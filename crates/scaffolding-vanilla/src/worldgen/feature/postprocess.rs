//! `LevelChunk.postProcessGeneration`: the last step of a generated chunk. For each block of the
//! postprocessing list, in the vanilla order:
//!
//! - a block with a fluid gets one fluid tick (`FlowingFluid.tick`): the fluid spreads down, or to
//!   the sides on the shortest path to a hole.
//! - a fluid block (`LiquidBlock`) gets its block tick: a water source above soul sand or magma
//!   becomes a bubble column, with the water sources above it.
//! - another block gets the shape updates from its neighbors (`Block.updateFromNeighbourShapes`):
//!   fences, walls, panes, bars and stairs connect, and blocks that lose their support break.
//!
//! Vanilla runs this when the chunk becomes a ticking chunk, and these changes can write to the
//! neighbor chunks. Scaffolding runs it when the chunk is finished (the chunk and its 8 neighbors are
//! decorated) and writes only to the chunk itself, because the neighbors can already be finished.
//!
//! Not done: the block updates that the new fluid blocks start in vanilla (`setBlockAndUpdate`:
//! lava next to water becomes obsidian or cobblestone, and the neighbors get shape updates), the
//! scheduled ticks that these updates add, and the light check of mushrooms (they need a light
//! level below 13 on most blocks, and Scaffolding has no light during the generation).

use super::vegetation::can_survive;
use super::{PostProcessPos, Region};
use crate::blocks::fluid::{FluidState, FluidWorld, Kind, Pos, face_order, fluid_tick, is_liquid_block, relative};
use crate::blocks::{BlockReader, neighbor_update};
use crate::worldgen::structure::processor::in_tag;
use sandstone::protocol::game::world::block_physics::{light_dampening, light_emission, light_occlusion};
use sandstone::protocol::game::world::block_states::{AIR, WATER};
use sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::ChunkPos;
use scaffolding_core::instance::block::{ALL_FACES, BlockPos, block_name, default_state, is_air, property, with_property};
use std::sync::OnceLock;

impl BlockReader for Region<'_> {
	fn block_at(&self, pos: BlockPos) -> i32 {
		self.block(pos.x, pos.y, pos.z)
	}
}

/// Run the postprocessing of the center chunk of the region, and clear its list.
pub fn post_process(region: &mut Region) {
	let center = region.center();
	let marks: Vec<PostProcessPos> = region.chunks[4].post_processing().collect();
	region.chunks[4].clear_post_processing();
	let (base_x, base_z) = (center.x * 16, center.z * 16);
	for mark in marks {
		let pos = (base_x + mark.x as i32, mark.y, base_z + mark.z as i32);
		let state = region.block(pos.0, pos.1, pos.2);
		let fluid = FluidState::of(state);
		if fluid.kind != Kind::Empty {
			let mut ctx = Writer {
				region: &mut *region,
				center,
			};
			fluid_tick(&mut ctx, pos, state, fluid);
		}
		if is_liquid_block(state) {
			liquid_tick(region, center, pos, state);
		} else {
			let new = update_from_neighbour_shapes(region, pos, state);
			if new != state {
				Writer {
					region: &mut *region,
					center,
				}
				.set(pos, new);
			}
		}
	}
}

fn opposite(face: BlockFace) -> BlockFace {
	scaffolding_core::instance::block::opposite(face)
}

/// Writes to the center chunk only.
struct Writer<'r, 'a> {
	region: &'r mut Region<'a>,
	center: ChunkPos,
}

impl Writer<'_, '_> {
	fn block(&self, (x, y, z): Pos) -> i32 {
		self.region.block(x, y, z)
	}

	/// `setBlock` with no updates of the neighbors. A block outside the center chunk is not set.
	fn set(&mut self, (x, y, z): Pos, state: i32) {
		if ChunkPos::of_block(x, z) == self.center {
			self.region.set_block_known_shape(x, y, z, state);
		}
	}
}

/// The fluid rules in the generation: no neighbor updates, no scheduled ticks, no drops.
impl FluidWorld for Writer<'_, '_> {
	fn block(&self, pos: Pos) -> i32 {
		Writer::block(self, pos)
	}

	fn fast_lava(&self) -> bool {
		self.region.fast_lava
	}

	fn set(&mut self, pos: Pos, state: i32) {
		Writer::set(self, pos, state);
	}
}

/// `LiquidBlock.tick`: a full water source above soul sand or magma becomes a bubble column with
/// the water sources above it (`BubbleColumnBlock.updateColumn`).
fn liquid_tick(region: &mut Region, center: ChunkPos, pos: Pos, state: i32) {
	let fluid = FluidState::of(state);
	if fluid.kind != Kind::Water || !fluid.source {
		return;
	}
	let below = region.block(pos.0, pos.1 - 1, pos.2);
	let column = bubble_column_state(below, state);
	let mut w = Writer {
		region,
		center,
	};
	if !can_occupy(state) {
		return;
	}
	w.set(pos, column);
	let mut at = relative(pos, BlockFace::Top);
	while can_occupy(w.block(at)) {
		if ChunkPos::of_block(at.0, at.2) != center || at.1 >= w.region.min_y() + w.region.height() {
			return;
		}
		w.set(at, column);
		at = relative(at, BlockFace::Top);
	}
}

fn bubble_column(drag: bool) -> i32 {
	static STATES: OnceLock<[i32; 2]> = OnceLock::new();
	let states = STATES.get_or_init(|| {
		let column = default_state("bubble_column").unwrap_or(WATER);
		[with_property(column, "drag", "false").unwrap_or(column), with_property(column, "drag", "true").unwrap_or(column)]
	});
	states[drag as usize]
}

fn is_bubble_column(state: i32) -> bool {
	block_name(state) == Some("minecraft:bubble_column")
}

/// `BubbleColumnBlock.canOccupy`.
fn can_occupy(state: i32) -> bool {
	is_bubble_column(state) || (is_liquid_block(state) && FluidState::of(state) == FluidState::source(Kind::Water, false))
}

/// `BubbleColumnBlock.getColumnState`.
fn bubble_column_state(below: i32, occupy: i32) -> i32 {
	if is_bubble_column(below) {
		below
	} else if block_name(below) == Some("minecraft:soul_sand") {
		bubble_column(false)
	} else if block_name(below) == Some("minecraft:magma_block") {
		bubble_column(true)
	} else if is_bubble_column(occupy) {
		WATER
	} else {
		occupy
	}
}

/// `Block.updateFromNeighbourShapes` for the blocks whose shape updates Scaffolding has: the blocks
/// of `blocks::neighbor_update`, glow lichen and sculk veins, and plants that lose their ground.
pub(crate) fn update_from_neighbour_shapes(region: &Region, (x, y, z): Pos, state: i32) -> i32 {
	if is_air(state) {
		return state;
	}
	let pos = BlockPos::new(x, y, z);
	if let Some(new) = neighbor_update(region, pos, state) {
		return new;
	}
	match block_name(state) {
		Some("minecraft:glow_lichen" | "minecraft:sculk_vein" | "minecraft:resin_clump") => multiface_update(region, (x, y, z), state),
		// `MushroomBlock.canSurvive`: on a block of `overrides_mushroom_light_requirement`, or on a
		// solid block with a raw brightness below 13. Scaffolding has no sky light here, so in a
		// dimension with skylight the mushroom stays. Without skylight, the brightness is the block
		// light, and only the light sources within 2 blocks can give 13 or more.
		Some("minecraft:brown_mushroom" | "minecraft:red_mushroom") => {
			let below = region.block(x, y - 1, z);
			let survives = region.has_skylight()
				|| in_tag("minecraft:overrides_mushroom_light_requirement", below)
				|| (near_block_light(region, (x, y, z)) < 13 && crate::worldgen::structure::piece::is_solid_render(below));
			if survives {
				state
			} else {
				AIR
			}
		}
		_ if is_plant(state) && !can_survive(state, region, (x, y, z)) => {
			if FluidState::of(state).kind == Kind::Water && property(state, "waterlogged").is_some() {
				WATER
			} else {
				AIR
			}
		}
		_ => state,
	}
}

/// The block light at a block from the light sources at most 2 steps away, as the vanilla light
/// engine spreads it: each step into a block costs the light dampening of that block (at least
/// 1), and no light goes between two faces that together cover the whole face. Each step costs at
/// least 1 and a source gives at most 15, so a source 3 or more steps away gives 12 or less. The
/// result is thus exact if it is 13 or more.
fn near_block_light(region: &Region, pos: Pos) -> u8 {
	let block = |p: Pos| region.block(p.0, p.1, p.2);
	let emission = |state: i32| light_emission(state).unwrap_or(0);
	let cost = |state: i32| light_dampening(state).unwrap_or(15).max(1);
	let target = block(pos);
	let mut level = emission(target);
	for face in ALL_FACES {
		let near = relative(pos, face);
		let near_state = block(near);
		if light_occludes(near_state, target, opposite(face)) {
			continue;
		}
		let mut near_level = emission(near_state);
		for far_face in ALL_FACES {
			let far = relative(near, far_face);
			if far == pos {
				continue;
			}
			let far_state = block(far);
			if !light_occludes(far_state, near_state, opposite(far_face)) {
				near_level = near_level.max(emission(far_state).saturating_sub(cost(near_state)));
			}
		}
		level = level.max(near_level.saturating_sub(cost(target)));
	}
	level
}

/// `LightEngine.shapeOccludes`: light cannot go from `from` to `to` in the direction `direction`
/// if the face of `from` toward `to` and the opposite face of `to` together cover all of it.
/// Only the blocks that use their shape for light (slabs, stairs) have faces.
fn light_occludes(from: i32, to: i32, direction: BlockFace) -> bool {
	let (Some(from_faces), Some(to_faces)) = (light_occlusion(from), light_occlusion(to)) else {
		return false;
	};
	let (a, b) = (&from_faces[face_order(direction) as usize], &to_faces[face_order(opposite(direction)) as usize]);
	a.iter().zip(b).all(|(a, b)| a | b == u64::MAX)
}

/// The plants whose shape update is the survival check of `VegetationBlock` and its subtypes.
fn is_plant(state: i32) -> bool {
	in_tag("minecraft:flowers", state)
		|| in_tag("minecraft:saplings", state)
		|| matches!(
			block_name(state),
			Some(
				"minecraft:short_grass"
					| "minecraft:fern"
					| "minecraft:tall_grass"
					| "minecraft:large_fern"
					| "minecraft:dead_bush"
					| "minecraft:bush"
					| "minecraft:short_dry_grass"
					| "minecraft:tall_dry_grass"
					| "minecraft:firefly_bush"
					| "minecraft:sweet_berry_bush"
					| "minecraft:leaf_litter"
					| "minecraft:azalea"
					| "minecraft:flowering_azalea"
			)
		)
}

/// `MultifaceBlock.updateShape` for each side: a face whose block does not hold it goes, and the
/// block goes with its last face.
fn multiface_update(region: &Region, pos: Pos, mut state: i32) -> i32 {
	let faces = [
		(BlockFace::West, "west"),
		(BlockFace::East, "east"),
		(BlockFace::North, "north"),
		(BlockFace::South, "south"),
		(BlockFace::Bottom, "down"),
		(BlockFace::Top, "up"),
	];
	for (face, name) in faces {
		if property(state, name) != Some("true") {
			continue;
		}
		let (nx, ny, nz) = relative(pos, face);
		let neighbor = region.block(nx, ny, nz);
		if !scaffolding_core::instance::placement::is_face_sturdy(neighbor, opposite(face)) {
			state = with_property(state, name, "false").unwrap_or(state);
		}
	}
	let any = faces.iter().any(|(_, name)| property(state, name) == Some("true"));
	if any {
		state
	} else if property(state, "waterlogged") == Some("true") {
		WATER
	} else {
		AIR
	}
}
