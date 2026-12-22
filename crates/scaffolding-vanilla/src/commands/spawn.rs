//! `/seed`, `/setworldspawn` and `/spawnpoint`.
//!
//! ```text
//! /seed
//! /setworldspawn [<pos>] [<rotation>]
//! /spawnpoint [<targets>] [<pos>] [<rotation>]
//! ```
//!
//! `/seed` shows the seed of `LevelPlugin`. `/setworldspawn` changes the spawn point of the
//! instance of the sender (the console uses the default instance of `LevelPlugin`, or the
//! first instance). `LevelPlugin` saves the spawn point of the default instance in `level.dat`.
//!
//! `/spawnpoint` sets a forced `RespawnPoint` (no bed or anchor is necessary) in the instance of
//! the sender. `RespawnPlugin` registers it, because only that plugin uses the point when a
//! player respawns.
//!
//! The position is the block at the coordinates. Without a position, the commands use the block
//! of the sender. The rotation is `<yaw> <pitch>`. The spawn point keeps only the yaw.

use super::target::{command_origin, describe_players, players, players_argument};
use super::teleport::angle;
use super::tell;
use crate::VanillaLevel;
use crate::respawn::{RespawnPoint, set_respawn_point};
use scaffolding_core::command::{ArgumentType, CommandNode, Commands, argument, literal};
use scaffolding_core::instance::dimension::DimensionKey;
use scaffolding_core::sandstone::protocol::packets::{Packet, SetDefaultSpawnPositionPacket};
use scaffolding_core::sandstone::protocol_types::datatypes::game_types::Position;
use scaffolding_core::{BlockPos, CommandContext, CommandError, CommandResult, CommandSender, GameContext, InstanceId, Location};

pub(super) fn register(commands: &mut Commands) {
	commands.register(literal("seed").requires_permission_or_level("scaffolding.command.seed", 2).executes(seed));
	commands.register(with_position(literal("setworldspawn").requires_permission_or_level("scaffolding.command.setworldspawn", 2), set_world_spawn));
}

/// Build the vanilla `/spawnpoint [<targets>] [<pos>] [<rotation>]` command, with the permission
/// node `scaffolding.command.spawnpoint` (default: level 2). `RespawnPlugin` registers it.
pub fn spawnpoint_command() -> CommandNode {
	let targets = with_position(players_argument("targets"), set_spawnpoint);
	with_position(literal("spawnpoint").requires_permission_or_level("scaffolding.command.spawnpoint", 2), set_spawnpoint).then(targets)
}

type Handler = fn(&mut GameContext, &CommandContext) -> CommandResult;

/// Add `[<pos>] [<rotation>]` to `node`, each level with `handler`.
fn with_position(node: CommandNode, handler: Handler) -> CommandNode {
	node.executes(handler).then(
		argument("pos", ArgumentType::Position)
			.executes(handler)
			.then(argument("rotation", ArgumentType::Rotation).executes(handler)),
	)
}

fn seed(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let level = VanillaLevel::get(ctx).ok_or("There is no vanilla level, so there is no seed")?;
	let seed = level.seed();
	cmd.reply(ctx, format!("Seed: [{seed}]"));
	Ok(())
}

/// The instance, the block and the yaw of the command: the arguments, or the sender.
fn target_point(ctx: &GameContext, cmd: &CommandContext) -> Result<(InstanceId, BlockPos, f32), CommandError> {
	let (instance, origin) = match cmd.sender {
		CommandSender::Player(_) => command_origin(ctx, cmd.sender),
		_ => console_origin(ctx),
	}
	.ok_or("There is no world")?;
	let position = cmd.args.position("pos").unwrap_or(origin.position);
	let block = BlockPos::new(position.x.floor() as i32, position.y.floor() as i32, position.z.floor() as i32);
	let world = ctx.instances.get(instance).ok_or("The world is unavailable")?;
	let dimension = world.dimension_type;
	if block.y < dimension.min_y || block.y >= dimension.min_y + dimension.height {
		return Err("That position is out of this world!".into());
	}
	let yaw = match cmd.args.rotation("rotation") {
		Some(rotation) => {
			let (yaw, _) = rotation.split_once(' ').ok_or("Specify both yaw and pitch")?;
			angle(yaw, origin.yaw)?
		}
		None => origin.yaw,
	};
	Ok((instance, block, yaw))
}

/// The origin of the console: the spawn point of the default instance of `LevelPlugin`, or of the
/// first instance.
fn console_origin(ctx: &GameContext) -> Option<(InstanceId, Location)> {
	let id = VanillaLevel::get(ctx).and_then(VanillaLevel::default_instance).or_else(|| ctx.instances.iter().next().map(|(id, _)| id))?;
	let world = ctx.instances.get(id)?;
	Some((id, Location::new(world.spawn.position(), world.spawn.yaw, 0.0)))
}

fn describe_point(block: BlockPos, yaw: f32, dimension: &DimensionKey) -> String {
	format!("{}, {}, {} [{yaw}] in {}", block.x, block.y, block.z, dimension.as_str())
}

fn set_world_spawn(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let (instance, block, yaw) = target_point(ctx, cmd)?;
	let world = ctx.instances.get_mut(instance).ok_or("The world is unavailable")?;
	world.spawn.x = block.x;
	world.spawn.y = block.y;
	world.spawn.z = block.z;
	world.spawn.yaw = yaw;
	let dimension = world.dimension_key.clone();
	// As in vanilla, the compasses of the players in the instance point to the new spawn.
	let identifier = dimension.identifier().map_err(|_| "The dimension key is not a valid identifier")?;
	let packet = SetDefaultSpawnPositionPacket::new(identifier, Position::new(block.x.into(), block.y.into(), block.z.into()), yaw, 0.0);
	for player in ctx.players.values().filter(|p| p.instance() == instance) {
		player.connection.send(Packet::SetDefaultSpawnPosition(packet.clone()));
	}
	tell(ctx, cmd, format!("Set the world spawn point to {}", describe_point(block, yaw, &dimension)));
	Ok(())
}

fn set_spawnpoint(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let targets = players(ctx, cmd, "targets")?;
	let (instance, block, yaw) = target_point(ctx, cmd)?;
	let dimension = ctx.instances.get(instance).ok_or("The world is unavailable")?.dimension_key.clone();
	for target in &targets {
		let point = RespawnPoint {
			dimension: dimension.clone(),
			position: block,
			yaw,
			forced: true,
		};
		set_respawn_point(ctx, *target, Some(point), false);
	}
	let who = describe_players(ctx, &targets);
	tell(ctx, cmd, format!("Set spawn point to {} for {who}", describe_point(block, yaw, &dimension)));
	Ok(())
}
