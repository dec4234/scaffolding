//! `/summon <entity> [<pos>]` (the `mobs` feature).
//!
//! The supported entities are the mobs of `MobKind` and `lightning_bolt`. A mob comes from the
//! mob factory (`mobs::create`), so it gets the vanilla goals of its kind, random equipment and
//! the door breaking skill, as a mob from natural spawning. Monsters can despawn, as in vanilla.
//! Without a position, the entity appears at the sender (the console uses the spawn of the
//! overworld). NBT is not supported yet.

use super::target::command_origin;
use super::tell;
use crate::lightning::{LightningOptions, strike};
use crate::mobs::{self, MobCategory, MobKind, MobState};
use scaffolding_core::command::{ArgumentType, CommandNode, argument, literal};
use scaffolding_core::entity::ai::Random;
use scaffolding_core::sandstone::protocol_types::datatypes::internal_types::Identifier;
use scaffolding_core::{CommandContext, CommandResult, GameContext, Vec3};

/// The entity types that `/summon` can make, other than the mobs.
const OTHER_ENTITIES: &[&str] = &["lightning_bolt"];

/// The vanilla limits of `Level.isInSpawnableBounds`.
const MAX_HORIZONTAL: f64 = 30_000_000.0;
const MAX_VERTICAL: f64 = 20_000_000.0;

/// Build the vanilla `/summon <entity> [<pos>]` command, with the permission node
/// `scaffolding.command.summon` (default: level 2).
pub fn summon_command() -> CommandNode {
	let entity = match Identifier::minecraft("entity_type") {
		Ok(registry) => ArgumentType::Resource(registry),
		Err(_) => {
			log::error!("Invalid summon command registry ID entity_type");
			ArgumentType::Word
		}
	};
	literal("summon").requires_permission_or_level("scaffolding.command.summon", 2).then(
		argument("entity", entity)
			.suggests(|_, _, partial| suggestions(partial))
			.executes(summon)
			.then(argument("pos", ArgumentType::Position).executes(summon)),
	)
}

/// The supported entity IDs with the namespace, that match what the player typed.
fn suggestions(partial: &str) -> Vec<String> {
	let partial = partial.to_ascii_lowercase();
	let short = partial.strip_prefix("minecraft:").unwrap_or(&partial);
	MobKind::ALL
		.iter()
		.map(|kind| kind.name())
		.chain(OTHER_ENTITIES.iter().copied())
		.filter(|name| name.starts_with(short) || "minecraft".starts_with(partial.as_str()))
		.map(|name| format!("minecraft:{name}"))
		.collect()
}

fn summon(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let id = cmd.args.string("entity").ok_or("Specify an entity")?;
	let name = id.strip_prefix("minecraft:").unwrap_or(id).to_string();
	let (instance, origin) = command_origin(ctx, cmd.sender).ok_or("There is no world")?;
	let position = cmd.args.position("pos").unwrap_or(origin.position);
	if !in_bounds(position) {
		return Err("Invalid position for summon".into());
	}
	if name == "lightning_bolt" {
		strike(ctx, instance, position, LightningOptions::default()).0.ok_or("Unable to summon entity")?;
	} else {
		let kind = MobKind::from_name(&name).ok_or_else(|| format!("Summoning {name} is not supported yet"))?;
		let mut entity = mobs::create(kind, position);
		let mut random = Random::from_counter();
		mobs::equip_randomly(&mut entity, kind, mobs::difficulty(ctx), &mut random);
		mobs::roll_door_breaking(ctx, instance, &mut entity, &mut random);
		if let Some(state) = entity.get_mut::<MobState>() {
			state.persistent = kind.category() == MobCategory::Creature;
		}
		ctx.spawn_entity(instance, entity).ok_or("Unable to summon entity")?;
	}
	tell(ctx, cmd, format!("Summoned new {name}"));
	Ok(())
}

fn in_bounds(position: Vec3) -> bool {
	position.x.abs() < MAX_HORIZONTAL && position.z.abs() < MAX_HORIZONTAL && position.y.abs() < MAX_VERTICAL
}
