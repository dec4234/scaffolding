//! The adventure mode rules of items (vanilla `AdventureModePredicate`): a player in adventure
//! mode breaks only the blocks that the `can_break` component of the held item allows, and places
//! blocks only on the blocks that the `can_place_on` component allows.
//!
//! A component is a list of block predicates, and one match is enough. A predicate checks the
//! block (a list of block IDs or a block tag), the block state properties (an exact value, or a
//! range for numbers), and the data of the block entity (each tag of the predicate must be in the
//! block entity with the same value).

use crate::instance::block::{block_index, property};
use crate::item::ItemStack;
use crate::tags::block_tag;
use sandstone::protocol::game::player::inventory::components::StructuredComponent;
use sandstone::protocol::packets::packet_parts::block::{BlockPredicate, BlockProperty};
use sandstone::protocol_types::datatypes::nbt::NbtCompound;

/// The component IDs of `can_place_on` and `can_break`.
const CAN_PLACE_ON: i32 = 14;
const CAN_BREAK: i32 = 15;

/// True if the item lets an adventure mode player break the block.
pub fn can_break(item: Option<&ItemStack>, state: i32, block_entity: Option<&NbtCompound>) -> bool {
	match item.and_then(|i| i.component(CAN_BREAK)) {
		Some(StructuredComponent::CanBreak(list)) => list.slice().iter().any(|p| matches(p, state, block_entity)),
		_ => false,
	}
}

/// True if the item lets an adventure mode player place a block on the block.
pub fn can_place_on(item: Option<&ItemStack>, state: i32, block_entity: Option<&NbtCompound>) -> bool {
	match item.and_then(|i| i.component(CAN_PLACE_ON)) {
		Some(StructuredComponent::CanPlaceOn(list)) => list.slice().iter().any(|p| matches(p, state, block_entity)),
		_ => false,
	}
}

/// True if a block predicate matches a block state and its block entity data.
pub fn matches(predicate: &BlockPredicate, state: i32, block_entity: Option<&NbtCompound>) -> bool {
	if let Some(set) = predicate.blocks.value() {
		let Some(block) = block_index(state).and_then(|i| i32::try_from(i).ok()) else { return false };
		let found = match (&set.tag_name, &set.ids) {
			(Some(tag), _) => block_tag(&tag.to_string()).is_some_and(|t| t.contains(&block)),
			(None, Some(ids)) => ids.iter().any(|id| id.0 == block),
			(None, None) => false,
		};
		if !found {
			return false;
		}
	}
	if let Some(properties) = predicate.properties.value()
		&& !properties.slice().iter().all(|p| property_matches(p, state))
	{
		return false;
	}
	if let Some(nbt) = predicate.nbt.value() {
		let Some(data) = block_entity else { return false };
		return nbt.iter().all(|(key, value)| data.get(key.as_str()) == Some(value));
	}
	true
}

fn property_matches(p: &BlockProperty, state: i32) -> bool {
	let Some(value) = property(state, &p.name) else { return false };
	if p.is_exact {
		return p.exact_value.as_deref() == Some(value);
	}
	// A range: numbers compare as numbers, other values must be one of the two ends.
	let in_range = |end: &Option<String>, below: bool| match end.as_deref() {
		None | Some("") => true,
		Some(end) => match (value.parse::<i64>(), end.parse::<i64>()) {
			(Ok(v), Ok(e)) => {
				if below {
					v <= e
				} else {
					v >= e
				}
			}
			_ => value == end,
		},
	};
	in_range(&p.min_value, false) && in_range(&p.max_value, true)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::instance::block::{default_state, with_property};
	use sandstone::protocol::serialization::serializer_types::{PrefixedArray, PrefixedOptional};
	use sandstone::protocol_types::datatypes::internal_types::{IDSet, Identifier};
	use sandstone::protocol_types::datatypes::var_types::VarInt;

	fn predicate(blocks: Option<IDSet>, properties: Option<Vec<BlockProperty>>) -> BlockPredicate {
		BlockPredicate {
			blocks: PrefixedOptional::new(blocks),
			properties: PrefixedOptional::new(properties.map(PrefixedArray::new)),
			nbt: PrefixedOptional::new(None),
			components: Default::default(),
		}
	}

	#[test]
	fn predicates_match_blocks_tags_and_properties() {
		let stone = default_state("stone").unwrap();
		let stone_id = block_index(stone).unwrap() as i32;
		let ids = IDSet {
			typ: VarInt(2),
			tag_name: None,
			ids: Some(vec![VarInt(stone_id)]),
		};
		let tool = ItemStack::of("diamond_pickaxe").unwrap().with_component(StructuredComponent::CanBreak(PrefixedArray::new(vec![predicate(Some(ids), None)])));
		assert!(can_break(Some(&tool), stone, None));
		assert!(!can_break(Some(&tool), default_state("dirt").unwrap(), None));
		assert!(!can_place_on(Some(&tool), stone, None));
		assert!(!can_break(None, stone, None));

		let logs = IDSet {
			typ: VarInt(0),
			tag_name: Some(Identifier::new("minecraft", "logs").unwrap()),
			ids: None,
		};
		assert!(matches(&predicate(Some(logs), None), default_state("oak_log").unwrap(), None));

		let wheat = default_state("wheat").unwrap();
		let ripe = with_property(wheat, "age", "7").unwrap();
		let range = BlockProperty {
			name: "age".into(),
			is_exact: false,
			exact_value: None,
			min_value: Some("5".into()),
			max_value: Some("7".into()),
		};
		assert!(matches(&predicate(None, Some(vec![range.clone()])), ripe, None));
		assert!(!matches(&predicate(None, Some(vec![range])), wheat, None));
	}
}
