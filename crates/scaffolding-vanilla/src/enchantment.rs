//! The vanilla enchantments that this crate uses, by their ID in the `minecraft:enchantment`
//! registry that Scaffolding sends (the vanilla names in alphabetical order).

use scaffolding_core::ItemStack;
use scaffolding_core::sandstone::protocol::game::player::inventory::components::StructuredComponent;

/// The `minecraft:data_component_type` ID of the `enchantments` component.
const ENCHANTMENTS_COMPONENT: i32 = 13;

pub const AQUA_AFFINITY: i32 = 0;
pub const BLAST_PROTECTION: i32 = 3;
pub const EFFICIENCY: i32 = 8;
pub const FEATHER_FALLING: i32 = 9;
pub const FIRE_PROTECTION: i32 = 11;
pub const FORTUNE: i32 = 13;
pub const FROST_WALKER: i32 = 14;
pub const INFINITY: i32 = 16;
pub const LOOTING: i32 = 18;
pub const MENDING: i32 = 23;
pub const MULTISHOT: i32 = 24;
pub const POWER: i32 = 26;
pub const PROJECTILE_PROTECTION: i32 = 27;
pub const PROTECTION: i32 = 28;
pub const QUICK_CHARGE: i32 = 30;
pub const RESPIRATION: i32 = 31;
pub const SILK_TOUCH: i32 = 34;
pub const SWEEPING_EDGE: i32 = 37;
pub const UNBREAKING: i32 = 40;

/// The ID of a vanilla enchantment by name (`"minecraft:fortune"` or `"fortune"`).
pub fn by_name(name: &str) -> Option<i32> {
	let name = name.trim_start_matches("minecraft:");
	scaffolding_core::sandstone::protocol::game::info::registry::vanilla_registries::SYNCED_REGISTRIES
		.iter()
		.find(|(r, _)| *r == "minecraft:enchantment")
		.and_then(|(_, names)| names.iter().position(|n| n.trim_start_matches("minecraft:") == name))
		.and_then(|i| i32::try_from(i).ok())
}

/// True if the item has one or more enchantments.
pub fn is_enchanted(item: &ItemStack) -> bool {
	matches!(item.component(ENCHANTMENTS_COMPONENT), Some(StructuredComponent::Enchantments(list)) if !list.entries.slice().is_empty())
}

/// The level of an enchantment on an item (0 if the item does not have it).
pub fn level(item: &ItemStack, enchantment: i32) -> i32 {
	match item.component(ENCHANTMENTS_COMPONENT) {
		Some(StructuredComponent::Enchantments(list)) => list.entries.slice().iter().find(|e| e.type_id.0 == enchantment).map_or(0, |e| e.level.0.clamp(0, 255)),
		_ => 0,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_ids_are_the_registry_order() {
		for (id, name) in [
			(AQUA_AFFINITY, "aqua_affinity"),
			(BLAST_PROTECTION, "blast_protection"),
			(EFFICIENCY, "efficiency"),
			(FEATHER_FALLING, "feather_falling"),
			(FIRE_PROTECTION, "fire_protection"),
			(FORTUNE, "fortune"),
			(FROST_WALKER, "frost_walker"),
			(INFINITY, "infinity"),
			(LOOTING, "looting"),
			(MENDING, "mending"),
			(MULTISHOT, "multishot"),
			(POWER, "power"),
			(PROJECTILE_PROTECTION, "projectile_protection"),
			(PROTECTION, "protection"),
			(QUICK_CHARGE, "quick_charge"),
			(RESPIRATION, "respiration"),
			(SILK_TOUCH, "silk_touch"),
			(SWEEPING_EDGE, "sweeping_edge"),
			(UNBREAKING, "unbreaking"),
		] {
			assert_eq!(by_name(name), Some(id), "{name}");
		}
		assert_eq!(by_name("minecraft:fortune"), Some(FORTUNE));
	}
}
