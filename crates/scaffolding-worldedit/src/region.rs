//! Cuboid regions and directions.

use crate::args::DIRECTIONS;
use scaffolding_core::BlockPos;

/// A direction along one axis: one of `dx`, `dy` and `dz` is 1 or -1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Direction {
	pub dx: i32,
	pub dy: i32,
	pub dz: i32,
}

impl Direction {
	pub const UP: Direction = Direction::new(0, 1, 0);
	pub const DOWN: Direction = Direction::new(0, -1, 0);
	pub const NORTH: Direction = Direction::new(0, 0, -1);
	pub const SOUTH: Direction = Direction::new(0, 0, 1);
	pub const EAST: Direction = Direction::new(1, 0, 0);
	pub const WEST: Direction = Direction::new(-1, 0, 0);

	pub const fn new(dx: i32, dy: i32, dz: i32) -> Self {
		Self {
			dx,
			dy,
			dz,
		}
	}

	pub fn opposite(self) -> Self {
		Self::new(-self.dx, -self.dy, -self.dz)
	}

	/// The direction after a quarter turn clockwise (seen from above): north to east.
	pub fn clockwise(self) -> Self {
		Self::new(-self.dz, self.dy, self.dx)
	}

	/// The direction after a quarter turn counter-clockwise (seen from above): north to west.
	pub fn counter_clockwise(self) -> Self {
		Self::new(self.dz, self.dy, -self.dx)
	}

	/// The direction that a player looks, along the nearest axis. Like WorldEdit, a player who
	/// looks more than 67.5 degrees up or down looks up or down.
	pub fn of_look(yaw: f32, pitch: f32) -> Self {
		if pitch > 67.5 {
			return Self::DOWN;
		}
		if pitch < -67.5 {
			return Self::UP;
		}
		match ((yaw as f64 / 90.0 + 0.5).floor() as i64).rem_euclid(4) {
			0 => Self::SOUTH,
			1 => Self::WEST,
			2 => Self::NORTH,
			_ => Self::EAST,
		}
	}

	/// Read a direction name. `me` (the default), `forward`, `back`, `left` and `right` are
	/// relative to the look direction of the player.
	pub fn parse(text: Option<&str>, yaw: f32, pitch: f32) -> Result<Self, String> {
		let look = Self::of_look(yaw, pitch);
		let horizontal = Self::of_look(yaw, 0.0);
		Ok(match text.unwrap_or("me").to_ascii_lowercase().as_str() {
			"me" | "m" | "forward" | "f" => look,
			"back" | "b" => look.opposite(),
			"left" | "l" => horizontal.counter_clockwise(),
			"right" | "r" => horizontal.clockwise(),
			"up" | "u" => Self::UP,
			"down" | "d" => Self::DOWN,
			"north" | "n" => Self::NORTH,
			"south" | "s" => Self::SOUTH,
			"east" | "e" => Self::EAST,
			"west" | "w" => Self::WEST,
			other => return Err(format!("Unknown direction: {other}. Use one of: {}", DIRECTIONS.join(", "))),
		})
	}

	/// True if `text` is a direction name.
	pub fn is_name(text: &str) -> bool {
		Self::parse(Some(text), 0.0, 0.0).is_ok()
	}

	pub fn times(self, amount: i32) -> (i32, i32, i32) {
		(self.dx * amount, self.dy * amount, self.dz * amount)
	}
}

/// A box of blocks between two corners. Both corners are in the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cuboid {
	pub min: BlockPos,
	pub max: BlockPos,
}

impl Cuboid {
	/// The box between two corners, in any order.
	pub fn new(a: BlockPos, b: BlockPos) -> Self {
		Self {
			min: BlockPos::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
			max: BlockPos::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
		}
	}

	/// The size on the X, Y and Z axes.
	pub fn size(&self) -> (i32, i32, i32) {
		(self.max.x - self.min.x + 1, self.max.y - self.min.y + 1, self.max.z - self.min.z + 1)
	}

	/// The number of blocks.
	pub fn volume(&self) -> u64 {
		let (x, y, z) = self.size();
		x as u64 * y as u64 * z as u64
	}

	pub fn contains(&self, pos: BlockPos) -> bool {
		(self.min.x..=self.max.x).contains(&pos.x) && (self.min.y..=self.max.y).contains(&pos.y) && (self.min.z..=self.max.z).contains(&pos.z)
	}

	/// All positions, from the bottom layer to the top layer.
	pub fn iter(&self) -> impl Iterator<Item = BlockPos> + use<> {
		let (min, max) = (self.min, self.max);
		(min.y..=max.y).flat_map(move |y| (min.z..=max.z).flat_map(move |z| (min.x..=max.x).map(move |x| BlockPos::new(x, y, z))))
	}

	/// The columns (X and Z) of the box.
	pub fn columns(&self) -> impl Iterator<Item = (i32, i32)> + use<> {
		let (min, max) = (self.min, self.max);
		(min.z..=max.z).flat_map(move |z| (min.x..=max.x).map(move |x| (x, z)))
	}

	/// Make the box larger in a direction. A negative amount makes it larger in the opposite
	/// direction, the same as WorldEdit.
	pub fn expand(&mut self, direction: Direction, amount: i32) {
		let (direction, amount) = if amount < 0 {
			(direction.opposite(), -amount)
		} else {
			(direction, amount)
		};
		let (dx, dy, dz) = direction.times(amount);
		self.min = BlockPos::new(self.min.x + dx.min(0), self.min.y + dy.min(0), self.min.z + dz.min(0));
		self.max = BlockPos::new(self.max.x + dx.max(0), self.max.y + dy.max(0), self.max.z + dz.max(0));
	}

	/// Make the box smaller, the same as WorldEdit: the face opposite to `direction` moves in
	/// that direction (`up` moves the bottom face up). A negative amount moves the face in
	/// `direction` back. The box keeps at least one layer.
	pub fn contract(&mut self, direction: Direction, amount: i32) {
		let (direction, amount) = if amount < 0 {
			(direction.opposite(), -amount)
		} else {
			(direction, amount)
		};
		let (dx, dy, dz) = direction.times(amount);
		self.min = BlockPos::new(
			(self.min.x + dx.max(0)).min(self.max.x),
			(self.min.y + dy.max(0)).min(self.max.y),
			(self.min.z + dz.max(0)).min(self.max.z),
		);
		self.max = BlockPos::new(
			(self.max.x + dx.min(0)).max(self.min.x),
			(self.max.y + dy.min(0)).max(self.min.y),
			(self.max.z + dz.min(0)).max(self.min.z),
		);
	}

	/// Move the box.
	pub fn shift(&mut self, dx: i32, dy: i32, dz: i32) {
		self.min = self.min.offset(dx, dy, dz);
		self.max = self.max.offset(dx, dy, dz);
	}

	/// Make the box larger on all sides (or on the horizontal or the vertical sides only). A
	/// negative amount makes it smaller, but it keeps at least one layer.
	pub fn outset(&mut self, amount: i32, horizontal: bool, vertical: bool) {
		let (h, v) = (
			if horizontal {
				amount
			} else {
				0
			},
			if vertical {
				amount
			} else {
				0
			},
		);
		let min = BlockPos::new(self.min.x - h, self.min.y - v, self.min.z - h);
		let max = BlockPos::new(self.max.x + h, self.max.y + v, self.max.z + h);
		let mid = |a: i32, b: i32| a + (b - a) / 2;
		let (cx, cy, cz) = (mid(self.min.x, self.max.x), mid(self.min.y, self.max.y), mid(self.min.z, self.max.z));
		self.min = BlockPos::new(min.x.min(cx), min.y.min(cy), min.z.min(cz));
		self.max = BlockPos::new(max.x.max(self.min.x), max.y.max(self.min.y), max.z.max(self.min.z));
	}

	/// Keep the Y range in the given limits (the height of the world).
	pub fn clamp_y(&mut self, min_y: i32, max_y: i32) {
		self.min.y = self.min.y.clamp(min_y, max_y);
		self.max.y = self.max.y.clamp(min_y, max_y);
	}

	/// The faces of the box: positions with X, Y or Z at a limit. With `walls_only`, only the
	/// four side faces.
	pub fn is_face(&self, pos: BlockPos, walls_only: bool) -> bool {
		let side = pos.x == self.min.x || pos.x == self.max.x || pos.z == self.min.z || pos.z == self.max.z;
		side || (!walls_only && (pos.y == self.min.y || pos.y == self.max.y))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn expand_and_contract() {
		let mut region = Cuboid::new(BlockPos::new(5, 5, 5), BlockPos::new(0, 0, 0));
		assert_eq!(region.size(), (6, 6, 6));
		region.expand(Direction::UP, 4);
		assert_eq!(region.max.y, 9);
		region.expand(Direction::UP, -2);
		assert_eq!(region.min.y, -2);
		region.contract(Direction::UP, 3);
		assert_eq!((region.min.y, region.max.y), (1, 9));
		region.contract(Direction::DOWN, 100);
		assert_eq!(region.min.y, region.max.y);
		region.outset(2, true, false);
		assert_eq!((region.min.x, region.max.x), (-2, 7));
		region.outset(-100, true, true);
		assert_eq!(region.size().0, 1);
		region.shift(1, 2, 3);
		assert_eq!(region.min, BlockPos::new(3, 3, 5));
	}

	#[test]
	fn directions() {
		assert_eq!(Direction::of_look(180.0, 0.0), Direction::NORTH);
		assert_eq!(Direction::of_look(0.0, 80.0), Direction::DOWN);
		assert_eq!(Direction::parse(Some("left"), 180.0, 0.0).unwrap(), Direction::WEST);
		assert_eq!(Direction::parse(Some("right"), 180.0, 0.0).unwrap(), Direction::EAST);
		assert_eq!(Direction::NORTH.clockwise(), Direction::EAST);
		assert!(Direction::parse(Some("sideways"), 0.0, 0.0).is_err());
		assert_eq!(Cuboid::new(BlockPos::new(0, 0, 0), BlockPos::new(1, 1, 1)).iter().count(), 8);
	}
}
