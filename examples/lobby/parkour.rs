//! A parkour course in the lobby, made with the public API of `scaffolding-lobby` only.
//!
//! A course has a start, checkpoints in order, and a finish. Each point is a block position: a
//! player is at the point when its feet are in that block (a pressure plate) or on top of it (a
//! solid block). The timer starts on the start plate, and the action bar shows it.
//!
//! The course uses the events of the lobby plugin:
//! - `LobbyFall`: a player that runs the course goes back to its last checkpoint, not to the
//!   spawn of the lobby.
//! - `LobbyExit`: a player that leaves the lobby stops its run.
//!
//! The state of a run is a `Run` attachment on the player. The best times are in the `Records`
//! resource while the server runs.

use scaffolding::event::{Priority, ServerTick};
use scaffolding::lobby::events::{LobbyExit, LobbyFall};
use scaffolding::ui::sound::Sound;
use scaffolding::{BlockPos, Cancellable, GameContext, InstanceId, Player, PlayerId, TextColor, TextComponent, Vec3};
use std::collections::HashMap;

/// The ticks between two updates of the timer in the action bar.
const TIMER_PERIOD: u64 = 2;

/// A parkour course.
#[derive(Debug, Clone)]
pub struct Parkour {
	/// The name that players see.
	pub name: String,
	pub start: BlockPos,
	/// The checkpoints, in the order that players must reach them.
	pub checkpoints: Vec<BlockPos>,
	pub finish: BlockPos,
}

impl Parkour {
	pub fn new(name: impl Into<String>, start: BlockPos, finish: BlockPos) -> Self {
		Self {
			name: name.into(),
			start,
			checkpoints: Vec::new(),
			finish,
		}
	}

	/// Add a checkpoint after the others.
	pub fn checkpoint(mut self, position: BlockPos) -> Self {
		self.checkpoints.push(position);
		self
	}

	fn point_at(&self, feet: BlockPos) -> Option<Point> {
		let at = |p: BlockPos| feet == p || feet == BlockPos::new(p.x, p.y + 1, p.z);
		if at(self.start) {
			return Some(Point::Start);
		}
		if at(self.finish) {
			return Some(Point::Finish);
		}
		self.checkpoints.iter().position(|c| at(*c)).map(Point::Checkpoint)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Point {
	Start,
	Checkpoint(usize),
	Finish,
}

/// The attachment of a player in the lobby: its run, and the point under it at the last tick.
#[derive(Debug, Clone, Default)]
struct Runner {
	run: Option<Run>,
	last_point: Option<Point>,
}

#[derive(Debug, Clone)]
struct Run {
	/// The index of the next checkpoint (equal to the number of checkpoints when only the finish
	/// is left).
	next: usize,
	start_tick: u64,
	/// Where a fall puts the player: the last checkpoint, or the start.
	respawn: (Vec3, f32, f32),
}

/// The best times in ticks, by player name, while the server runs.
#[derive(Debug, Default)]
struct Records(HashMap<String, u64>);

/// Add the course to a lobby instance. Call it one time.
pub fn install(ctx: &mut GameContext, lobby: InstanceId, course: Parkour) {
	ctx.resources.insert(Records::default());
	ctx.events.listen::<ServerTick>().priority(Priority::NORMAL).handle(move |ctx, _| tick(ctx, lobby, &course));
	// A fall during a run goes back to the last checkpoint.
	ctx.events.on(|ctx, e: &mut LobbyFall| {
		if to_checkpoint(ctx, e.player) {
			e.cancel();
		}
	});
	ctx.events.on(|ctx, e: &mut LobbyExit| {
		if let Some(p) = ctx.players.get_mut(e.player) {
			p.detach::<Runner>();
		}
	});
}

/// Stop the run of a player. Returns false if it had no run.
pub fn cancel_run(ctx: &mut GameContext, player: PlayerId) -> bool {
	let Some(p) = ctx.players.get_mut(player) else { return false };
	let Some(runner) = p.get_mut::<Runner>() else { return false };
	if runner.run.take().is_none() {
		return false;
	}
	p.send_action_bar(TextComponent::new("Parkour cancelled").color(TextColor::Red));
	true
}

/// Put a player that runs the course at its last checkpoint. Returns false if it has no run.
fn to_checkpoint(ctx: &mut GameContext, player: PlayerId) -> bool {
	let Some(p) = ctx.players.get_mut(player) else { return false };
	let Some((position, yaw, pitch)) = p.get::<Runner>().and_then(|r| r.run.as_ref()).map(|r| r.respawn) else {
		return false;
	};
	p.set_velocity(Vec3::new(0.0, 0.0, 0.0));
	p.set_fall_distance(0.0);
	p.teleport(position, yaw, pitch);
	true
}

fn seconds(ticks: u64) -> String {
	format!("{:.2} s", ticks as f64 / 20.0)
}

fn feet(position: Vec3) -> BlockPos {
	BlockPos::new(position.x.floor() as i32, position.y.floor() as i32, position.z.floor() as i32)
}

/// The center of the top of a point, where a fall puts the player.
fn respawn_at(point: BlockPos, yaw: f32) -> (Vec3, f32, f32) {
	(Vec3::new(point.x as f64 + 0.5, point.y as f64, point.z as f64 + 0.5), yaw, 0.0)
}

/// Check the points under the players in the lobby. Runs each tick.
fn tick(ctx: &mut GameContext, lobby: InstanceId, course: &Parkour) {
	let players: Vec<PlayerId> = ctx.players.in_instance(lobby).map(|p| p.id).collect();
	let now = ctx.tick;
	for player in players {
		let Some(p) = ctx.players.get_mut(player) else { continue };
		// Take the state out of the player, and put it back after the checks.
		let mut runner = p.detach::<Runner>().unwrap_or_default();
		let point = course.point_at(feet(p.position));
		let changed = runner.last_point != point;
		runner.last_point = point;
		let finished = step(p, &mut runner, course, point, changed, now);
		let name = p.name.clone();
		p.attach(runner);
		if let Some(ticks) = finished {
			finish(ctx, player, name, course, ticks);
		}
	}
}

/// Update the run of one player. Returns the time if the player finished the course.
fn step(p: &mut Player, runner: &mut Runner, course: &Parkour, point: Option<Point>, changed: bool, now: u64) -> Option<u64> {
	let flying = p.is_flying();
	if flying && runner.run.take().is_some() {
		p.send_action_bar(TextComponent::new("Parkour cancelled").color(TextColor::Red));
		p.send_message(TextComponent::new("You cannot fly in parkour.").color(TextColor::Red));
		return None;
	}
	match point {
		// The timer starts again while the player stands on the start.
		Some(Point::Start) if !flying => {
			runner.run = Some(Run {
				next: 0,
				start_tick: now,
				respawn: respawn_at(course.start, p.yaw),
			});
			if changed {
				p.send_message(TextComponent::new(format!("Parkour started: {}. Go!", course.name)).color(TextColor::Green));
				p.play_sound(&Sound::new("minecraft:block.note_block.pling"));
			}
		}
		Some(Point::Checkpoint(index)) if changed => {
			let run = runner.run.as_mut()?;
			if index != run.next {
				if index > run.next {
					p.send_message(TextComponent::new("You missed a checkpoint.").color(TextColor::Red));
				}
				return None;
			}
			let checkpoint = *course.checkpoints.get(index)?;
			run.next = index + 1;
			run.respawn = respawn_at(checkpoint, p.yaw);
			let ticks = now.saturating_sub(run.start_tick);
			p.send_message(TextComponent::new(format!("Checkpoint {}/{} ({})", index + 1, course.checkpoints.len(), seconds(ticks))).color(TextColor::Aqua));
			p.play_sound(&Sound::new("minecraft:entity.experience_orb.pickup"));
		}
		Some(Point::Finish) if changed => {
			let run = runner.run.as_ref()?;
			if run.next < course.checkpoints.len() {
				p.send_message(TextComponent::new(format!("You need all {} checkpoints.", course.checkpoints.len())).color(TextColor::Red));
				return None;
			}
			let ticks = now.saturating_sub(run.start_tick);
			runner.run = None;
			return Some(ticks);
		}
		_ => {
			if let Some(run) = &runner.run
				&& now.is_multiple_of(TIMER_PERIOD)
			{
				let text = format!("{}: {}", course.name, seconds(now.saturating_sub(run.start_tick)));
				p.send_action_bar(TextComponent::new(text).color(TextColor::Yellow));
			}
		}
	}
	None
}

/// Tell the player its time, and tell all players about a new record.
fn finish(ctx: &mut GameContext, player: PlayerId, name: String, course: &Parkour, ticks: u64) {
	let previous = ctx.resources.get::<Records>().and_then(|r| r.0.get(&name).copied());
	let record = previous.is_none_or(|best| ticks < best);
	if let Some(p) = ctx.players.get(player) {
		p.send_message(TextComponent::new(format!("You finished {} in {}!", course.name, seconds(ticks))).color(TextColor::Gold));
		p.play_sound(&Sound::new("minecraft:ui.toast.challenge_complete"));
	}
	if record {
		if let Some(records) = ctx.resources.get_mut::<Records>() {
			records.0.insert(name.clone(), ticks);
		}
		ctx.players.broadcast(TextComponent::new(format!("{name} set a record on {}: {}", course.name, seconds(ticks))).color(TextColor::Gold));
	}
}
