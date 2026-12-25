//! The vanilla 26.3 feature stage (milestone 16.3): `ChunkGenerator.applyBiomeDecoration` and the
//! world generation region that it writes to.
//!
//! - `ProtoChunk` is a chunk after the terrain stage, with the heightmaps of a vanilla
//!   `ProtoChunk`: the two worldgen heightmaps (`WORLD_SURFACE_WG` and `OCEAN_FLOOR_WG`) stay as
//!   the terrain stage left them, and the four final heightmaps follow each block that a feature
//!   sets.
//! - `Region` is the `WorldGenRegion` of one chunk: the chunk and its 8 neighbors. A feature can
//!   read and write each block of these 9 chunks.
//! - `FeatureStage` decorates chunks as vanilla does, and keeps the chunks that are not finished.
//!   In the order of the requests, a chunk is finished when it and its 8 neighbors are decorated,
//!   because the features of a chunk can write to its neighbors. If the cache removes a chunk
//!   that is needed again while a cached chunk has features of its neighbors, the stage restores
//!   it: it decorates the decorated neighbors of the chunk again in a new local cache. An area
//!   with no cached chunks left generates again as new chunks do. The fixed order (`fixed`) has
//!   its own rules for finished chunks, restores, and the cache.
//! - The workers share the stage. Each decoration and each restore runs with no lock held, on the
//!   9 chunks that the worker took out of the cache. Decorations of areas that do not overlap run
//!   in parallel. A small shared terrain cache (`TERRAIN_CACHE_CHUNKS`) keeps the terrain of the
//!   last chunks, so the restores along the border of an area do not make the same terrain again.
//! - `placement` has the placed features and the placement modifiers (`FeaturePlacer`), and
//!   `sorter` has the order of the features in each step (`FeatureSorter`).
//! - `end` has the End features, and `nether` has the feature lists of the Nether biomes.
//! - `template` has the features that place structure templates: fossils and the templates of
//!   the desert well.
//! - `postprocess` finishes a chunk (`LevelChunk.postProcessGeneration`): the fluid updates and
//!   the shape updates of the blocks that the generation marked.
//!
//! The result of a block where the features of two chunks overlap depends on the order in which
//! the chunks are decorated. In vanilla, this order comes from the requests and the worker
//! threads. `FeatureStage` has two orders (`DecorationOrder`):
//!
//! - `Fixed` (the default, in `fixed`): each chunk has a phase from 0 to 8 (from its X and Z
//!   modulo 3), and of two chunks whose areas overlap, the chunk with the lower phase is always
//!   decorated first. The finished chunks are thus the same for each request order, worker count,
//!   and cache size.
//! - `Requests`: the chunks are decorated in the order of the requests, as vanilla does. The
//!   reference comparison uses it to decorate in the recorded vanilla order (`decorate_chunk`).

pub mod basalt;
pub mod cave;
pub mod dripstone;
pub mod end;
pub mod fungus;
pub mod iceberg;
pub mod lake;
pub mod multiface;
pub mod nether;
#[cfg(test)]
mod nether_tests;
pub mod ore;
pub mod overworld;
pub mod placement;
pub mod postprocess;
pub mod predicate;
mod fixed;
pub mod provider;
pub mod sculk;
pub mod simple;
pub mod sorter;
pub mod template;
pub mod tree;
pub mod vegetation;
pub mod vegetation_patch;

use super::carver::GenerationContext;
use super::random::RandomSource;
use super::random::{Random, WorldgenRandom, XoroshiroRandom};
use super::reference::HeightmapRules;
use super::structure::template::StructureTemplates;
use super::structure::{BoundingBox, StructureStart};
use super::surface::zoom_biome;
use sandstone::protocol::game::world::block_states::AIR;
use scaffolding_core::instance::chunk::{BlockEntity, GeneratedEntity};
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::{Chunk, ChunkPos};
use sorter::FeatureSteps;
use std::collections::{HashMap, HashSet};
use scaffolding_core::instance::generator::{GenerationStage, GenerationStats, GenerationTable, GenerationValue, StageTimer};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

/// The six vanilla heightmap types (`Heightmap.Types`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HeightmapType {
	WorldSurfaceWg,
	WorldSurface,
	OceanFloorWg,
	OceanFloor,
	MotionBlocking,
	MotionBlockingNoLeaves,
}

impl HeightmapType {
	/// The index of a final type in `HeightmapRules::flags`, or `None` for a worldgen type.
	fn final_index(self) -> Option<usize> {
		match self {
			Self::WorldSurface => Some(0),
			Self::OceanFloor => Some(1),
			Self::MotionBlocking => Some(2),
			Self::MotionBlockingNoLeaves => Some(3),
			Self::WorldSurfaceWg | Self::OceanFloorWg => None,
		}
	}

	/// The data pack name (`WORLD_SURFACE_WG`, ...).
	pub fn name(self) -> &'static str {
		match self {
			Self::WorldSurfaceWg => "WORLD_SURFACE_WG",
			Self::WorldSurface => "WORLD_SURFACE",
			Self::OceanFloorWg => "OCEAN_FLOOR_WG",
			Self::OceanFloor => "OCEAN_FLOOR",
			Self::MotionBlocking => "MOTION_BLOCKING",
			Self::MotionBlockingNoLeaves => "MOTION_BLOCKING_NO_LEAVES",
		}
	}
}

/// The heightmap flags of a state (bit `i` is the type `i` of `HeightmapRules::flags`: world
/// surface, ocean floor, motion blocking, and motion blocking without leaves), from a table of
/// all states, made once. The worldgen types use the same rules as `WORLD_SURFACE` and
/// `OCEAN_FLOOR`.
fn heightmap_flags(state: i32) -> u8 {
	fn pack(flags: [bool; 4]) -> u8 {
		flags.iter().enumerate().fold(0, |bits, (i, set)| bits | ((*set as u8) << i))
	}
	static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
	let table = TABLE.get_or_init(|| {
		let rules = HeightmapRules::vanilla();
		let mut table = Vec::new();
		let mut state = 0;
		while scaffolding_core::instance::block::is_valid_state(state) {
			table.push(pack(rules.flags(state)));
			state += 1;
		}
		table
	});
	match usize::try_from(state).ok().and_then(|i| table.get(i)) {
		Some(flags) => *flags,
		None => pack(HeightmapRules::vanilla().flags(state)),
	}
}

/// One heightmap: the first free Y of each column (index `z * 16 + x`), or the bottom of the chunk
/// if no block of the column matches.
type Heights = [i32; 256];

/// A block that vanilla marks for postprocessing (`ChunkAccess.markPosForPostProcessing`). `x`
/// and `z` are local to the chunk, and `y` is the world Y.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostProcessPos {
	pub x: u8,
	pub y: i32,
	pub z: u8,
}

/// A chunk after the terrain stage, and the blocks that the terrain stage marked for
/// postprocessing (the fluids of the aquifers and the surface).
#[derive(Debug, Clone)]
pub struct TerrainChunk {
	pub chunk: Chunk,
	pub post_processing: Vec<PostProcessPos>,
}

impl From<Chunk> for TerrainChunk {
	fn from(chunk: Chunk) -> Self {
		Self {
			chunk,
			post_processing: Vec::new(),
		}
	}
}

/// A chunk after the terrain stage, with its heightmaps (a vanilla `ProtoChunk`), its
/// postprocessing list, and the block entities and entities that the features give it (in the
/// `Chunk`).
#[derive(Clone)]
pub struct ProtoChunk {
	chunk: Chunk,
	/// `WORLD_SURFACE_WG` and `OCEAN_FLOOR_WG` at the end of the terrain stage.
	worldgen: Box<[Heights; 2]>,
	/// The four final heightmaps, or `None` before the first read or write (vanilla primes them
	/// then).
	heights: Option<Box<[Heights; 4]>>,
	/// The postprocessing list of each section (`ProtoChunk.postProcessing`): the packed offsets
	/// (`packOffsetCoordinates`), in the order of the marks. A block can be in a list more than one
	/// time.
	post_processing: Vec<Vec<u16>>,
}

impl ProtoChunk {
	/// A proto chunk from a chunk after the terrain stage.
	pub fn new(chunk: Chunk) -> Self {
		Self::from_terrain(chunk.into())
	}

	/// A proto chunk from a chunk after the terrain stage, with the postprocessing marks of the
	/// terrain stage.
	pub fn from_terrain(terrain: TerrainChunk) -> Self {
		let chunk = terrain.chunk;
		let maps = scan_heights(&chunk, 0b11);
		let worldgen = Box::new([maps[0], maps[1]]);
		let mut proto = Self {
			chunk,
			worldgen,
			heights: None,
			post_processing: Vec::new(),
		};
		for p in terrain.post_processing {
			proto.mark_post_processing(p.x, p.y, p.z);
		}
		proto
	}

	pub fn chunk(&self) -> &Chunk {
		&self.chunk
	}

	pub fn chunk_mut(&mut self) -> &mut Chunk {
		&mut self.chunk
	}

	pub fn into_chunk(self) -> Chunk {
		self.chunk
	}

	/// `markPosForPostProcessing`. A Y outside the chunk does nothing.
	pub fn mark_post_processing(&mut self, x: u8, y: i32, z: u8) {
		if y < self.chunk.min_y() || y >= self.chunk.max_y() {
			return;
		}
		let section = ((y - self.chunk.min_y()) >> 4) as usize;
		if self.post_processing.len() <= section {
			self.post_processing.resize_with(section + 1, Vec::new);
		}
		self.post_processing[section].push((x & 15) as u16 | ((y & 15) as u16) << 4 | ((z & 15) as u16) << 8);
	}

	/// The postprocessing list, in the vanilla order (each section from the bottom, then the order
	/// of the marks).
	pub fn post_processing(&self) -> impl Iterator<Item = PostProcessPos> + '_ {
		let min_y = self.chunk.min_y();
		self.post_processing.iter().enumerate().flat_map(move |(section, list)| {
			list.iter().map(move |packed| PostProcessPos {
				x: (packed & 15) as u8,
				y: min_y + section as i32 * 16 + ((packed >> 4) & 15) as i32,
				z: ((packed >> 8) & 15) as u8,
			})
		})
	}

	/// Clear the postprocessing list (after `LevelChunk.postProcessGeneration`).
	pub fn clear_post_processing(&mut self) {
		self.post_processing.clear();
	}

	/// The block at local `x` and `z` and world `y`, or air outside the chunk.
	pub fn block(&self, x: u8, y: i32, z: u8) -> i32 {
		self.chunk.block(x, y, z).unwrap_or(AIR)
	}

	/// The first free Y of a column (`ChunkAccess.getHeight + 1`).
	pub fn height(&mut self, kind: HeightmapType, x: u8, z: u8) -> i32 {
		let column = z as usize * 16 + x as usize;
		match kind.final_index() {
			Some(i) => self.final_heights()[i][column],
			None => {
				self.worldgen[if kind == HeightmapType::WorldSurfaceWg {
					0
				} else {
					1
				}][column]
			}
		}
	}

	fn final_heights(&mut self) -> &mut [Heights; 4] {
		let chunk = &self.chunk;
		self.heights.get_or_insert_with(|| Box::new(scan_heights(chunk, 0b1111)))
	}

	/// Set a block in the section, with no heightmap update (`LevelChunkSection.setBlockState`, as
	/// the ores do). A Y outside the chunk does nothing.
	pub fn set_block_raw(&mut self, x: u8, y: i32, z: u8, state: i32) {
		if y >= self.chunk.min_y() && y < self.chunk.max_y() {
			self.chunk.set_block(x, y, z, state);
		}
	}

	/// `ProtoChunk.setBlockState`: set a block and update the final heightmaps
	/// (`Heightmap.update`). A Y outside the chunk does nothing.
	pub fn set_block(&mut self, x: u8, y: i32, z: u8, state: i32) {
		if y < self.chunk.min_y() || y >= self.chunk.max_y() {
			return;
		}
		self.chunk.set_block(x, y, z, state);
		let flags = heightmap_flags(state);
		let min_y = self.chunk.min_y();
		let column = z as usize * 16 + x as usize;
		self.final_heights();
		let Some(heights) = self.heights.as_deref_mut() else { return };
		for (i, map) in heights.iter_mut().enumerate() {
			let first_free = map[column];
			if y <= first_free - 2 {
				continue;
			}
			if flags & (1 << i) != 0 {
				if y >= first_free {
					map[column] = y + 1;
				}
			} else if first_free - 1 == y {
				let mut top = min_y;
				for below in (min_y..y).rev() {
					let state = self.chunk.block(x, below, z).unwrap_or(AIR);
					if heightmap_flags(state) & (1 << i) != 0 {
						top = below + 1;
						break;
					}
				}
				map[column] = top;
			}
		}
	}
}

/// The heightmaps of the flag bits in `mask` (bit `i` gives the map `i`), from the blocks.
fn scan_heights(chunk: &Chunk, mask: u8) -> [Heights; 4] {
	let min_y = chunk.min_y();
	let mut maps = [[min_y; 256]; 4];
	for z in 0..16u8 {
		for x in 0..16u8 {
			let column = z as usize * 16 + x as usize;
			let mut left = mask;
			for y in (min_y..chunk.max_y()).rev() {
				if left == 0 {
					break;
				}
				let flags = heightmap_flags(chunk.block(x, y, z).unwrap_or(AIR)) & left;
				for (i, map) in maps.iter_mut().enumerate() {
					if flags & (1 << i) != 0 {
						map[column] = y + 1;
					}
				}
				left &= !flags;
			}
		}
	}
	maps
}

/// The offset on Y of the block that `BlockState.getPostProcessPos` marks when a feature sets
/// `state`: 0 for the mushrooms (`postProcessSelf`), 1 for soul sand and magma
/// (`postProcessAbove`), or `None`.
fn post_process_offset(state: i32) -> Option<i32> {
	static BLOCKS: OnceLock<[Option<usize>; 4]> = OnceLock::new();
	let blocks = BLOCKS.get_or_init(|| {
		["brown_mushroom", "red_mushroom", "soul_sand", "magma_block"].map(|name| scaffolding_core::instance::block::default_state(name).and_then(scaffolding_core::instance::block::block_index))
	});
	let index = scaffolding_core::instance::block::block_index(state)?;
	let at = blocks.iter().position(|b| *b == Some(index))?;
	Some(if at < 2 {
		0
	} else {
		1
	})
}

/// The noise biome of a quart outside the chunks of a region (`getUncachedNoiseBiome`), as a
/// biome ID.
pub type UncachedBiome<'a> = &'a dyn Fn(i32, i32, i32) -> i32;

/// Lava flows fast in a dimension (vanilla `isFastLava`, the environment attribute
/// `fast_lava`): only the Nether.
pub(crate) fn fast_lava(dimension: &DimensionType) -> bool {
	dimension.name == DimensionType::THE_NETHER.name
}

/// The `WorldGenRegion` of one chunk: the chunk and its 8 neighbors.
pub struct Region<'a> {
	center: ChunkPos,
	/// The 9 chunks, in the order Z, then X (index `(dz + 1) * 3 + dx + 1`).
	chunks: Vec<ProtoChunk>,
	seed: i64,
	zoom_seed: i64,
	min_y: i32,
	height: i32,
	context: GenerationContext,
	/// The sea level of the generator (`WorldGenerationContext.seaLevel`).
	sea_level: i32,
	/// The dimension has skylight. Without it, the unlit chunks of the decoration have a raw
	/// brightness of 0.
	has_skylight: bool,
	/// Lava flows fast (vanilla `isFastLava`, the Nether): it flows 4 blocks to find a hole, and
	/// it loses 1 level for each block, not 2.
	fast_lava: bool,
	uncached_biome: UncachedBiome<'a>,
	random: Option<Random>,
	/// The structure templates for the template features, if the generator has them.
	templates: Option<&'a StructureTemplates>,
}

impl Region<'_> {
	/// The structure templates of the generator (`getStructureTemplateManager`), or `None` if it
	/// has no templates.
	pub fn templates(&self) -> Option<&StructureTemplates> {
		self.templates
	}

	pub fn center(&self) -> ChunkPos {
		self.center
	}

	/// The world seed (`WorldGenLevel.getSeed`).
	pub fn seed(&self) -> i64 {
		self.seed
	}

	/// The decoration region's random, separate from the random reseeded for each feature.
	pub(crate) fn random(&mut self) -> &mut Random {
		self.random.get_or_insert_with(|| {
			super::seed::GenerationSeeds::new(self.seed, false)
				.positional("minecraft:worldgen_region_random")
				.at(self.center.x << 4, 0, self.center.z << 4)
		})
	}

	/// The bottom Y of the dimension.
	pub fn min_y(&self) -> i32 {
		self.min_y
	}

	/// The height of the dimension.
	pub fn height(&self) -> i32 {
		self.height
	}

	/// The `WorldGenerationContext` of the generator in this dimension.
	pub fn context(&self) -> &GenerationContext {
		&self.context
	}

	/// The sea level of the generator (`WorldGenerationContext.seaLevel`).
	pub fn sea_level(&self) -> i32 {
		self.sea_level
	}

	/// The dimension has skylight.
	pub fn has_skylight(&self) -> bool {
		self.has_skylight
	}

	fn index(&self, x: i32, z: i32) -> Option<usize> {
		let dx = (x >> 4) - self.center.x + 1;
		let dz = (z >> 4) - self.center.z + 1;
		((0..3).contains(&dx) && (0..3).contains(&dz)).then_some((dz * 3 + dx) as usize)
	}

	/// `getBlockState`. A block outside the 9 chunks is air.
	pub fn block(&self, x: i32, y: i32, z: i32) -> i32 {
		match self.index(x, z) {
			Some(i) => self.chunks[i].block((x & 15) as u8, y, (z & 15) as u8),
			None => AIR,
		}
	}

	/// `isEmptyBlock`: the block is air.
	pub fn is_empty(&self, x: i32, y: i32, z: i32) -> bool {
		scaffolding_core::instance::block::is_air(self.block(x, y, z))
	}

	/// `setBlock`. A block outside the 9 chunks (`ensureCanWrite`) or outside the dimension is not
	/// set, and the result is false.
	///
	/// As `WorldGenRegion.setBlock`, a block with a block entity gets a new empty block entity, a
	/// block with no block entity loses the old one, and the block that `getPostProcessPos` gives
	/// (a mushroom itself, the block above soul sand or magma) is marked for postprocessing.
	pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: i32) -> bool {
		if !self.set_block_known_shape(x, y, z, state) {
			return false;
		}
		if let Some(dy) = post_process_offset(state) {
			self.mark_post_processing(x, y + dy, z);
		}
		true
	}

	/// `setBlock` with the flag `UPDATE_KNOWN_SHAPE` (16): no postprocessing mark.
	pub fn set_block_known_shape(&mut self, x: i32, y: i32, z: i32, state: i32) -> bool {
		let Some(i) = self.index(x, z) else { return false };
		if y < self.min_y || y >= self.min_y + self.height {
			return false;
		}
		let (lx, lz) = ((x & 15) as u8, (z & 15) as u8);
		let proto = &mut self.chunks[i];
		proto.set_block(lx, y, lz, state);
		if let Some(entity) = super::block_entity::default_block_entity(state) {
			// Vanilla keeps a block entity that a feature already loaded (`setBlockEntityNbt` does
			// nothing then), for example a chest of a template that becomes waterlogged.
			let loaded = proto.chunk.block_entity(lx, y, lz).is_some_and(|old| old.kind_id() == entity.kind_id());
			if !loaded {
				proto.chunk.set_block_entity(lx, y, lz, entity);
			}
		} else {
			proto.chunk.remove_block_entity(lx, y, lz);
		}
		true
	}

	/// `markPosForPostProcessing` of the chunk of a block. A block outside the 9 chunks is not
	/// marked.
	pub fn mark_post_processing(&mut self, x: i32, y: i32, z: i32) {
		if let Some(i) = self.index(x, z) {
			self.chunks[i].mark_post_processing((x & 15) as u8, y, (z & 15) as u8);
		}
	}

	/// Vanilla `Feature.markAboveForPostProcessing`: mark the 2 blocks above a block, and stop at
	/// the first air block.
	pub fn mark_above_for_post_processing(&mut self, x: i32, y: i32, z: i32) {
		for dy in 1..=2 {
			if scaffolding_core::instance::block::is_air(self.block(x, y + dy, z)) {
				return;
			}
			self.mark_post_processing(x, y + dy, z);
		}
	}

	/// The block entity at a block, if its chunk is in the region.
	pub fn block_entity_mut(&mut self, x: i32, y: i32, z: i32) -> Option<&mut BlockEntity> {
		let i = self.index(x, z)?;
		self.chunks[i].chunk.block_entity_mut((x & 15) as u8, y, (z & 15) as u8)
	}

	/// Set the block entity at a block. A block outside the 9 chunks is not set.
	pub fn set_block_entity(&mut self, x: i32, y: i32, z: i32, entity: BlockEntity) {
		if let Some(i) = self.index(x, z) {
			self.chunks[i].chunk.set_block_entity((x & 15) as u8, y, (z & 15) as u8, entity);
		}
	}

	/// Set the loot table of the container at a block (`RandomizableContainer.setBlockEntityLootTable`):
	/// the seed is the next long of `random`. The seed is drawn also if the block has no block
	/// entity.
	pub fn set_loot_table(&mut self, x: i32, y: i32, z: i32, random: &mut impl RandomSource, table: &str) {
		let seed = random.next_long();
		if let Some(entity) = self.block_entity_mut(x, y, z) {
			super::block_entity::add_loot(&mut entity.data, table, seed);
		}
	}

	/// `SpawnerBlockEntity.setEntityId`: the spawner at a block spawns one entity type. It draws
	/// nothing from the random.
	pub fn set_spawner_entity(&mut self, x: i32, y: i32, z: i32, entity: &str) {
		if let Some(block_entity) = self.block_entity_mut(x, y, z) {
			block_entity.data = super::block_entity::spawner_data(entity);
		}
	}

	/// Add an entity by its type key (`minecraft:drowned`) at an exact position. A mob of a
	/// structure gets `PersistenceRequired`. An unknown key adds nothing.
	pub fn add_entity_of(&mut self, id: &str, x: f64, y: f64, z: f64, persistent: bool) {
		let Some(kind) = scaffolding_core::EntityType::from_name(id) else {
			log::debug!("the generated entity {id} has no entity type");
			return;
		};
		let mut entity = GeneratedEntity::new(kind, scaffolding_core::Vec3::new(x, y, z));
		if persistent {
			entity.data.add("PersistenceRequired", sandstone::protocol_types::datatypes::nbt::NbtTag::Byte(1));
		}
		self.add_entity(entity);
	}

	/// `addFreshEntity`: the entity goes into the chunk of its block position, if that chunk is in
	/// the region.
	pub fn add_entity(&mut self, entity: GeneratedEntity) {
		let (x, z) = (entity.position.x.floor() as i32, entity.position.z.floor() as i32);
		if let Some(i) = self.index(x, z) {
			self.chunks[i].chunk.add_generated_entity(entity);
		}
	}

	/// `ensureCanWrite` for the column: the block is in one of the 9 chunks.
	pub fn can_write(&self, x: i32, z: i32) -> bool {
		self.index(x, z).is_some()
	}

	/// Set a block with no heightmap update (`LevelChunkSection.setBlockState`), as the ores do.
	pub fn set_block_raw(&mut self, x: i32, y: i32, z: i32, state: i32) {
		if let Some(i) = self.index(x, z) {
			self.chunks[i].set_block_raw((x & 15) as u8, y, (z & 15) as u8, state);
		}
	}

	/// `getHeight(type, x, z)`: the first free Y of the column. A column outside the 9 chunks
	/// gives the bottom of the dimension.
	pub fn height_at(&mut self, kind: HeightmapType, x: i32, z: i32) -> i32 {
		match self.index(x, z) {
			Some(i) => self.chunks[i].height(kind, (x & 15) as u8, (z & 15) as u8),
			None => self.min_y,
		}
	}

	/// `ChunkAccess.getNoiseBiome` of the chunk of a quart (the Y is clamped to the chunk), or the
	/// uncached biome outside the 9 chunks.
	pub fn noise_biome(&self, quart_x: i32, quart_y: i32, quart_z: i32) -> i32 {
		let Some(i) = self.index(quart_x << 2, quart_z << 2) else {
			return (self.uncached_biome)(quart_x, quart_y, quart_z);
		};
		let min_quart_y = self.min_y >> 2;
		let max_quart_y = min_quart_y + (self.height >> 2) - 1;
		let y = quart_y.clamp(min_quart_y, max_quart_y) << 2;
		self.chunks[i].chunk.biome(((quart_x & 3) << 2) as u8, y, ((quart_z & 3) << 2) as u8).unwrap_or(0)
	}

	/// `getBiome`: the biome ID at a block, with the fiddled zoom of `BiomeManager`.
	pub fn biome(&self, x: i32, y: i32, z: i32) -> i32 {
		zoom_biome(self.zoom_seed, x, y, z, |qx, qy, qz| self.noise_biome(qx, qy, qz))
	}
}

/// The generator side of the feature stage: the chunks after the terrain stage and the biomes.
/// The fixed order makes terrain and decorates chunks on more than one thread, so a source must
/// be `Sync`.
pub trait TerrainSource: Sync {
	/// A chunk after the terrain stage, with its biomes and its postprocessing marks.
	fn terrain(&self, pos: ChunkPos) -> TerrainChunk;

	/// The noise biome of a quart from the biome source, as a biome ID.
	fn uncached_noise_biome(&self, quart_x: i32, quart_y: i32, quart_z: i32) -> i32;

	/// The structure starts that reference a chunk (`startsForStructure` of each structure), in
	/// the order of the structure registry. A generator with no structures gives none.
	fn structure_starts(&self, _pos: ChunkPos) -> Vec<StructureStart> {
		Vec::new()
	}

	/// The structure templates for the template features (fossils and desert wells). A generator
	/// with no templates gives `None`, and these features place nothing.
	fn structure_templates(&self) -> Option<&StructureTemplates> {
		None
	}
}

/// The most chunks that a `FeatureStage` keeps. It removes the least recently used chunks first.
/// With `DecorationOrder::Fixed`, the first area of a view distance of 12 decorates about 1300
/// chunks and uses about 1500 chunks. A smaller cache removes chunks that are needed again, and
/// the stage must make them again (`work_of_a_flight` in `fixed`).
pub const FEATURE_CACHE_CHUNKS: usize = 2048;

/// The most terrain chunks that a `FeatureStage` keeps for restores and for overlapping requests.
/// It removes the least recently used terrain first. A restore needs the terrain of up to 25
/// chunks, and the restores along the border of an area share most of these chunks. Terrain that
/// a request still holds (such as the terrain of a cascade in the fixed order) is not removed, so
/// the cache can have more chunks while such a request runs.
pub const TERRAIN_CACHE_CHUNKS: usize = 128;

/// The order in which a `FeatureStage` decorates the chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DecorationOrder {
	/// A fixed order from the chunk positions: the finished chunks do not depend on the order of
	/// the requests or on the number of workers.
	#[default]
	Fixed,
	/// The order of the requests, as in vanilla: a chunk is decorated when the first request
	/// needs it. `decorate_chunk` can set the order of an area before the requests.
	Requests,
}

/// The feature stage of one dimension: the vanilla decoration of each chunk, and the chunks that
/// are not finished yet.
///
/// More than one worker can use the stage at the same time. A worker takes the 9 chunks of a
/// decoration out of the cache and marks them busy, then it decorates them with no lock held.
/// Decorations of areas that do not overlap run in parallel. A worker that needs a busy chunk
/// waits until the chunk is put back.
pub struct FeatureStage {
	seed: i64,
	zoom_seed: i64,
	dimension: DimensionType,
	context: GenerationContext,
	steps: &'static FeatureSteps,
	cache: Mutex<FeatureCache>,
	/// Signals that a worker put busy chunks back (`FeatureCache::busy`).
	released: Condvar,
	/// The terrain of the last chunks, shared by all workers.
	terrain: Mutex<TerrainCache>,
	/// The most chunks in the cache (`FEATURE_CACHE_CHUNKS`).
	capacity: usize,
	order: DecorationOrder,
	/// The helper threads that run now (`parallel_for`), for all workers together.
	helpers: AtomicUsize,
	/// The most helper threads at the same time (`set_helper_threads`).
	max_helpers: usize,
	/// The measurements of the stage, for the timings report.
	timings: FeatureTimings,
}

/// The measurements of a `FeatureStage` (`FeatureStage::generation_stats`).
#[derive(Default)]
struct FeatureTimings {
	/// `generate`: one finished chunk, with all the work that it waits for.
	generate: StageTimer,
	terrain: StageTimer,
	decorate: StageTimer,
	structure_starts: StageTimer,
	postprocess: StageTimer,
	/// The time that a worker waited for chunks that another worker had taken (`wait_free`).
	wait_busy: StageTimer,
	/// The decorations in a local cache: work that the stage did before and does again,
	/// because the cache removed a chunk that it needed again.
	restores: AtomicU64,
	cascades: AtomicU64,
	cascade_chunks: AtomicU64,
	largest_cascade: AtomicU64,
	helper_threads: AtomicU64,
	evicted: AtomicU64,
	forgotten: AtomicU64,
	/// The time of each placed feature, by step and index (`FeatureSteps::feature`).
	features: Vec<Vec<StageTimer>>,
	/// The time of the pieces of each structure in the decorations.
	structures: Mutex<HashMap<&'static str, Arc<StageTimer>>>,
}

/// The most rows of each table of the timings report.
const TABLE_ROWS: usize = 60;

impl FeatureTimings {
	fn new(steps: &FeatureSteps) -> Self {
		Self {
			features: (0..steps.step_count()).map(|step| (0..steps.features_in_step(step)).map(|_| StageTimer::new()).collect()).collect(),
			..Self::default()
		}
	}

	fn structure(&self, name: &'static str) -> Arc<StageTimer> {
		self.structures.lock().unwrap_or_else(|e| e.into_inner()).entry(name).or_default().clone()
	}

	fn reset(&self) {
		for timer in [&self.generate, &self.terrain, &self.decorate, &self.structure_starts, &self.postprocess, &self.wait_busy] {
			timer.reset();
		}
		self.features.iter().flatten().for_each(StageTimer::reset);
		self.structures.lock().unwrap_or_else(|e| e.into_inner()).clear();
		for counter in [&self.restores, &self.cascades, &self.cascade_chunks, &self.largest_cascade, &self.helper_threads, &self.evicted, &self.forgotten] {
			counter.store(0, Ordering::Relaxed);
		}
	}
}

/// Helper threads that `FeatureStage::parallel_for` reserved. The drop gives them back, also if a
/// helper panics.
struct HelperSlots<'a> {
	count: &'a AtomicUsize,
	reserved: usize,
}

impl Drop for HelperSlots<'_> {
	fn drop(&mut self) {
		self.count.fetch_sub(self.reserved, Ordering::AcqRel);
	}
}

#[derive(Default)]
struct FeatureCache {
	chunks: HashMap<ChunkPos, CachedChunk>,
	/// The chunks that a worker took out of `chunks` to decorate, restore, or finish. No other
	/// worker uses them until they are put back.
	busy: HashSet<ChunkPos>,
	/// The chunks that were decorated, or that a worker is decorating. A decorated chunk is never
	/// decorated again.
	decorated: HashSet<ChunkPos>,
	/// The last use stamp (`CachedChunk::used`).
	clock: u64,
}

impl FeatureCache {
	/// Put a chunk into the cache, as the most recently used chunk.
	fn insert(&mut self, pos: ChunkPos, mut chunk: CachedChunk) {
		self.clock += 1;
		chunk.used = self.clock;
		self.chunks.insert(pos, chunk);
	}

	/// Take the chunks of `area` out of the cache and mark them busy. No chunk of `area` can be
	/// busy. A chunk that is not in the cache gets the list of its decorated neighbors, which
	/// restore it (`FeatureStage::make`).
	fn claim(&mut self, area: &[ChunkPos]) -> Vec<Claimed> {
		area.iter()
			.map(|pos| {
				self.busy.insert(*pos);
				match self.chunks.remove(pos) {
					Some(cached) => Claimed::Cached(cached),
					None => Claimed::Make(neighbors(*pos).filter(|n| self.decorated.contains(n)).collect()),
				}
			})
			.collect()
	}
}

/// A chunk that a worker took out of the cache.
enum Claimed {
	Cached(CachedChunk),
	/// The chunk was not in the cache. The worker makes it from its terrain and the features of
	/// these decorated neighbors, in the fixed order (a restore if the list is not empty).
	Make(Vec<ChunkPos>),
}

/// The busy chunks of one worker. `release` puts them back. If the worker panics, the drop
/// releases them, and the chunks that were taken are restored when they are needed again.
struct Busy<'a> {
	stage: &'a FeatureStage,
	area: Vec<ChunkPos>,
}

impl Busy<'_> {
	/// Mark the chunks as not busy and wake the waiting workers.
	fn release(mut self, cache: &mut FeatureCache) {
		for pos in self.area.drain(..) {
			cache.busy.remove(&pos);
		}
		self.stage.released.notify_all();
	}
}

impl Drop for Busy<'_> {
	fn drop(&mut self) {
		if self.area.is_empty() {
			return;
		}
		let mut cache = self.stage.lock();
		for pos in self.area.drain(..) {
			cache.busy.remove(&pos);
		}
		drop(cache);
		self.stage.released.notify_all();
	}
}

struct CachedChunk {
	proto: ProtoChunk,
	/// The chunk and its 8 neighbors are decorated, so no feature changes it again.
	finished: bool,
	/// The stamp of the last time that the stage put the chunk into the cache.
	used: u64,
}

/// The terrain of a chunk, made once by the first worker that needs it.
type SharedTerrain = Arc<OnceLock<TerrainChunk>>;

/// The terrain of the last `TERRAIN_CACHE_CHUNKS` chunks.
#[derive(Default)]
struct TerrainCache {
	/// The terrain and the stamp of its last use.
	chunks: HashMap<ChunkPos, (SharedTerrain, u64)>,
	clock: u64,
}

impl FeatureStage {
	/// The feature stage of a dimension with this world seed. `context` is the
	/// `WorldGenerationContext` of the generator, and `steps` the features of the biomes.
	pub fn new(seed: i64, dimension: DimensionType, context: GenerationContext, steps: &'static FeatureSteps) -> Self {
		Self {
			seed,
			zoom_seed: super::seed::obfuscate_seed(seed),
			dimension,
			context,
			steps,
			cache: Mutex::new(FeatureCache::default()),
			released: Condvar::new(),
			terrain: Mutex::new(TerrainCache::default()),
			capacity: FEATURE_CACHE_CHUNKS,
			order: DecorationOrder::default(),
			helpers: AtomicUsize::new(0),
			max_helpers: std::thread::available_parallelism().map_or(0, |n| n.get()),
			timings: FeatureTimings::new(steps),
		}
	}

	/// The measurements of the stage since the last reset, and its cache sizes now.
	pub fn generation_stats(&self) -> GenerationStats {
		let t = &self.timings;
		let count = |c: &AtomicU64| c.load(Ordering::Relaxed);
		let (cached, decorated, busy) = {
			let cache = self.lock();
			(cache.chunks.len(), cache.decorated.len(), cache.busy.len())
		};
		let terrain_cached = self.terrain.lock().unwrap_or_else(|e| e.into_inner()).chunks.len();
		GenerationStats {
			stages: vec![
				t.generate.stage("Finished chunk", "One generate call of a chunk worker: the chunk and all the work that it waits for (terrain, decorations, postprocessing)."),
				t.terrain.stage("Terrain", "The terrain of one chunk: biomes, noise, surface and carvers, with the structure references."),
				t.decorate.stage("Decoration", "applyBiomeDecoration of one chunk: the structure pieces and the features in its 3 x 3 area."),
				t.structure_starts.stage("Structure starts (decoration)", "The structure starts that reference a chunk, before its decoration."),
				t.postprocess.stage("Postprocessing", "The fluid and shape updates of a finished chunk."),
				t.wait_busy.stage("Wait for busy chunks", "A worker waited for chunks that another worker was decorating or finishing."),
			],
			counters: vec![
				GenerationValue::new("Restored decorations", "Decorations made again in a local cache, because the feature cache removed a chunk that was needed again.", count(&t.restores)),
				GenerationValue::new("Cascades", "Groups of decorations that a request started (the chunks that must be decorated first in the fixed order).", count(&t.cascades)),
				GenerationValue::new("Cascade chunks", "The chunks that all cascades decorated.", count(&t.cascade_chunks)),
				GenerationValue::new("Largest cascade", "The most chunks in one cascade.", count(&t.largest_cascade)),
				GenerationValue::new("Helper threads", "The decoration helper threads that were started.", count(&t.helper_threads)),
				GenerationValue::new("Evicted chunks", "Chunks that the feature cache removed.", count(&t.evicted)),
				GenerationValue::new("Forgotten decorations", "Decorated chunks that the cache forgot. They are decorated again if they are needed.", count(&t.forgotten)),
			],
			tables: self.tables(),
			gauges: vec![
				GenerationValue::new("Feature cache chunks", "The chunks in the feature cache now.", cached as u64),
				GenerationValue::new("Feature cache capacity", "The most chunks in the feature cache.", self.capacity as u64),
				GenerationValue::new("Decorated chunks", "The chunks that the stage records as decorated now.", decorated as u64),
				GenerationValue::new("Busy chunks", "The chunks that workers have taken out of the cache now.", busy as u64),
				GenerationValue::new("Terrain cache chunks", "The chunks in the shared terrain cache now.", terrain_cached as u64),
				GenerationValue::new("Helper threads running", "The decoration helper threads that run now.", self.helpers.load(Ordering::Relaxed) as u64),
			],
		}
	}

	/// Clear the measurements of `generation_stats`.
	pub fn reset_generation_stats(&self) {
		self.timings.reset();
	}

	/// The tables of the features and the structure pieces, most total time first.
	fn tables(&self) -> Vec<GenerationTable> {
		let sorted = |mut rows: Vec<GenerationStage>| {
			rows.retain(|r| r.calls > 0);
			rows.sort_by(|a, b| b.total.cmp(&a.total));
			rows.truncate(TABLE_ROWS);
			rows
		};
		let features = self
			.timings
			.features
			.iter()
			.enumerate()
			.flat_map(|(step, timers)| timers.iter().enumerate().filter_map(move |(index, timer)| Some((self.steps.feature(step, index)?, timer))))
			.map(|(feature, timer)| timer.stage(feature.key, "One placed feature (all its placements) in one decoration."))
			.collect();
		let structures = self
			.timings
			.structures
			.lock()
			.unwrap_or_else(|e| e.into_inner())
			.iter()
			.map(|(name, timer)| timer.stage(name, "The pieces of one structure start in one decoration."))
			.collect();
		vec![
			GenerationTable {
				name: "Features",
				description: "The time of each placed feature in the decorations.",
				rows: sorted(features),
			},
			GenerationTable {
				name: "Structure pieces",
				description: "The time to place the pieces of each structure in the decorations.",
				rows: sorted(structures),
			},
		]
	}

	/// Use at most `threads` helper threads at the same time, for all workers together. The fixed
	/// order uses them to make the terrain of a cascade and to decorate the chunks of one phase in
	/// parallel. With 0, each worker does its cascade alone. The default is the number of CPUs. The
	/// finished chunks do not depend on this value.
	pub fn set_helper_threads(&mut self, threads: usize) {
		self.max_helpers = threads;
	}

	/// Run `work` for each item, on this thread and on the helper threads that are free. The items
	/// can run in any order and at the same time.
	fn parallel_for<T: Sync>(&self, items: &[T], work: impl Fn(&T) + Sync) {
		let slots = HelperSlots {
			count: &self.helpers,
			reserved: self.reserve_helpers(items.len().saturating_sub(1)),
		};
		if slots.reserved == 0 {
			items.iter().for_each(work);
			return;
		}
		let next = AtomicUsize::new(0);
		let run = || {
			while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
				work(item);
			}
		};
		std::thread::scope(|scope| {
			for _ in 0..slots.reserved {
				// If the system cannot make a thread, the threads that run do the work.
				if std::thread::Builder::new().name("decoration helper".into()).spawn_scoped(scope, &run).is_err() {
					break;
				}
				self.timings.helper_threads.fetch_add(1, Ordering::Relaxed);
			}
			run();
		});
		drop(slots);
	}

	/// Reserve up to `wanted` helper threads, as many as are free.
	fn reserve_helpers(&self, wanted: usize) -> usize {
		let mut current = self.helpers.load(Ordering::Acquire);
		loop {
			let reserved = wanted.min(self.max_helpers.saturating_sub(current));
			if reserved == 0 {
				return 0;
			}
			match self.helpers.compare_exchange_weak(current, current + reserved, Ordering::AcqRel, Ordering::Acquire) {
				Ok(_) => return reserved,
				Err(now) => current = now,
			}
		}
	}

	/// Set the decoration order. Set it before the first chunk: the chunks that are already
	/// decorated keep the features of the old order.
	pub fn set_decoration_order(&mut self, order: DecorationOrder) {
		self.order = order;
	}

	/// The decoration order.
	pub fn decoration_order(&self) -> DecorationOrder {
		self.order
	}

	/// Keep at most `capacity` chunks in the cache (at least 25, the chunks that one decoration
	/// and its neighbors need).
	pub fn set_cache_capacity(&mut self, capacity: usize) {
		self.capacity = capacity.max(25);
	}

	/// The number of chunks in the cache.
	pub fn cached_chunks(&self) -> usize {
		self.lock().chunks.len()
	}

	/// The number of chunks that the stage records as decorated.
	#[cfg(test)]
	pub(crate) fn decorated_chunks(&self) -> usize {
		self.lock().decorated.len()
	}

	/// The chunk is decorated, or a worker is decorating it.
	#[cfg(test)]
	pub(crate) fn is_decorated(&self, pos: ChunkPos) -> bool {
		self.lock().decorated.contains(&pos)
	}

	fn lock(&self) -> MutexGuard<'_, FeatureCache> {
		self.cache.lock().unwrap_or_else(|e| e.into_inner())
	}

	/// Wait until no chunk of `area` is busy.
	fn wait_free<'a>(&'a self, mut cache: MutexGuard<'a, FeatureCache>, area: &[ChunkPos]) -> MutexGuard<'a, FeatureCache> {
		if !area.iter().any(|p| cache.busy.contains(p)) {
			return cache;
		}
		let start = Instant::now();
		while area.iter().any(|p| cache.busy.contains(p)) {
			cache = self.released.wait(cache).unwrap_or_else(|e| e.into_inner());
		}
		self.timings.wait_busy.record(start.elapsed());
		cache
	}

	/// Generate the finished chunk at `pos` into `out`: the terrain of the chunk and the features
	/// of the chunk and of its 8 neighbors.
	pub fn generate(&self, source: &dyn TerrainSource, pos: ChunkPos, out: &mut Chunk) {
		let start = Instant::now();
		match self.order {
			DecorationOrder::Fixed => self.generate_fixed(source, pos, out),
			DecorationOrder::Requests => self.generate_requests(source, pos, out),
		}
		self.timings.generate.record(start.elapsed());
	}

	/// `generate` in the order of the requests.
	fn generate_requests(&self, source: &dyn TerrainSource, pos: ChunkPos, out: &mut Chunk) {
		let prefetched = {
			let cache = self.lock();
			if let Some(cached) = cache.chunks.get(&pos).filter(|c| c.finished) {
				out.copy_from(cached.proto.chunk());
				return;
			}
			let mut needed: HashSet<_> = neighbors(pos)
				.filter(|n| !cache.decorated.contains(n))
				.flat_map(neighbors)
				.filter(|n| !cache.chunks.contains_key(n) && !cache.busy.contains(n))
				.collect();
			drop(cache);
			// Build the requested column first. Other workers with overlapping neighborhoods
			// can build their own columns before waiting for shared terrain.
			let first = needed.remove(&pos).then_some(pos);
			first.into_iter().chain(needed).map(|n| (n, self.terrain_handle(n))).collect::<Vec<_>>()
		};
		for (pos, chunk) in &prefetched {
			chunk.get_or_init(|| self.timings.terrain.time(|| source.terrain(*pos)));
		}
		let prefetched: HashMap<ChunkPos, SharedTerrain> = prefetched.into_iter().collect();

		loop {
			for n in neighbors(pos) {
				self.decorate_shared(source, n, &prefetched);
			}
			let area: Vec<ChunkPos> = neighbors(pos).collect();
			let mut cache = self.wait_free(self.lock(), &area);
			if let Some(cached) = cache.chunks.get(&pos).filter(|c| c.finished) {
				out.copy_from(cached.proto.chunk());
				return;
			}
			// Another worker can evict a neighbor's area while this worker waits, and the stage
			// then forgets that the neighbor was decorated. Decorate it again first.
			if !neighbors(pos).all(|n| cache.decorated.contains(&n)) {
				continue;
			}
			// The postprocessing reads the neighbors, so the worker takes the whole area.
			let claimed = cache.claim(&area);
			drop(cache);
			let busy = Busy {
				stage: self,
				area: area.clone(),
			};
			let mut finished = Vec::with_capacity(9);
			let protos = claimed
				.into_iter()
				.zip(&area)
				.map(|(claimed, p)| {
					let cached = match claimed {
						Claimed::Cached(cached) => cached,
						Claimed::Make(restore) => self.make(source, *p, &restore, &prefetched),
					};
					finished.push(cached.finished);
					cached.proto
				})
				.collect();
			let mut protos = self.finish(source, pos, protos);
			let center = &mut protos[4];
			out.copy_from(center.chunk());
			finished[4] = true;
			let mut cache = self.lock();
			for ((p, proto), finished) in area.iter().zip(protos).zip(finished) {
				cache.insert(
					*p,
					CachedChunk {
						proto,
						finished,
						used: 0,
					},
				);
			}
			busy.release(&mut cache);
			self.evict(&mut cache);
			return;
		}
	}

	/// Decorate one chunk (`applyBiomeDecoration`) if it is not decorated yet, with no request to
	/// finish a chunk. With `DecorationOrder::Requests`, a caller can decorate the chunks of an
	/// area in its own order first, and then `generate` finishes them. With
	/// `DecorationOrder::Fixed`, the stage first decorates the chunks that come before this chunk
	/// in the fixed order.
	pub fn decorate_chunk(&self, source: &dyn TerrainSource, pos: ChunkPos) {
		match self.order {
			DecorationOrder::Fixed => self.ensure_decorated(source, pos),
			DecorationOrder::Requests => self.decorate_shared(source, pos, &HashMap::new()),
		}
	}

	/// Finish the center chunk of `protos` (the chunk and its 8 neighbors in the order of
	/// `neighbors`): `LevelChunk.postProcessGeneration`. Only the center chunk changes.
	fn finish(&self, source: &dyn TerrainSource, pos: ChunkPos, protos: Vec<ProtoChunk>) -> Vec<ProtoChunk> {
		let uncached = |qx, qy, qz| source.uncached_noise_biome(qx, qy, qz);
		let mut region = Region {
			center: pos,
			chunks: protos,
			seed: self.seed,
			zoom_seed: self.zoom_seed,
			min_y: self.dimension.min_y,
			height: self.dimension.height,
			context: self.context,
			sea_level: self.dimension.sea_level,
			has_skylight: self.dimension.has_skylight,
			fast_lava: fast_lava(&self.dimension),
			uncached_biome: &uncached,
			random: None,
			templates: source.structure_templates(),
		};
		self.timings.postprocess.time(|| postprocess::post_process(&mut region));
		region.chunks
	}

	/// Decorate one chunk of the shared cache (`applyBiomeDecoration`), if no worker did. The 9
	/// chunks of its area are busy while the decoration runs with no lock held.
	fn decorate_shared(&self, source: &dyn TerrainSource, pos: ChunkPos, prefetched: &HashMap<ChunkPos, SharedTerrain>) {
		let area: Vec<ChunkPos> = neighbors(pos).collect();
		let mut cache = self.lock();
		if cache.decorated.contains(&pos) {
			return;
		}
		cache = self.wait_free(cache, &area);
		if cache.decorated.contains(&pos) {
			return;
		}
		// The restore lists do not have `pos`: its features come from this decoration.
		let claimed = cache.claim(&area);
		cache.decorated.insert(pos);
		drop(cache);
		let busy = Busy {
			stage: self,
			area: area.clone(),
		};

		let mut finished = Vec::with_capacity(9);
		let protos = claimed
			.into_iter()
			.zip(&area)
			.map(|(claimed, p)| {
				let cached = match claimed {
					Claimed::Cached(cached) => cached,
					Claimed::Make(restore) => self.make(source, *p, &restore, prefetched),
				};
				finished.push(cached.finished);
				cached.proto
			})
			.collect();
		let protos = self.decorate(source, pos, protos);

		let mut cache = self.lock();
		for ((p, proto), finished) in area.iter().zip(protos).zip(finished) {
			cache.insert(
				*p,
				CachedChunk {
					proto,
					finished,
					used: 0,
				},
			);
		}
		busy.release(&mut cache);
	}

	/// Make a chunk that is not in the cache: its terrain, then the features of its decorated
	/// neighbors in `restore`. If the cache removed the chunk after these neighbors were
	/// decorated, this restores it: the neighbors are decorated again in a new local cache, in the
	/// fixed order, and the chunk is taken from there. The other chunks of the local cache are not
	/// kept. This runs with no lock held.
	fn make(&self, source: &dyn TerrainSource, pos: ChunkPos, restore: &[ChunkPos], prefetched: &HashMap<ChunkPos, SharedTerrain>) -> CachedChunk {
		let mut local: HashMap<ChunkPos, ProtoChunk> = HashMap::new();
		for &n in restore {
			let protos = neighbors(n)
				.map(|p| local.remove(&p).unwrap_or_else(|| ProtoChunk::from_terrain(self.terrain(source, p, prefetched))))
				.collect();
			self.timings.restores.fetch_add(1, Ordering::Relaxed);
			let protos = self.decorate(source, n, protos);
			local.extend(neighbors(n).zip(protos));
		}
		let proto = match local.remove(&pos) {
			Some(proto) => proto,
			None => ProtoChunk::from_terrain(self.terrain(source, pos, prefetched)),
		};
		CachedChunk {
			proto,
			finished: false,
			used: 0,
		}
	}

	/// The shared terrain of a chunk, as the most recently used terrain. The terrain is not made
	/// here.
	fn terrain_handle(&self, pos: ChunkPos) -> SharedTerrain {
		let mut cache = self.terrain.lock().unwrap_or_else(|e| e.into_inner());
		cache.clock += 1;
		let clock = cache.clock;
		let entry = cache.chunks.entry(pos).or_default();
		entry.1 = clock;
		let handle = entry.0.clone();
		if cache.chunks.len() > TERRAIN_CACHE_CHUNKS {
			// Remove only the terrain that no request holds, so that two requests that need the
			// same terrain at the same time share it.
			let mut free: Vec<(u64, ChunkPos)> = cache.chunks.iter().filter(|(_, (terrain, _))| Arc::strong_count(terrain) == 1).map(|(p, (_, used))| (*used, *p)).collect();
			let excess = (cache.chunks.len() - TERRAIN_CACHE_CHUNKS).min(free.len());
			if excess > 0 {
				free.select_nth_unstable(excess - 1);
				for (_, p) in &free[..excess] {
					cache.chunks.remove(p);
				}
			}
		}
		handle
	}

	/// The terrain of a chunk: from the terrain that this request prefetched, else from the shared
	/// terrain cache. The first worker that needs it makes it.
	fn terrain(&self, source: &dyn TerrainSource, pos: ChunkPos, prefetched: &HashMap<ChunkPos, SharedTerrain>) -> TerrainChunk {
		let handle = prefetched.get(&pos).cloned().unwrap_or_else(|| self.terrain_handle(pos));
		handle.get_or_init(|| self.timings.terrain.time(|| source.terrain(pos))).clone()
	}

	/// Remove the least recently used chunks until the cache has `capacity` chunks. The chunks of
	/// the last decorations are the most recently used, so they stay.
	///
	/// Then forget each decorated chunk that has no chunk of its 3 x 3 area in the cache: no
	/// cached chunk has its features, so its area generates again as new chunks do. If the
	/// stage kept these chunks in `decorated`, each chunk of an area that the player comes
	/// back to would be restored (`make`), and a restore decorates up to 8 chunks again. A busy
	/// chunk counts as cached, because its worker puts it back.
	///
	/// The chunks at the sides of a path through the world are not finished, and they are not
	/// used again. If the stage kept the chunks that are not finished, these chunks would fill
	/// the cache, and their decorated neighbors would be restored each time.
	fn evict(&self, cache: &mut FeatureCache) {
		if cache.chunks.len() <= self.capacity {
			return;
		}
		let FeatureCache {
			chunks,
			decorated,
			busy,
			..
		} = cache;
		let mut by_use: Vec<(u64, ChunkPos)> = chunks.iter().map(|(pos, c)| (c.used, *pos)).collect();
		let excess = chunks.len() - self.capacity;
		by_use.select_nth_unstable(excess - 1);
		by_use.truncate(excess);
		for &(_, p) in &by_use {
			chunks.remove(&p);
		}
		self.timings.evicted.fetch_add(by_use.len() as u64, Ordering::Relaxed);
		for (_, p) in by_use {
			for d in neighbors(p) {
				if decorated.contains(&d) && !neighbors(d).any(|n| chunks.contains_key(&n) || busy.contains(&n)) {
					decorated.remove(&d);
					self.timings.forgotten.fetch_add(1, Ordering::Relaxed);
				}
			}
		}
	}

	/// Decorate one chunk (`applyBiomeDecoration`): `protos` are the chunk and its 8 neighbors in
	/// the order of `neighbors`, and the result has the same order.
	fn decorate(&self, source: &dyn TerrainSource, pos: ChunkPos, protos: Vec<ProtoChunk>) -> Vec<ProtoChunk> {
		let uncached = |qx, qy, qz| source.uncached_noise_biome(qx, qy, qz);
		let mut region = Region {
			center: pos,
			chunks: protos,
			seed: self.seed,
			zoom_seed: self.zoom_seed,
			min_y: self.dimension.min_y,
			height: self.dimension.height,
			context: self.context,
			sea_level: self.dimension.sea_level,
			has_skylight: self.dimension.has_skylight,
			fast_lava: fast_lava(&self.dimension),
			uncached_biome: &uncached,
			random: None,
			templates: source.structure_templates(),
		};
		let start = Instant::now();
		let starts = self.timings.structure_starts.time(|| source.structure_starts(pos));
		self.apply_biome_decoration(&mut region, &starts);
		self.timings.decorate.record(start.elapsed());
		region.chunks
	}

	/// `ChunkGenerator.applyBiomeDecoration` for the center chunk of the region: in each step, the
	/// structure starts of the step, then the features.
	fn apply_biome_decoration(&self, region: &mut Region, starts: &[StructureStart]) {
		let pos = region.center;
		let (origin_x, origin_y, origin_z) = (pos.x * 16, region.min_y, pos.z * 16);
		let mut random = WorldgenRandom::new(Random::Xoroshiro(XoroshiroRandom::new(0)));
		let decoration_seed = random.set_decoration_seed(self.seed, origin_x, origin_z);

		// The biomes of the sections of the 3 x 3 chunks.
		let mut possible: Vec<i32> = Vec::new();
		for proto in &region.chunks {
			let chunk = proto.chunk();
			let mut y = chunk.min_y();
			while y < chunk.max_y() {
				for qz in 0..4u8 {
					for qx in 0..4u8 {
						if let Some(biome) = chunk.biome(qx * 4, y, qz * 4)
							&& !possible.contains(&biome)
						{
							possible.push(biome);
						}
					}
				}
				y += 4;
			}
		}

		// `getWritableArea`: the chunk, from one block above the bottom of the dimension.
		let chunk_box = BoundingBox::new(origin_x, region.min_y + 1, origin_z, origin_x + 15, region.min_y + region.height - 1, origin_z + 15);
		let steps = self.steps.step_count().max(GENERATION_STEPS);
		for step in 0..steps {
			let mut last: Option<&str> = None;
			for start in starts.iter().filter(|s| s.structure.step as usize == step) {
				if last != Some(start.structure.name) {
					random.set_feature_seed(decoration_seed, start.structure.step_index(), step as i32);
					last = Some(start.structure.name);
				}
				let timer = self.timings.structure(start.structure.name);
				timer.time(|| start.place_in_chunk(region, &mut random, &chunk_box));
			}
			if step >= self.steps.step_count() {
				continue;
			}
			let mut indices: Vec<usize> = possible.iter().filter_map(|b| self.steps.biome(*b)).flat_map(|b| b.step(step)).copied().collect();
			indices.sort_unstable();
			indices.dedup();
			for index in indices {
				let Some(feature) = self.steps.feature(step, index) else { continue };
				random.set_feature_seed(decoration_seed, index as i32, step as i32);
				let start = Instant::now();
				placement::place_with_biome_check(feature, self.steps, region, &mut random, (origin_x, origin_y, origin_z));
				if let Some(timer) = self.timings.features.get(step).and_then(|t| t.get(index)) {
					timer.record(start.elapsed());
				}
			}
		}
	}
}

/// The number of decoration steps (`GenerationStep.Decoration`).
pub const GENERATION_STEPS: usize = 11;

/// The chunk and its 8 neighbors, in the order Z, then X.
fn neighbors(pos: ChunkPos) -> impl Iterator<Item = ChunkPos> {
	(-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| ChunkPos::new(pos.x + dx, pos.z + dz)))
}

/// A configured feature (`Feature` with its configuration).
#[derive(Debug, Clone, PartialEq)]
pub enum Feature {
	/// `end_spike` with no fixed spikes: the 10 spikes of the world seed.
	EndSpike,
	/// `end_gateway`. The exit of the gateway is a block entity, which Scaffolding does not set.
	EndGateway {
		exit: Option<(i32, i32, i32)>,
		exact: bool,
	},
	/// `chorus_plant`.
	ChorusPlant,
	/// `end_island`.
	EndIsland,
	/// `end_platform`.
	EndPlatform,
	/// `ore`.
	Ore(ore::Ore),
	/// `scattered_ore`.
	ScatteredOre(ore::Ore),
	/// `freeze_top_layer`.
	FreezeTopLayer,
	/// `disk`.
	Disk(simple::Disk),
	/// `lake`.
	Lake(lake::Lake),
	/// `spring_feature`.
	Spring(simple::Spring),
	/// `block_blob`.
	BlockBlob(simple::BlockBlob),
	/// `underwater_magma`.
	UnderwaterMagma(simple::UnderwaterMagma),
	/// `blue_ice`.
	BlueIce,
	/// `iceberg`.
	Iceberg(iceberg::Iceberg),
	IceSpike(cave::IceSpike),
	Geode(Box<cave::Geode>),
	MonsterRoom,
	Speleothem(dripstone::Speleothem),
	SpeleothemCluster(Box<dripstone::SpeleothemCluster>),
	LargeDripstone(Box<dripstone::LargeDripstone>),
	SculkPatch(sculk::SculkPatch),
	SimpleBlock(provider::PlantStateProvider),
	BlockColumn(vegetation::BlockColumn),
	Bamboo(f32),
	Vines,
	MultifaceGrowth(multiface::MultifaceGrowth),
	VegetationPatch(vegetation_patch::VegetationPatch),
	RootSystem(vegetation_patch::RootSystem),
	Selector(vegetation::Selector),
	Tree(Box<tree::Tree>),
	FallenTree(tree::FallenTree),
	HugeMushroom(tree::HugeMushroom),
	/// `netherrack_replace_blobs`.
	ReplaceBlobs(basalt::ReplaceBlobs),
	/// `delta_feature`.
	Delta(basalt::Delta),
	/// `stepped_column_cluster`.
	SteppedColumnCluster(Box<basalt::SteppedColumnCluster>),
	/// `single_block_pillar`.
	SingleBlockPillar(Box<basalt::SingleBlockPillar>),
	/// `projected_random_patchy_square`.
	PatchySquare(basalt::PatchySquare),
	/// `random_neighbor_spread`.
	NeighborSpread(Box<simple::NeighborSpread>),
	/// `huge_fungus`.
	HugeFungus(Box<fungus::HugeFungus>),
	/// `fossil`.
	Fossil(Box<template::Fossil>),
	/// `template`.
	Template(template::Template),
	/// `overlay`: each placed feature at the origin, in order.
	Overlay(Vec<placement::PlacedFeature>),
	/// A feature type that is not ported yet. It places nothing.
	Unsupported(&'static str),
}

impl Feature {
	/// `Feature.place`: place the feature at `origin`. The result is true if the feature placed
	/// something.
	pub fn place(&self, region: &mut Region, random: &mut WorldgenRandom, origin: (i32, i32, i32)) -> bool {
		match self {
			Self::EndSpike => end::place_end_spikes(region, random, origin),
			Self::EndGateway {
				exit,
				exact,
			} => end::place_end_gateway(region, origin, *exit, *exact),
			Self::ChorusPlant => end::place_chorus_plant(region, random, origin),
			Self::EndIsland => end::place_end_island(region, random, origin),
			Self::EndPlatform => end::place_end_platform(region, origin),
			Self::Ore(ore) => ore.place(region, random, origin),
			Self::ScatteredOre(ore) => ore.place_scattered(region, random, origin),
			Self::FreezeTopLayer => simple::place_freeze_top_layer(region, origin),
			Self::Disk(disk) => disk.place(region, random, origin),
			Self::Lake(lake) => lake.place(region, random, origin),
			Self::Spring(spring) => spring.place(region, origin),
			Self::BlockBlob(blob) => blob.place(region, random, origin),
			Self::UnderwaterMagma(magma) => magma.place(region, random, origin),
			Self::BlueIce => simple::place_blue_ice(region, random, origin),
			Self::Iceberg(iceberg) => iceberg.place(region, random, origin),
			Self::IceSpike(spike) => spike.place(region, random, origin),
			Self::Geode(geode) => geode.place(region, random, origin),
			Self::MonsterRoom => cave::place_monster_room(region, random, origin),
			Self::Speleothem(speleothem) => speleothem.place(region, random, origin),
			Self::SpeleothemCluster(cluster) => cluster.place(region, random, origin),
			Self::LargeDripstone(dripstone) => dripstone.place(region, random, origin),
			Self::SculkPatch(patch) => patch.place(region, random, origin),
			Self::SimpleBlock(provider) => vegetation::place_simple_block(provider, region, random, origin),
			Self::BlockColumn(column) => column.place(region, random, origin),
			Self::Bamboo(chance) => vegetation::place_bamboo(region, random, origin, *chance),
			Self::Vines => vegetation::place_vines(region, origin),
			Self::MultifaceGrowth(growth) => growth.place(region, random, origin),
			Self::VegetationPatch(patch) => patch.place(region, random, origin),
			Self::RootSystem(roots) => roots.place(region, random, origin),
			Self::Selector(selector) => selector.place(region, random, origin),
			Self::Tree(tree) => tree.place(region, random, origin),
			Self::FallenTree(tree) => tree.place(region, random, origin),
			Self::HugeMushroom(mushroom) => mushroom.place(region, random, origin),
			Self::ReplaceBlobs(blobs) => blobs.place(region, random, origin),
			Self::Delta(delta) => delta.place(region, random, origin),
			Self::SteppedColumnCluster(cluster) => cluster.place(region, random, origin),
			Self::SingleBlockPillar(pillar) => pillar.place(region, random, origin),
			Self::PatchySquare(square) => square.place(region, random, origin),
			Self::NeighborSpread(spread) => spread.place(region, random, origin),
			Self::HugeFungus(fungus) => fungus.place(region, random, origin),
			Self::Fossil(fossil) => fossil.place(region, random, origin),
			Self::Template(template) => template.place(region, random, origin),
			Self::Overlay(features) => features.iter().fold(false, |placed, f| placement::place_nested(f, region, random, origin) | placed),
			Self::Unsupported(_) => false,
		}
	}
}
