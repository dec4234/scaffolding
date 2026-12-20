//! Blocks that hang on another block: torches, signs, banners, heads, coral fans, ladders,
//! buttons, levers and lanterns. Most of them break when the block that holds them goes.

use super::{BlockReader, facing, get, is_solid, is_true, looking_directions, set, set_bool, set_facing, short_name, waterlog};
use sandstone::protocol::game::world::block_states::AIR;
use sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::instance::block::{BlockPos, block_by_name, horizontal_facing, is_horizontal, opposite, property, rotate_clockwise, rotate_counter_clockwise};
use scaffolding_core::instance::placement::{BlockPlacementRule, PlacementState, UpdateState, UseState, can_support_center, is_face_sturdy};

/// What a block needs from the block that holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
	/// The center of the face (a standing torch on a fence).
	Center,
	/// The full face (a wall torch, a ladder, a button).
	Sturdy,
	/// A block with collision (a sign or a banner).
	Solid,
	/// Any block that is not air, water or lava, only when the player places it. It does not
	/// break later (a head).
	Present,
}

/// True if the block in the direction `toward` from `pos` holds a block with `support`.
pub(crate) fn supported(instance: &dyn BlockReader, pos: BlockPos, toward: BlockFace, support: Support) -> bool {
	let holder = get(instance, pos.relative(toward));
	let face = opposite(toward);
	match support {
		Support::Center => can_support_center(holder, face),
		Support::Sturdy => is_face_sturdy(holder, face),
		Support::Solid => is_solid(holder),
		Support::Present => !super::is_replaceable(holder),
	}
}

/// True if the block still has its holder after a neighbor changed.
fn survives(instance: &dyn BlockReader, pos: BlockPos, toward: BlockFace, support: Support) -> bool {
	support == Support::Present || supported(instance, pos, toward, support)
}

/// How a standing block turns with the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
	/// No `rotation` property (a torch).
	None,
	/// The front looks at the player (a sign or a banner).
	FacePlayer,
	/// The front looks the way the player looks (a head).
	WithPlayer,
}

/// The 16-step `rotation` from a yaw (vanilla `RotationSegment.convertToSegment`).
fn rotation_segment(yaw: f32) -> i32 {
	((yaw as f64 / 22.5 + 0.5).floor() as i32).rem_euclid(16)
}

/// The standing block of a pair (`torch` and `wall_torch`). The player gets the wall block on a
/// side and the standing block on top of a block. The item is of the standing block.
pub struct StandingRule {
	pub wall: i32,
	pub rotation: Rotation,
	pub support: Support,
	pub wall_support: Support,
}

impl BlockPlacementRule for StandingRule {
	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		for toward in looking_directions(state) {
			let block = match toward {
				BlockFace::Top => continue,
				BlockFace::Bottom if supported(state.instance, state.position, toward, self.support) => match self.rotation {
					Rotation::None => state.block,
					Rotation::FacePlayer => set(state.block, "rotation", &rotation_segment(state.yaw + 180.0).to_string()),
					Rotation::WithPlayer => set(state.block, "rotation", &rotation_segment(state.yaw).to_string()),
				},
				BlockFace::Bottom => continue,
				_ if supported(state.instance, state.position, toward, self.wall_support) => set_facing(self.wall, opposite(toward)),
				_ => continue,
			};
			return Some(waterlog(state, block));
		}
		None
	}

	fn block_update(&self, state: &UpdateState) -> i32 {
		if survives(state.instance, state.position, BlockFace::Bottom, self.support) {
			state.block
		} else {
			AIR
		}
	}
}

/// The wall block of a pair (`wall_torch`). It breaks when the block behind it goes.
pub struct WallRule {
	pub support: Support,
}

impl BlockPlacementRule for WallRule {
	fn block_update(&self, state: &UpdateState) -> i32 {
		let Some(face) = facing(state.block) else { return state.block };
		if survives(state.instance, state.position, opposite(face), self.support) {
			state.block
		} else {
			AIR
		}
	}
}

/// The rules for a standing block and its wall block, by the name of the standing block (with
/// no namespace). Returns `None` if the block is not one of a pair.
pub fn standing_and_wall(name: &str) -> Option<(StandingRule, String, WallRule)> {
	if name.contains("_wall_") || name.contains("hanging") || name == "piston_head" {
		return None;
	}
	let (wall, rotation, support, wall_support) = if let Some(base) = name.strip_suffix("torch") {
		(format!("{base}wall_torch"), Rotation::None, Support::Center, Support::Sturdy)
	} else if let Some(base) = name.strip_suffix("_coral_fan") {
		(format!("{base}_coral_wall_fan"), Rotation::None, Support::Sturdy, Support::Sturdy)
	} else if let Some(base) = name.strip_suffix("_sign") {
		(format!("{base}_wall_sign"), Rotation::FacePlayer, Support::Solid, Support::Solid)
	} else if let Some(base) = name.strip_suffix("_banner") {
		(format!("{base}_wall_banner"), Rotation::FacePlayer, Support::Solid, Support::Solid)
	} else if let Some(base) = name.strip_suffix("_skull") {
		(format!("{base}_wall_skull"), Rotation::WithPlayer, Support::Present, Support::Present)
	} else {
		let base = name.strip_suffix("_head")?;
		(format!("{base}_wall_head"), Rotation::WithPlayer, Support::Present, Support::Present)
	};
	let wall_block = block_by_name(&wall)?;
	let standing = StandingRule {
		wall: wall_block.default_id,
		rotation,
		support,
		wall_support,
	};
	Some((
		standing,
		wall,
		WallRule {
			support: wall_support,
		},
	))
}

/// Ladders and tripwire hooks hang on the sturdy side of a block and break when it goes.
pub struct LadderRule;

impl BlockPlacementRule for LadderRule {
	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		let toward = looking_directions(state)
			.into_iter()
			.find(|f| is_horizontal(*f) && supported(state.instance, state.position, *f, Support::Sturdy))?;
		Some(waterlog(state, set_facing(state.block, opposite(toward))))
	}

	fn block_update(&self, state: &UpdateState) -> i32 {
		let Some(face) = facing(state.block) else { return state.block };
		if supported(state.instance, state.position, opposite(face), Support::Sturdy) {
			state.block
		} else {
			AIR
		}
	}
}

/// The direction from a button or lever to the block that holds it.
fn attached_toward(state: i32) -> Option<BlockFace> {
	match property(state, "face")? {
		"floor" => Some(BlockFace::Bottom),
		"ceiling" => Some(BlockFace::Top),
		_ => facing(state).map(opposite),
	}
}

/// The `face` and `facing` of a block that hangs on the block in the direction `toward` (vanilla
/// `FaceAttachedHorizontalDirectionalBlock`). On the floor or the ceiling, it faces the way the
/// player looks.
pub(crate) fn attach_to(block: i32, toward: BlockFace, yaw: f32) -> i32 {
	match toward {
		BlockFace::Top => set_facing(set(block, "face", "ceiling"), horizontal_facing(yaw)),
		BlockFace::Bottom => set_facing(set(block, "face", "floor"), horizontal_facing(yaw)),
		side => set_facing(set(block, "face", "wall"), opposite(side)),
	}
}

/// Buttons and levers: on the floor, the ceiling or a wall, from the clicked face. Use moves a
/// lever, or presses a button. The `redstone` listeners release the button after its time.
pub struct FaceAttachedRule;

impl BlockPlacementRule for FaceAttachedRule {
	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		let toward = looking_directions(state).into_iter().find(|f| supported(state.instance, state.position, *f, Support::Sturdy))?;
		Some(attach_to(state.block, toward, state.yaw))
	}

	fn block_update(&self, state: &UpdateState) -> i32 {
		let Some(toward) = attached_toward(state.block) else { return state.block };
		if supported(state.instance, state.position, toward, Support::Sturdy) {
			state.block
		} else {
			AIR
		}
	}

	fn block_use(&self, state: &UseState) -> Option<i32> {
		if short_name(state.block) == "lever" || !is_true(state.block, "powered") {
			Some(set_bool(state.block, "powered", !is_true(state.block, "powered")))
		} else {
			// A pressed button uses the click and stays pressed.
			Some(state.block)
		}
	}
}

/// Lanterns stand on a block or hang under it.
pub struct LanternRule;

impl BlockPlacementRule for LanternRule {
	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		let toward = looking_directions(state)
			.into_iter()
			.find(|f| !is_horizontal(*f) && supported(state.instance, state.position, *f, Support::Center))?;
		Some(waterlog(state, set_bool(state.block, "hanging", toward == BlockFace::Top)))
	}

	fn block_update(&self, state: &UpdateState) -> i32 {
		let toward = if is_true(state.block, "hanging") {
			BlockFace::Top
		} else {
			BlockFace::Bottom
		};
		if supported(state.instance, state.position, toward, Support::Center) {
			state.block
		} else {
			AIR
		}
	}
}

/// True if two horizontal faces are on the same axis.
fn same_axis(a: BlockFace, b: BlockFace) -> bool {
	a == b || a == opposite(b)
}

/// The 16-step `rotation` of a horizontal face (vanilla `RotationSegment.convertToSegment`).
fn face_segment(face: BlockFace) -> i32 {
	match face {
		BlockFace::West => 4,
		BlockFace::North => 8,
		BlockFace::East => 12,
		_ => 0,
	}
}

/// The horizontal face of a 16-step `rotation`, if it is one of the four faces (vanilla
/// `RotationSegment.convertToDirection`).
fn segment_face(segment: i32) -> Option<BlockFace> {
	match segment {
		0 => Some(BlockFace::South),
		4 => Some(BlockFace::West),
		8 => Some(BlockFace::North),
		12 => Some(BlockFace::East),
		_ => None,
	}
}

fn is_hanging_sign(state: i32) -> bool {
	short_name(state).ends_with("_hanging_sign")
}

/// True if a hanging sign hangs under the block above `pos` (vanilla `CeilingHangingSignBlock.canSurvive`).
fn ceiling_sign_survives(reader: &dyn BlockReader, pos: BlockPos) -> bool {
	can_support_center(get(reader, pos.offset(0, 1, 0)), BlockFace::Bottom)
}

/// True if a wall hanging sign with `facing` hangs on a block at one of its sides (vanilla
/// `WallHangingSignBlock.canPlace`): a full side, or another wall hanging sign on the same axis.
fn wall_sign_survives(reader: &dyn BlockReader, pos: BlockPos, facing: BlockFace) -> bool {
	let holds = |side: BlockFace| {
		let holder = get(reader, pos.relative(side));
		if is_hanging_sign(holder) && short_name(holder).contains("_wall_") {
			super::facing(holder).is_some_and(|f| same_axis(f, facing))
		} else {
			is_face_sturdy(holder, opposite(side))
		}
	};
	holds(rotate_clockwise(facing)) || holds(rotate_counter_clockwise(facing))
}

/// Hanging signs: under a block (the ceiling sign), or on the side of a block (the wall sign).
/// The item is of the ceiling sign. Vanilla `HangingSignItem` with `CeilingHangingSignBlock` and
/// `WallHangingSignBlock`.
pub struct HangingSignRule {
	/// The default state of the wall sign.
	pub wall: i32,
}

impl HangingSignRule {
	/// Vanilla `CeilingHangingSignBlock.getStateForPlacement`: a sign under a full face, or under
	/// a hanging sign on the same axis, has no chains in a V shape (`attached` false) and turns to
	/// a face. Else it turns in 16 steps to the player.
	fn ceiling(&self, state: &PlacementState) -> i32 {
		let above = get(state.instance, state.position.offset(0, 1, 0));
		let look = horizontal_facing(state.yaw);
		let mut attached = !is_face_sturdy(above, BlockFace::Bottom) || state.sneaking;
		if is_hanging_sign(above) && !state.sneaking {
			let face = super::facing(above).or_else(|| property(above, "rotation").and_then(|r| r.parse().ok()).and_then(segment_face));
			if face.is_some_and(|f| same_axis(f, look)) {
				attached = false;
			}
		}
		let rotation = if attached {
			rotation_segment(state.yaw + 180.0)
		} else {
			face_segment(opposite(look))
		};
		set_bool(set(state.block, "rotation", &rotation.to_string()), "attached", attached)
	}

	/// Vanilla `WallHangingSignBlock.getStateForPlacement`: the sign faces away from a look
	/// direction that is not on the axis of the clicked face, and hangs on a side.
	fn wall(&self, state: &PlacementState) -> Option<i32> {
		looking_directions(state)
			.into_iter()
			.filter(|toward| is_horizontal(*toward) && !same_axis(*toward, state.face))
			.map(opposite)
			.find(|facing| wall_sign_survives(state.instance, state.position, *facing))
			.map(|facing| set_facing(self.wall, facing))
	}
}

impl BlockPlacementRule for HangingSignRule {
	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		let wall = self.wall(state);
		for toward in looking_directions(state) {
			let block = match toward {
				BlockFace::Bottom => continue,
				BlockFace::Top if ceiling_sign_survives(state.instance, state.position) => self.ceiling(state),
				BlockFace::Top => continue,
				_ => match wall {
					Some(wall) => wall,
					None => continue,
				},
			};
			return Some(waterlog(state, block));
		}
		None
	}

	fn block_update(&self, state: &UpdateState) -> i32 {
		if state.from_face != BlockFace::Top || ceiling_sign_survives(state.instance, state.position) {
			state.block
		} else {
			AIR
		}
	}
}

/// The wall hanging sign. It breaks when no side holds it.
pub struct WallHangingSignRule;

impl BlockPlacementRule for WallHangingSignRule {
	fn block_update(&self, state: &UpdateState) -> i32 {
		let Some(face) = facing(state.block) else { return state.block };
		if !same_axis(state.from_face, rotate_clockwise(face)) || wall_sign_survives(state.instance, state.position, face) {
			state.block
		} else {
			AIR
		}
	}
}

/// The state of a block that hangs on another block after its neighbors changed: the same state,
/// or air if it lost its holder. `None` for another block.
pub(crate) fn neighbor_update(reader: &dyn BlockReader, pos: BlockPos, state: i32) -> Option<i32> {
	let name = short_name(state);
	let keep = |survives: bool| {
		Some(if survives {
			state
		} else {
			AIR
		})
	};
	if name.ends_with("_hanging_sign") {
		if name.contains("_wall_") {
			let face = facing(state)?;
			return keep(wall_sign_survives(reader, pos, face));
		}
		return keep(ceiling_sign_survives(reader, pos));
	}
	if name == "ladder" || name == "tripwire_hook" {
		let face = facing(state)?;
		return keep(supported(reader, pos, opposite(face), Support::Sturdy));
	}
	if name.ends_with("_button") || name == "lever" {
		let toward = attached_toward(state)?;
		return keep(supported(reader, pos, toward, Support::Sturdy));
	}
	if name.ends_with("lantern") && property(state, "hanging").is_some() {
		let toward = if is_true(state, "hanging") {
			BlockFace::Top
		} else {
			BlockFace::Bottom
		};
		return keep(supported(reader, pos, toward, Support::Center));
	}
	if name == "wall_torch" || name.contains("_wall_") {
		// The standing block of the pair has the support rule of the wall block.
		let standing = if name == "wall_torch" {
			"torch".to_string()
		} else {
			name.replacen("_wall_", "_", 1)
		};
		let (_, _, wall) = standing_and_wall(&standing)?;
		let face = facing(state)?;
		return keep(survives(reader, pos, opposite(face), wall.support));
	}
	let (standing, _, _) = standing_and_wall(name)?;
	keep(survives(reader, pos, BlockFace::Bottom, standing.support))
}
