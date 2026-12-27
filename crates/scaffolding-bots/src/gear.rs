//! What a bot knows about items: the damage and the attack speed of weapons, the armor points of
//! armor, the food values, and the best item of each kind in an inventory. The values are the
//! vanilla 26.3 values (the same as `scaffolding-vanilla`). An `attribute_modifiers` component
//! on a stack replaces the vanilla values, as in vanilla.

use scaffolding_core::inventory::slot;
use scaffolding_core::item::ItemStack;
use scaffolding_core::sandstone::protocol::game::player::inventory::components::StructuredComponent;
use scaffolding_core::{Player, PlayerInventory};

/// The attribute registry IDs (26.3).
const ATTACK_DAMAGE: i32 = 3;
const ATTACK_SPEED: i32 = 5;
const ARMOR: i32 = 1;
/// The `attribute_modifiers` component.
const ATTRIBUTE_MODIFIERS: i32 = 16;

/// The combat rules of the server, so that bots time their hits like the server counts them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CombatStyle {
	/// Attack cooldowns (1.9 and later): a hit does full damage only after the weapon charged.
	#[default]
	Modern,
	/// No attack cooldown (1.8): bots click fast, and only the hurt time of the target limits
	/// the hits.
	Legacy,
}

impl CombatStyle {
	/// The base attack speed of a player.
	pub fn base_attack_speed(self) -> f64 {
		match self {
			CombatStyle::Modern => 4.0,
			CombatStyle::Legacy => 1024.0,
		}
	}
}

fn short(name: &str) -> &str {
	name.trim_start_matches("minecraft:")
}

/// The vanilla attribute modifier of an item in the main hand: (damage, speed).
fn vanilla_weapon(name: &str) -> (f64, f64) {
	let name = short(name);
	match name {
		"trident" => return (8.0, -2.9),
		"mace" => return (5.0, -3.4),
		_ => {}
	}
	let Some((material, kind)) = name.split_once('_') else { return (0.0, 0.0) };
	let tier = match material {
		"wooden" | "golden" => 0.0,
		"stone" | "copper" => 1.0,
		"iron" => 2.0,
		"diamond" => 3.0,
		"netherite" => 4.0,
		_ => return (0.0, 0.0),
	};
	match kind {
		"sword" => (3.0 + tier, -2.4),
		"axe" => (
			match material {
				"wooden" | "golden" => 6.0,
				"netherite" => 9.0,
				_ => 8.0,
			},
			match material {
				"wooden" | "stone" => -3.2,
				"copper" | "iron" => -3.1,
				_ => -3.0,
			},
		),
		"pickaxe" => (1.0 + tier, -2.8),
		"shovel" => (1.5 + tier, -3.0),
		"hoe" => (
			0.0,
			match material {
				"wooden" | "golden" => -3.0,
				"stone" | "copper" => -2.0,
				"iron" => -1.0,
				_ => 0.0,
			},
		),
		_ => (0.0, 0.0),
	}
}

/// The sum of the add modifiers of an attribute in the main hand from the component, or `None`
/// if the stack has no `attribute_modifiers` component.
fn component_modifier(item: &ItemStack, attribute: i32, hand_slots: &[i32]) -> Option<f64> {
	let Some(StructuredComponent::AttributeModifiers(list)) = item.component(ATTRIBUTE_MODIFIERS) else {
		return None;
	};
	let mut add = 0.0;
	for entry in list.entries.slice() {
		if entry.attribute_id.0 == attribute && entry.value.is_finite() && entry.operation.0 == 0 && hand_slots.contains(&entry.slot.0) {
			add += entry.value;
		}
	}
	Some(add)
}

/// The slot groups of the main hand: any, the main hand, any hand.
const MAIN_HAND_GROUPS: [i32; 3] = [0, 1, 3];

/// The attack damage of a player that holds `item` (1 with an empty hand), with no effects and
/// no enchantments.
pub fn attack_damage(item: Option<&ItemStack>) -> f64 {
	let Some(item) = item else { return 1.0 };
	let add = component_modifier(item, ATTACK_DAMAGE, &MAIN_HAND_GROUPS).unwrap_or_else(|| vanilla_weapon(item.name()).0);
	(1.0 + add).max(0.0)
}

/// The attack speed (attacks for each second at full charge) of a player that holds `item`.
pub fn attack_speed(item: Option<&ItemStack>, style: CombatStyle) -> f64 {
	let base = style.base_attack_speed();
	let Some(item) = item else { return base };
	let add = component_modifier(item, ATTACK_SPEED, &MAIN_HAND_GROUPS).unwrap_or_else(|| vanilla_weapon(item.name()).1);
	(base + add).clamp(0.1, 1024.0)
}

/// The ticks from a hit to the next hit at full charge.
pub fn cooldown_ticks(item: Option<&ItemStack>, style: CombatStyle) -> f64 {
	20.0 / attack_speed(item, style)
}

/// The attack strength after `ticks` ticks of charge, as the server counts it (0.2 to 1 of the
/// damage comes from it).
pub fn attack_strength(ticks: u64, item: Option<&ItemStack>, style: CombatStyle) -> f32 {
	(((ticks as f64 + 0.5) * attack_speed(item, style)) / 20.0).min(1.0) as f32
}

/// How good an item is as a melee weapon: the damage, and in modern combat the damage that it
/// gives in each second too (so a sword is better than an axe of the same material for a long
/// fight).
pub fn weapon_score(item: Option<&ItemStack>, style: CombatStyle) -> f64 {
	let damage = attack_damage(item);
	match style {
		CombatStyle::Modern => damage * 0.5 + damage * attack_speed(item, style).min(4.0) * 0.5,
		CombatStyle::Legacy => damage,
	}
}

/// True for items that bots use to fight in melee.
pub fn is_melee_weapon(item: &ItemStack) -> bool {
	let name = short(item.name());
	name.ends_with("_sword") || name.ends_with("_axe") || name == "trident" || name == "mace"
}

/// True for bows and crossbows.
pub fn is_bow(item: &ItemStack) -> bool {
	short(item.name()) == "bow"
}

/// True for the items that a bow shoots.
pub fn is_arrow(item: &ItemStack) -> bool {
	matches!(short(item.name()), "arrow" | "spectral_arrow" | "tipped_arrow")
}

pub fn is_shield(item: &ItemStack) -> bool {
	short(item.name()) == "shield"
}

/// The armor slot (`inventory::slot::HEAD` and the others) and the armor points of an armor
/// item, or `None` if it is not armor.
pub fn armor(item: &ItemStack) -> Option<(usize, f64)> {
	let name = short(item.name());
	if name == "turtle_helmet" {
		return Some((slot::HEAD, 2.0));
	}
	let (material, kind) = name.rsplit_once('_')?;
	let (index, slot) = match kind {
		"helmet" => (3, slot::HEAD),
		"chestplate" => (2, slot::CHEST),
		"leggings" => (1, slot::LEGS),
		"boots" => (0, slot::FEET),
		_ => return None,
	};
	let points: [f64; 4] = match material {
		"leather" => [1.0, 2.0, 3.0, 1.0],
		"golden" => [1.0, 3.0, 5.0, 2.0],
		"chainmail" => [1.0, 4.0, 5.0, 2.0],
		"copper" => [1.0, 3.0, 4.0, 2.0],
		"iron" => [2.0, 5.0, 6.0, 2.0],
		"diamond" => [3.0, 6.0, 8.0, 3.0],
		// The toughness of netherite makes it a little better than diamond.
		"netherite" => [3.5, 6.5, 8.5, 3.5],
		_ => return None,
	};
	let groups = [0, 8, 4 + index as i32];
	let points = component_modifier(item, ARMOR, &groups).unwrap_or(points[index]);
	Some((slot, points))
}

/// The food and the saturation of a food item, and whether a full player can eat it.
pub fn food(item: &ItemStack) -> Option<(i32, f32, bool)> {
	Some(match short(item.name()) {
		"golden_apple" => (4, 9.6, true),
		"enchanted_golden_apple" => (4, 9.6, true),
		"cooked_beef" | "cooked_porkchop" => (8, 12.8, false),
		"rabbit_stew" => (10, 12.0, false),
		"cooked_mutton" | "cooked_salmon" => (6, 9.6, false),
		"cooked_chicken" | "cooked_rabbit" | "beetroot_soup" | "mushroom_stew" | "baked_potato" => (6, 7.2, false),
		"bread" | "cooked_cod" => (5, 6.0, false),
		"golden_carrot" => (6, 14.4, false),
		"pumpkin_pie" => (8, 4.8, false),
		"apple" | "chorus_fruit" => (4, 2.4, false),
		"carrot" => (3, 3.6, false),
		"melon_slice" | "cookie" | "beef" | "porkchop" | "mutton" | "cod" | "salmon" | "sweet_berries" | "glow_berries" => (2, 1.2, false),
		"dried_kelp" => (1, 0.6, false),
		_ => return None,
	})
}

/// True for golden apples, which heal (regeneration and absorption).
pub fn is_healing_food(item: &ItemStack) -> bool {
	matches!(short(item.name()), "golden_apple" | "enchanted_golden_apple")
}

/// The hotbar index (0 to 8) of the best item by `score` (higher is better), with no item
/// under `min`.
pub fn best_hotbar(inventory: &PlayerInventory, min: f64, score: impl Fn(&ItemStack) -> Option<f64>) -> Option<(u8, f64)> {
	(0u8..9)
		.filter_map(|i| inventory.get(slot::hotbar(i)).and_then(&score).filter(|s| *s >= min).map(|s| (i, s)))
		.max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
}

/// The best melee weapon in the hotbar, or `None` if the hand is better than all items.
pub fn best_weapon_slot(player: &Player, style: CombatStyle) -> Option<u8> {
	let hand = weapon_score(None, style);
	best_hotbar(player.inventory(), hand + 0.01, |item| is_melee_weapon(item).then(|| weapon_score(Some(item), style)))
		.or_else(|| best_hotbar(player.inventory(), hand + 0.01, |item| Some(weapon_score(Some(item), style))))
		.map(|(i, _)| i)
}

/// True if the inventory has an arrow anywhere.
pub fn has_arrows(inventory: &PlayerInventory) -> bool {
	inventory.iter().any(|(_, item)| is_arrow(item))
}

/// The hotbar index of a bow, if the inventory has arrows too.
pub fn bow_slot(player: &Player) -> Option<u8> {
	let inventory = player.inventory();
	if !has_arrows(inventory) {
		return None;
	}
	best_hotbar(inventory, 0.0, |item| is_bow(item).then_some(1.0)).map(|(i, _)| i)
}

/// The hotbar index of the food to eat: a golden apple if `heal`, else the food with the most
/// saturation that the player can eat now.
pub fn food_slot(player: &Player, heal: bool) -> Option<u8> {
	let can_eat_any = player.food() < 20;
	let inventory = player.inventory();
	if heal && let Some((i, _)) = best_hotbar(inventory, 0.0, |item| is_healing_food(item).then_some(1.0)) {
		return Some(i);
	}
	best_hotbar(inventory, 0.0, |item| {
		let (food, saturation, always) = food(item)?;
		// Golden apples are kept for healing.
		if is_healing_food(item) && !heal {
			return None;
		}
		(can_eat_any || always).then_some(food as f64 + saturation as f64)
	})
	.map(|(i, _)| i)
}

/// True if the off hand holds a shield.
pub fn has_shield(player: &Player) -> bool {
	player.inventory().off_hand().is_some_and(is_shield)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn item(name: &str) -> ItemStack {
		ItemStack::of(name).unwrap()
	}

	#[test]
	fn weapons_have_the_vanilla_values() {
		assert_eq!(attack_damage(None), 1.0);
		assert_eq!(attack_damage(Some(&item("diamond_sword"))), 7.0);
		assert_eq!(attack_damage(Some(&item("netherite_axe"))), 10.0);
		assert!((attack_speed(Some(&item("iron_sword")), CombatStyle::Modern) - 1.6).abs() < 1e-9);
		assert!((cooldown_ticks(Some(&item("iron_sword")), CombatStyle::Modern) - 12.5).abs() < 1e-9);
		assert_eq!(attack_strength(0, Some(&item("iron_sword")), CombatStyle::Legacy), 1.0);
		assert!(attack_strength(5, Some(&item("iron_sword")), CombatStyle::Modern) < 0.5);
		assert!(weapon_score(Some(&item("diamond_sword")), CombatStyle::Modern) > weapon_score(Some(&item("diamond_axe")), CombatStyle::Modern));
		assert!(weapon_score(Some(&item("stone_sword")), CombatStyle::Modern) > weapon_score(None, CombatStyle::Modern));
	}

	#[test]
	fn armor_and_food() {
		assert_eq!(armor(&item("diamond_chestplate")), Some((slot::CHEST, 8.0)));
		assert_eq!(armor(&item("leather_boots")), Some((slot::FEET, 1.0)));
		assert_eq!(armor(&item("diamond_sword")), None);
		assert_eq!(food(&item("cooked_beef")).map(|f| f.0), Some(8));
		assert!(food(&item("stone")).is_none());
	}
}
