//! Plants with placement rules: cocoa on jungle logs, big dripleaf and its stem, and mushrooms.

use super::{BlockReader, facing, get, is_solid_render, looking_directions, same_block, set_bool, set_facing, short_name, waterlog};
use sandstone::protocol::game::world::block_states::AIR;
use sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::Instance;
use scaffolding_core::instance::block::{BlockPos, default_state, horizontal_facing, is_horizontal, opposite, property};
use scaffolding_core::instance::placement::{BlockPlacementRule, PlacementState, UpdateState};

/// True if the block in the direction `toward` from `pos` is a jungle log (vanilla tag
/// `jungle_logs`).
fn on_jungle_log(reader: &dyn BlockReader, pos: BlockPos, toward: BlockFace) -> bool {
	matches!(
		short_name(get(reader, pos.relative(toward))),
		"jungle_log" | "jungle_wood" | "stripped_jungle_log" | "stripped_jungle_wood"
	)
}

/// Cocoa grows on the side of a jungle log. Its `facing` points to the log. Vanilla
/// `CocoaBlock`.
pub struct CocoaRule;

impl BlockPlacementRule for CocoaRule {
	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		looking_directions(state)
			.into_iter()
			.find(|toward| is_horizontal(*toward) && on_jungle_log(state.instance, state.position, *toward))
			.map(|toward| set_facing(state.block, toward))
	}

	fn block_update(&self, state: &UpdateState) -> i32 {
		match facing(state.block) {
			Some(toward) if state.from_face == toward && !on_jungle_log(state.instance, state.position, toward) => AIR,
			_ => state.block,
		}
	}
}

/// The blocks that hold big dripleaf (vanilla tag `big_dripleaf_placeable`).
fn holds_dripleaf(state: i32) -> bool {
	matches!(
		short_name(state),
		"clay" | "moss_block" | "pale_moss_block" | "dirt" | "grass_block" | "podzol" | "coarse_dirt" | "mycelium" | "rooted_dirt" | "mud" | "muddy_mangrove_roots" | "farmland"
	)
}

fn is_leaf(state: i32) -> bool {
	short_name(state) == "big_dripleaf"
}

fn is_stem(state: i32) -> bool {
	short_name(state) == "big_dripleaf_stem"
}

/// True if a big dripleaf stands at `pos` (vanilla `BigDripleafBlock.canSurvive`).
fn leaf_survives(reader: &dyn BlockReader, pos: BlockPos) -> bool {
	let below = get(reader, pos.offset(0, -1, 0));
	is_leaf(below) || is_stem(below) || holds_dripleaf(below)
}

/// Big dripleaf: the leaf at the top of a stem. A leaf on a leaf or a stem turns like it, and the
/// leaf under the new leaf becomes a stem. Vanilla `BigDripleafBlock`.
pub struct BigDripleafRule;

impl BlockPlacementRule for BigDripleafRule {
	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		if !leaf_survives(state.instance, state.position) {
			return None;
		}
		let below = get(state.instance, state.position.offset(0, -1, 0));
		let face = if is_leaf(below) || is_stem(below) {
			facing(below)?
		} else {
			opposite(horizontal_facing(state.yaw))
		};
		Some(waterlog(state, set_facing(state.block, face)))
	}

	fn block_update(&self, state: &UpdateState) -> i32 {
		match state.from_face {
			BlockFace::Bottom if !leaf_survives(state.instance, state.position) => AIR,
			BlockFace::Top if is_leaf(get(state.instance, state.position.offset(0, 1, 0))) => {
				// A leaf above: this leaf becomes a stem with the same facing and water.
				let Some(stem) = default_state("big_dripleaf_stem") else { return state.block };
				let stem = facing(state.block).map_or(stem, |f| set_facing(stem, f));
				set_bool(stem, "waterlogged", property(state.block, "waterlogged") == Some("true"))
			}
			_ => state.block,
		}
	}
}

/// The stem of big dripleaf. It needs a stem or a soil block under it and a stem or a leaf over
/// it. Vanilla `BigDripleafStemBlock`.
pub struct BigDripleafStemRule;

impl BlockPlacementRule for BigDripleafStemRule {
	fn block_update(&self, state: &UpdateState) -> i32 {
		if is_horizontal(state.from_face) {
			return state.block;
		}
		let below = get(state.instance, state.position.offset(0, -1, 0));
		let above = get(state.instance, state.position.offset(0, 1, 0));
		let holds = (same_block(below, state.block) || holds_dripleaf(below)) && (same_block(above, state.block) || is_leaf(above));
		if holds {
			state.block
		} else {
			AIR
		}
	}
}

/// The blocks on which mushrooms grow in all light (vanilla tag `overrides_mushroom_light_requirement`).
fn grows_mushrooms(state: i32) -> bool {
	matches!(short_name(state), "mycelium" | "podzol" | "crimson_nylium" | "warped_nylium")
}

/// True if a mushroom stays at `pos` (vanilla `MushroomBlock.canSurvive`): on mycelium, podzol or
/// nylium, or in a light below 13 on a solid block.
pub fn mushroom_survives(instance: &Instance, pos: BlockPos) -> bool {
	let below = get(instance, pos.offset(0, -1, 0));
	if grows_mushrooms(below) {
		return true;
	}
	let light = instance.sky_light(pos).unwrap_or(0).max(instance.block_light(pos).unwrap_or(0));
	light < 13 && is_solid_render(below)
}

/// Brown and red mushrooms: vanilla `MushroomBlock`. They break when they cannot stay.
pub struct MushroomRule;

impl BlockPlacementRule for MushroomRule {
	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		mushroom_survives(state.instance, state.position).then_some(state.block)
	}

	fn block_update(&self, state: &UpdateState) -> i32 {
		if mushroom_survives(state.instance, state.position) {
			state.block
		} else {
			AIR
		}
	}
}
