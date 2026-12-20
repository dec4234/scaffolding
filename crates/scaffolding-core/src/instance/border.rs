//! The world border of an instance, with the rules of the vanilla `WorldBorder` (26.3).
//!
//! The border is a square around a center on X and Z. Its size can move to a new size over a
//! number of ticks: the size changes in each game tick, and the clients move it at the same
//! speed. The sync pass sends the border to the players in the instance after a join, a
//! transfer, or a change.
//!
//! The core uses the border like vanilla:
//!
//! - Entities with physics cannot go through the border from the inside.
//! - Players cannot break, place or use blocks outside the border, and they cannot attack or
//!   use entities outside the border.
//!
//! The damage outside the border is gameplay: `scaffolding-vanilla` gives it (see
//! `damage_per_block` and `safe_zone`). The client also stops the player at the border, and
//! shows the warning.
//!
//! ```ignore
//! let border = ctx.instances.get_mut(id).unwrap().world_border_mut();
//! border.set_center(0.5, 0.5);
//! // Shrink from the current size to 100 blocks in one minute.
//! border.lerp_size_to(100.0, 60 * 20);
//! ```

use crate::entity::Aabb;
use crate::instance::block::BlockPos;
use crate::instance::chunk::ChunkPos;
use crate::player::Vec3;
use std::sync::atomic::{AtomicU64, Ordering};

/// The largest size (vanilla `WorldBorder.MAX_SIZE`).
pub const MAX_SIZE: f64 = 5.9999968e7;
/// The largest distance of the center from 0 on X or Z (vanilla `MAX_CENTER_COORDINATE`).
pub const MAX_CENTER: f64 = 2.9999984e7;
/// The default and the largest absolute limit of the border edges (vanilla `max-world-size`).
pub const ABSOLUTE_MAX_SIZE: i32 = 29_999_984;
/// The vanilla default damage for each block past the safe zone.
pub const DEFAULT_DAMAGE_PER_BLOCK: f64 = 0.2;
/// The vanilla default safe zone, in blocks.
pub const DEFAULT_SAFE_ZONE: f64 = 5.0;
/// The vanilla default warning distance, in blocks.
pub const DEFAULT_WARNING_BLOCKS: i32 = 5;
/// The vanilla default warning time, in ticks (15 seconds).
pub const DEFAULT_WARNING_TIME: i32 = 300;

/// The vanilla margin at the high edges of a box (`AABB` checks use the float 1e-5).
const EDGE_MARGIN: f64 = 1.0e-5_f32 as f64;

/// The revisions of all borders come from one counter, so that two borders never have the same
/// revision. The sync pass then sees a change also after a player goes to another instance.
static NEXT_REVISION: AtomicU64 = AtomicU64::new(1);

fn next_revision() -> u64 {
	NEXT_REVISION.fetch_add(1, Ordering::Relaxed)
}

/// What the size of a border does now (vanilla `BorderStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderStatus {
	Growing,
	Shrinking,
	Stationary,
}

/// The size of a border: fixed, or moving to a new size.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Extent {
	Static {
		size: f64,
	},
	/// Vanilla `MovingBorderExtent`. `remaining` goes down by 1 in each tick.
	Moving {
		from: f64,
		to: f64,
		duration: i64,
		remaining: i64,
		size: f64,
	},
}

impl Extent {
	fn size(&self) -> f64 {
		match *self {
			Extent::Static {
				size,
			}
			| Extent::Moving {
				size,
				..
			} => size,
		}
	}
}

/// The size at a point of a move (vanilla `MovingBorderExtent.calculateSize`).
fn moving_size(from: f64, to: f64, duration: i64, remaining: i64) -> f64 {
	let progress = (duration - remaining) as f64 / duration as f64;
	if progress < 1.0 {
		from + (to - from) * progress
	} else {
		to
	}
}

/// A size that a border can have: 0 to `MAX_SIZE`. `None` for a value that is not finite.
fn valid_size(size: f64) -> Option<f64> {
	size.is_finite().then(|| size.clamp(0.0, MAX_SIZE))
}

/// The world border of an instance. The default is the vanilla border: center 0, 0, size
/// `MAX_SIZE`, and the vanilla damage and warning values.
///
/// A value that is not finite does not change the border.
#[derive(Debug, Clone)]
pub struct WorldBorder {
	center_x: f64,
	center_z: f64,
	damage_per_block: f64,
	safe_zone: f64,
	warning_blocks: i32,
	warning_time: i32,
	absolute_max_size: i32,
	extent: Extent,
	/// A new number after each change, so that the sync pass sends the change.
	revision: u64,
}

impl Default for WorldBorder {
	fn default() -> Self {
		Self {
			center_x: 0.0,
			center_z: 0.0,
			damage_per_block: DEFAULT_DAMAGE_PER_BLOCK,
			safe_zone: DEFAULT_SAFE_ZONE,
			warning_blocks: DEFAULT_WARNING_BLOCKS,
			warning_time: DEFAULT_WARNING_TIME,
			absolute_max_size: ABSOLUTE_MAX_SIZE,
			extent: Extent::Static {
				size: MAX_SIZE,
			},
			revision: next_revision(),
		}
	}
}

impl WorldBorder {
	pub fn new() -> Self {
		Self::default()
	}

	/// A border with this center and size.
	pub fn with_center_and_size(center_x: f64, center_z: f64, size: f64) -> Self {
		let mut border = Self::default();
		border.set_center(center_x, center_z);
		border.set_size(size);
		border
	}

	/// Give the border a new revision, so that the sync pass sends it.
	pub(crate) fn changed(&mut self) {
		self.revision = next_revision();
	}

	/// The center on the X axis.
	pub fn center_x(&self) -> f64 {
		self.center_x
	}

	/// The center on the Z axis.
	pub fn center_z(&self) -> f64 {
		self.center_z
	}

	/// Set the center. Each value is clamped to `-MAX_CENTER..=MAX_CENTER`.
	pub fn set_center(&mut self, x: f64, z: f64) {
		if !x.is_finite() || !z.is_finite() {
			return;
		}
		let (x, z) = (x.clamp(-MAX_CENTER, MAX_CENTER), z.clamp(-MAX_CENTER, MAX_CENTER));
		if (x, z) != (self.center_x, self.center_z) {
			self.center_x = x;
			self.center_z = z;
			self.changed();
		}
	}

	/// The size (the length of one side) now. While the border moves, this is the size of the
	/// current tick.
	pub fn size(&self) -> f64 {
		self.extent.size()
	}

	/// The size at the end of the move, or the size if the border does not move (vanilla
	/// `getLerpTarget`).
	pub fn target_size(&self) -> f64 {
		match self.extent {
			Extent::Static {
				size,
			} => size,
			Extent::Moving {
				to,
				..
			} => to,
		}
	}

	/// The ticks until the end of the move, or 0 if the border does not move (vanilla
	/// `getLerpTime`).
	pub fn remaining_ticks(&self) -> i64 {
		match self.extent {
			Extent::Static {
				..
			} => 0,
			Extent::Moving {
				remaining,
				..
			} => remaining,
		}
	}

	/// True if the size moves.
	pub fn is_moving(&self) -> bool {
		matches!(self.extent, Extent::Moving { .. })
	}

	/// Growing, shrinking or stationary.
	pub fn status(&self) -> BorderStatus {
		match self.extent {
			Extent::Static {
				..
			} => BorderStatus::Stationary,
			Extent::Moving {
				from,
				to,
				..
			} if to < from => BorderStatus::Shrinking,
			Extent::Moving {
				..
			} => BorderStatus::Growing,
		}
	}

	/// The change of the size in each tick while the border moves, in blocks (vanilla
	/// `getLerpSpeed`). 0 if the border does not move.
	pub fn speed(&self) -> f64 {
		match self.extent {
			Extent::Static {
				..
			} => 0.0,
			Extent::Moving {
				from,
				to,
				duration,
				..
			} => (from - to).abs() / duration as f64,
		}
	}

	/// Set the size now. A move stops. The size is clamped to `0..=MAX_SIZE`.
	pub fn set_size(&mut self, size: f64) {
		let Some(size) = valid_size(size) else { return };
		self.extent = Extent::Static {
			size,
		};
		self.changed();
	}

	/// Move the size from `from` to `to` in `ticks` game ticks (vanilla `lerpSizeBetween`). With 0
	/// ticks or the same sizes, the size is `to` now. The sizes are clamped to `0..=MAX_SIZE`.
	pub fn lerp_size(&mut self, from: f64, to: f64, ticks: i64) {
		let (Some(from), Some(to)) = (valid_size(from), valid_size(to)) else { return };
		if ticks <= 0 || from == to {
			self.set_size(to);
			return;
		}
		self.extent = Extent::Moving {
			from,
			to,
			duration: ticks,
			remaining: ticks,
			size: from,
		};
		self.changed();
	}

	/// Move the size from the current size to `to` in `ticks` game ticks.
	pub fn lerp_size_to(&mut self, to: f64, ticks: i64) {
		self.lerp_size(self.size(), to, ticks);
	}

	/// The damage for each block that a player is past the safe zone (vanilla default 0.2).
	pub fn damage_per_block(&self) -> f64 {
		self.damage_per_block
	}

	pub fn set_damage_per_block(&mut self, damage: f64) {
		if damage.is_finite() && damage != self.damage_per_block {
			self.damage_per_block = damage;
			self.changed();
		}
	}

	/// The distance outside the border with no damage, in blocks (vanilla default 5).
	pub fn safe_zone(&self) -> f64 {
		self.safe_zone
	}

	pub fn set_safe_zone(&mut self, distance: f64) {
		if distance.is_finite() && distance != self.safe_zone {
			self.safe_zone = distance;
			self.changed();
		}
	}

	/// The distance from the border at which the client shows the red warning, in blocks.
	pub fn warning_blocks(&self) -> i32 {
		self.warning_blocks
	}

	/// Set the warning distance. A value less than 0 becomes 0.
	pub fn set_warning_blocks(&mut self, blocks: i32) {
		let blocks = blocks.max(0);
		if blocks != self.warning_blocks {
			self.warning_blocks = blocks;
			self.changed();
		}
	}

	/// The client shows the warning when a shrinking border gets to the player in less than
	/// this time, in ticks.
	pub fn warning_time(&self) -> i32 {
		self.warning_time
	}

	/// Set the warning time in ticks. A value less than 0 becomes 0.
	pub fn set_warning_time(&mut self, ticks: i32) {
		let ticks = ticks.max(0);
		if ticks != self.warning_time {
			self.warning_time = ticks;
			self.changed();
		}
	}

	/// The edges of the border never go farther from 0 than this (vanilla `max-world-size`). The
	/// client also uses it as the limit of portal teleports.
	pub fn absolute_max_size(&self) -> i32 {
		self.absolute_max_size
	}

	/// Set the absolute limit, clamped to `1..=ABSOLUTE_MAX_SIZE`.
	pub fn set_absolute_max_size(&mut self, size: i32) {
		let size = size.clamp(1, ABSOLUTE_MAX_SIZE);
		if size != self.absolute_max_size {
			self.absolute_max_size = size;
			self.changed();
		}
	}

	fn edge(&self, center: f64, sign: f64) -> f64 {
		let limit = self.absolute_max_size as f64;
		(center + sign * self.size() / 2.0).clamp(-limit, limit)
	}

	/// The west edge (the smallest X inside).
	pub fn min_x(&self) -> f64 {
		self.edge(self.center_x, -1.0)
	}

	/// The east edge (X values from here are outside).
	pub fn max_x(&self) -> f64 {
		self.edge(self.center_x, 1.0)
	}

	/// The north edge (the smallest Z inside).
	pub fn min_z(&self) -> f64 {
		self.edge(self.center_z, -1.0)
	}

	/// The south edge (Z values from here are outside).
	pub fn max_z(&self) -> f64 {
		self.edge(self.center_z, 1.0)
	}

	fn contains_with_margin(&self, x: f64, z: f64, margin: f64) -> bool {
		x >= self.min_x() - margin && x < self.max_x() + margin && z >= self.min_z() - margin && z < self.max_z() + margin
	}

	/// True if a point is inside the border (vanilla `isWithinBounds`).
	pub fn contains(&self, x: f64, z: f64) -> bool {
		self.contains_with_margin(x, z, 0.0)
	}

	/// True if a position is inside the border.
	pub fn contains_position(&self, position: Vec3) -> bool {
		self.contains(position.x, position.z)
	}

	/// True if the corner of a block with the smallest X and Z is inside the border. Players can
	/// change only these blocks.
	pub fn contains_block(&self, pos: BlockPos) -> bool {
		self.contains(pos.x as f64, pos.z as f64)
	}

	/// True if all blocks of a chunk are inside the border.
	pub fn contains_chunk(&self, pos: ChunkPos) -> bool {
		let (x, z) = ((pos.x as f64) * 16.0, (pos.z as f64) * 16.0);
		self.contains(x, z) && self.contains(x + 15.0, z + 15.0)
	}

	/// True if a box is fully inside the border on X and Z.
	pub fn contains_box(&self, aabb: &Aabb) -> bool {
		self.contains(aabb.min.x, aabb.min.z) && self.contains(aabb.max.x - EDGE_MARGIN, aabb.max.z - EDGE_MARGIN)
	}

	/// The distance on X or Z to the nearest edge. It is less than 0 outside the border.
	pub fn distance_to_border(&self, x: f64, z: f64) -> f64 {
		let to_z = (z - self.min_z()).min(self.max_z() - z);
		let to_x = (x - self.min_x()).min(self.max_x() - x);
		to_x.min(to_z)
	}

	/// The nearest position inside the border. Y does not change.
	pub fn clamp(&self, position: Vec3) -> Vec3 {
		let clamp = |v: f64, min: f64, max: f64| v.min(max - EDGE_MARGIN).max(min);
		Vec3::new(clamp(position.x, self.min_x(), self.max_x()), position.y, clamp(position.z, self.min_z(), self.max_z()))
	}

	/// The nearest block inside the border. Y does not change.
	pub fn clamp_block(&self, pos: BlockPos) -> BlockPos {
		let p = self.clamp(Vec3::new(pos.x as f64, pos.y as f64, pos.z as f64));
		BlockPos::containing(p.x, p.y, p.z)
	}

	/// Move the size one tick (vanilla `WorldBorder.tick`). The clients move the border at the
	/// same speed, so this is not a change to send.
	pub(crate) fn tick(&mut self) {
		if let Extent::Moving {
			from,
			to,
			duration,
			remaining,
			..
		} = self.extent
		{
			let remaining = remaining - 1;
			self.extent = if remaining <= 0 {
				Extent::Static {
					size: to,
				}
			} else {
				Extent::Moving {
					from,
					to,
					duration,
					remaining,
					size: moving_size(from, to, duration, remaining),
				}
			};
		}
	}

	/// A number that changes with each change of the border (not with the ticks of a move). No
	/// two borders have the same revision. Use it to see if a border changed, for example
	/// before a save.
	pub fn revision(&self) -> u64 {
		self.revision
	}

	/// Add the border walls to the collision boxes of an entity at `position` that moves in
	/// `area`. Like vanilla `isInsideCloseToBorder`, only an entity that is inside the border (or
	/// near it) and near an edge gets the walls, so an entity outside the border can move.
	pub(crate) fn collision_boxes(&self, position: Vec3, area: &Aabb, out: &mut Vec<Aabb>) {
		let margin = (area.max.x - area.min.x).abs().max((area.max.z - area.min.z).abs()).max(1.0);
		if self.distance_to_border(position.x, position.z) >= margin * 2.0 || !self.contains_with_margin(position.x, position.z, margin) {
			return;
		}
		// Vanilla: everything outside the box from the floor of the low edges to the ceiling of
		// the high edges. The walls here cover only the area (and 1 block more).
		let (west, east) = (self.min_x().floor(), self.max_x().ceil());
		let (north, south) = (self.min_z().floor(), self.max_z().ceil());
		let lo = Vec3::new(area.min.x - 1.0, area.min.y - 1.0, area.min.z - 1.0);
		let hi = Vec3::new(area.max.x + 1.0, area.max.y + 1.0, area.max.z + 1.0);
		if lo.x < west {
			out.push(Aabb::new(lo, Vec3::new(west, hi.y, hi.z)));
		}
		if hi.x > east {
			out.push(Aabb::new(Vec3::new(east, lo.y, lo.z), hi));
		}
		if lo.z < north {
			out.push(Aabb::new(lo, Vec3::new(hi.x, hi.y, north)));
		}
		if hi.z > south {
			out.push(Aabb::new(Vec3::new(lo.x, lo.y, south), hi));
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn default_is_the_vanilla_border() {
		let border = WorldBorder::new();
		assert_eq!(border.size(), MAX_SIZE);
		assert_eq!(border.min_x(), -(ABSOLUTE_MAX_SIZE as f64));
		assert_eq!(border.max_z(), ABSOLUTE_MAX_SIZE as f64);
		assert_eq!(border.status(), BorderStatus::Stationary);
		assert_eq!(border.warning_time(), 300);
		assert!(border.contains(0.0, 0.0));
		assert!(!border.contains(3.0e7, 0.0));
	}

	#[test]
	fn bounds_and_distance() {
		let border = WorldBorder::with_center_and_size(10.0, -10.0, 20.0);
		assert_eq!((border.min_x(), border.max_x(), border.min_z(), border.max_z()), (0.0, 20.0, -20.0, 0.0));
		assert!(border.contains(0.0, -20.0), "the low edges are inside");
		assert!(!border.contains(20.0, -10.0), "the high edges are outside");
		assert!(border.contains_block(BlockPos::new(19, 64, -1)));
		assert!(!border.contains_block(BlockPos::new(20, 64, -1)));
		assert!(!border.contains_block(BlockPos::new(-1, 64, -5)));
		assert!(border.contains_chunk(ChunkPos::new(0, -1)));
		assert!(!border.contains_chunk(ChunkPos::new(1, -1)), "blocks 16 to 31 go past X 20");
		assert_eq!(border.distance_to_border(10.0, -10.0), 10.0);
		assert_eq!(border.distance_to_border(25.0, -10.0), -5.0);
		let inside = Aabb::new(Vec3::new(19.4, 0.0, -1.0), Vec3::new(20.0, 1.8, -0.4));
		assert!(border.contains_box(&inside), "a box that touches the edge is inside");
		let clamped = border.clamp(Vec3::new(50.0, 70.0, -50.0));
		assert!(clamped.x < 20.0 && clamped.x > 19.99 && clamped.z == -20.0 && clamped.y == 70.0);
		assert_eq!(border.clamp_block(BlockPos::new(50, 70, 3)), BlockPos::new(19, 70, -1));
	}

	#[test]
	fn the_size_moves_in_game_ticks() {
		let mut border = WorldBorder::with_center_and_size(0.0, 0.0, 100.0);
		border.lerp_size_to(50.0, 10);
		assert_eq!(border.status(), BorderStatus::Shrinking);
		assert_eq!(border.size(), 100.0);
		assert_eq!(border.target_size(), 50.0);
		assert_eq!(border.remaining_ticks(), 10);
		assert_eq!(border.speed(), 5.0);
		let revision = border.revision();
		border.tick();
		assert_eq!(border.size(), 95.0);
		assert_eq!(border.remaining_ticks(), 9);
		assert_eq!(border.revision(), revision, "a tick is not a change to send");
		for _ in 0..9 {
			border.tick();
		}
		assert_eq!(border.size(), 50.0);
		assert_eq!(border.status(), BorderStatus::Stationary);
		border.lerp_size_to(80.0, 0);
		assert_eq!((border.size(), border.is_moving()), (80.0, false));
		border.lerp_size(80.0, 90.0, 4);
		assert_eq!(border.status(), BorderStatus::Growing);
	}

	#[test]
	fn bad_values_do_not_change_the_border() {
		let mut border = WorldBorder::with_center_and_size(1.0, 2.0, 30.0);
		border.set_center(f64::NAN, 0.0);
		border.set_size(f64::INFINITY);
		border.lerp_size_to(f64::NAN, 20);
		border.set_damage_per_block(f64::NAN);
		assert_eq!((border.center_x(), border.center_z(), border.size()), (1.0, 2.0, 30.0));
		assert_eq!(border.damage_per_block(), DEFAULT_DAMAGE_PER_BLOCK);
		border.set_center(1.0e9, -1.0e9);
		assert_eq!((border.center_x(), border.center_z()), (MAX_CENTER, -MAX_CENTER));
		border.set_size(-4.0);
		assert_eq!(border.size(), 0.0);
		border.set_warning_time(-1);
		assert_eq!(border.warning_time(), 0);
	}

	#[test]
	fn changes_get_new_revisions() {
		let mut border = WorldBorder::new();
		let start = border.revision();
		border.set_center(0.0, 0.0);
		assert_eq!(border.revision(), start, "the same center is no change");
		border.set_center(5.0, 0.0);
		assert_ne!(border.revision(), start);
	}

	#[test]
	fn walls_only_near_the_edge_and_from_the_inside() {
		let border = WorldBorder::with_center_and_size(0.0, 0.0, 20.0);
		let mut boxes = Vec::new();
		let area = |x: f64| Aabb::new(Vec3::new(x - 0.3, 0.0, -0.3), Vec3::new(x + 0.3, 1.8, 0.3));
		border.collision_boxes(Vec3::new(0.0, 0.0, 0.0), &area(0.0), &mut boxes);
		assert!(boxes.is_empty(), "far from the edges");
		border.collision_boxes(Vec3::new(9.5, 0.0, 0.0), &area(9.5), &mut boxes);
		assert_eq!(boxes.len(), 1);
		assert_eq!(boxes[0].min.x, 10.0, "the east wall");
		boxes.clear();
		border.collision_boxes(Vec3::new(15.0, 0.0, 0.0), &area(15.0), &mut boxes);
		assert!(boxes.is_empty(), "an entity outside the border is not trapped");
	}
}
