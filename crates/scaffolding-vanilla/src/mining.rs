//! Vanilla mining: the dig speed of players, the drops of the blocks that players break, the
//! durability of tools and the experience of ores. `SurvivalPlugin::mining` turns it on.
//!
//! - Dig speed: each tick, `Player::dig_speed` gets Efficiency (from the item in the main hand),
//!   Haste and Conduit Power, Mining Fatigue, and Aqua Affinity (from the helmet), with the
//!   vanilla values. The core uses it for the crack that other players see and for the check of
//!   the dig time (see `scaffolding_core::game::dig`), so the server and the client agree.
//! - Drops: a block that a player in survival or adventure mode breaks drops the items of its
//!   loot table (see `loot`), but only if the tool is correct for the drops (vanilla
//!   `hasCorrectToolForDrops`: no item from stone by hand). Shulker boxes and decorated pots
//!   drop their own items (see `blocks`).
//! - Durability: the tool in the main hand takes 1 damage for each block with a hardness that
//!   is not 0 (2 for swords, tridents and maces), and shears take 1 damage for the blocks that
//!   they cut (see `durability`).
//! - Experience: ores, sculk and spawners drop experience orbs (vanilla
//!   `DropExperienceBlock`), but not with Silk Touch.

use crate::durability;
use crate::effects::{self, EffectType};
use crate::enchantment;
use crate::loot::{self, LootContext};
use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::{BlockBreak, ServerTick};
use scaffolding_core::game::dig::{DigSpeed, has_correct_tool_for_drops};
use scaffolding_core::instance::block::block_name;
use scaffolding_core::inventory::slot;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::game::world::block_physics::hardness;
use scaffolding_core::{EntityRef, GameContext, Hand, PlayerId, Priority, Vec3};

/// True for the blocks that drop their own item with their contents (shulker boxes and decorated
/// pots, see `blocks::container` and `blocks::animated`), so the loot table does not drop them.
pub fn drops_own_item(state: i32) -> bool {
	block_name(state).is_some_and(|n| n.ends_with("shulker_box") || n == "minecraft:decorated_pot")
}

/// The experience that a block drops when a player breaks it without Silk Touch (vanilla
/// `DropExperienceBlock` and `SculkBlock`): a random amount in the range, or `None`.
pub fn block_experience(state: i32) -> Option<(i32, i32)> {
	let name = block_name(state)?.trim_start_matches("minecraft:").trim_start_matches("deepslate_");
	Some(match name {
		"coal_ore" => (0, 2),
		"nether_gold_ore" => (0, 1),
		"diamond_ore" | "emerald_ore" => (3, 7),
		"lapis_ore" | "nether_quartz_ore" => (2, 5),
		"redstone_ore" => (1, 5),
		"sculk" | "sculk_catalyst" | "sculk_shrieker" | "sculk_sensor" | "calibrated_sculk_sensor" => match name {
			"sculk" => (1, 1),
			_ => (5, 5),
		},
		"spawner" => (15, 43),
		_ => return None,
	})
}

/// The dig speed of a player from its items and effects (vanilla `Player.getDestroySpeed`).
pub fn dig_speed(ctx: &GameContext, player: PlayerId) -> DigSpeed {
	let Some(p) = ctx.players.get(player) else { return DigSpeed::default() };
	let mut speed = DigSpeed::default();
	if let Some(tool) = p.item_in_hand(Hand::Main) {
		let level = enchantment::level(tool, enchantment::EFFICIENCY);
		if level > 0 {
			speed.efficiency = (level * level + 1) as f32;
		}
	}
	if p.inventory().get(slot::HEAD).is_some_and(|h| enchantment::level(h, enchantment::AQUA_AFFINITY) > 0) {
		speed.submerged = 1.0;
	}
	let target = EntityRef::Player(player);
	let amplifier = |kind| effects::amplifier(ctx, target, kind).map(i32::from);
	// Haste and Conduit Power: the higher amplifier.
	if let Some(a) = amplifier(EffectType::HASTE).max(amplifier(EffectType::CONDUIT_POWER)) {
		speed.multiplier *= 1.0 + (a + 1) as f32 * 0.2;
	}
	if let Some(a) = amplifier(EffectType::MINING_FATIGUE) {
		speed.multiplier *= match a {
			0 => 0.3,
			1 => 0.09,
			2 => 0.0027,
			_ => 8.1e-4,
		};
	}
	speed
}

/// The damage that a tool takes for breaking a block (vanilla `Tool.damagePerBlock` and
/// `ShearsItem.mineBlock`).
fn tool_damage(tool: &str, state: i32) -> i32 {
	let tool = tool.trim_start_matches("minecraft:");
	let hard = hardness(state).is_some_and(|h| h != 0.0);
	if tool == "shears" {
		let name = block_name(state).unwrap_or_default().trim_start_matches("minecraft:");
		let cuts = name.ends_with("leaves") || name.ends_with("wool") || matches!(name, "cobweb" | "short_grass" | "tall_grass" | "fern" | "large_fern" | "vine" | "glow_lichen" | "hanging_roots" | "tripwire" | "dead_bush" | "seagrass");
		return i32::from(cuts || hard);
	}
	if !hard {
		return 0;
	}
	if tool.ends_with("_sword") || tool == "trident" || tool == "mace" {
		2
	} else {
		1
	}
}

/// Register the mining listeners.
pub(crate) fn listen(ctx: &mut GameContext) {
	ctx.events.on(|ctx: &mut GameContext, _: &mut ServerTick| {
		let players: Vec<PlayerId> = ctx.players.iter().map(|(id, _)| id).collect();
		for id in players {
			let speed = dig_speed(ctx, id);
			if let Some(p) = ctx.players.get_mut(id)
				&& p.dig_speed != speed
			{
				p.dig_speed = speed;
			}
		}
	});
	// After the other listeners, so a container or a pot reads its block entity first.
	ctx.events.listen::<BlockBreak>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| {
		let Some(player) = ctx.players.get(e.player) else { return };
		if !matches!(player.game_mode, GameMode::Survival | GameMode::Adventure) {
			return;
		}
		let tool = player.item_in_hand(Hand::Main).cloned();
		let held = player.hand_slot(Hand::Main);
		let mut random = Random::from_counter();
		if has_correct_tool_for_drops(e.block, tool.as_ref()) && !drops_own_item(e.block) {
			let items = {
				let world = ctx.instances.get(e.instance);
				let block_entity = world.and_then(|w| w.block_entity(e.position)).map(|b| &b.data);
				let block_at = |dx: i32, dy: i32, dz: i32| world.and_then(|w| w.get_block(e.position.offset(dx, dy, dz)));
				let context = LootContext::player(e.block, tool.as_ref()).with_block_entity(block_entity).with_neighbors(&block_at);
				loot::drops(&context, &mut random)
			};
			for item in items {
				loot::pop_resource(ctx, e.instance, e.position, item, &mut random);
			}
			let silk = tool.as_ref().is_some_and(|t| enchantment::level(t, enchantment::SILK_TOUCH) > 0);
			if !silk && let Some((min, max)) = block_experience(e.block) {
				let amount = min + random.below((max - min + 1) as u32) as i32;
				if amount > 0 {
					let at = Vec3::new(e.position.x as f64 + 0.5, e.position.y as f64 + 0.5, e.position.z as f64 + 0.5);
					crate::experience::spawn_orbs(ctx, e.instance, at, amount);
				}
			}
		}
		if let Some(tool) = tool {
			let amount = tool_damage(tool.name(), e.block);
			durability::hurt_player_item(ctx, e.player, held, amount);
		}
	});
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::instance::block::default_state;

	#[test]
	fn tools_take_the_vanilla_damage() {
		let stone = default_state("stone").unwrap();
		let grass = default_state("short_grass").unwrap();
		assert_eq!(tool_damage("diamond_pickaxe", stone), 1);
		assert_eq!(tool_damage("diamond_sword", stone), 2);
		assert_eq!(tool_damage("diamond_pickaxe", grass), 0);
		assert_eq!(tool_damage("shears", grass), 1);
		assert_eq!(tool_damage("shears", default_state("oak_leaves").unwrap()), 1);
	}

	#[test]
	fn ores_drop_experience() {
		assert_eq!(block_experience(default_state("deepslate_diamond_ore").unwrap()), Some((3, 7)));
		assert_eq!(block_experience(default_state("coal_ore").unwrap()), Some((0, 2)));
		assert_eq!(block_experience(default_state("iron_ore").unwrap()), None);
	}
}
