//! Item durability (vanilla `ItemStack.hurtAndBreak`): tools, weapons and armor take damage when
//! they are used, and break at their max damage.
//!
//! - The max damage comes from the `max_damage` component of the stack, or else from the vanilla
//!   value of the item (the table in `vanilla_max_damage`).
//! - The `damage` component keeps the damage. `unbreakable` items and players in creative mode
//!   take no damage.
//! - Unbreaking: each point of damage is ignored with the chance `level / (level + 1)` for tools
//!   and weapons, and `0.6 * level / (level + 1)` for armor (the vanilla chances).
//! - A broken item goes away. The player and the players near it hear `entity.item.break` and see
//!   the break particles (entity events 47 to 52).
//!
//! The vanilla uses: `mining` (1 for each block with a hardness that is not 0, 2 for a sword or a
//! trident), `pvp` (1 for each attack with a sword, 2 with a tool, 1 for each armor piece when
//! the player takes damage, and 1 for each bow shot).

use crate::enchantment;
use scaffolding_core::entity::ai::Random;
use scaffolding_core::inventory::slot;
use scaffolding_core::item::component_id;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::game::player::inventory::components::StructuredComponent;
use scaffolding_core::sandstone::protocol::packets::packet_parts::entity::EntityStatusEnum;
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::entity::damage::DamageType;
use scaffolding_core::ui::Sound;
use scaffolding_core::{GameContext, ItemStack, PlayerId};

/// The vanilla max damage of an item, or `None` for an item with no durability.
pub fn vanilla_max_damage(name: &str) -> Option<i32> {
	let name = name.trim_start_matches("minecraft:");
	let fixed = match name {
		"bow" => 384,
		"crossbow" => 465,
		"trident" => 250,
		"shield" => 336,
		"shears" => 238,
		"flint_and_steel" | "fishing_rod" | "brush" => 64,
		"carrot_on_a_stick" => 25,
		"warped_fungus_on_a_stick" => 100,
		"elytra" => 432,
		"mace" => 500,
		"wolf_armor" => 64,
		"turtle_helmet" => 275,
		_ => 0,
	};
	if fixed > 0 {
		return Some(fixed);
	}
	let (material, kind) = name.rsplit_once('_')?;
	let tool = match material {
		"wooden" => Some(59),
		"stone" => Some(131),
		"copper" => Some(190),
		"iron" => Some(250),
		"golden" => Some(32),
		"diamond" => Some(1561),
		"netherite" => Some(2031),
		_ => None,
	};
	if matches!(kind, "sword" | "pickaxe" | "axe" | "shovel" | "hoe" | "spear") {
		return tool;
	}
	// Armor: the base of the material times the factor of the slot.
	let base = match material {
		"leather" => 5,
		"copper" => 11,
		"chainmail" | "iron" => 15,
		"golden" => 7,
		"diamond" => 33,
		"netherite" => 37,
		_ => return None,
	};
	let factor = match kind {
		"helmet" => 11,
		"chestplate" => 16,
		"leggings" => 15,
		"boots" => 13,
		_ => return None,
	};
	Some(base * factor)
}

/// The max damage of a stack: its `max_damage` component, or the vanilla value of the item.
pub fn max_damage(item: &ItemStack) -> Option<i32> {
	match item.component(component_id::MAX_DAMAGE) {
		Some(StructuredComponent::MaxDamage(v)) => Some(v.0),
		_ => vanilla_max_damage(item.name()),
	}
}

/// The damage of a stack (the `damage` component, 0 if it has none).
pub fn damage(item: &ItemStack) -> i32 {
	match item.component(component_id::DAMAGE) {
		Some(StructuredComponent::Damage(v)) => v.0,
		_ => 0,
	}
}

/// True for the items that use the armor chance of Unbreaking.
fn is_armor(item: &ItemStack) -> bool {
	let name = item.name();
	["_helmet", "_chestplate", "_leggings", "_boots"].iter().any(|s| name.ends_with(s)) || name.ends_with("wolf_armor")
}

/// The damage that a stack takes for `amount` points after Unbreaking.
pub fn damage_after_unbreaking(item: &ItemStack, amount: i32, random: &mut Random) -> i32 {
	let level = enchantment::level(item, enchantment::UNBREAKING);
	if level <= 0 {
		return amount;
	}
	let ignore = level as f64 / (level as f64 + 1.0);
	let ignore = if is_armor(item) {
		0.6 * ignore
	} else {
		ignore
	};
	(0..amount).filter(|_| !random.chance(ignore)).count() as i32
}

/// Damage a stack by `amount`. Returns the stack after the damage, or `None` if it broke. A stack
/// with no durability or with `unbreakable` does not change.
pub fn hurt(item: ItemStack, amount: i32, random: &mut Random) -> Option<ItemStack> {
	let Some(max) = max_damage(&item).filter(|m| *m > 0) else { return Some(item) };
	if amount <= 0 || item.component(component_id::UNBREAKABLE).is_some() {
		return Some(item);
	}
	let amount = damage_after_unbreaking(&item, amount, random);
	if amount <= 0 {
		return Some(item);
	}
	let new = damage(&item) + amount;
	if new >= max {
		return None;
	}
	Some(item.with_component(StructuredComponent::Damage(VarInt(new))))
}

/// The entity event that shows the break of the item in a player inventory slot.
fn break_status(slot: usize, held: usize) -> Option<EntityStatusEnum> {
	Some(match slot {
		s if s == held => EntityStatusEnum::LivingEntity47,
		slot::OFF_HAND => EntityStatusEnum::LivingEntity48,
		slot::HEAD => EntityStatusEnum::LivingEntity49,
		slot::CHEST => EntityStatusEnum::LivingEntity50,
		slot::LEGS => EntityStatusEnum::LivingEntity51,
		slot::FEET => EntityStatusEnum::LivingEntity52,
		_ => return None,
	})
}

/// The durability that one attack takes from a weapon (the vanilla `weapon` component): 1 for a
/// sword, a mace, a spear or a trident, 2 for an axe, a pickaxe, a shovel or a hoe, else 0.
pub fn attack_cost(item: &ItemStack) -> i32 {
	let name = item.name().trim_start_matches("minecraft:");
	if name.ends_with("_sword") || name.ends_with("_spear") || name == "mace" || name == "trident" {
		1
	} else if name.ends_with("_axe") || name.ends_with("_pickaxe") || name.ends_with("_shovel") || name.ends_with("_hoe") {
		2
	} else {
		0
	}
}

/// Damage the armor of a player that takes `amount` damage (vanilla `hurtArmor`): each armor
/// piece takes `max(1, amount / 4)` durability. Damage that bypasses armor does nothing, and
/// netherite items take no fire damage.
pub fn hurt_armor(ctx: &mut GameContext, player: PlayerId, amount: f32, damage_type: DamageType) {
	if amount <= 0.0 || damage_type.is_in_tag("minecraft:bypasses_armor") {
		return;
	}
	let points = ((amount / 4.0).max(1.0)) as i32;
	let fire = damage_type.is_in_tag("minecraft:is_fire");
	for armor_slot in [slot::HEAD, slot::CHEST, slot::LEGS, slot::FEET] {
		let Some(item) = ctx.players.get(player).and_then(|p| p.inventory().get(armor_slot).cloned()) else { continue };
		if !is_armor(&item) || (fire && item.name().starts_with("minecraft:netherite_")) {
			continue;
		}
		hurt_player_item(ctx, player, armor_slot, points);
	}
}

/// Damage the item in a slot of the player inventory (a window slot, see
/// `scaffolding_core::inventory::slot`) by `amount`. Players in creative mode take no damage.
/// Returns true if the item broke.
pub fn hurt_player_item(ctx: &mut GameContext, player: PlayerId, slot: usize, amount: i32) -> bool {
	let Some(p) = ctx.players.get_mut(player) else { return false };
	if p.game_mode == GameMode::Creative || amount <= 0 {
		return false;
	}
	let Some(item) = p.inventory().get(slot).cloned() else { return false };
	if max_damage(&item).is_none_or(|m| m <= 0) {
		return false;
	}
	let mut random = Random::from_counter();
	match hurt(item, amount, &mut random) {
		Some(item) => {
			p.inventory_mut().set(slot, item);
			false
		}
		None => {
			p.inventory_mut().set(slot, None);
			let held = p.hand_slot(scaffolding_core::Hand::Main);
			if let Some(status) = break_status(slot, held) {
				p.send_status(status);
			}
			let (instance, position) = (p.instance(), p.position);
			ctx.play_sound(instance, position, &Sound::new("minecraft:entity.item.break").volume(0.8).pitch(0.8 + random.float() as f32 * 0.4));
			true
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::sandstone::protocol::game::player::inventory::components::{EnchantmentEntry, EnchantmentList};
	use scaffolding_core::sandstone::protocol::serialization::serializer_types::PrefixedArray;

	#[test]
	fn vanilla_max_damage_values() {
		assert_eq!(vanilla_max_damage("diamond_pickaxe"), Some(1561));
		assert_eq!(vanilla_max_damage("minecraft:wooden_sword"), Some(59));
		assert_eq!(vanilla_max_damage("iron_chestplate"), Some(240));
		assert_eq!(vanilla_max_damage("leather_boots"), Some(65));
		assert_eq!(vanilla_max_damage("netherite_helmet"), Some(407));
		assert_eq!(vanilla_max_damage("bow"), Some(384));
		assert_eq!(vanilla_max_damage("stone"), None);
		assert_eq!(vanilla_max_damage("iron_ingot"), None);
	}

	#[test]
	fn items_take_damage_and_break() {
		let mut random = Random::new(1);
		let pickaxe = ItemStack::of("golden_pickaxe").unwrap();
		let pickaxe = hurt(pickaxe, 30, &mut random).unwrap();
		assert_eq!(damage(&pickaxe), 30);
		assert!(hurt(pickaxe.clone(), 2, &mut random).is_none(), "32 is the max damage");
		let stone = ItemStack::of("stone").unwrap();
		assert_eq!(hurt(stone.clone(), 5, &mut random), Some(stone));
		let unbreakable = ItemStack::of("golden_pickaxe").unwrap().with_unbreakable();
		assert_eq!(damage(&hurt(unbreakable, 100, &mut random).unwrap()), 0);
	}

	#[test]
	fn unbreaking_ignores_some_damage() {
		let mut random = Random::new(3);
		let tool = ItemStack::of("diamond_pickaxe").unwrap().with_component(StructuredComponent::Enchantments(EnchantmentList {
			entries: PrefixedArray::new(vec![EnchantmentEntry {
				type_id: VarInt(enchantment::UNBREAKING),
				level: VarInt(3),
			}]),
		}));
		// Unbreaking III: 1 in 4 points count.
		let taken = damage_after_unbreaking(&tool, 4000, &mut random);
		assert!((800..1200).contains(&taken), "{taken}");
	}
}
