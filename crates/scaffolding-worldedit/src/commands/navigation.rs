//! Navigation commands: move up and down between floors, through walls, and to the block in
//! view.

use super::{Actor, actor, add, args, height_of, info, info_to, run_edit};
use crate::args::Slot;
use crate::pattern::is_solid;
use crate::region::Direction;
use scaffolding_core::instance::block::{default_state, is_air};
use scaffolding_core::{BlockPos, CommandContext, CommandError, CommandResult, GameContext, Instance, PlayerId, Vec3};

pub(super) fn register(ctx: &mut GameContext) {
	add(ctx, &["unstuck", "!"], "navigation.unstuck", &[], &[], unstuck);
	add(ctx, &["ascend", "asc"], "navigation.ascend", &[Slot::Words(&["1", "2", "5"])], &[], ascend);
	add(ctx, &["descend", "desc"], "navigation.descend", &[Slot::Words(&["1", "2", "5"])], &[], descend);
	add(ctx, &["ceil"], "navigation.ceiling", &[Slot::Words(&["0", "1", "2"])], &[], ceil);
	add(ctx, &["thru"], "navigation.thru", &[], &[], thru);
	add(ctx, &["jumpto", "j"], "navigation.jumpto", &[], &[], jumpto);
	add(ctx, &["up"], "navigation.up", &[Slot::Words(&["5", "10", "20"])], &[], up);
}

/// The unit vector of a look direction.
fn look_vector(yaw: f32, pitch: f32) -> Vec3 {
	let (yaw, pitch) = ((yaw as f64).to_radians(), (pitch as f64).to_radians());
	Vec3::new(-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos())
}

/// The first block that is not air in the view of the player, in `range` blocks, and the block
/// before it. Blocks in chunks that are not loaded stop the trace.
pub(crate) fn trace(ctx: &GameContext, actor: &Actor, range: f64) -> Option<(BlockPos, BlockPos)> {
	let instance = ctx.instances.get(actor.instance)?;
	let direction = look_vector(actor.yaw, actor.pitch);
	let eye = actor.eye;
	let mut previous = BlockPos::containing(eye.x, eye.y, eye.z);
	let steps = (range / 0.1) as i32;
	for i in 1..=steps {
		let t = i as f64 * 0.1;
		let pos = BlockPos::containing(eye.x + direction.x * t, eye.y + direction.y * t, eye.z + direction.z * t);
		if pos == previous {
			continue;
		}
		let (min_y, max_y) = crate::edit::world_height(instance);
		if pos.y < min_y || pos.y > max_y {
			return None;
		}
		let state = instance.get_block(pos)?;
		if !is_air(state) {
			return Some((pos, previous));
		}
		previous = pos;
	}
	None
}

/// True if a player can stand at `pos`: the block and the block above it have no collision.
fn is_free(instance: &Instance, pos: BlockPos) -> bool {
	let open = |p: BlockPos| instance.get_block(p).is_some_and(|s| !is_solid(s));
	open(pos) && open(pos.offset(0, 1, 0))
}

fn is_floor(instance: &Instance, pos: BlockPos) -> bool {
	instance.get_block(pos).is_some_and(is_solid)
}

fn teleport(ctx: &mut GameContext, player: PlayerId, pos: BlockPos) {
	if let Some(p) = ctx.players.get_mut(player) {
		let (yaw, pitch) = (p.yaw, p.pitch);
		p.teleport(Vec3::new(pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5), yaw, pitch);
	}
}

fn instance<'a>(ctx: &'a GameContext, actor: &Actor) -> Result<&'a Instance, CommandError> {
	ctx.instances.get(actor.instance).ok_or_else(|| CommandError::new("Your world is not loaded"))
}

fn unstuck(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let (_, max_y) = height_of(ctx, &actor);
	let here = actor.block();
	let instance = instance(ctx, &actor)?;
	let free = (here.y..=max_y)
		.map(|y| BlockPos::new(here.x, y, here.z))
		.find(|p| is_free(instance, *p))
		.ok_or("No free space above you")?;
	teleport(ctx, actor.id, free);
	info(ctx, cmd, "There you go!");
	Ok(())
}

fn ascend(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let levels = args(cmd).int_or(0, 1)?.max(1);
	let (_, max_y) = height_of(ctx, &actor);
	let instance = instance(ctx, &actor)?;
	let mut pos = actor.block();
	let mut done = 0;
	for _ in 0..levels {
		let Some(next) = (pos.y + 1..=max_y)
			.map(|y| BlockPos::new(pos.x, y, pos.z))
			.find(|p| is_floor(instance, p.offset(0, -1, 0)) && is_free(instance, *p))
		else {
			break;
		};
		pos = next;
		done += 1;
	}
	if done == 0 {
		return Err("No free spot above you found".into());
	}
	teleport(ctx, actor.id, pos);
	info(ctx, cmd, format!("Ascended {done} levels."));
	Ok(())
}

fn descend(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let levels = args(cmd).int_or(0, 1)?.max(1);
	let (min_y, _) = height_of(ctx, &actor);
	let instance = instance(ctx, &actor)?;
	let mut pos = actor.block();
	let mut done = 0;
	for _ in 0..levels {
		let Some(next) = (min_y + 1..pos.y)
			.rev()
			.map(|y| BlockPos::new(pos.x, y, pos.z))
			.find(|p| is_floor(instance, p.offset(0, -1, 0)) && is_free(instance, *p))
		else {
			break;
		};
		pos = next;
		done += 1;
	}
	if done == 0 {
		return Err("No free spot below you found".into());
	}
	teleport(ctx, actor.id, pos);
	info(ctx, cmd, format!("Descended {done} levels."));
	Ok(())
}

/// Put glass under `pos` if there is air, and move the player to `pos`.
fn platform(ctx: &mut GameContext, actor: &Actor, pos: BlockPos) -> Result<(), CommandError> {
	let glass = default_state("glass").unwrap_or(0);
	let below = pos.offset(0, -1, 0);
	run_edit(ctx, actor, |edit| {
		if is_air(edit.get_or_air(below)) {
			edit.set(below, glass)?;
		}
		Ok(())
	})?;
	teleport(ctx, actor.id, pos);
	Ok(())
}

fn ceil(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let clearance = args(cmd).int_or(0, 0)?.max(0);
	let (_, max_y) = height_of(ctx, &actor);
	let here = actor.block();
	let instance = instance(ctx, &actor)?;
	let ceiling = (here.y + 2..=max_y).find(|y| is_floor(instance, BlockPos::new(here.x, *y, here.z))).ok_or("No ceiling found")?;
	let target = BlockPos::new(here.x, ceiling - 2 - clearance, here.z);
	if target.y <= here.y {
		return Err("No space under the ceiling".into());
	}
	platform(ctx, &actor, target)?;
	info(ctx, cmd, "Whoosh!");
	Ok(())
}

fn up(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let distance = args(cmd).int_or(0, 0)?;
	if distance < 1 {
		return Err("Usage: /up <distance>".into());
	}
	let (_, max_y) = height_of(ctx, &actor);
	let here = actor.block();
	let target = here.offset(0, distance, 0);
	let instance = instance(ctx, &actor)?;
	if target.y + 1 > max_y || !(here.y + 1..=target.y + 1).all(|y| instance.get_block(BlockPos::new(here.x, y, here.z)).is_some_and(|s| !is_solid(s))) {
		return Err("You would hit something above you".into());
	}
	platform(ctx, &actor, target)?;
	info(ctx, cmd, "Whoosh!");
	Ok(())
}

/// Move the player to the top of the block in view. The navigation wand uses it.
pub(crate) fn jump_to(ctx: &mut GameContext, actor: &Actor) -> Result<(), CommandError> {
	let (target, _) = trace(ctx, actor, 300.0).ok_or("No block in sight (or too far)")?;
	let (_, max_y) = height_of(ctx, actor);
	let instance = instance(ctx, actor)?;
	let spot = (target.y + 1..=max_y)
		.map(|y| BlockPos::new(target.x, y, target.z))
		.find(|p| is_free(instance, *p))
		.ok_or("No free space there")?;
	teleport(ctx, actor.id, spot);
	info_to(ctx, actor.id, "Poof!");
	Ok(())
}

/// Move the player through the wall in front. The navigation wand uses it.
pub(crate) fn pass_through(ctx: &mut GameContext, actor: &Actor) -> Result<(), CommandError> {
	let direction = Direction::of_look(actor.yaw, actor.pitch);
	let instance = instance(ctx, actor)?;
	let mut pos = actor.block();
	let mut wall = false;
	for _ in 0..64 {
		pos = pos.offset(direction.dx, direction.dy, direction.dz);
		if instance.get_block(pos).is_none() {
			break;
		}
		if !is_free(instance, pos) {
			wall = true;
		} else if wall {
			teleport(ctx, actor.id, pos);
			info_to(ctx, actor.id, "Whoosh!");
			return Ok(());
		}
	}
	Err("Nothing to pass through (or no free spot behind it)".into())
}

fn thru(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	pass_through(ctx, &actor)
}

fn jumpto(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	jump_to(ctx, &actor)
}
