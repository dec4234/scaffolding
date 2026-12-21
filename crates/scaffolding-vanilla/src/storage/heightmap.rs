//! The heightmaps of a saved chunk (the vanilla `Heightmaps` tag). Vanilla reads them when it
//! loads a chunk, so it does not have to calculate them again.
//!
//! The rules are the vanilla 26.3 rules (`Heightmap.Types`), with the block tags of sandstone:
//!
//! - `WORLD_SURFACE`: not air.
//! - `OCEAN_FLOOR`: in the block tag `minecraft:blocks_motion_in_heightmap`.
//! - `MOTION_BLOCKING`: in that tag, or has a fluid.
//! - `MOTION_BLOCKING_NO_LEAVES`: in `minecraft:blocks_motion_in_heightmap_no_leaves`, or has a
//!   fluid.

use sandstone::protocol::game::info::registry::vanilla_registries::VANILLA_TAGS;
use scaffolding_core::Chunk;
use scaffolding_core::instance::block::{block_index, block_name, is_air, is_fluid, is_valid_state};
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

/// The heightmaps that vanilla saves in a finished chunk, in the order of the flags.
pub const HEIGHTMAP_TYPES: [&str; 4] = ["WORLD_SURFACE", "OCEAN_FLOOR", "MOTION_BLOCKING", "MOTION_BLOCKING_NO_LEAVES"];

/// The blocks that always hold water. Each other water block has `waterlogged=true`.
const ALWAYS_WATER: [&str; 5] = ["minecraft:seagrass", "minecraft:tall_seagrass", "minecraft:kelp", "minecraft:kelp_plant", "minecraft:bubble_column"];

/// The block indices of a vanilla block tag, from the tag data of sandstone.
fn block_tag(name: &str) -> HashSet<usize> {
	VANILLA_TAGS
		.iter()
		.filter(|(registry, _)| *registry == "minecraft:block")
		.flat_map(|(_, tags)| tags.iter())
		.filter(|(tag, _)| *tag == name)
		.flat_map(|(_, ids)| ids.iter().filter_map(|id| usize::try_from(*id).ok()))
		.collect()
}

/// The four flags of each state (bit `i` is `HEIGHTMAP_TYPES[i]`), made once.
fn flags(state: i32) -> u8 {
	static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
	let table = TABLE.get_or_init(|| {
		let motion = block_tag("minecraft:blocks_motion_in_heightmap");
		let motion_no_leaves = block_tag("minecraft:blocks_motion_in_heightmap_no_leaves");
		let mut table = Vec::new();
		let mut state = 0;
		while is_valid_state(state) {
			let index = block_index(state);
			let fluid = is_fluid(state) || block_name(state).is_some_and(|n| ALWAYS_WATER.contains(&n));
			let in_motion = index.is_some_and(|i| motion.contains(&i));
			let in_no_leaves = index.is_some_and(|i| motion_no_leaves.contains(&i));
			let bits = [!is_air(state), in_motion, in_motion || fluid, in_no_leaves || fluid];
			table.push(bits.iter().enumerate().fold(0u8, |acc, (i, set)| acc | ((*set as u8) << i)));
			state += 1;
		}
		table
	});
	usize::try_from(state).ok().and_then(|i| table.get(i)).copied().unwrap_or(0)
}

/// The heights of the four heightmaps: for each column (index `z * 16 + x`), the Y above the
/// highest block that the rule accepts, or the bottom of the chunk if there is none.
pub fn heights(chunk: &Chunk) -> [[i32; 256]; 4] {
	let min_y = chunk.min_y();
	let mut maps = [[min_y; 256]; 4];
	for z in 0..16u8 {
		for x in 0..16u8 {
			let column = z as usize * 16 + x as usize;
			let mut found = 0u8;
			for y in (min_y..chunk.max_y()).rev() {
				let bits = flags(chunk.block(x, y, z).unwrap_or(0)) & !found;
				for (i, map) in maps.iter_mut().enumerate() {
					if bits & (1 << i) != 0 {
						map[column] = y + 1;
					}
				}
				found |= bits;
				if found == 0b1111 {
					break;
				}
			}
		}
	}
	maps
}

/// Pack 256 heights the same as vanilla (`SimpleBitStorage`): each value is the height above the
/// bottom, with the fewest bits for `0..=height`, and no value crosses a long.
pub fn pack(heights: &[i32; 256], min_y: i32, height: i32) -> Vec<i64> {
	let bits = (u32::BITS - (height.max(1) as u32).leading_zeros()).max(1);
	let per_long = (64 / bits) as usize;
	let mask = (1u64 << bits) - 1;
	let mut longs = vec![0u64; 256usize.div_ceil(per_long)];
	for (i, h) in heights.iter().enumerate() {
		let value = ((h - min_y).clamp(0, height) as u64) & mask;
		longs[i / per_long] |= value << ((i % per_long) as u32 * bits);
	}
	longs.into_iter().map(|l| l as i64).collect()
}

/// The `Heightmaps` tag of a chunk: each type, packed.
pub fn heightmaps(chunk: &Chunk) -> BTreeMap<String, Vec<i64>> {
	let height = chunk.max_y() - chunk.min_y();
	HEIGHTMAP_TYPES
		.iter()
		.zip(heights(chunk).iter())
		.map(|(name, map)| (name.to_string(), pack(map, chunk.min_y(), height)))
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;
	use sandstone::protocol::game::world::block_states::{OAK_LEAVES, STONE, WATER};
	use scaffolding_core::ChunkPos;
	use scaffolding_core::instance::block::default_state;
	use scaffolding_core::instance::dimension::DimensionType;

	#[test]
	fn the_four_rules() {
		let mut chunk = Chunk::new(ChunkPos::new(0, 0), &DimensionType::OVERWORLD);
		chunk.set_block(0, 10, 0, STONE);
		chunk.set_block(0, 11, 0, WATER);
		chunk.set_block(0, 12, 0, OAK_LEAVES);
		chunk.set_block(0, 13, 0, default_state("short_grass").unwrap());
		let maps = heights(&chunk);
		// Leaves block motion, but not in the map with no leaves. Water is a fluid. Grass is only
		// in the world surface.
		assert_eq!([maps[0][0], maps[1][0], maps[2][0], maps[3][0]], [14, 13, 13, 12]);
		assert_eq!(maps[0][1], -64, "an empty column is at the bottom");
	}

	#[test]
	fn packs_like_vanilla() {
		// 384 blocks need 9 bits: 7 values in each long, 37 longs.
		let mut heights = [-64; 256];
		heights[0] = 0;
		heights[7] = 320;
		let packed = pack(&heights, -64, 384);
		assert_eq!(packed.len(), 37);
		assert_eq!(packed[0], 64);
		assert_eq!(packed[1], 384);
	}
}
