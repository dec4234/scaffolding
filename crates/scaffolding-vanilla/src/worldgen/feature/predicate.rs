//! Block tests of the features: the rule tests of the ores (`RuleTest`) and the block predicates
//! of the placement modifiers and features (`BlockPredicate`).

use super::Region;
use crate::worldgen::material::VerticalAnchor;
use crate::worldgen::random::RandomSource;
use crate::worldgen::reference::{BlockTags, has_fluid};
use sandstone::protocol::game::world::block_state_table::{BLOCK_STATE_COUNT, BLOCKS};
use sandstone::protocol::game::world::block_states::{LAVA, WATER};
use sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::instance::block::{block_index, block_info, property};
use std::sync::{Arc, LazyLock, OnceLock};

/// A set of blocks (not states), by their index in the block table. It is a bitset with one bit
/// for each block, because features test it for very many blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockSet(Arc<Vec<u64>>);

impl BlockSet {
	/// The blocks of a vanilla block tag (`minecraft:...`).
	pub fn tag(tag: &str) -> Self {
		static TAGS: OnceLock<BlockTags> = OnceLock::new();
		let tags = TAGS.get_or_init(BlockTags::vanilla);
		Self::blocks(tags.resolve(tag).iter().map(String::as_str))
	}

	/// The blocks with these names.
	pub fn blocks<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
		let mut bits = vec![0u64; BLOCKS.len().div_ceil(64)];
		for index in names.into_iter().filter_map(scaffolding_core::instance::block::block_by_name).filter_map(|b| block_index(b.default_id)) {
			if let Some(word) = bits.get_mut(index / 64) {
				*word |= 1 << (index % 64);
			}
		}
		Self(Arc::new(bits))
	}

	/// `BlockState.is(set)`: the block of the state is in the set.
	pub fn contains(&self, state: i32) -> bool {
		block_index(state).is_some_and(|i| self.0.get(i / 64).is_some_and(|word| word & (1 << (i % 64)) != 0))
	}
}

/// `RuleTest`: a test of a block state at a position.
#[derive(Debug, Clone, PartialEq)]
pub enum RuleTest {
	/// `minecraft:always_true`.
	AlwaysTrue,
	/// `minecraft:tag_match` and `minecraft:block_match`.
	Blocks(BlockSet),
	/// `minecraft:height_match`: the Y of the position is in the range.
	Height { min: i32, max: i32 },
	/// `minecraft:all_of`.
	AllOf(Vec<RuleTest>),
	/// `minecraft:any_of`.
	AnyOf(Vec<RuleTest>),
	/// `minecraft:not`.
	Not(Box<RuleTest>),
}

impl RuleTest {
	/// `RuleTest.test`. None of the supported tests use the random.
	pub fn test(&self, state: i32, y: i32, random: &mut impl RandomSource) -> bool {
		match self {
			Self::AlwaysTrue => true,
			Self::Blocks(set) => set.contains(state),
			Self::Height {
				min,
				max,
			} => *min <= y && y <= *max,
			Self::AllOf(rules) => rules.iter().all(|r| r.test(state, y, random)),
			Self::AnyOf(rules) => rules.iter().any(|r| r.test(state, y, random)),
			Self::Not(rule) => !rule.test(state, y, random),
		}
	}
}

/// The fluid of a block state (`getFluidState().getType()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fluid {
	Empty,
	Water,
	FlowingWater,
	Lava,
	FlowingLava,
}

impl Fluid {
	/// The fluid type of a state: a fluid block of level 0 is the source, another level is the
	/// flowing fluid, and a block with water (waterlogged, or a water plant) has water.
	pub fn of(state: i32) -> Self {
		// World generation asks this for very many blocks, so keep the answer for each state.
		static TABLE: LazyLock<Vec<Fluid>> = LazyLock::new(|| (0..BLOCK_STATE_COUNT).map(Fluid::compute).collect());
		match usize::try_from(state).ok().and_then(|i| TABLE.get(i)) {
			Some(&fluid) => fluid,
			None => Self::compute(state),
		}
	}

	fn compute(state: i32) -> Self {
		let Some(info) = block_info(state) else { return Self::Empty };
		if info.first_id == WATER || info.first_id == LAVA {
			let source = property(state, "level") == Some("0");
			return match (info.first_id == WATER, source) {
				(true, true) => Self::Water,
				(true, false) => Self::FlowingWater,
				(false, true) => Self::Lava,
				(false, false) => Self::FlowingLava,
			};
		}
		if has_fluid(state) {
			Self::Water
		} else {
			Self::Empty
		}
	}

	/// The fluid by its key, or `None` for an unknown key.
	pub fn by_name(name: &str) -> Option<Self> {
		match name {
			"minecraft:empty" => Some(Self::Empty),
			"minecraft:water" => Some(Self::Water),
			"minecraft:flowing_water" => Some(Self::FlowingWater),
			"minecraft:lava" => Some(Self::Lava),
			"minecraft:flowing_lava" => Some(Self::FlowingLava),
			_ => None,
		}
	}
}

/// `BlockPredicate`: a test of the block at a position and an offset.
#[derive(Debug, Clone, PartialEq)]
pub enum BlockPredicate {
	/// `minecraft:true`.
	True,
	/// `minecraft:matching_blocks` and `minecraft:matching_block_tag`.
	MatchingBlocks {
		offset: (i32, i32, i32),
		blocks: BlockSet,
	},
	/// `minecraft:matching_fluids`.
	MatchingFluids {
		offset: (i32, i32, i32),
		fluids: Vec<Fluid>,
	},
	/// `minecraft:inside_world_bounds`.
	InsideWorldBounds {
		offset: (i32, i32, i32),
	},
	/// `minecraft:solid`, the legacy solidity check.
	Solid {
		offset: (i32, i32, i32),
	},
	HasSturdyFace {
		offset: (i32, i32, i32),
		face: BlockFace,
	},
	WouldSurvive {
		offset: (i32, i32, i32),
		state: i32,
	},
	Replaceable {
		offset: (i32, i32, i32),
	},
	/// `minecraft:all_of`.
	AllOf(Vec<BlockPredicate>),
	/// `minecraft:any_of`.
	AnyOf(Vec<BlockPredicate>),
	/// `minecraft:not`.
	Not(Box<BlockPredicate>),
	/// `minecraft:height_range`: the Y of the position is from `min` to `max` (inclusive) in the
	/// `WorldGenerationContext` of the generator.
	HeightRange {
		min: HeightAnchor,
		max: HeightAnchor,
	},
	/// `minecraft:volume_match`: the predicate is true at each offset from `min` to `max`
	/// (inclusive).
	VolumeMatch {
		min: (i32, i32, i32),
		max: (i32, i32, i32),
		predicate: Box<BlockPredicate>,
	},
}

impl BlockPredicate {
	/// `BlockPredicate.test(level, pos)`.
	pub fn test(&self, region: &Region, pos: (i32, i32, i32)) -> bool {
		let at = |offset: &(i32, i32, i32)| (pos.0 + offset.0, pos.1 + offset.1, pos.2 + offset.2);
		match self {
			Self::True => true,
			Self::MatchingBlocks {
				offset,
				blocks,
			} => {
				let (x, y, z) = at(offset);
				blocks.contains(region.block(x, y, z))
			}
			Self::MatchingFluids {
				offset,
				fluids,
			} => {
				let (x, y, z) = at(offset);
				fluids.contains(&Fluid::of(region.block(x, y, z)))
			}
			Self::InsideWorldBounds {
				offset,
			} => {
				let y = at(offset).1;
				y >= region.min_y() && y < region.min_y() + region.height()
			}
			Self::Solid {
				offset,
			} => {
				let (x, y, z) = at(offset);
				is_solid(region.block(x, y, z))
			}
			Self::HasSturdyFace {
				offset,
				face,
			} => {
				let (x, y, z) = at(offset);
				scaffolding_core::instance::placement::is_face_sturdy(region.block(x, y, z), *face)
			}
			Self::WouldSurvive {
				offset,
				state,
			} => super::vegetation::can_survive(*state, region, at(offset)),
			Self::Replaceable {
				offset,
			} => {
				let (x, y, z) = at(offset);
				super::vegetation::replaceable(region.block(x, y, z))
			}
			Self::HeightRange {
				min,
				max,
			} => min.resolve(region) <= pos.1 && pos.1 <= max.resolve(region),
			Self::AllOf(predicates) => predicates.iter().all(|p| p.test(region, pos)),
			Self::AnyOf(predicates) => predicates.iter().any(|p| p.test(region, pos)),
			Self::Not(predicate) => !predicate.test(region, pos),
			Self::VolumeMatch {
				min,
				max,
				predicate,
			} => (min.0..=max.0).all(|dx| (min.2..=max.2).all(|dz| (min.1..=max.1).all(|dy| predicate.test(region, (pos.0 + dx, pos.1 + dy, pos.2 + dz))))),
		}
	}
}

/// A `VerticalAnchor` of a block predicate, which can also count from the sea level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeightAnchor {
	/// An anchor that resolves in the generation range.
	Anchor(VerticalAnchor),
	/// `relative_to_sea_level`: an offset from the sea level of the generator.
	RelativeToSeaLevel(i32),
}

impl HeightAnchor {
	/// `VerticalAnchor.resolveY` in the `WorldGenerationContext` of the region.
	pub fn resolve(self, region: &Region) -> i32 {
		match self {
			Self::Anchor(anchor) => anchor.resolve(region.context().min_y, region.context().height),
			Self::RelativeToSeaLevel(offset) => region.sea_level() + offset,
		}
	}
}

/// `BlockStateBase.isSolid`.
pub(super) use crate::blocks::fluid::is_solid;
