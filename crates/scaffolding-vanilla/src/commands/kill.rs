//! `/kill [<targets>]`.
//!
//! A player or a living entity dies through the death pipeline (`GameContext::kill` with the
//! `generic_kill` damage type), so `EntityDeath` fires and the death messages, the drops and the
//! respawn screen work. The game mode does not protect a player, as in vanilla. A nonliving
//! entity (a dropped item, a projectile, a lightning bolt) has no health, so it goes away with
//! no death. Without targets, the sender dies.
//!
//! The targets are a player name, a UUID or a selector (`@a`, `@e`, `@p`, `@r`, `@s` or `@n`, with
//! the `limit`, `sort` and `type` options), for example `/kill @e[type=zombie]`.

use super::target::{entity_argument, select};
use super::tell;
use scaffolding_core::command::{CommandNode, Commands, literal};
use scaffolding_core::entity::damage::DamageSource;
use scaffolding_core::text::TextComponent;
use scaffolding_core::{CommandContext, CommandResult, EntityRef, GameContext};

pub(super) fn register(commands: &mut Commands) {
	commands.register(kill_command());
}

/// Build the vanilla `/kill [<targets>]` command, with the permission node
/// `scaffolding.command.kill` (default: level 2).
pub fn kill_command() -> CommandNode {
	let targets = entity_argument("targets", false).executes(kill);
	literal("kill").requires_permission_or_level("scaffolding.command.kill", 2).executes(kill).then(targets)
}

fn kill(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let targets = match cmd.args.entity("targets") {
		Some(selector) => select(ctx, cmd.sender, selector)?,
		None => vec![cmd.player()?.into()],
	};
	// The name before the kill, because a nonliving entity is gone after it.
	let mut killed = Vec::new();
	for target in targets {
		let name = ctx.display_name(target);
		if kill_target(ctx, target) {
			killed.push(name);
		}
	}
	let name = match killed.as_slice() {
		[] => return Err("No entities matched".into()),
		[one] => one.clone().unwrap_or_else(|| TextComponent::new("an entity")),
		many => TextComponent::new(format!("{} entities", many.len())),
	};
	tell(ctx, cmd, TextComponent::new("Killed ").append(name));
	Ok(())
}

/// Kill a player or a living entity, or remove a nonliving entity. Returns false if the target
/// is gone or already dead.
pub fn kill_target(ctx: &mut GameContext, target: EntityRef) -> bool {
	if ctx.health(target).is_some() {
		return ctx.kill(target, DamageSource::generic_kill());
	}
	match target {
		EntityRef::Entity(id) => ctx.remove_entity(id).is_some(),
		EntityRef::Player(_) => false,
	}
}
