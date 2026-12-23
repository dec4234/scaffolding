//! The vanilla block and item tags (the tags that the server sends to the clients), for lookups
//! by name: `block_has_tag("minecraft:logs", state)`, `item_has_tag("minecraft:planks", item)`.
//!
//! A tag name can have the `#` of a datapack reference. The sets are made once, on the first use.

use crate::instance::block::block_index;
use sandstone::protocol::game::info::registry::vanilla_registries::VANILLA_TAGS;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

type TagMap = HashMap<&'static str, HashSet<i32>>;

fn registry(name: &str) -> TagMap {
	VANILLA_TAGS
		.iter()
		.filter(|(registry, _)| *registry == name)
		.flat_map(|(_, tags)| tags.iter())
		.map(|(tag, ids)| (*tag, ids.iter().copied().collect()))
		.collect()
}

fn blocks() -> &'static TagMap {
	static TAGS: OnceLock<TagMap> = OnceLock::new();
	TAGS.get_or_init(|| registry("minecraft:block"))
}

fn items() -> &'static TagMap {
	static TAGS: OnceLock<TagMap> = OnceLock::new();
	TAGS.get_or_init(|| registry("minecraft:item"))
}

/// The full name of a tag: no `#`, and `minecraft:` if it has no namespace.
fn full_name(tag: &str) -> std::borrow::Cow<'_, str> {
	let tag = tag.trim_start_matches('#');
	if tag.contains(':') {
		tag.into()
	} else {
		format!("minecraft:{tag}").into()
	}
}

/// The block indices (see `block_index`) of a vanilla block tag, or `None` for an unknown tag.
pub fn block_tag(tag: &str) -> Option<&'static HashSet<i32>> {
	blocks().get(full_name(tag).as_ref())
}

/// The item IDs of a vanilla item tag, or `None` for an unknown tag.
pub fn item_tag(tag: &str) -> Option<&'static HashSet<i32>> {
	items().get(full_name(tag).as_ref())
}

/// True if the block of a block state is in a vanilla block tag.
pub fn block_has_tag(tag: &str, state: i32) -> bool {
	let Some(index) = block_index(state).and_then(|i| i32::try_from(i).ok()) else { return false };
	block_tag(tag).is_some_and(|set| set.contains(&index))
}

/// True if an item ID is in a vanilla item tag.
pub fn item_has_tag(tag: &str, item: i32) -> bool {
	item_tag(tag).is_some_and(|set| set.contains(&item))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::instance::block::default_state;
	use crate::item::item_id;

	#[test]
	fn vanilla_tags_are_found() {
		assert!(block_has_tag("minecraft:logs", default_state("oak_log").unwrap()));
		assert!(block_has_tag("#logs", default_state("birch_log").unwrap()));
		assert!(!block_has_tag("logs", default_state("stone").unwrap()));
		assert!(item_has_tag("minecraft:planks", item_id("oak_planks").unwrap()));
		assert!(!item_has_tag("minecraft:planks", item_id("stone").unwrap()));
		assert!(block_tag("minecraft:no_such_tag").is_none());
	}
}
