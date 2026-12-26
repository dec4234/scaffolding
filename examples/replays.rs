//! In-game replays: record what a player sees and does in an arena, then watch it again.
//!
//! The server records the PLAY packets of the player (`Player::start_recording`). A replay makes
//! the viewer a spectator of `SpectatorPlugin` in an empty instance, turns off the chunk sends of
//! the server for the viewer (`Player::set_chunk_streaming`), and sends the recorded packets at
//! their recorded times through a `ReplayView`. The view lets only the world through (chunks,
//! blocks, entities, sounds and particles), and shows the recorded player as a player entity.
//!
//! The spectator is not in the vanilla spectator mode: it flies in adventure mode and has
//! control items in the hotbar. The teleporter shows the recorded player (a target of
//! `spectator::set_target_provider`), and auto follow keeps the viewer near it. The first-person
//! view (`ReplayView::set_first_person`) puts the camera of the viewer on the recorded player.
//!
//! Run: `cargo run --example replays`, then in the game:
//! - `/record`: go to the arena and start a recording. Build, break blocks, and walk near the NPC.
//! - `/record stop`: stop the recording and go back to the lobby.
//! - `/replay <name> [speed]`: watch a recording (for example `/replay Steve-1 2`). Fly around
//!   while it plays, and use the hotbar:
//!   - Teleporter (compass): teleport to the recorded player.
//!   - First Person View (eye of ender): watch from the eyes of the recorded player. Sneak, or
//!     use the item again, to fly freely again.
//!   - Spectator Settings (comparator): the flight speed, auto follow, and other spectators.
//!   - Return to Lobby (red bed): stop the replay.
//! - `/replay view`: change between the first-person view and free flight.
//! - `/replay stop`: stop the replay early.
//! - `/spectate`: be a spectator in the lobby or the arena, and spectate the other players.
//!   Use the red bed to stop.

use scaffolding::command::{ArgumentType, CommandResult, argument, literal};
use scaffolding::event::{PlayerLeave, PlayerPreJoin, PlayerToggleSneak};
use scaffolding::instance::dimension::DimensionType;
use scaffolding::instance::generator::{FlatGenerator, FlatLayer, VoidGenerator};
use scaffolding::network::recording::{Direction, EXTENSION, Recording, ReplayView};
use scaffolding::player::gamemode::GameMode;
use scaffolding::spectator::{self, SpectatorControl, SpectatorItemUse, SpectatorLeave, SpectatorPlugin, SpectatorTarget, TargetKey};
use scaffolding::sandstone::protocol::game::world::block_states::{BEDROCK, GRASS_BLOCK, STONE};
use scaffolding::sandstone::protocol::packets::Packet;
use scaffolding::sandstone::protocol::packets::packet_parts::player::TeleportFlags;
use scaffolding::{Cancellable, GameContext, ItemStack, TextColor, TextComponent, Instance, InstanceId, NpcLook, PlayerId, PlayerNpc, Plugin, Server, ServerConfig, Vec3};
use scaffolding_example_tools::ExampleTools;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

const FOLDER: &str = "replays";
/// The ID of the control item that changes the first-person view.
const FIRST_PERSON: &str = "first_person";
/// The hotbar slot of the first-person control item.
const FIRST_PERSON_SLOT: u8 = 2;
/// An empty hotbar slot. In first person the viewer holds it, and the replay shows the held item
/// of the recorded player in it.
const EMPTY_SLOT: u8 = 1;
/// In first person, the viewer's own player stays this near the recorded player. Auto follow
/// does not move it (it moves the viewer only farther than 12 blocks), because the place behind
/// the recorded player can be in the ground, and a player in a block sees a dark screen.
const FIRST_PERSON_RANGE: f64 = 8.0;

struct Worlds {
	lobby: InstanceId,
	arena: InstanceId,
	/// An empty instance. The viewers of replays are here, and the replay sends their world.
	theater: InstanceId,
}

/// The number of recordings of each player in this run of the server, for the names.
#[derive(Default)]
struct Names(HashMap<String, u32>);

/// A recording that is decoded and ready to play.
struct Tape {
	packets: Vec<(Duration, Direction, Packet)>,
	/// The first position of the recorded player.
	start: Option<Vec3>,
	/// The entity ID of the recorded player.
	entity: Option<i32>,
}

/// A replay that plays for one viewer.
struct Playback {
	tape: Tape,
	next: usize,
	time: Duration,
	speed: f64,
	view: ReplayView,
}

#[derive(Default)]
struct Playbacks(HashMap<PlayerId, Playback>);

fn recording_path(name: &str) -> PathBuf {
	PathBuf::from(FOLDER).join(format!("{name}.{EXTENSION}"))
}

fn worlds(ctx: &GameContext) -> &Worlds {
	ctx.resources.get::<Worlds>().expect("added in on_enable")
}

fn start_recording(ctx: &mut GameContext, player: PlayerId) -> CommandResult {
	if ctx.resources.get::<Playbacks>().is_some_and(|p| p.0.contains_key(&player)) {
		return Err("Stop the replay first".into());
	}
	if spectator::is_spectating(ctx, player) {
		return Err("Stop spectating first".into());
	}
	let arena = worlds(ctx).arena;
	let spawn = ctx.instances.get(arena).ok_or("The arena was removed")?.spawn.position();
	let p = ctx.players.get(player).ok_or("You are not online")?;
	let count = ctx.resources.get_or_insert_with(Names::default).0.entry(p.name.clone()).or_default();
	*count += 1;
	let name = format!("{}-{count}", p.name);
	// Start first: the move to the arena sends the chunks and the entities that the replay needs.
	p.start_recording(recording_path(&name)).map_err(|e| format!("Cannot record: {e}"))?;
	p.send_message(format!("Recording {name}. Use /record stop to stop."));
	ctx.transfer(player, arena, spawn);
	Ok(())
}

fn stop_recording(ctx: &mut GameContext, player: PlayerId) -> CommandResult {
	let lobby = worlds(ctx).lobby;
	let spawn = ctx.instances.get(lobby).ok_or("The lobby was removed")?.spawn.position();
	let p = ctx.players.get(player).ok_or("You are not online")?;
	let stopped = p.stop_recording().ok_or("You do not record")?;
	ctx.transfer(player, lobby, spawn);
	// The writer thread closes the file in the background.
	ctx.scheduler.spawn_async_then(stopped.finished(), move |ctx, result| {
		let Some(p) = ctx.players.get(player) else { return };
		match result {
			Ok(summary) => {
				let name = summary.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
				p.send_message(format!(
					"Saved {name}: {} packets in {:.1} s. Watch it with /replay {name}",
					summary.records,
					summary.duration.as_secs_f64()
				));
			}
			Err(e) => p.send_message(format!("The recording failed: {e}")),
		}
	});
	Ok(())
}

/// Read and decode a recording off the game loop.
fn load(name: &str) -> Result<Tape, String> {
	let recording = Recording::read(recording_path(name)).map_err(|e| format!("Cannot read {name}: {e}"))?;
	if !recording.info.is_current_protocol() {
		return Err(format!("{name} is for protocol {}, not for this server", recording.info.protocol));
	}
	let mut start = None;
	let mut packets = Vec::with_capacity(recording.records.len());
	for record in &recording.records {
		let Ok(packet) = record.decode() else { continue };
		if start.is_none() {
			start = match (&packet, record.direction) {
				(Packet::SyncPlayerPosition(p), Direction::Clientbound) if p.flags == TeleportFlags::default() => Some(Vec3::new(p.x, p.y, p.z)),
				(Packet::SetPlayerPosition(p), Direction::Serverbound) => Some(Vec3::new(p.x, p.y, p.z)),
				(Packet::SetPlayerPositionRotation(p), Direction::Serverbound) => Some(Vec3::new(p.x, p.y, p.z)),
				_ => None,
			};
		}
		packets.push((record.time, record.direction, packet));
	}
	Ok(Tape {
		packets,
		start,
		entity: recording.info.player_entity_id,
	})
}

fn play(ctx: &mut GameContext, viewer: PlayerId, name: String, speed: f64) -> CommandResult {
	let p = ctx.players.get(viewer).ok_or("You are not online")?;
	if p.is_recording() {
		return Err("Stop the recording first".into());
	}
	if ctx.resources.get::<Playbacks>().is_some_and(|p| p.0.contains_key(&viewer)) {
		return Err("A replay plays already. Use /replay stop".into());
	}
	p.send_message(format!("Loading {name}..."));
	let loading = tokio::task::spawn_blocking(move || load(&name));
	ctx.scheduler.spawn_async_then(loading, move |ctx, result| {
		let tape = match result {
			Ok(Ok(tape)) => tape,
			Ok(Err(e)) => return message(ctx, viewer, e),
			Err(e) => return message(ctx, viewer, format!("The load failed: {e}")),
		};
		begin(ctx, viewer, tape, speed);
	});
	Ok(())
}

fn message(ctx: &GameContext, player: PlayerId, text: String) {
	if let Some(p) = ctx.players.get(player) {
		p.send_message(text);
	}
}

fn begin(ctx: &mut GameContext, viewer: PlayerId, tape: Tape, speed: f64) {
	let theater = worlds(ctx).theater;
	let actor = ctx.new_entity_id();
	let online: Vec<_> = ctx.players.values().map(|p| p.uuid).collect();
	let Some(p) = ctx.players.get_mut(viewer) else { return };
	if ctx.resources.get::<Playbacks>().is_some_and(|p| p.0.contains_key(&viewer)) {
		return;
	}
	let Some(start) = tape.start else {
		p.send_message("The recording has no position of the player");
		return;
	};
	let view = ReplayView::new(p.entity_id(), p.uuid, actor, "Recorded").recorded_entity(tape.entity).keep_players(online).first_person_hand(EMPTY_SLOT);
	p.send_message(format!("Playing {} packets at {speed}x. Use /replay stop to stop.", tape.packets.len()));
	// Fly with the control items of a spectator.
	if let Err(e) = spectator::start(ctx, viewer) {
		message(ctx, viewer, format!("Cannot spectate: {e}"));
		return;
	}
	// Watch from behind and above the start of the recorded player.
	ctx.transfer(viewer, theater, Vec3::new(start.x, start.y + 3.0, start.z - 5.0));
	ctx.resources.get_or_insert_with(Playbacks::default).0.insert(
		viewer,
		Playback {
			tape,
			next: 0,
			time: Duration::ZERO,
			speed,
			view,
		},
	);
	// The transfer runs after this handler and sends the empty chunks of the theater. After it,
	// the replay sends the chunks.
	ctx.scheduler.run_later(1, move |ctx| {
		if let Some(p) = ctx.players.get_mut(viewer) {
			p.set_chunk_streaming(false);
		}
	});
}

/// Send the packets that are due, for each replay.
fn tick(ctx: &mut GameContext) {
	let tick = Duration::from_secs_f64(1.0 / f64::from(ctx.config.tps.max(1)));
	let Some(mut playbacks) = ctx.resources.remove::<Playbacks>() else { return };
	let mut done = Vec::new();
	let mut keep_near = Vec::new();
	for (viewer, playback) in &mut playbacks.0 {
		let Some(p) = ctx.players.get(*viewer) else {
			done.push(*viewer);
			continue;
		};
		// Wait one tick for the transfer and the pause of the chunk sends.
		if p.chunk_streaming() {
			continue;
		}
		playback.time += tick.mul_f64(playback.speed);
		while let Some((time, direction, packet)) = playback.tape.packets.get(playback.next) {
			if *time > playback.time {
				break;
			}
			let packets = match direction {
				Direction::Clientbound => playback.view.clientbound(packet.clone()),
				Direction::Serverbound => playback.view.serverbound(packet),
			};
			for packet in packets {
				p.connection.send(packet);
			}
			playback.next += 1;
		}
		if playback.next >= playback.tape.packets.len() {
			done.push(*viewer);
		}
		if playback.view.is_first_person()
			&& let Some(actor) = playback.view.actor_position()
			&& distance(actor, p.position) > FIRST_PERSON_RANGE
		{
			keep_near.push((*viewer, actor));
		}
	}
	for (viewer, actor) in keep_near {
		if let Some(p) = ctx.players.get_mut(viewer) {
			// The recorded player was there, so the place is not in a block.
			p.teleport(actor, p.yaw, p.pitch);
		}
	}
	for viewer in done {
		if let Some(playback) = playbacks.0.remove(&viewer) {
			finish(ctx, viewer, playback);
		}
	}
	ctx.resources.insert(playbacks);
}

fn finish(ctx: &mut GameContext, viewer: PlayerId, mut playback: Playback) {
	let lobby = worlds(ctx).lobby;
	let Some(spawn) = ctx.instances.get(lobby).map(|i| i.spawn.position()) else { return };
	let Some(p) = ctx.players.get(viewer) else { return };
	for packet in playback.view.cleanup() {
		p.connection.send(packet);
	}
	p.send_message("The replay ended");
	// The viewer gets its items and game mode again.
	let _ = spectator::stop(ctx, viewer);
	// The transfer turns the chunk sends on again.
	ctx.transfer(viewer, lobby, spawn);
}

fn stop_replay(ctx: &mut GameContext, viewer: PlayerId) -> CommandResult {
	let playback = ctx.resources.get_mut::<Playbacks>().and_then(|p| p.0.remove(&viewer)).ok_or("No replay plays")?;
	finish(ctx, viewer, playback);
	Ok(())
}

/// Watch from the eyes of the recorded player (`Some(true)`), fly freely (`Some(false)`), or
/// change between the two (`None`).
fn set_first_person(ctx: &mut GameContext, viewer: PlayerId, first_person: Option<bool>) -> CommandResult {
	let playback = ctx.resources.get_mut::<Playbacks>().and_then(|p| p.0.get_mut(&viewer)).ok_or("No replay plays")?;
	let on = first_person.unwrap_or(!playback.view.is_first_person());
	let packets = playback.view.set_first_person(on);
	let spawned = playback.view.actor_spawned();
	let actor = playback.view.actor_position().map(|position| (position, playback.view.actor_rotation()));
	let p = ctx.players.get_mut(viewer).ok_or("You are not online")?;
	for packet in packets {
		p.connection.send(packet);
	}
	if on {
		p.set_held_slot(EMPTY_SLOT);
		// Leave the place of auto follow, that can be in the ground.
		if let Some((position, _)) = actor {
			p.teleport(position, p.yaw, p.pitch);
		}
		let text = if spawned {
			"First-person view. Sneak to fly freely."
		} else {
			"First-person view when the recorded player appears. Sneak to fly freely."
		};
		p.send_message(TextComponent::new(text).color(TextColor::Gray));
	} else if let Some((position, (yaw, pitch))) = actor {
		// Leave the view where the recorded player is, and look the same way.
		p.teleport(position, yaw, pitch);
	}
	Ok(())
}

fn distance(a: Vec3, b: Vec3) -> f64 {
	((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

/// True if the viewer watches a replay in first person.
fn is_first_person(ctx: &GameContext, viewer: PlayerId) -> bool {
	ctx.resources.get::<Playbacks>().and_then(|p| p.0.get(&viewer)).is_some_and(|p| p.view.is_first_person())
}

/// The recorded player of the replay of a viewer, for the teleporter.
fn replay_targets(ctx: &GameContext, viewer: PlayerId) -> Vec<SpectatorTarget> {
	match ctx.resources.get::<Playbacks>().and_then(|p| p.0.get(&viewer)) {
		Some(playback) => playback.view.actor_position().map(|position| SpectatorTarget::new(TargetKey::Custom("actor".into()), "Recorded", position).with_details(["The recorded player"])).into_iter().collect(),
		// Not in a replay: the players in the instance.
		None => spectator::player_targets(ctx, viewer),
	}
}

/// Start or stop spectating outside a replay.
fn spectate(ctx: &mut GameContext, player: PlayerId) -> CommandResult {
	if ctx.resources.get::<Playbacks>().is_some_and(|p| p.0.contains_key(&player)) {
		return Err("Stop the replay first".into());
	}
	if spectator::is_spectating(ctx, player) {
		spectator::stop(ctx, player)?;
	} else {
		spectator::start(ctx, player)?;
	}
	Ok(())
}

fn flat(top: i32, biome: &str) -> Instance {
	let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(top, 3)];
	Instance::new(DimensionType::OVERWORLD, FlatGenerator::new(&DimensionType::OVERWORLD, &layers, biome))
}

struct Replays;

impl Plugin for Replays {
	fn name(&self) -> &str {
		"replays"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let lobby = ctx.instances.add(flat(GRASS_BLOCK, "minecraft:plains"));
		let arena = ctx.instances.add(flat(STONE, "minecraft:desert"));
		let theater = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, VoidGenerator));
		ctx.resources.insert(Worlds {
			lobby,
			arena,
			theater,
		});
		// An NPC that turns its head to the nearest player, so the replay has a moving entity.
		let spawn = ctx.instances.get(arena).map(|i| i.spawn.position()).unwrap_or(Vec3::new(0.5, -60.0, 0.5));
		PlayerNpc::new("Guide", Vec3::new(spawn.x + 4.0, spawn.y, spawn.z + 4.0)).look(NpcLook::NearestPlayer(16.0)).spawn(ctx, arena);

		ctx.commands.register(
			literal("record")
				.executes(|ctx, cmd| start_recording(ctx, cmd.player()?))
				.then(literal("stop").executes(|ctx, cmd| stop_recording(ctx, cmd.player()?))),
		);
		let speed = |ctx: &mut GameContext, cmd: &scaffolding::CommandContext, speed: f64| {
			let name = cmd.args.string("name").ok_or("Name a recording")?.to_string();
			play(ctx, cmd.player()?, name, speed)
		};
		ctx.commands.register(
			literal("replay")
				.then(literal("stop").executes(|ctx, cmd| stop_replay(ctx, cmd.player()?)))
				.then(literal("view").executes(|ctx, cmd| set_first_person(ctx, cmd.player()?, None)))
				.then(
				argument("name", ArgumentType::Word)
					.suggests(|ctx, _, _| ctx.resources.get::<Names>().map_or_else(Vec::new, |n| n.0.iter().flat_map(|(name, count)| (1..=*count).map(move |i| format!("{name}-{i}"))).collect()))
					.executes(move |ctx, cmd| speed(ctx, cmd, 1.0))
					.then(argument("speed", ArgumentType::float_range(0.25, 8.0)).executes(move |ctx, cmd| {
						let value = cmd.args.float("speed").unwrap_or(1.0);
						speed(ctx, cmd, value)
					})),
			),
		);

		ctx.commands.register(literal("spectate").executes(|ctx, cmd| spectate(ctx, cmd.player()?)));
		spectator::set_target_provider(ctx, replay_targets);
		// "Return to Lobby" in a replay stops the replay. Outside a replay, the plugin stops the
		// spectating.
		ctx.events.on(|ctx, e: &mut SpectatorLeave| {
			if stop_replay(ctx, e.player).is_ok() {
				e.cancel();
			}
		});

		ctx.events.on(|ctx, e: &mut SpectatorItemUse| {
			if e.id == FIRST_PERSON
				&& let Err(error) = set_first_person(ctx, e.player, None)
				&& let Some(p) = ctx.players.get(e.player)
			{
				p.send_message(error.0.color(TextColor::Red));
			}
		});
		// Sneak leaves the first-person view, like the vanilla spectator mode.
		ctx.events.on(|ctx, e: &mut PlayerToggleSneak| {
			if e.sneaking && is_first_person(ctx, e.player) {
				let _ = set_first_person(ctx, e.player, Some(false));
			}
		});

		ctx.scheduler.run_every(1, |ctx, _| tick(ctx));
		ctx.events.on(move |_, e: &mut PlayerPreJoin| {
			e.set_instance(lobby);
			e.game_mode = GameMode::Creative;
		});
		ctx.events.on(|ctx, e: &mut PlayerLeave| {
			if let Some(playbacks) = ctx.resources.get_mut::<Playbacks>() {
				playbacks.0.remove(&e.player.id);
			}
		});
	}
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let config = ServerConfig::load_or_create("scaffolding.toml")?;
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;
	let eye = ItemStack::of("ender_eye")
		.ok_or_else(|| anyhow::anyhow!("no ender_eye item"))?
		.with_name(TextComponent::new("First Person View").color(TextColor::Aqua).italic(false))
		.with_lore([TextComponent::new("Right-click to watch from the eyes of the recorded player").color(TextColor::Gray).italic(false)]);
	let spectators = SpectatorPlugin::new().follow_by_default(true).control(SpectatorControl::new(FIRST_PERSON_SLOT, eye, FIRST_PERSON));
	Server::builder(config).plugin(spectators).plugin(Replays).plugin(ExampleTools::new().operator_by_default()).build().run().await
}
