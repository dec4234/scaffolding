//! `/effect give` and `/effect clear`.
//!
//! ```text
//! /effect give <targets> <effect> [<seconds>|infinite] [<amplifier>] [<hideParticles>]
//! /effect clear [<targets>] [<effect>]
//! ```
//!
//! The command uses the effect API (`effects::add_effect`, `remove_effect`, `clear_effects`), so
//! the vanilla rules apply: a stronger effect of the same type stays, and an instant effect acts
//! one time. The default time is 30 seconds (1 tick for an instant effect, where `<seconds>` is
//! ticks, as in vanilla). The effects tick only with `SurvivalPlugin`. Without targets,
//! `/effect clear` uses the sender.

use super::target::{entity_argument, select};
use super::tell;
use crate::effects::{self, Effect, EffectType, INFINITE};
use scaffolding_core::command::{ArgumentType, CommandNode, Commands, argument, literal};
use scaffolding_core::sandstone::protocol_types::datatypes::internal_types::Identifier;
use scaffolding_core::text::TextComponent;
use scaffolding_core::{CommandContext, CommandError, CommandResult, EntityRef, GameContext};

/// The vanilla default time of an effect, in seconds.
const DEFAULT_SECONDS: i32 = 30;
/// The vanilla limit of `<seconds>`.
const MAX_SECONDS: i32 = 1_000_000;

pub(super) fn register(commands: &mut Commands) {
	commands.register(effect_command());
}

/// Build the vanilla `/effect` command, with the permission node `scaffolding.command.effect`
/// (default: level 2).
pub fn effect_command() -> CommandNode {
	let give: Handler = |ctx, cmd| give_effect(ctx, cmd, false);
	let give_infinite: Handler = |ctx, cmd| give_effect(ctx, cmd, true);
	let amplifier = |handler: Handler| {
		argument("amplifier", ArgumentType::integer_range(0, 255))
			.executes(handler)
			.then(argument("hideParticles", ArgumentType::Bool).executes(handler))
	};
	let effect = effect_argument()
		.executes(give)
		.then(argument("seconds", ArgumentType::integer_range(1, MAX_SECONDS)).executes(give).then(amplifier(give)))
		.then(literal("infinite").executes(give_infinite).then(amplifier(give_infinite)));
	literal("effect")
		.requires_permission_or_level("scaffolding.command.effect", 2)
		.then(
			literal("clear")
				.executes(clear)
				.then(entities_argument().executes(clear).then(effect_argument().executes(clear))),
		)
		.then(literal("give").then(entities_argument().then(effect)))
}

type Handler = fn(&mut GameContext, &CommandContext) -> CommandResult;

fn entities_argument() -> CommandNode {
	entity_argument("targets", false)
}

fn effect_argument() -> CommandNode {
	let ty = match Identifier::minecraft("mob_effect") {
		Ok(registry) => ArgumentType::Resource(registry),
		Err(_) => {
			log::error!("Invalid effect command registry ID mob_effect");
			ArgumentType::Word
		}
	};
	argument("effect", ty).suggests(|_, _, partial| {
		let partial = partial.to_ascii_lowercase();
		let short = partial.strip_prefix("minecraft:").unwrap_or(&partial).to_string();
		EffectType::names()
			.iter()
			.filter(|name| name.starts_with(short.as_str()) || "minecraft".starts_with(partial.as_str()))
			.map(|name| format!("minecraft:{name}"))
			.collect()
	})
}

fn effect_type(cmd: &CommandContext) -> Result<Option<EffectType>, CommandError> {
	match cmd.args.string("effect") {
		Some(id) => EffectType::from_name(id).map(Some).ok_or_else(|| format!("Unknown effect: {id}").into()),
		None => Ok(None),
	}
}

fn targets(ctx: &GameContext, cmd: &CommandContext) -> Result<Vec<EntityRef>, CommandError> {
	match cmd.args.entity("targets") {
		Some(selector) => select(ctx, cmd.sender, selector),
		None => Ok(vec![cmd.player()?.into()]),
	}
}

fn give_effect(ctx: &mut GameContext, cmd: &CommandContext, infinite: bool) -> CommandResult {
	let kind = effect_type(cmd)?.ok_or("Specify an effect")?;
	let seconds = cmd.args.integer("seconds");
	let duration = match (infinite, seconds, kind.is_instant()) {
		(true, _, _) => INFINITE,
		(false, Some(ticks), true) => ticks,
		(false, Some(seconds), false) => seconds.saturating_mul(20),
		(false, None, true) => 1,
		(false, None, false) => DEFAULT_SECONDS * 20,
	};
	let amplifier = u8::try_from(cmd.args.integer("amplifier").unwrap_or(0)).map_err(|_| "The amplifier must be from 0 to 255")?;
	let hide_particles = cmd.args.bool("hideParticles").unwrap_or(false);
	let effect = Effect::new(kind, duration, amplifier).with_particles(!hide_particles);
	let mut applied = Vec::new();
	for target in targets(ctx, cmd)? {
		if effects::add_effect(ctx, target, effect) {
			applied.push(target);
		}
	}
	if applied.is_empty() {
		return Err("Unable to apply this effect (target is either immune to effects, or has something stronger)".into());
	}
	let text = TextComponent::new(format!("Applied effect {} to ", effect_name(kind))).append(describe(ctx, &applied));
	tell(ctx, cmd, text);
	Ok(())
}

fn clear(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let kind = effect_type(cmd)?;
	let mut cleared = Vec::new();
	for target in targets(ctx, cmd)? {
		let removed = match kind {
			Some(kind) => effects::remove_effect(ctx, target, kind),
			None => effects::clear_effects(ctx, target) > 0,
		};
		if removed {
			cleared.push(target);
		}
	}
	let text = match kind {
		_ if cleared.is_empty() && kind.is_some() => return Err("Target doesn't have the requested effect".into()),
		_ if cleared.is_empty() => return Err("Target has no effects to remove".into()),
		Some(kind) => TextComponent::new(format!("Removed effect {} from ", effect_name(kind))),
		None => TextComponent::new("Removed every effect from "),
	};
	tell(ctx, cmd, text.append(describe(ctx, &cleared)));
	Ok(())
}

/// The name of one target, or the number of targets.
fn describe(ctx: &GameContext, targets: &[EntityRef]) -> TextComponent {
	match targets {
		[one] => ctx.display_name(*one).unwrap_or_else(|| TextComponent::new("an entity")),
		_ => TextComponent::new(format!("{} targets", targets.len())),
	}
}

/// The English name of an effect, for example "Jump Boost" for `minecraft:jump_boost`.
fn effect_name(kind: EffectType) -> String {
	let name = kind.name();
	let id = name.strip_prefix("minecraft:").unwrap_or(&name);
	id.split('_')
		.map(|word| {
			let mut chars = word.chars();
			chars.next().map_or_else(String::new, |first| first.to_ascii_uppercase().to_string() + chars.as_str())
		})
		.collect::<Vec<_>>()
		.join(" ")
}
