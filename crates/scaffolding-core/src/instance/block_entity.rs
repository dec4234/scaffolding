//! The block entity type of each block (`BlockState.hasBlockEntity`). `Instance::set_block`
//! gives a block that must have a block entity its empty block entity, because the client draws
//! some blocks (for example chests and ender chests) only from their block entity.
//!
//! `BLOCK_ENTITY_BLOCKS` comes from the vanilla 26.3 classes: each block that is an `EntityBlock`,
//! with the block entity type whose `isValid` accepts its default state. Beds have no block entity
//! since 26.1.

use sandstone::protocol::game::world::block_state_table::BLOCKS;
use crate::instance::block::block_index;
use crate::instance::chunk::{BlockEntity, Chunk};
use std::sync::OnceLock;

/// Each block with a block entity and the type of its block entity, sorted by block name.
pub const BLOCK_ENTITY_BLOCKS: &[(&str, &str)] = &[
	("minecraft:acacia_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:acacia_shelf", "minecraft:shelf"),
	("minecraft:acacia_sign", "minecraft:sign"),
	("minecraft:acacia_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:acacia_wall_sign", "minecraft:sign"),
	("minecraft:bamboo_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:bamboo_shelf", "minecraft:shelf"),
	("minecraft:bamboo_sign", "minecraft:sign"),
	("minecraft:bamboo_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:bamboo_wall_sign", "minecraft:sign"),
	("minecraft:barrel", "minecraft:barrel"),
	("minecraft:beacon", "minecraft:beacon"),
	("minecraft:bee_nest", "minecraft:beehive"),
	("minecraft:beehive", "minecraft:beehive"),
	("minecraft:bell", "minecraft:bell"),
	("minecraft:birch_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:birch_shelf", "minecraft:shelf"),
	("minecraft:birch_sign", "minecraft:sign"),
	("minecraft:birch_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:birch_wall_sign", "minecraft:sign"),
	("minecraft:black_banner", "minecraft:banner"),
	("minecraft:black_shulker_box", "minecraft:shulker_box"),
	("minecraft:black_wall_banner", "minecraft:banner"),
	("minecraft:blast_furnace", "minecraft:blast_furnace"),
	("minecraft:blue_banner", "minecraft:banner"),
	("minecraft:blue_shulker_box", "minecraft:shulker_box"),
	("minecraft:blue_wall_banner", "minecraft:banner"),
	("minecraft:brewing_stand", "minecraft:brewing_stand"),
	("minecraft:brown_banner", "minecraft:banner"),
	("minecraft:brown_shulker_box", "minecraft:shulker_box"),
	("minecraft:brown_wall_banner", "minecraft:banner"),
	("minecraft:calibrated_sculk_sensor", "minecraft:calibrated_sculk_sensor"),
	("minecraft:campfire", "minecraft:campfire"),
	("minecraft:chain_command_block", "minecraft:command_block"),
	("minecraft:cherry_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:cherry_shelf", "minecraft:shelf"),
	("minecraft:cherry_sign", "minecraft:sign"),
	("minecraft:cherry_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:cherry_wall_sign", "minecraft:sign"),
	("minecraft:chest", "minecraft:chest"),
	("minecraft:chiseled_bookshelf", "minecraft:chiseled_bookshelf"),
	("minecraft:command_block", "minecraft:command_block"),
	("minecraft:comparator", "minecraft:comparator"),
	("minecraft:conduit", "minecraft:conduit"),
	("minecraft:copper_chest", "minecraft:chest"),
	("minecraft:copper_golem_statue", "minecraft:copper_golem_statue"),
	("minecraft:crafter", "minecraft:crafter"),
	("minecraft:creaking_heart", "minecraft:creaking_heart"),
	("minecraft:creeper_head", "minecraft:skull"),
	("minecraft:creeper_wall_head", "minecraft:skull"),
	("minecraft:crimson_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:crimson_shelf", "minecraft:shelf"),
	("minecraft:crimson_sign", "minecraft:sign"),
	("minecraft:crimson_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:crimson_wall_sign", "minecraft:sign"),
	("minecraft:cyan_banner", "minecraft:banner"),
	("minecraft:cyan_shulker_box", "minecraft:shulker_box"),
	("minecraft:cyan_wall_banner", "minecraft:banner"),
	("minecraft:dark_oak_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:dark_oak_shelf", "minecraft:shelf"),
	("minecraft:dark_oak_sign", "minecraft:sign"),
	("minecraft:dark_oak_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:dark_oak_wall_sign", "minecraft:sign"),
	("minecraft:daylight_detector", "minecraft:daylight_detector"),
	("minecraft:decorated_pot", "minecraft:decorated_pot"),
	("minecraft:dispenser", "minecraft:dispenser"),
	("minecraft:dragon_head", "minecraft:skull"),
	("minecraft:dragon_wall_head", "minecraft:skull"),
	("minecraft:dropper", "minecraft:dropper"),
	("minecraft:enchanting_table", "minecraft:enchanting_table"),
	("minecraft:end_gateway", "minecraft:end_gateway"),
	("minecraft:end_portal", "minecraft:end_portal"),
	("minecraft:ender_chest", "minecraft:ender_chest"),
	("minecraft:exposed_copper_chest", "minecraft:chest"),
	("minecraft:exposed_copper_golem_statue", "minecraft:copper_golem_statue"),
	("minecraft:furnace", "minecraft:furnace"),
	("minecraft:gray_banner", "minecraft:banner"),
	("minecraft:gray_shulker_box", "minecraft:shulker_box"),
	("minecraft:gray_wall_banner", "minecraft:banner"),
	("minecraft:green_banner", "minecraft:banner"),
	("minecraft:green_shulker_box", "minecraft:shulker_box"),
	("minecraft:green_wall_banner", "minecraft:banner"),
	("minecraft:hopper", "minecraft:hopper"),
	("minecraft:jigsaw", "minecraft:jigsaw"),
	("minecraft:jukebox", "minecraft:jukebox"),
	("minecraft:jungle_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:jungle_shelf", "minecraft:shelf"),
	("minecraft:jungle_sign", "minecraft:sign"),
	("minecraft:jungle_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:jungle_wall_sign", "minecraft:sign"),
	("minecraft:lectern", "minecraft:lectern"),
	("minecraft:light_blue_banner", "minecraft:banner"),
	("minecraft:light_blue_shulker_box", "minecraft:shulker_box"),
	("minecraft:light_blue_wall_banner", "minecraft:banner"),
	("minecraft:light_gray_banner", "minecraft:banner"),
	("minecraft:light_gray_shulker_box", "minecraft:shulker_box"),
	("minecraft:light_gray_wall_banner", "minecraft:banner"),
	("minecraft:lime_banner", "minecraft:banner"),
	("minecraft:lime_shulker_box", "minecraft:shulker_box"),
	("minecraft:lime_wall_banner", "minecraft:banner"),
	("minecraft:magenta_banner", "minecraft:banner"),
	("minecraft:magenta_shulker_box", "minecraft:shulker_box"),
	("minecraft:magenta_wall_banner", "minecraft:banner"),
	("minecraft:mangrove_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:mangrove_shelf", "minecraft:shelf"),
	("minecraft:mangrove_sign", "minecraft:sign"),
	("minecraft:mangrove_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:mangrove_wall_sign", "minecraft:sign"),
	("minecraft:moving_piston", "minecraft:piston"),
	("minecraft:oak_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:oak_shelf", "minecraft:shelf"),
	("minecraft:oak_sign", "minecraft:sign"),
	("minecraft:oak_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:oak_wall_sign", "minecraft:sign"),
	("minecraft:orange_banner", "minecraft:banner"),
	("minecraft:orange_shulker_box", "minecraft:shulker_box"),
	("minecraft:orange_wall_banner", "minecraft:banner"),
	("minecraft:oxidized_copper_chest", "minecraft:chest"),
	("minecraft:oxidized_copper_golem_statue", "minecraft:copper_golem_statue"),
	("minecraft:pale_oak_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:pale_oak_shelf", "minecraft:shelf"),
	("minecraft:pale_oak_sign", "minecraft:sign"),
	("minecraft:pale_oak_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:pale_oak_wall_sign", "minecraft:sign"),
	("minecraft:piglin_head", "minecraft:skull"),
	("minecraft:piglin_wall_head", "minecraft:skull"),
	("minecraft:pink_banner", "minecraft:banner"),
	("minecraft:pink_shulker_box", "minecraft:shulker_box"),
	("minecraft:pink_wall_banner", "minecraft:banner"),
	("minecraft:player_head", "minecraft:skull"),
	("minecraft:player_wall_head", "minecraft:skull"),
	("minecraft:poplar_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:poplar_shelf", "minecraft:shelf"),
	("minecraft:poplar_sign", "minecraft:sign"),
	("minecraft:poplar_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:poplar_wall_sign", "minecraft:sign"),
	("minecraft:potent_sulfur", "minecraft:potent_sulfur"),
	("minecraft:purple_banner", "minecraft:banner"),
	("minecraft:purple_shulker_box", "minecraft:shulker_box"),
	("minecraft:purple_wall_banner", "minecraft:banner"),
	("minecraft:red_banner", "minecraft:banner"),
	("minecraft:red_shulker_box", "minecraft:shulker_box"),
	("minecraft:red_wall_banner", "minecraft:banner"),
	("minecraft:repeating_command_block", "minecraft:command_block"),
	("minecraft:sculk_catalyst", "minecraft:sculk_catalyst"),
	("minecraft:sculk_sensor", "minecraft:sculk_sensor"),
	("minecraft:sculk_shrieker", "minecraft:sculk_shrieker"),
	("minecraft:shulker_box", "minecraft:shulker_box"),
	("minecraft:skeleton_skull", "minecraft:skull"),
	("minecraft:skeleton_wall_skull", "minecraft:skull"),
	("minecraft:smoker", "minecraft:smoker"),
	("minecraft:soul_campfire", "minecraft:campfire"),
	("minecraft:spawner", "minecraft:mob_spawner"),
	("minecraft:spruce_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:spruce_shelf", "minecraft:shelf"),
	("minecraft:spruce_sign", "minecraft:sign"),
	("minecraft:spruce_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:spruce_wall_sign", "minecraft:sign"),
	("minecraft:structure_block", "minecraft:structure_block"),
	("minecraft:suspicious_gravel", "minecraft:brushable_block"),
	("minecraft:suspicious_sand", "minecraft:brushable_block"),
	("minecraft:test_block", "minecraft:test_block"),
	("minecraft:test_instance_block", "minecraft:test_instance_block"),
	("minecraft:trapped_chest", "minecraft:trapped_chest"),
	("minecraft:trial_spawner", "minecraft:trial_spawner"),
	("minecraft:vault", "minecraft:vault"),
	("minecraft:warped_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:warped_shelf", "minecraft:shelf"),
	("minecraft:warped_sign", "minecraft:sign"),
	("minecraft:warped_wall_hanging_sign", "minecraft:hanging_sign"),
	("minecraft:warped_wall_sign", "minecraft:sign"),
	("minecraft:waxed_copper_chest", "minecraft:chest"),
	("minecraft:waxed_copper_golem_statue", "minecraft:copper_golem_statue"),
	("minecraft:waxed_exposed_copper_chest", "minecraft:chest"),
	("minecraft:waxed_exposed_copper_golem_statue", "minecraft:copper_golem_statue"),
	("minecraft:waxed_oxidized_copper_chest", "minecraft:chest"),
	("minecraft:waxed_oxidized_copper_golem_statue", "minecraft:copper_golem_statue"),
	("minecraft:waxed_weathered_copper_chest", "minecraft:chest"),
	("minecraft:waxed_weathered_copper_golem_statue", "minecraft:copper_golem_statue"),
	("minecraft:weathered_copper_chest", "minecraft:chest"),
	("minecraft:weathered_copper_golem_statue", "minecraft:copper_golem_statue"),
	("minecraft:white_banner", "minecraft:banner"),
	("minecraft:white_shulker_box", "minecraft:shulker_box"),
	("minecraft:white_wall_banner", "minecraft:banner"),
	("minecraft:wither_skeleton_skull", "minecraft:skull"),
	("minecraft:wither_skeleton_wall_skull", "minecraft:skull"),
	("minecraft:yellow_banner", "minecraft:banner"),
	("minecraft:yellow_shulker_box", "minecraft:shulker_box"),
	("minecraft:yellow_wall_banner", "minecraft:banner"),
	("minecraft:zombie_head", "minecraft:skull"),
	("minecraft:zombie_wall_head", "minecraft:skull"),
];

/// The block entity type of the block of a state (`BlockState.hasBlockEntity`), or `None`.
pub fn block_entity_type(state: i32) -> Option<&'static str> {
	static TABLE: OnceLock<Vec<Option<&'static str>>> = OnceLock::new();
	let table = TABLE.get_or_init(|| {
		BLOCKS
			.iter()
			.map(|info| BLOCK_ENTITY_BLOCKS.binary_search_by(|(block, _)| (*block).cmp(info.name)).ok().map(|i| BLOCK_ENTITY_BLOCKS[i].1))
			.collect()
	});
	block_index(state).and_then(|i| table.get(i).copied().flatten())
}

/// The empty block entity of the block of a state, or `None` if the block has no block entity.
pub fn default_block_entity(state: i32) -> Option<BlockEntity> {
	block_entity_type(state).and_then(BlockEntity::empty)
}

/// Give the block at a local position of a chunk its empty block entity, if the block must have
/// one and has none. Returns true if a block entity was added.
pub(crate) fn add_missing_block_entity(chunk: &mut Chunk, x: u8, y: i32, z: u8) -> bool {
	if chunk.block_entity(x, y, z).is_some() {
		return false;
	}
	let Some(entity) = chunk.block(x, y, z).and_then(default_block_entity) else { return false };
	chunk.set_block_entity(x, y, z, entity);
	true
}

/// Give each block of a chunk that must have a block entity, and has none, its empty block
/// entity. The client draws some blocks (for example chests and ender chests) only from their
/// block entity. Returns the number of block entities that were added.
pub fn add_missing_block_entities(chunk: &mut Chunk) -> usize {
	let min_y = chunk.min_y();
	let mut missing = Vec::new();
	for (section_index, section) in chunk.sections().iter().enumerate() {
		if section.is_empty() {
			continue;
		}
		let base_y = min_y + section_index as i32 * 16;
		for (index, state) in section.block_states().enumerate() {
			let state = state as i32;
			if block_entity_type(state).is_none() {
				continue;
			}
			let (x, y, z) = ((index & 15) as u8, base_y + (index >> 8) as i32, ((index >> 4) & 15) as u8);
			if chunk.block_entity(x, y, z).is_none() {
				missing.push((x, y, z, state));
			}
		}
	}
	let mut added = 0;
	for (x, y, z, state) in missing {
		if let Some(entity) = default_block_entity(state) {
			chunk.set_block_entity(x, y, z, entity);
			added += 1;
		}
	}
	added
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::instance::block::default_state;
	use crate::instance::chunk::ChunkPos;
	use crate::instance::dimension::DimensionType;

	#[test]
	fn block_entity_types() {
		assert!(BLOCK_ENTITY_BLOCKS.windows(2).all(|w| w[0].0 < w[1].0), "sorted for the search");
		let ty = |name: &str| block_entity_type(default_state(name).unwrap());
		assert_eq!(ty("chest"), Some("minecraft:chest"));
		assert_eq!(ty("spawner"), Some("minecraft:mob_spawner"));
		assert_eq!(ty("oak_wall_sign"), Some("minecraft:sign"));
		assert_eq!(ty("bee_nest"), Some("minecraft:beehive"));
		assert_eq!(ty("suspicious_sand"), Some("minecraft:brushable_block"));
		assert_eq!(ty("ender_chest"), Some("minecraft:ender_chest"));
		assert_eq!(ty("stone"), None);
		assert_eq!(ty("red_bed"), None);
		assert_eq!(BLOCK_ENTITY_BLOCKS.len(), 191);
	}

	#[test]
	fn missing_block_entities_are_added() {
		let mut chunk = Chunk::new(ChunkPos::new(0, 0), &DimensionType::OVERWORLD);
		chunk.set_block(1, 70, 2, default_state("ender_chest").unwrap());
		chunk.set_block(3, 70, 2, default_state("chest").unwrap());
		chunk.set_block(5, 70, 2, default_state("stone").unwrap());
		let mut data = sandstone::protocol_types::datatypes::nbt::NbtCompound::new_no_name();
		data.add("Lock", "key");
		chunk.set_block_entity(3, 70, 2, BlockEntity::new("chest", data.clone()).unwrap());
		assert_eq!(add_missing_block_entities(&mut chunk), 1);
		assert_eq!(chunk.block_entity(1, 70, 2).map(|e| e.kind()), Some("minecraft:ender_chest"));
		assert_eq!(chunk.block_entity(3, 70, 2).map(|e| &e.data), Some(&data), "an old block entity is kept");
		assert!(chunk.block_entity(5, 70, 2).is_none());
		assert_eq!(add_missing_block_entities(&mut chunk), 0);
	}
}
