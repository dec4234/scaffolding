//! Water and lava: the vanilla fluid rules (`FlowingFluid`, `WaterFluid`, `LavaFluid` and
//! `LiquidBlock`) and the fluid ticks of a running server.
//!
//! A fluid tick (`FlowingFluid.tick`) changes a flowing fluid to the fluid that its neighbors
//! give, then the fluid spreads down, or to the sides on the shortest path to a hole. Water flows
//! 7 blocks and makes a new source between two sources. Lava flows 3 blocks (7 blocks in the
//! Nether). The world generation uses the same rules in its postprocessing step
//! (`worldgen::feature::postprocess`).
//!
//! `FluidPlugin` runs the fluid ticks:
//!
//! - A change next to a fluid (`NeighborUpdate`) schedules the tick of the fluid: after 5 ticks
//!   for water, 30 for lava, and 10 for lava in the Nether. The fluid ticks are scheduled block
//!   ticks (`GameContext::schedule_block_tick`), so the chunks save them with their other ticks.
//! - Lava next to water becomes obsidian (a source) or cobblestone (flowing lava), and lava above
//!   soul soil next to blue ice becomes basalt (`LiquidBlock.shouldSpreadLiquid`). Lava that flows
//!   down into water makes stone. These changes play the fizz sound.
//! - Water that flows into a block of `minecraft:washed_away_by_fluids` (a torch, a flower)
//!   drops the item of the block. Lava destroys the block with the fizz sound.
//! - A waterlogged block gives its water to the blocks next to it, and takes a water source
//!   that flows into it.
//! - Players fill and empty buckets of water and lava (`blocks::bucket`).
//!
//! Not done: bubble columns at runtime, lava that sets fire to blocks near it, and the fluid
//! game rules (`waterSourceConversion`, `lavaSourceConversion`) with values other than the
//! defaults.

use crate::blocks::short_name;
use sandstone::protocol::game::info::registry::vanilla_registries::VANILLA_TAGS;
use sandstone::protocol::game::world::block_physics::collision_shape;
use sandstone::protocol::game::world::block_states::{AIR, LAVA, STONE, WATER};
use sandstone::protocol::packets::packet_parts::block::BlockFace;
use sandstone::protocol::packets::{Packet, WorldEventPacket};
use sandstone::protocol_types::datatypes::game_types::{Position, WorldEventType};
use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::{BlockTick, NeighborUpdate};
use scaffolding_core::instance::block::{ALL_FACES, BlockPos, block_index, block_info, block_name, default_state, property, with_property};
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::{GameContext, InstanceId, Plugin, Vec3};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// Runs the fluid ticks of water and lava in all instances (see the module documentation).
pub struct FluidPlugin;

impl Plugin for FluidPlugin {
	fn name(&self) -> &str {
		"vanilla-fluids"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		register_events(ctx);
		super::bucket::register_events(ctx);
	}
}

/// A block position as `(x, y, z)`.
pub(crate) type Pos = (i32, i32, i32);

/// The horizontal directions in the vanilla order (`Direction.Plane.HORIZONTAL`).
const HORIZONTAL: [BlockFace; 4] = [BlockFace::North, BlockFace::East, BlockFace::South, BlockFace::West];

pub(crate) fn relative((x, y, z): Pos, face: BlockFace) -> Pos {
	let (dx, dy, dz) = scaffolding_core::instance::block::face_offset(face);
	(x + dx, y + dy, z + dz)
}

fn opposite(face: BlockFace) -> BlockFace {
	scaffolding_core::instance::block::opposite(face)
}

/// The index of a direction in the vanilla `Direction` order: down, up, north, south, west, east.
pub(crate) fn face_order(face: BlockFace) -> u8 {
	match face {
		BlockFace::Bottom => 0,
		BlockFace::Top => 1,
		BlockFace::North => 2,
		BlockFace::South => 3,
		BlockFace::West => 4,
		BlockFace::East => 5,
	}
}

/// Where the fluid rules read and change blocks: a region of the world generation, or an
/// instance of a running server.
pub(crate) trait FluidWorld {
	/// The block at `pos`, or air if it is not loaded.
	fn block(&self, pos: Pos) -> i32;

	/// True if lava flows fast here (vanilla `isFastLava`, the Nether).
	fn fast_lava(&self) -> bool;

	/// Set the block at `pos` (vanilla `setBlock`).
	fn set(&mut self, pos: Pos, state: i32);

	/// A fluid tick changed the flowing fluid at `pos` from `old` to `new`: schedule the next tick
	/// of the new fluid (vanilla `scheduleTick` with `getSpreadDelay`). The default does nothing.
	fn reschedule(&mut self, _pos: Pos, _old: FluidState, _new: FluidState) {}

	/// A fluid replaces the block `state` at `pos` (vanilla `beforeDestroyingBlock`): water drops
	/// the items of the block, and lava plays the fizz sound. The default does nothing.
	fn before_destroying(&mut self, _pos: Pos, _state: i32, _kind: Kind) {}

	/// Play the fizz sound and smoke of lava at `pos` (vanilla level event 1501). The default does
	/// nothing.
	fn fizz(&mut self, _pos: Pos) {}
}

/// A fluid type of a fluid state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
	Empty,
	Water,
	Lava,
}

/// A vanilla `FluidState`: the fluid, source or flowing, the amount (1 to 8) and `falling`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FluidState {
	pub(crate) kind: Kind,
	pub(crate) source: bool,
	pub(crate) amount: u8,
	pub(crate) falling: bool,
}

/// The blocks that always hold water. Each other water block has `waterlogged=true`.
const ALWAYS_WATER: [&str; 5] = ["minecraft:seagrass", "minecraft:tall_seagrass", "minecraft:kelp", "minecraft:kelp_plant", "minecraft:bubble_column"];

impl FluidState {
	pub(crate) const EMPTY: Self = Self {
		kind: Kind::Empty,
		source: false,
		amount: 0,
		falling: false,
	};

	/// `BlockState.getFluidState`.
	pub(crate) fn of(state: i32) -> Self {
		let Some(info) = block_info(state) else { return Self::EMPTY };
		let kind = if info.first_id == WATER {
			Kind::Water
		} else if info.first_id == LAVA {
			Kind::Lava
		} else if property(state, "waterlogged") == Some("true") || ALWAYS_WATER.contains(&info.name) {
			return Self::source(Kind::Water, false);
		} else {
			return Self::EMPTY;
		};
		let level: u8 = property(state, "level").and_then(|l| l.parse().ok()).unwrap_or(0);
		match level {
			0 => Self::source(kind, false),
			1..=7 => Self::flowing(kind, 8 - level, false),
			_ => Self::flowing(kind, 8, true),
		}
	}

	pub(crate) fn source(kind: Kind, falling: bool) -> Self {
		Self {
			kind,
			source: true,
			amount: 8,
			falling,
		}
	}

	pub(crate) fn flowing(kind: Kind, amount: u8, falling: bool) -> Self {
		Self {
			kind,
			source: false,
			amount,
			falling,
		}
	}

	/// `createLegacyBlock`: the fluid block with the legacy `level`.
	pub(crate) fn legacy_block(self) -> i32 {
		let block = match self.kind {
			Kind::Empty => return AIR,
			Kind::Water => WATER,
			Kind::Lava => LAVA,
		};
		let level = if self.source {
			0
		} else {
			8 - self.amount.min(8)
				+ if self.falling {
					8
				} else {
					0
				}
		};
		with_property(block, "level", &level.to_string()).unwrap_or(block)
	}

	/// `getOwnHeight`.
	fn own_height(self) -> f32 {
		self.amount as f32 / 9.0
	}
}

/// The settings of one flowing fluid (`WaterFluid` and `LavaFluid`, with the default source
/// conversion game rules: water yes, lava no).
pub(crate) struct Fluid {
	kind: Kind,
	slope_find_distance: i32,
	drop_off: u8,
	converts_to_source: bool,
}

const WATER_FLUID: Fluid = Fluid {
	kind: Kind::Water,
	slope_find_distance: 4,
	drop_off: 1,
	converts_to_source: true,
};

const LAVA_FLUID: Fluid = Fluid {
	kind: Kind::Lava,
	slope_find_distance: 2,
	drop_off: 2,
	converts_to_source: false,
};

/// Lava where it flows fast (`LavaFluid.isFastLava`, the Nether).
const FAST_LAVA_FLUID: Fluid = Fluid {
	kind: Kind::Lava,
	slope_find_distance: 4,
	drop_off: 1,
	converts_to_source: false,
};

/// True for `water` and `lava` (`LiquidBlock`).
pub(crate) fn is_liquid_block(state: i32) -> bool {
	block_info(state).is_some_and(|b| b.first_id == WATER || b.first_id == LAVA)
}

/// True for the blocks that hold a fluid of their own (`LiquidBlockContainer`): the waterlogged
/// blocks, kelp and seagrass.
pub(crate) fn is_container(state: i32) -> bool {
	property(state, "waterlogged").is_some() || matches!(block_name(state), Some("minecraft:kelp" | "minecraft:kelp_plant" | "minecraft:seagrass" | "minecraft:tall_seagrass"))
}

/// True for the blocks of the vanilla block tag `minecraft:washed_away_by_fluids`: air, and the
/// blocks that a fluid replaces (torches, flowers, rails).
fn washed_away(state: i32) -> bool {
	static BLOCKS: OnceLock<HashSet<usize>> = OnceLock::new();
	let blocks = BLOCKS.get_or_init(|| {
		VANILLA_TAGS
			.iter()
			.filter(|(registry, _)| *registry == "minecraft:block")
			.flat_map(|(_, tags)| tags.iter())
			.filter(|(tag, _)| *tag == "minecraft:washed_away_by_fluids")
			.flat_map(|(_, ids)| ids.iter().filter_map(|id| usize::try_from(*id).ok()))
			.collect()
	});
	block_index(state).is_some_and(|i| blocks.contains(&i))
}

/// `canHoldAnyFluid`.
fn can_hold_any_fluid(state: i32) -> bool {
	is_container(state) || washed_away(state)
}

/// `canHoldSpecificFluid`: a container takes only a water source (`SimpleWaterloggedBlock`), kelp
/// and seagrass take nothing.
fn can_hold_specific_fluid(state: i32, fluid: FluidState) -> bool {
	if !is_container(state) {
		return true;
	}
	property(state, "waterlogged").is_some() && fluid.kind == Kind::Water && fluid.source
}

const FULL: [[f64; 6]; 1] = [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];

fn shape(state: i32) -> &'static [[f64; 6]] {
	collision_shape(state).unwrap_or(&FULL)
}

fn is_full(boxes: &[[f64; 6]]) -> bool {
	boxes == FULL
}

/// True if a box touches the face of its block in a direction, and covers the point `(a, b)` of
/// that face (the axes of `face_covers`).
fn covers_point(bounds: &[f64; 6], face: BlockFace, a: f64, b: f64) -> bool {
	let [min_x, min_y, min_z, max_x, max_y, max_z] = *bounds;
	let (touches, (a0, a1), (b0, b1)) = match face {
		BlockFace::Bottom => (min_y <= 0.0, (min_x, max_x), (min_z, max_z)),
		BlockFace::Top => (max_y >= 1.0, (min_x, max_x), (min_z, max_z)),
		BlockFace::North => (min_z <= 0.0, (min_x, max_x), (min_y, max_y)),
		BlockFace::South => (max_z >= 1.0, (min_x, max_x), (min_y, max_y)),
		BlockFace::West => (min_x <= 0.0, (min_z, max_z), (min_y, max_y)),
		BlockFace::East => (max_x >= 1.0, (min_z, max_z), (min_y, max_y)),
	};
	touches && a > a0 && a < a1 && b > b0 && b < b1
}

/// `Shapes.mergedFaceOccludes`: the face of `from` toward `direction` and the opposite face of
/// `to` together cover the whole face, at the precision of one pixel.
fn merged_face_occludes(from: &[[f64; 6]], to: &[[f64; 6]], direction: BlockFace) -> bool {
	let back = opposite(direction);
	(0..16).all(|i| {
		(0..16).all(|j| {
			let (a, b) = ((i as f64 + 0.5) / 16.0, (j as f64 + 0.5) / 16.0);
			from.iter().any(|r| covers_point(r, direction, a, b)) || to.iter().any(|r| covers_point(r, back, a, b))
		})
	})
}

/// `canPassThroughWall`: the fluid can go from `from` to `to` in `direction`.
fn can_pass_through_wall(direction: BlockFace, from: i32, to: i32) -> bool {
	let to_shape = shape(to);
	if is_full(to_shape) {
		return false;
	}
	let from_shape = shape(from);
	if is_full(from_shape) {
		return false;
	}
	if from_shape.is_empty() && to_shape.is_empty() {
		return true;
	}
	!merged_face_occludes(from_shape, to_shape, direction)
}

/// `BlockStateBase.isSolid`. Vanilla tests the size of the collision bounds, skips dynamic
/// shapes, and allows block properties to override either result.
pub(crate) fn is_solid(state: i32) -> bool {
	let Some(info) = block_info(state) else { return false };
	match info.name {
		"minecraft:azalea"
		| "minecraft:big_dripleaf"
		| "minecraft:chorus_flower"
		| "minecraft:chorus_plant"
		| "minecraft:end_rod"
		| "minecraft:flowering_azalea"
		| "minecraft:ladder"
		| "minecraft:snow" => false,
		name => (!info.dynamic_shape && solid_collision_bounds(state)) || forces_solidity(name),
	}
}

fn solid_collision_bounds(state: i32) -> bool {
	let Some((first, rest)) = collision_shape(state).and_then(<[_]>::split_first) else {
		return false;
	};
	let mut bounds = *first;
	for b in rest {
		for axis in 0..3 {
			bounds[axis] = bounds[axis].min(b[axis]);
			bounds[axis + 3] = bounds[axis + 3].max(b[axis + 3]);
		}
	}
	let [x, y, z] = std::array::from_fn(|axis| bounds[axis + 3] - bounds[axis]);
	y >= 1.0 || (x + y + z) / 3.0 >= 0.7291666666666666
}

fn forces_solidity(name: &str) -> bool {
	const SOLID_FAMILIES: [&str; 10] = [
		"_fence_gate",
		"_sign",
		"_pressure_plate",
		"_banner",
		"_wall",
		"_shulker_box",
		"_chain",
		"_lantern",
		"_lightning_rod",
		"_amethyst_bud",
	];
	matches!(
		name,
		"minecraft:amethyst_cluster"
			| "minecraft:bamboo"
			| "minecraft:bamboo_sapling"
			| "minecraft:bell"
			| "minecraft:cake"
			| "minecraft:cobweb"
			| "minecraft:conduit"
			| "minecraft:dried_ghast"
			| "minecraft:lantern"
			| "minecraft:lightning_rod"
			| "minecraft:moving_piston"
			| "minecraft:pointed_dripstone"
			| "minecraft:sculk_vein"
			| "minecraft:shulker_box"
			| "minecraft:sulfur_spike"
			| "minecraft:turtle_egg"
	) || SOLID_FAMILIES.iter().any(|suffix| name.ends_with(suffix))
		|| (name.starts_with("minecraft:dead_") && ["_coral", "_coral_fan", "_coral_wall_fan"].iter().any(|suffix| name.ends_with(suffix)))
}

impl Fluid {
	/// The settings of a fluid. With `fast_lava` (the Nether), lava has the settings of water.
	pub(crate) fn for_kind(kind: Kind, fast_lava: bool) -> Option<&'static Fluid> {
		match kind {
			Kind::Water => Some(&WATER_FLUID),
			Kind::Lava if fast_lava => Some(&FAST_LAVA_FLUID),
			Kind::Lava => Some(&LAVA_FLUID),
			Kind::Empty => None,
		}
	}

	fn is_source_of_this(&self, fluid: FluidState) -> bool {
		fluid.kind == self.kind && fluid.source
	}

	/// `canMaybePassThrough`.
	fn can_maybe_pass_through(&self, from: i32, direction: BlockFace, to: i32) -> bool {
		!self.is_source_of_this(FluidState::of(to)) && can_hold_any_fluid(to) && can_pass_through_wall(direction, from, to)
	}

	/// `canPassThrough` with the flowing fluid.
	fn can_pass_through(&self, from: i32, direction: BlockFace, to: i32) -> bool {
		self.can_maybe_pass_through(from, direction, to) && can_hold_specific_fluid(to, FluidState::flowing(self.kind, 1, false))
	}

	/// `isWaterHole`.
	fn is_hole(&self, top: i32, bottom: i32) -> bool {
		if !can_pass_through_wall(BlockFace::Bottom, top, bottom) {
			return false;
		}
		FluidState::of(bottom).kind == self.kind || (can_hold_any_fluid(bottom) && can_hold_specific_fluid(bottom, FluidState::flowing(self.kind, 1, false)))
	}

	/// `canBeReplacedWith` of the fluid at a block.
	fn can_be_replaced(&self, w: &dyn FluidWorld, pos: Pos, existing: FluidState, direction: BlockFace) -> bool {
		match existing.kind {
			Kind::Empty => true,
			Kind::Water => direction == BlockFace::Bottom && self.kind != Kind::Water,
			Kind::Lava => {
				let height = if FluidState::of(w.block(relative(pos, BlockFace::Top))).kind == Kind::Lava {
					1.0
				} else {
					existing.own_height()
				};
				height >= 0.444_444_45 && self.kind == Kind::Water
			}
		}
	}

	/// `getNewLiquid`: the fluid that a block gets from its neighbors.
	fn new_liquid(&self, w: &dyn FluidWorld, pos: Pos, state: i32) -> FluidState {
		let mut highest = 0;
		let mut sources = 0;
		for face in HORIZONTAL {
			let n = w.block(relative(pos, face));
			let fluid = FluidState::of(n);
			if fluid.kind == self.kind && can_pass_through_wall(face, state, n) {
				if fluid.source {
					sources += 1;
				}
				highest = highest.max(fluid.amount);
			}
		}
		if sources >= 2 && self.converts_to_source {
			let below = w.block(relative(pos, BlockFace::Bottom));
			if is_solid(below) || self.is_source_of_this(FluidState::of(below)) {
				return FluidState::source(self.kind, false);
			}
		}
		let above = w.block(relative(pos, BlockFace::Top));
		let above_fluid = FluidState::of(above);
		if above_fluid.kind == self.kind && can_pass_through_wall(BlockFace::Top, state, above) {
			return FluidState::flowing(self.kind, 8, true);
		}
		match highest.checked_sub(self.drop_off) {
			Some(amount) if amount > 0 => FluidState::flowing(self.kind, amount, false),
			_ => FluidState::EMPTY,
		}
	}

	/// `getSlopeDistance`.
	fn slope_distance(&self, w: &dyn FluidWorld, pos: Pos, pass: i32, from: BlockFace, state: i32, holes: &mut HashMap<Pos, bool>) -> i32 {
		let mut lowest = 1000;
		for face in HORIZONTAL {
			if face == from {
				continue;
			}
			let test = relative(pos, face);
			let test_state = w.block(test);
			if self.can_pass_through(state, face, test_state) {
				if self.cached_hole(w, test, holes) {
					return pass;
				}
				if pass < self.slope_find_distance {
					lowest = lowest.min(self.slope_distance(w, test, pass + 1, opposite(face), test_state, holes));
				}
			}
		}
		lowest
	}

	fn cached_hole(&self, w: &dyn FluidWorld, pos: Pos, holes: &mut HashMap<Pos, bool>) -> bool {
		*holes.entry(pos).or_insert_with(|| self.is_hole(w.block(pos), w.block(relative(pos, BlockFace::Bottom))))
	}

	/// `getSpread`: the directions to the nearest holes, with the new fluid of each side.
	fn spread_targets(&self, w: &dyn FluidWorld, pos: Pos, state: i32) -> Vec<(BlockFace, FluidState)> {
		let mut lowest = 1000;
		let mut result: Vec<(BlockFace, FluidState)> = Vec::new();
		let mut holes = HashMap::new();
		for face in HORIZONTAL {
			let test = relative(pos, face);
			let test_state = w.block(test);
			if !self.can_maybe_pass_through(state, face, test_state) {
				continue;
			}
			let new = self.new_liquid(w, test, test_state);
			if !can_hold_specific_fluid(test_state, new) {
				continue;
			}
			let distance = if self.cached_hole(w, test, &mut holes) {
				0
			} else {
				self.slope_distance(w, test, 1, opposite(face), test_state, &mut holes)
			};
			if distance < lowest {
				result.clear();
			}
			if distance <= lowest {
				if self.can_be_replaced(w, test, FluidState::of(test_state), face) {
					result.push((face, new));
				}
				lowest = distance;
			}
		}
		// `EnumMap` order: down, up, north, south, west, east.
		result.sort_by_key(|(face, _)| face_order(*face));
		result
	}
}

/// `FlowingFluid.tick`: the fluid at `pos` takes the fluid that its neighbors give, then spreads.
pub(crate) fn fluid_tick(w: &mut dyn FluidWorld, pos: Pos, mut state: i32, mut fluid: FluidState) {
	let Some(kind) = Fluid::for_kind(fluid.kind, w.fast_lava()) else { return };
	if !fluid.source {
		let new = kind.new_liquid(w, pos, w.block(pos));
		if new.kind == Kind::Empty {
			fluid = new;
			state = AIR;
			w.set(pos, AIR);
		} else if new != fluid {
			let old = fluid;
			fluid = new;
			state = new.legacy_block();
			w.set(pos, state);
			w.reschedule(pos, old, new);
		}
	}
	spread(w, kind, pos, state, fluid);
}

/// `FlowingFluid.spread`.
fn spread(w: &mut dyn FluidWorld, kind: &Fluid, pos: Pos, state: i32, fluid: FluidState) {
	if fluid.kind == Kind::Empty {
		return;
	}
	let below_pos = relative(pos, BlockFace::Bottom);
	let below = w.block(below_pos);
	let below_fluid = FluidState::of(below);
	if kind.can_maybe_pass_through(state, BlockFace::Bottom, below) {
		let new = kind.new_liquid(w, below_pos, below);
		if kind.can_be_replaced(w, below_pos, below_fluid, BlockFace::Bottom) && can_hold_specific_fluid(below, new) {
			spread_to(w, kind, below_pos, below, BlockFace::Bottom, new);
			let sources = HORIZONTAL.iter().filter(|f| kind.is_source_of_this(FluidState::of(w.block(relative(pos, **f))))).count();
			if sources >= 3 {
				spread_to_sides(w, kind, pos, fluid, state);
			}
			return;
		}
	}
	if fluid.source || !kind.is_hole(state, below) {
		spread_to_sides(w, kind, pos, fluid, state);
	}
}

/// `spreadToSides`.
fn spread_to_sides(w: &mut dyn FluidWorld, kind: &Fluid, pos: Pos, fluid: FluidState, state: i32) {
	let amount = if fluid.falling {
		7
	} else {
		fluid.amount as i32 - kind.drop_off as i32
	};
	if amount <= 0 {
		return;
	}
	for (face, new) in kind.spread_targets(w, pos, state) {
		let target = relative(pos, face);
		let target_state = w.block(target);
		spread_to(w, kind, target, target_state, face, new);
	}
}

/// `spreadTo` (`LavaFluid.spreadTo` makes stone where lava flows down into water).
fn spread_to(w: &mut dyn FluidWorld, kind: &Fluid, pos: Pos, state: i32, direction: BlockFace, target: FluidState) {
	if kind.kind == Kind::Lava && direction == BlockFace::Bottom && FluidState::of(state).kind == Kind::Water {
		if is_liquid_block(state) {
			w.set(pos, STONE);
		}
		w.fizz(pos);
		return;
	}
	if is_container(state) {
		// `placeLiquid`: a waterlogged block takes only a water source.
		if property(state, "waterlogged") == Some("false") && target.kind == Kind::Water && target.source {
			w.set(pos, with_property(state, "waterlogged", "true").unwrap_or(state));
		}
		return;
	}
	if !scaffolding_core::instance::block::is_air(state) && !is_liquid_block(state) {
		w.before_destroying(pos, state, kind.kind);
	}
	w.set(pos, target.legacy_block());
}

/// The delay of the fluid tick of a fluid (vanilla `getTickDelay`).
fn tick_delay(kind: Kind, fast_lava: bool) -> u32 {
	match kind {
		Kind::Water => 5,
		Kind::Lava if fast_lava => 10,
		Kind::Lava => 30,
		Kind::Empty => 0,
	}
}

/// True if lava flows fast in a dimension (vanilla `isFastLava`, the environment attribute
/// `fast_lava`): only the Nether.
pub(crate) fn is_fast_lava(dimension: &DimensionType) -> bool {
	dimension.name == DimensionType::THE_NETHER.name
}

/// An instance of a running server, for the fluid rules. A change of a block updates its
/// neighbors (vanilla `setBlock` with the flags 3), so the fluids near it get their ticks.
struct LiveWorld<'a> {
	ctx: &'a mut GameContext,
	instance: InstanceId,
	fast_lava: bool,
}

fn block_pos((x, y, z): Pos) -> BlockPos {
	BlockPos::new(x, y, z)
}

fn block_center((x, y, z): Pos) -> Vec3 {
	Vec3::new(x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5)
}

impl FluidWorld for LiveWorld<'_> {
	fn block(&self, pos: Pos) -> i32 {
		self.ctx.instances.get(self.instance).and_then(|w| w.get_block(block_pos(pos))).unwrap_or(AIR)
	}

	fn fast_lava(&self) -> bool {
		self.fast_lava
	}

	fn set(&mut self, pos: Pos, state: i32) {
		let at = block_pos(pos);
		// A fluid does not load chunks: a block that is not loaded stays as it is.
		let Some(world) = self.ctx.instances.get_mut(self.instance).filter(|w| w.get_block(at).is_some()) else { return };
		if world.set_block(at, state) {
			self.ctx.update_neighbors(self.instance, at);
		}
	}

	/// `LavaFluid.getSpreadDelay`: lava that rises waits 4 times as long, 3 times in 4.
	fn reschedule(&mut self, pos: Pos, old: FluidState, new: FluidState) {
		let mut delay = tick_delay(new.kind, self.fast_lava);
		if new.kind == Kind::Lava && !old.source && !new.source && new.amount > old.amount && Random::from_counter().below(4) != 0 {
			delay *= 4;
		}
		self.ctx.schedule_block_tick(self.instance, block_pos(pos), delay);
	}

	fn before_destroying(&mut self, pos: Pos, state: i32, kind: Kind) {
		match kind {
			// `WaterFluid.beforeDestroyingBlock`: `Block.dropResources`.
			Kind::Water => drop_block_items(self.ctx, self.instance, pos, state),
			// `LavaFluid.beforeDestroyingBlock`: `fizz`.
			Kind::Lava => self.fizz(pos),
			Kind::Empty => {}
		}
	}

	fn fizz(&mut self, pos: Pos) {
		fizz(self.ctx, self.instance, pos);
	}
}

/// Drop the item of the block `state` at `pos` (vanilla `Block.dropResources`): at a random point
/// near the center, with a small random push.
pub(crate) fn drop_block_items(ctx: &mut GameContext, instance: InstanceId, pos: Pos, state: i32) {
	let Some(item) = crate::block_drops::block_drop(state) else { return };
	let mut random = Random::from_counter();
	let mut offset = || random.float() * 0.5 - 0.25;
	let center = block_center(pos);
	let at = Vec3::new(center.x + offset(), center.y + offset() - 0.125, center.z + offset());
	let velocity = Vec3::new(random.float() * 0.2 - 0.1, 0.2, random.float() * 0.2 - 0.1);
	crate::death::spawn_item(ctx, instance, at, item, velocity);
}

/// The distance at which players see a level event (vanilla `levelEvent`).
const EVENT_RANGE: f64 = 64.0;

/// The fizz of lava (vanilla level event 1501, `LavaConvertsBlock`): a sound and smoke.
fn fizz(ctx: &GameContext, instance: InstanceId, pos: Pos) {
	let packet = Packet::WorldEvent(WorldEventPacket::new(WorldEventType::LavaConvertsBlock, Position::new(pos.0 as i64, pos.1 as i64, pos.2 as i64), 0, false));
	let center = block_center(pos);
	for player in ctx.players.in_instance(instance) {
		let (dx, dy, dz) = (player.position.x - center.x, player.position.y - center.y, player.position.z - center.z);
		if dx * dx + dy * dy + dz * dz <= EVENT_RANGE * EVENT_RANGE {
			player.connection.send(packet.clone());
		}
	}
}

/// The block that lava at `pos` becomes, with the blocks near it (`LiquidBlock.shouldSpreadLiquid`):
/// obsidian or cobblestone next to water, or basalt above soul soil next to blue ice. `None` if
/// the lava stays.
fn lava_conversion(w: &dyn FluidWorld, pos: Pos, state: i32) -> Option<i32> {
	let fluid = FluidState::of(state);
	if fluid.kind != Kind::Lava || !is_liquid_block(state) {
		return None;
	}
	let over_soul_soil = short_name(w.block(relative(pos, BlockFace::Bottom))) == "soul_soil";
	// `POSSIBLE_FLOW_DIRECTIONS` (down, south, north, east, west), each in the opposite direction.
	for face in [BlockFace::Top, BlockFace::North, BlockFace::South, BlockFace::West, BlockFace::East] {
		let neighbor = w.block(relative(pos, face));
		if FluidState::of(neighbor).kind == Kind::Water {
			let name = if fluid.source {
				"obsidian"
			} else {
				"cobblestone"
			};
			return default_state(name);
		}
		if over_soul_soil && short_name(neighbor) == "blue_ice" {
			return default_state("basalt");
		}
	}
	None
}

/// `LiquidBlock.onPlace`, `neighborChanged` and `updateShape`, and the `updateShape` of the
/// waterlogged blocks: lava that touches water changes at once, and each other fluid gets its tick.
fn on_neighbor_change(ctx: &mut GameContext, instance: InstanceId, pos: Pos) {
	let Some(world) = ctx.instances.get(instance) else { return };
	let fast_lava = is_fast_lava(&world.dimension_type);
	let Some(state) = world.get_block(block_pos(pos)) else { return };
	let fluid = FluidState::of(state);
	if fluid.kind == Kind::Empty {
		return;
	}
	let mut live = LiveWorld {
		ctx,
		instance,
		fast_lava,
	};
	if let Some(block) = lava_conversion(&live, pos, state) {
		live.set(pos, block);
		live.fizz(pos);
		return;
	}
	live.ctx.schedule_block_tick(instance, block_pos(pos), tick_delay(fluid.kind, fast_lava));
}

fn register_events(ctx: &mut GameContext) {
	ctx.events.on(|ctx, e: &mut NeighborUpdate| {
		let pos = (e.position.x, e.position.y, e.position.z);
		on_neighbor_change(ctx, e.instance, pos);
		for face in ALL_FACES {
			on_neighbor_change(ctx, e.instance, relative(pos, face));
		}
	});
	ctx.events.on(|ctx, e: &mut BlockTick| {
		let fluid = FluidState::of(e.block);
		if fluid.kind == Kind::Empty {
			return;
		}
		let fast_lava = ctx.instances.get(e.instance).is_some_and(|w| is_fast_lava(&w.dimension_type));
		let mut live = LiveWorld {
			ctx,
			instance: e.instance,
			fast_lava,
		};
		fluid_tick(&mut live, (e.position.x, e.position.y, e.position.z), e.block, fluid);
	});
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::instance::generator::{FlatGenerator, FlatLayer};
	use scaffolding_core::player::gamemode::GameMode;
	use scaffolding_core::testing;
	use scaffolding_core::{ChunkPos, Instance};

	/// The y of the first block above the stone floor.
	const Y: i32 = -60;

	/// A flat stone world with the fluid plugin and a spectator that keeps the chunks loaded.
	fn world(dimension: DimensionType) -> (GameContext, InstanceId) {
		let mut ctx = testing::context();
		let mut instance = Instance::new(dimension, FlatGenerator::new(&dimension, &[FlatLayer::new(STONE, 4)], "minecraft:plains"));
		for x in -1..=1 {
			for z in -1..=1 {
				instance.load_chunk(ChunkPos::new(x, z));
			}
		}
		let instance = ctx.instances.add(instance);
		let at = Vec3::new(0.5, (dimension.min_y + 10) as f64, 0.5);
		let (player, _client) = testing::add_player(&mut ctx, "Steve", instance, at, GameMode::Spectator);
		testing::confirm_teleport(&mut ctx, player);
		FluidPlugin.on_enable(&mut ctx);
		(ctx, instance)
	}

	fn set(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, state: i32) {
		assert!(ctx.instances.get_mut(instance).unwrap().set_block(pos, state));
		ctx.update_neighbors(instance, pos);
	}

	fn get(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> i32 {
		ctx.instances.get(instance).unwrap().get_block(pos).unwrap()
	}

	fn run(ctx: &mut GameContext, ticks: u32) {
		for _ in 0..ticks {
			testing::tick(ctx);
		}
	}

	fn water(level: u8) -> i32 {
		with_property(WATER, "level", &level.to_string()).unwrap()
	}

	#[test]
	fn water_spreads_seven_blocks_and_drains_when_its_source_goes() {
		let (mut ctx, instance) = world(DimensionType::OVERWORLD);
		set(&mut ctx, instance, BlockPos::new(0, Y, 0), WATER);
		run(&mut ctx, 5);
		assert_eq!(get(&ctx, instance, BlockPos::new(1, Y, 0)), water(1), "one step after 5 ticks");
		assert_eq!(get(&ctx, instance, BlockPos::new(2, Y, 0)), AIR);
		run(&mut ctx, 100);
		for x in 1..=7 {
			assert_eq!(get(&ctx, instance, BlockPos::new(x, Y, 0)), water(x as u8), "level at x = {x}");
		}
		assert_eq!(get(&ctx, instance, BlockPos::new(8, Y, 0)), AIR, "water flows 7 blocks");
		assert_eq!(get(&ctx, instance, BlockPos::new(3, Y, 4)), water(7), "the flow is a diamond");

		set(&mut ctx, instance, BlockPos::new(0, Y, 0), AIR);
		run(&mut ctx, 100);
		for x in 0..=8 {
			assert_eq!(get(&ctx, instance, BlockPos::new(x, Y, 0)), AIR, "dry at x = {x}");
		}
	}

	#[test]
	fn water_falls_and_two_sources_make_a_third() {
		let (mut ctx, instance) = world(DimensionType::OVERWORLD);
		let pillar = BlockPos::new(0, Y + 2, 0);
		set(&mut ctx, instance, BlockPos::new(0, Y + 1, 0), STONE);
		set(&mut ctx, instance, pillar, WATER);
		run(&mut ctx, 60);
		assert_eq!(get(&ctx, instance, BlockPos::new(1, Y + 1, 0)), water(8), "falling water beside the pillar");
		assert_eq!(get(&ctx, instance, BlockPos::new(1, Y, 0)), water(8));
		assert_eq!(get(&ctx, instance, BlockPos::new(2, Y, 0)), water(1), "flows on from the bottom of the fall");

		let (mut ctx, instance) = world(DimensionType::OVERWORLD);
		set(&mut ctx, instance, BlockPos::new(10, Y, 10), WATER);
		set(&mut ctx, instance, BlockPos::new(12, Y, 10), WATER);
		run(&mut ctx, 20);
		assert_eq!(get(&ctx, instance, BlockPos::new(11, Y, 10)), WATER, "a new source between two sources");
	}

	#[test]
	fn lava_is_slow_and_short_and_fast_in_the_nether() {
		let (mut ctx, instance) = world(DimensionType::OVERWORLD);
		set(&mut ctx, instance, BlockPos::new(0, Y, 0), LAVA);
		run(&mut ctx, 29);
		assert_eq!(get(&ctx, instance, BlockPos::new(1, Y, 0)), AIR, "lava waits 30 ticks");
		run(&mut ctx, 1);
		assert_eq!(FluidState::of(get(&ctx, instance, BlockPos::new(1, Y, 0))), FluidState::flowing(Kind::Lava, 6, false));
		run(&mut ctx, 600);
		assert_eq!(FluidState::of(get(&ctx, instance, BlockPos::new(3, Y, 0))).kind, Kind::Lava);
		assert_eq!(get(&ctx, instance, BlockPos::new(4, Y, 0)), AIR, "lava flows 3 blocks");

		let (mut ctx, instance) = world(DimensionType::THE_NETHER);
		let y = ctx.instances.get(instance).unwrap().dimension_type.min_y + 4;
		set(&mut ctx, instance, BlockPos::new(0, y, 0), LAVA);
		run(&mut ctx, 10);
		assert_eq!(FluidState::of(get(&ctx, instance, BlockPos::new(1, y, 0))), FluidState::flowing(Kind::Lava, 7, false), "10 ticks in the Nether");
		run(&mut ctx, 200);
		assert_eq!(FluidState::of(get(&ctx, instance, BlockPos::new(7, y, 0))).kind, Kind::Lava, "lava flows 7 blocks in the Nether");
		assert_eq!(get(&ctx, instance, BlockPos::new(8, y, 0)), AIR);
	}

	#[test]
	fn lava_drains_when_its_source_goes() {
		let (mut ctx, instance) = world(DimensionType::OVERWORLD);
		set(&mut ctx, instance, BlockPos::new(0, Y, 0), LAVA);
		run(&mut ctx, 600);
		assert_eq!(FluidState::of(get(&ctx, instance, BlockPos::new(3, Y, 0))).kind, Kind::Lava);

		set(&mut ctx, instance, BlockPos::new(0, Y, 0), AIR);
		run(&mut ctx, 1200);
		for x in -4..=4 {
			for z in -4..=4 {
				assert_eq!(get(&ctx, instance, BlockPos::new(x, Y, z)), AIR, "dry at ({x}, {z})");
			}
		}

		// Lava on a pillar falls down its sides.
		let (mut ctx, instance) = world(DimensionType::OVERWORLD);
		for y in Y..Y + 3 {
			set(&mut ctx, instance, BlockPos::new(0, y, 0), STONE);
		}
		set(&mut ctx, instance, BlockPos::new(0, Y + 3, 0), LAVA);
		run(&mut ctx, 1200);
		assert_eq!(FluidState::of(get(&ctx, instance, BlockPos::new(1, Y, 0))).kind, Kind::Lava);
		set(&mut ctx, instance, BlockPos::new(0, Y + 3, 0), AIR);
		run(&mut ctx, 1200);
		for x in -4..=4 {
			for y in Y..Y + 4 {
				for z in -4..=4 {
					let state = get(&ctx, instance, BlockPos::new(x, y, z));
					assert_ne!(FluidState::of(state).kind, Kind::Lava, "dry at ({x}, {y}, {z})");
				}
			}
		}
	}

	#[test]
	fn lava_and_water_make_obsidian_cobblestone_and_stone() {
		let (mut ctx, instance) = world(DimensionType::OVERWORLD);
		set(&mut ctx, instance, BlockPos::new(0, Y, 0), WATER);
		set(&mut ctx, instance, BlockPos::new(1, Y, 0), LAVA);
		assert_eq!(short_name(get(&ctx, instance, BlockPos::new(1, Y, 0))), "obsidian", "a lava source next to water");

		let flowing_lava = FluidState::flowing(Kind::Lava, 4, false).legacy_block();
		set(&mut ctx, instance, BlockPos::new(5, Y, 5), WATER);
		set(&mut ctx, instance, BlockPos::new(6, Y, 5), flowing_lava);
		assert_eq!(short_name(get(&ctx, instance, BlockPos::new(6, Y, 5))), "cobblestone", "flowing lava next to water");

		// Lava above water flows down into it and makes stone.
		set(&mut ctx, instance, BlockPos::new(-5, Y, -5), WATER);
		set(&mut ctx, instance, BlockPos::new(-5, Y + 2, -5), STONE);
		set(&mut ctx, instance, BlockPos::new(-5, Y + 1, -5), LAVA);
		assert_eq!(short_name(get(&ctx, instance, BlockPos::new(-5, Y + 1, -5))), "lava", "no water at the sides of the lava");
		run(&mut ctx, 30);
		assert_eq!(get(&ctx, instance, BlockPos::new(-5, Y, -5)), STONE);
	}

	#[test]
	fn water_washes_torches_away_and_leaves_waterlogged_blocks() {
		let (mut ctx, instance) = world(DimensionType::OVERWORLD);
		let torch = default_state("torch").unwrap();
		set(&mut ctx, instance, BlockPos::new(1, Y, 0), torch);
		set(&mut ctx, instance, BlockPos::new(0, Y, 0), WATER);
		run(&mut ctx, 5);
		assert_eq!(get(&ctx, instance, BlockPos::new(1, Y, 0)), water(1), "the water takes the place of the torch");
		assert!(!ctx.entities.is_empty(), "the torch drops its item");

		let (mut ctx, instance) = world(DimensionType::OVERWORLD);
		let stairs = with_property(default_state("oak_stairs").unwrap(), "waterlogged", "true").unwrap();
		set(&mut ctx, instance, BlockPos::new(0, Y, 0), stairs);
		run(&mut ctx, 5);
		assert_eq!(get(&ctx, instance, BlockPos::new(0, Y, 1)), water(1), "a waterlogged block gives its water");
		let slab = default_state("oak_slab").unwrap();
		set(&mut ctx, instance, BlockPos::new(3, Y, 0), slab);
		run(&mut ctx, 40);
		assert_eq!(get(&ctx, instance, BlockPos::new(3, Y, 0)), slab, "flowing water does not fill a slab");
	}

	#[test]
	fn fluid_states_and_legacy_levels() {
		let water = |level: &str| with_property(WATER, "level", level).unwrap();
		assert_eq!(FluidState::of(WATER), FluidState::source(Kind::Water, false));
		assert_eq!(FluidState::of(water("3")), FluidState::flowing(Kind::Water, 5, false));
		assert_eq!(FluidState::of(water("8")), FluidState::flowing(Kind::Water, 8, true));
		for level in 0..16 {
			let state = water(&level.to_string());
			let back = FluidState::of(state).legacy_block();
			// Levels 9 to 15 are falling water of amount 8, the same as level 8.
			assert_eq!(back, water(&level.min(8).to_string()));
		}
		assert_eq!(FluidState::of(default_state("seagrass").unwrap()), FluidState::source(Kind::Water, false));
		let stairs = default_state("oak_stairs").unwrap();
		assert_eq!(FluidState::of(stairs), FluidState::EMPTY);
		assert_eq!(FluidState::of(with_property(stairs, "waterlogged", "true").unwrap()), FluidState::source(Kind::Water, false));
		assert!(washed_away(AIR), "air holds a fluid");
		assert!(washed_away(default_state("torch").unwrap()));
		assert!(!washed_away(STONE));
	}

	#[test]
	fn walls_stop_fluids() {
		assert!(!can_pass_through_wall(BlockFace::North, AIR, STONE));
		assert!(can_pass_through_wall(BlockFace::North, AIR, AIR));
		let slab = default_state("oak_slab").unwrap();
		assert!(can_pass_through_wall(BlockFace::North, AIR, slab), "a bottom slab does not cover the side");
		let top_slab = with_property(slab, "type", "top").unwrap();
		assert!(!can_pass_through_wall(BlockFace::Bottom, AIR, top_slab), "a top slab covers its top");
	}
}
