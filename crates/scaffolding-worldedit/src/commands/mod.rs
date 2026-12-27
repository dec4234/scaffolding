//! The commands of `WorldEditPlugin`, in the groups of the WorldEdit documentation.

mod brush;
mod clipboard;
mod general;
mod generation;
mod navigation;
mod region;
mod schematic;
mod selection;
mod utility;

pub(crate) use brush::use_brush;
pub(crate) use navigation::{jump_to, pass_through};

use crate::args::{Args, Slot, suggest};
use crate::edit::{EditSession, world_height};
use crate::pattern::{Mask, Pattern};
use crate::region::{Cuboid, Direction};
use crate::session::{LocalSession, Sessions, config, session};
use scaffolding_core::command::{ArgumentType, argument, literal};
use scaffolding_core::instance::block::block_for_item;
use scaffolding_core::{BlockPos, CommandContext, CommandError, CommandResult, GameContext, Hand, InstanceId, PlayerId, TextColor, TextComponent, Vec3};

/// The handler of a command.
pub(crate) type Handler = fn(&mut GameContext, &CommandContext) -> CommandResult;

/// The permission level of all WorldEdit commands when the permission node is not set.
const LEVEL: u8 = 2;

/// Add a command with its names (the first name and the aliases). Each name takes the
/// arguments as one greedy argument, with suggestions from `slots` and `flags`.
pub(crate) fn add(ctx: &mut GameContext, names: &[&str], permission: &str, slots: &'static [Slot], flags: &'static [&'static str], handler: Handler) {
	let node = format!("worldedit.{permission}");
	for name in names {
		let mut command = literal(*name).requires_permission_or_level(node.clone(), LEVEL).executes(handler);
		if !slots.is_empty() || !flags.is_empty() {
			command = command.then(argument("args", ArgumentType::Greedy).suggests(move |_, _, partial| suggest(partial, slots, flags)).executes(handler));
		}
		ctx.commands.register(command);
	}
}

/// Check the child node of a subcommand, for example `schematic.delete` for
/// `worldedit.schematic.delete`. The sender also needs the node of the command.
pub(crate) fn require(ctx: &GameContext, cmd: &CommandContext, permission: &str) -> Result<(), CommandError> {
	if cmd.sender.has_permission_or_level(ctx, &format!("worldedit.{permission}"), LEVEL) {
		Ok(())
	} else {
		Err(CommandError::new("You do not have permission to use this subcommand"))
	}
}

pub(crate) fn register_all(ctx: &mut GameContext) {
	general::register(ctx);
	selection::register(ctx);
	region::register(ctx);
	generation::register(ctx);
	clipboard::register(ctx);
	schematic::register(ctx);
	utility::register(ctx);
	navigation::register(ctx);
	brush::register(ctx);
}

/// The arguments of a command.
pub(crate) fn args(cmd: &CommandContext) -> Args {
	Args::parse(cmd.args.string("args"))
}

/// The player who runs a command, with the state that the commands need.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Actor {
	pub id: PlayerId,
	pub instance: InstanceId,
	pub position: Vec3,
	pub eye: Vec3,
	pub yaw: f32,
	pub pitch: f32,
	/// The block of the item in the main hand.
	pub hand: Option<i32>,
	/// The item in the main hand.
	pub item: Option<i32>,
}

impl Actor {
	pub fn of(ctx: &GameContext, id: PlayerId) -> Result<Self, CommandError> {
		let player = ctx.players.get(id).ok_or("You are not online")?;
		let item = player.item_in_hand(Hand::Main).map(|stack| stack.item());
		Ok(Self {
			id,
			instance: player.instance(),
			position: player.position,
			eye: player.eye_position(),
			yaw: player.yaw,
			pitch: player.pitch,
			hand: item.and_then(block_for_item),
			item,
		})
	}

	/// The block where the player stands.
	pub fn block(&self) -> BlockPos {
		BlockPos::containing(self.position.x, self.position.y, self.position.z)
	}

	pub fn direction(&self, text: Option<&str>) -> Result<Direction, CommandError> {
		Direction::parse(text, self.yaw, self.pitch).map_err(CommandError::new)
	}

	pub fn pattern(&self, text: &str) -> Result<Pattern, CommandError> {
		Pattern::parse(text, self.hand).map_err(CommandError::new)
	}

	pub fn mask(&self, text: &str) -> Result<Mask, CommandError> {
		Mask::parse(text, self.hand).map_err(CommandError::new)
	}
}

/// The player who sent the command.
pub(crate) fn actor(ctx: &GameContext, cmd: &CommandContext) -> Result<Actor, CommandError> {
	Actor::of(ctx, cmd.player()?)
}

/// Run `f` with the session of the player.
pub(crate) fn with_session<T>(ctx: &mut GameContext, player: PlayerId, f: impl FnOnce(&mut LocalSession) -> T) -> Result<T, CommandError> {
	let session = session(ctx, player).ok_or("You are not online")?;
	Ok(f(session))
}

/// The selected region of the player.
pub(crate) fn selection(ctx: &mut GameContext, actor: &Actor) -> Result<Cuboid, CommandError> {
	with_session(ctx, actor.id, |s| s.region(actor.instance))?.ok_or_else(|| CommandError::new("Make a region selection first: use //wand, or //pos1 and //pos2"))
}

/// The lowest Y and the highest Y of the world of the player.
pub(crate) fn height_of(ctx: &GameContext, actor: &Actor) -> (i32, i32) {
	ctx.instances.get(actor.instance).map_or((-64, 319), world_height)
}

/// Run an edit in the world of the player, with the limit and the global mask of the session.
/// The changes go to the history, also if `f` stops with an error.
pub(crate) fn run_edit<T>(ctx: &mut GameContext, actor: &Actor, f: impl FnOnce(&mut EditSession) -> Result<T, CommandError>) -> Result<T, CommandError> {
	let (limit, mask) = with_session(ctx, actor.id, |s| (s.limit, s.global_mask.clone()))?;
	run_edit_with(ctx, actor, limit, mask, f)
}

/// `run_edit` with a mask that is not the global mask (for brushes).
pub(crate) fn run_edit_with<T>(ctx: &mut GameContext, actor: &Actor, limit: Option<usize>, mask: Option<Mask>, f: impl FnOnce(&mut EditSession) -> Result<T, CommandError>) -> Result<T, CommandError> {
	let history_size = config(ctx).history_size;
	let instance = ctx.instances.get_mut(actor.instance).ok_or("Your world is not loaded")?;
	let mut edit = EditSession::new(instance, actor.instance, limit, mask);
	let result = f(&mut edit);
	let set = edit.finish();
	with_session(ctx, actor.id, |s| s.history.push(set, history_size))?;
	result
}

/// The sessions resource, and the instances, at the same time (for undo and redo).
pub(crate) fn sessions_and_instances(ctx: &mut GameContext) -> (&mut Sessions, &mut scaffolding_core::Instances) {
	(ctx.resources.get_or_insert_with(Sessions::default), &mut ctx.instances)
}

/// Show a WorldEdit message (light purple, the WorldEdit color).
pub(crate) fn info(ctx: &GameContext, cmd: &CommandContext, text: impl Into<String>) {
	cmd.reply(ctx, TextComponent::new(text.into()).color(TextColor::LightPurple));
}

/// Show a WorldEdit message to a player.
pub(crate) fn info_to(ctx: &GameContext, player: PlayerId, text: impl Into<String>) {
	if let Some(p) = ctx.players.get(player) {
		p.send_message(TextComponent::new(text.into()).color(TextColor::LightPurple));
	}
}

/// Check a radius against the largest radius of the settings.
pub(crate) fn check_radius(ctx: &GameContext, radius: f64) -> Result<(), CommandError> {
	let max = config(ctx).max_radius;
	if !(0.0..=max as f64).contains(&radius) {
		return Err(CommandError::new(format!("The radius must be from 0 to {max}")));
	}
	Ok(())
}

pub(crate) fn fmt_pos(pos: BlockPos) -> String {
	format!("({}, {}, {})", pos.x, pos.y, pos.z)
}
