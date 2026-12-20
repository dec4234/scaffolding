//! Slabs: a bottom or a top slab from the crosshair, and a double slab when the player places
//! the same slab in the empty half.

use super::{get, same_block, set, set_bool, waterlog};
use sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::instance::block::{is_horizontal, property};
use scaffolding_core::instance::placement::{BlockPlacementRule, PlacementState};

/// Slabs: vanilla `SlabBlock`. A click on a top face or on the lower half of a side gives a
/// bottom slab, else a top slab. The same slab placed into the empty half gives a double slab.
pub struct SlabRule;

impl BlockPlacementRule for SlabRule {
	fn can_be_replaced(&self, state: &PlacementState) -> bool {
		let existing = get(state.instance, state.position);
		let kind = property(existing, "type");
		if kind == Some("double") || !same_block(existing, state.block) {
			return false;
		}
		if !state.replace_clicked {
			return true;
		}
		let upper = state.click_in_block().y > 0.5;
		if kind == Some("bottom") {
			state.face == BlockFace::Top || (upper && is_horizontal(state.face))
		} else {
			state.face == BlockFace::Bottom || (!upper && is_horizontal(state.face))
		}
	}

	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		let existing = get(state.instance, state.position);
		if same_block(existing, state.block) {
			return Some(set_bool(set(existing, "type", "double"), "waterlogged", false));
		}
		let bottom = waterlog(state, set(state.block, "type", "bottom"));
		if state.face != BlockFace::Bottom && (state.face == BlockFace::Top || state.click_in_block().y <= 0.5) {
			Some(bottom)
		} else {
			Some(set(bottom, "type", "top"))
		}
	}
}
