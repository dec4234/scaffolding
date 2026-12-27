//! A `ChunkLoader` for vanilla region files (the Anvil format): `<dimension>/region/r.X.Z.mca`.
//!
//! The region file code and the Anvil chunk NBT are in sandstone
//! (`sandstone::protocol::game::world::anvil`). This loader changes an Anvil chunk to an
//! Scaffolding `Chunk` through the chunk packet form, and back.
//!
//! The Scaffolding block model has blocks, biomes and block entities. The region files keep the
//! biomes by name. The loader takes the names of the custom biomes from the `Registries` of the
//! server (`with_registries` or `set_registries`), so a custom biome keeps its name when the
//! plugins add the custom biomes in another order. A biome in a file that the registries do not
//! have (for example a custom biome that no plugin added) loads as plains.
//!
//! A save also writes:
//!
//! - the four vanilla heightmaps (see `heightmap`);
//! - the light, if the instance calculates it (`Lighting::Calculated`): then `isLightOn` is true.
//!   Without light data, `isLightOn` is false, so vanilla calculates the light when it loads the
//!   chunk;
//! - the scheduled block ticks (`block_ticks`), which a load schedules again;
//! - the entities, in a Scaffolding tag (`scaffolding:entities`) that vanilla ignores.
//!
//! A save keeps the other data of a vanilla chunk that is already in the file (the unknown tags,
//! for example the entities of old formats and the structure starts).
//!
//! A region file is not written to a temporary file and renamed: that would write the full file
//! (up to 1024 chunks) for each save. The sandstone writer gives the same safety: it writes the new
//! chunk data into free sectors first, and then changes the location in the header. If the
//! process stops in the middle, the file has the complete old chunk.

use log::{debug, warn};
use sandstone::protocol::game::world::anvil::{self, Compression, Dimension, RegionFile, region_file_name};
use sandstone::protocol::game::world::chunk::LightData;
use sandstone::protocol::packets::ChunkDataUpdateLightPacket;
use sandstone::protocol::serialization::serializer_types::PrefixedArray;
use crate::storage::heightmap;
use sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtTag};
use scaffolding_core::instance::block::{block_name, default_state};
use scaffolding_core::instance::chunk::SavedBlockTick;
use sandstone::util::java::bitset::BitSet;
use scaffolding_core::Chunk;
use scaffolding_core::ChunkLoader;
use scaffolding_core::ChunkPos;
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::registry::Registries;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

/// The most region files that stay open. Vanilla keeps 256.
const MAX_OPEN_REGIONS: usize = 256;
/// Write entity snapshots with the blocks in the same region record.
const SAVED_ENTITIES: &str = "scaffolding:entities";
/// The vanilla tag of the scheduled block ticks.
const BLOCK_TICKS: &str = "block_ticks";
/// The biome that replaces a biome that the registries do not have.
const FALLBACK_BIOME: &str = "minecraft:plains";

/// Reads and writes the region files of one dimension.
pub struct AnvilChunkLoader {
	region_dir: PathBuf,
	dimension: DimensionType,
	compression: Compression,
	regions: Mutex<Regions>,
	/// The registries of the server, for the names of the custom biomes.
	registries: RwLock<Registries>,
}

/// The open region files, by region position.
#[derive(Default)]
struct Regions {
	open: HashMap<(i32, i32), RegionFile>,
	/// The regions that a save wrote since the last flush. `flush` syncs only these.
	unsynced: HashSet<(i32, i32)>,
}

impl Regions {
	/// Write the data of the unsynced regions to the disk.
	fn sync(&mut self) -> anyhow::Result<()> {
		for key in std::mem::take(&mut self.unsynced) {
			if let Some(region) = self.open.get_mut(&key)
				&& let Err(e) = region.sync()
			{
				// Try again at the next flush.
				self.unsynced.insert(key);
				return Err(anyhow::anyhow!("region {}, {}: {e}", key.0, key.1));
			}
		}
		Ok(())
	}
}

impl AnvilChunkLoader {
	/// A loader for the region files in `region_dir` (for example
	/// `world/dimensions/minecraft/overworld/region`). The folder is made at the first save.
	///
	/// The loader knows only the vanilla biomes until it gets the registries of the server
	/// (`with_registries` or `set_registries`).
	pub fn new(region_dir: impl Into<PathBuf>, dimension: DimensionType) -> Self {
		Self {
			region_dir: region_dir.into(),
			dimension,
			compression: Compression::Zlib,
			regions: Mutex::new(Regions::default()),
			registries: RwLock::new(Registries::default()),
		}
	}

	/// Use the registries of the server (`ctx.registries`) for the names of the custom biomes.
	pub fn with_registries(self, registries: Registries) -> Self {
		self.set_registries(&registries);
		self
	}

	/// Use the registries of the server (`ctx.registries`) for the names of the custom biomes. For
	/// a loader that is already in an instance (`Instance::with_shared_loader`).
	pub fn set_registries(&self, registries: &Registries) {
		*self.registries.write().unwrap_or_else(|e| e.into_inner()) = registries.clone();
	}

	/// The names of the biomes in protocol ID order.
	fn biome_names(&self) -> Vec<String> {
		self.registries.read().unwrap_or_else(|e| e.into_inner()).biome_names()
	}

	/// Write new chunks with another compression. Vanilla uses zlib (the default).
	pub fn with_compression(mut self, compression: Compression) -> Self {
		self.compression = compression;
		self
	}

	pub fn region_dir(&self) -> &Path {
		&self.region_dir
	}

	fn anvil_dimension<'a>(&self, biomes: &'a [&'a str]) -> Dimension<'a> {
		Dimension {
			min_section_y: self.dimension.min_y >> 4,
			section_count: self.dimension.section_count(),
			biomes,
		}
	}

	/// Run `f` with the region file of a chunk. If the file does not exist and `create` is false,
	/// return `Ok(None)`: a load must not make files.
	fn with_region<R>(&self, pos: ChunkPos, create: bool, f: impl FnOnce(&mut RegionFile) -> anyhow::Result<R>) -> anyhow::Result<Option<R>> {
		let key = (pos.x >> 5, pos.z >> 5);
		let mut regions = self.regions.lock().map_err(|_| anyhow::anyhow!("a save thread panicked"))?;
		if !regions.open.contains_key(&key) {
			let path = self.region_dir.join(region_file_name(pos.x, pos.z));
			if !path.exists() {
				if !create {
					return Ok(None);
				}
				std::fs::create_dir_all(&self.region_dir)?;
			}
			if regions.open.len() >= MAX_OPEN_REGIONS {
				// A closed region cannot sync later, so sync the written regions first.
				regions.sync()?;
				regions.open.clear();
			}
			regions.open.insert(key, RegionFile::open(&path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?);
		}
		if create {
			regions.unsynced.insert(key);
		}
		f(regions.open.get_mut(&key).expect("just added")).map(Some)
	}
}

/// No light data: no bits in any mask.
fn no_light(dimension: &DimensionType) -> LightData {
	let count = dimension.section_count() + 2;
	LightData {
		sky_light_mask: BitSet::new(count),
		block_light_mask: BitSet::new(count),
		empty_light_mask: BitSet::new(count),
		empty_block_light_mask: BitSet::new(count),
		sky_light: PrefixedArray::new(vec![]),
		block_light: PrefixedArray::new(vec![]),
	}
}

/// The region position of a region file name (`r.X.Z.mca`).
fn parse_region_name(name: &str) -> Option<(i32, i32)> {
	let mut parts = name.strip_prefix("r.")?.strip_suffix(".mca")?.split('.');
	let x = parts.next()?.parse().ok()?;
	let z = parts.next()?.parse().ok()?;
	parts.next().is_none().then_some((x, z))
}

/// The vanilla `block_ticks` list: `[{i: "minecraft:stone_button", x, y, z, t: 10, p: 0}]`, with
/// world positions.
fn write_block_ticks(chunk: &Chunk) -> NbtTag {
	let pos = chunk.pos();
	let ticks: Vec<NbtTag> = chunk
		.block_ticks()
		.iter()
		.filter_map(|tick| {
			let name = block_name(tick.block)?;
			let mut nbt = NbtCompound::new_no_name();
			nbt.add("i", name);
			nbt.add("x", pos.x * 16 + tick.x as i32);
			nbt.add("y", tick.y);
			nbt.add("z", pos.z * 16 + tick.z as i32);
			nbt.add("t", i32::try_from(tick.delay).unwrap_or(i32::MAX));
			nbt.add("p", 0);
			Some(NbtTag::Compound(nbt))
		})
		.collect();
	NbtTag::from(ticks)
}

/// Read the vanilla `block_ticks` list. Ticks of unknown blocks or outside the chunk are ignored.
fn read_block_ticks(tag: &NbtTag, pos: ChunkPos) -> Vec<SavedBlockTick> {
	let NbtTag::List(list) = tag else { return Vec::new() };
	list.list
		.iter()
		.filter_map(|entry| {
			let NbtTag::Compound(nbt) = entry else { return None };
			let int = |name: &str| match nbt.get(name) {
				Some(NbtTag::Int(v)) => Some(*v),
				_ => None,
			};
			let (x, y, z, t) = (int("x")?, int("y")?, int("z")?, int("t")?);
			if x >> 4 != pos.x || z >> 4 != pos.z {
				return None;
			}
			Some(SavedBlockTick {
				x: (x & 15) as u8,
				y,
				z: (z & 15) as u8,
				block: default_state(&nbt.get_string("i")?)?,
				delay: t.max(1) as u32,
			})
		})
		.collect()
}

/// Change the biomes of `chunk` that are not in `known` to plains, and give their names.
fn replace_unknown_biomes(chunk: &mut anvil::Chunk, known: &HashSet<&str>) -> Vec<String> {
	let mut unknown = Vec::new();
	for name in chunk.sections.iter_mut().filter_map(|s| s.biomes.as_mut()).flat_map(|b| b.palette.iter_mut()) {
		if !known.contains(name.as_str()) {
			unknown.push(std::mem::replace(name, FALLBACK_BIOME.to_string()));
		}
	}
	unknown.sort();
	unknown.dedup();
	unknown
}

/// Keep the data of the old chunk that the new chunk does not have: the unknown tags. The block
/// entities come from the new chunk.
fn keep_old_data(old: anvil::Chunk, new: &mut anvil::Chunk) {
	new.other = old.other;
}

impl ChunkLoader for AnvilChunkLoader {
	fn stores_entities(&self) -> bool {
		true
	}

	fn structure_starts(&self, pos: ChunkPos) -> anyhow::Result<Option<Vec<String>>> {
		let Some(Some(chunk)) = self.with_region(pos, false, |region| Ok(region.read_chunk(pos.x, pos.z)?))? else {
			return Ok(None);
		};
		let Some(NbtTag::Compound(structures)) = chunk.other.get("structures") else {
			return Ok(None);
		};
		let starts = match structures.get("starts") {
			Some(NbtTag::Compound(starts)) => starts
				.iter()
				.filter_map(|(name, value)| {
					let NbtTag::Compound(start) = value else { return None };
					let id = start.get_string("id")?;
					(id != "INVALID").then(|| name.clone())
				})
				.collect(),
			_ => Vec::new(),
		};
		Ok(Some(starts))
	}

	fn load(&self, pos: ChunkPos, dimension: &DimensionType) -> anyhow::Result<Option<Chunk>> {
		let Some(Some(mut anvil_chunk)) = self.with_region(pos, false, |region| Ok(region.read_chunk(pos.x, pos.z)?))? else {
			return Ok(None);
		};
		if anvil_chunk.status != "minecraft:full" {
			// Vanilla did not finish this chunk, so the generator makes it.
			debug!("Chunk {}, {} has status {}, so the generator makes it", pos.x, pos.z, anvil_chunk.status);
			return Ok(None);
		}
		let names = self.biome_names();
		let biomes: Vec<&str> = names.iter().map(String::as_str).collect();
		let unknown = replace_unknown_biomes(&mut anvil_chunk, &biomes.iter().copied().collect());
		if !unknown.is_empty() {
			warn!("Chunk {}, {} has biomes that the registries do not have, and they are plains: {}", pos.x, pos.z, unknown.join(", "));
		}
		let packet = anvil_chunk.to_packet(&self.anvil_dimension(&biomes))?;
		let mut chunk = Chunk::from_packet_data(pos, dimension, &packet.data)?;
		// Older saves of this server have no block entity for a placed block that never had data,
		// and the client does not draw an ender chest or a chest without one.
		let added = scaffolding_core::instance::block_entity::add_missing_block_entities(&mut chunk);
		if added > 0 {
			debug!("Added {added} missing block entities to chunk {}, {}", pos.x, pos.z);
		}
		if let Some(tag) = anvil_chunk.other.get(SAVED_ENTITIES) {
			let entities = Vec::try_from(tag.clone()).map_err(|e| anyhow::anyhow!("invalid saved entities in chunk {}, {}: {e:?}", pos.x, pos.z))?;
			chunk.set_saved_entities(entities);
		}
		if let Some(tag) = anvil_chunk.other.get(BLOCK_TICKS) {
			chunk.set_block_ticks(read_block_ticks(tag, pos));
		}
		Ok(Some(chunk))
	}

	fn save(&self, chunk: &Chunk) -> anyhow::Result<()> {
		let pos = chunk.pos();
		let light = chunk.light_data();
		let lit = light.is_some();
		let packet = ChunkDataUpdateLightPacket::new(pos.x, pos.z, chunk.to_packet_data(), light.unwrap_or_else(|| no_light(&self.dimension)));
		let names = self.biome_names();
		let biomes: Vec<&str> = names.iter().map(String::as_str).collect();
		let mut new = anvil::Chunk::from_packet(&packet, &self.anvil_dimension(&biomes))?;
		new.is_light_on = Some(lit);
		new.heightmaps = heightmap::heightmaps(chunk);
		let compression = self.compression;
		self.with_region(pos, true, |region| {
			// An old chunk that does not read is replaced.
			if let Ok(Some(old)) = region.read_chunk(pos.x, pos.z) {
				keep_old_data(old, &mut new);
			}
			if let Some(entities) = chunk.saved_entities() {
				new.other.add(SAVED_ENTITIES, entities.to_vec());
			}
			new.other.add(BLOCK_TICKS, write_block_ticks(chunk));
			Ok(region.write_chunk(&new, compression)?)
		})?;
		Ok(())
	}

	fn stored_chunks(&self) -> anyhow::Result<Option<Vec<ChunkPos>>> {
		// Save the open regions first, so that their headers are on disk.
		self.flush()?;
		let entries = match std::fs::read_dir(&self.region_dir) {
			Ok(entries) => entries,
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Some(Vec::new())),
			Err(e) => return Err(anyhow::anyhow!("{}: {e}", self.region_dir.display())),
		};
		let mut chunks = Vec::new();
		for entry in entries {
			let name = entry?.file_name();
			let Some((rx, rz)) = name.to_str().and_then(parse_region_name) else { continue };
			let Some(found) = self.with_region(ChunkPos::new(rx * 32, rz * 32), false, |region| {
				let mut found = Vec::new();
				for z in 0..32 {
					for x in 0..32 {
						let (cx, cz) = (rx * 32 + x, rz * 32 + z);
						if region.has_chunk(cx, cz) {
							found.push(ChunkPos::new(cx, cz));
						}
					}
				}
				Ok(found)
			})?
			else {
				continue;
			};
			chunks.extend(found);
		}
		Ok(Some(chunks))
	}

	/// Force the saved chunks to the disk, so that a power loss cannot lose them.
	fn flush(&self) -> anyhow::Result<()> {
		self.regions.lock().map_err(|_| anyhow::anyhow!("a save thread panicked"))?.sync()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use sandstone::protocol::game::world::anvil::vanilla_biomes;
	use sandstone::protocol::game::world::block_states::{AIR, BEDROCK, CHEST, STONE};
	use sandstone::protocol_types::datatypes::nbt::NbtCompound;
	use scaffolding_core::CustomBiome;
	use scaffolding_core::instance::generator::{ChunkGenerator, FlatGenerator, FlatLayer, biome_id};

	fn temp_dir(name: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("scaffolding-anvil-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		dir
	}

	fn flat_chunk(pos: ChunkPos) -> Chunk {
		let dimension = DimensionType::OVERWORLD;
		let generator = FlatGenerator::new(&dimension, &[FlatLayer::new(BEDROCK, 1), FlatLayer::new(STONE, 3)], "minecraft:desert");
		let mut chunk = Chunk::new(pos, &dimension);
		generator.generate(pos, &mut chunk);
		chunk
	}

	#[test]
	fn entity_snapshots_round_trip_and_can_be_cleared() {
		let dir = temp_dir("entities");
		let pos = ChunkPos::new(-1, 2);
		let mut chunk = flat_chunk(pos);
		let mut entity = NbtCompound::new_no_name();
		entity.add("id", "minecraft:chest_minecart");
		chunk.set_saved_entities(vec![entity.clone()]);

		let loader = AnvilChunkLoader::new(&dir, DimensionType::OVERWORLD);
		loader.save(&chunk).unwrap();
		loader.flush().unwrap();
		drop(loader);

		let loader = AnvilChunkLoader::new(&dir, DimensionType::OVERWORLD);
		let mut loaded = loader.load(pos, &DimensionType::OVERWORLD).unwrap().unwrap();
		assert_eq!(loaded.saved_entities(), Some([entity].as_slice()));
		loaded.set_saved_entities(Vec::new());
		loader.save(&loaded).unwrap();
		let loaded = loader.load(pos, &DimensionType::OVERWORLD).unwrap().unwrap();
		assert_eq!(loaded.saved_entities(), Some([].as_slice()));
		drop(loader);
		std::fs::remove_dir_all(dir).unwrap();
	}

	/// The save task calls flush after each group of saves. It must sync each region that a save
	/// wrote, and no other region, because a sync of each open region is slow.
	#[test]
	fn flush_syncs_the_written_regions() {
		let dir = temp_dir("flush");
		let loader = AnvilChunkLoader::new(&dir, DimensionType::OVERWORLD);
		let unsynced = || loader.regions.lock().unwrap().unsynced.len();
		loader.save(&flat_chunk(ChunkPos::new(0, 0))).unwrap();
		loader.save(&flat_chunk(ChunkPos::new(1, 0))).unwrap();
		loader.save(&flat_chunk(ChunkPos::new(40, 0))).unwrap();
		assert_eq!(unsynced(), 2, "two regions");

		loader.flush().unwrap();
		assert_eq!(unsynced(), 0);
		// A load writes nothing, so the next flush has nothing to sync.
		loader.load(ChunkPos::new(0, 0), &DimensionType::OVERWORLD).unwrap().unwrap();
		assert_eq!(unsynced(), 0);
	}

	/// A custom biome is saved by its name, so it keeps its biome when the custom biomes get other
	/// IDs (another plugin order), and a biome that no plugin added loads as plains.
	#[test]
	fn custom_biomes_are_saved_by_name() {
		let dir = temp_dir("custom-biomes");
		let pos = ChunkPos::new(2, -3);
		let writer = Registries::default();
		writer.register_biome(CustomBiome::new("test:dark")).unwrap();
		let glow = writer.register_biome(CustomBiome::new("test:glow")).unwrap();
		let mut chunk = flat_chunk(pos);
		chunk.fill_biome(glow);
		chunk.set_biome(0, 0, 0, biome_id("minecraft:desert"));
		let loader = AnvilChunkLoader::new(&dir, DimensionType::OVERWORLD).with_registries(writer);
		loader.save(&chunk).unwrap();
		loader.flush().unwrap();
		drop(loader);

		// The reader has the glow biome first.
		let reader = Registries::default();
		let glow_now = reader.register_biome(CustomBiome::new("test:glow")).unwrap();
		reader.register_biome(CustomBiome::new("test:dark")).unwrap();
		assert_ne!(glow, glow_now);
		let loader = AnvilChunkLoader::new(&dir, DimensionType::OVERWORLD);
		loader.set_registries(&reader);
		let back = loader.load(pos, &DimensionType::OVERWORLD).unwrap().unwrap();
		assert_eq!(back.biome(4, 0, 4), Some(glow_now));
		assert_eq!(back.biome(0, 0, 0), Some(biome_id("minecraft:desert")));

		// Without the custom biome, the biome is plains, and the chunk still loads.
		let loader = AnvilChunkLoader::new(&dir, DimensionType::OVERWORLD);
		let back = loader.load(pos, &DimensionType::OVERWORLD).unwrap().unwrap();
		assert_eq!(back.biome(4, 0, 4), Some(biome_id("minecraft:plains")));
		assert_eq!(back.block(1, -61, 0), Some(STONE));
		drop(loader);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn save_then_load_keeps_blocks_and_biomes() {
		let dir = temp_dir("round-trip");
		let loader = AnvilChunkLoader::new(&dir, DimensionType::OVERWORLD);
		let pos = ChunkPos::new(-33, 5);
		assert!(loader.load(pos, &DimensionType::OVERWORLD).unwrap().is_none());
		assert!(!dir.exists(), "a load makes no files");

		let mut chunk = flat_chunk(pos);
		chunk.set_block(3, 100, 4, STONE);
		chunk.set_block(0, -64, 0, AIR);
		loader.save(&chunk).unwrap();
		assert!(dir.join("r.-2.0.mca").exists());

		let loader = AnvilChunkLoader::new(&dir, DimensionType::OVERWORLD);
		let back = loader.load(pos, &DimensionType::OVERWORLD).unwrap().unwrap();
		assert_eq!(back.pos(), pos);
		assert_eq!(back.block(3, 100, 4), Some(STONE));
		assert_eq!(back.block(0, -64, 0), Some(AIR));
		assert_eq!(back.block(1, -64, 0), Some(BEDROCK));
		assert_eq!(back.block(1, -61, 0), Some(STONE));
		assert_eq!(back.to_packet_data().data.data[0].biomes, chunk.to_packet_data().data.data[0].biomes);
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn save_keeps_old_tags_and_the_block_entities() {
		let dir = temp_dir("keep");
		std::fs::create_dir_all(&dir).unwrap();
		let pos = ChunkPos::new(0, 0);
		let dimension = Dimension {
			min_section_y: -4,
			section_count: 24,
			biomes: vanilla_biomes(),
		};

		// A "vanilla" chunk with two chests and a tag that Scaffolding does not know.
		let mut chunk = flat_chunk(pos);
		chunk.set_block(1, -60, 1, CHEST);
		chunk.set_block(2, -60, 1, CHEST);
		let packet = ChunkDataUpdateLightPacket::new(0, 0, chunk.to_packet_data(), no_light(&DimensionType::OVERWORLD));
		let mut vanilla = anvil::Chunk::from_packet(&packet, &dimension).unwrap();
		vanilla.other.add("InhabitedTime", 77i64);
		let mut starts = NbtCompound::new_no_name();
		for (name, id) in [("minecraft:village_plains", "minecraft:village_plains"), ("minecraft:mineshaft", "INVALID")] {
			let mut start = NbtCompound::new_no_name();
			start.add("id", id);
			starts.add(name, start);
		}
		let mut structures = NbtCompound::new_no_name();
		structures.add("starts", starts);
		vanilla.other.add("structures", structures);
		for x in [1, 2] {
			let mut chest = NbtCompound::new_no_name();
			chest.add("id", "minecraft:chest");
			chest.add("x", x);
			chest.add("y", -60);
			chest.add("z", 1);
			vanilla.block_entities.push(chest);
		}
		RegionFile::open(dir.join("r.0.0.mca")).unwrap().write_chunk(&vanilla, Compression::Zlib).unwrap();

		let loader = AnvilChunkLoader::new(&dir, DimensionType::OVERWORLD);
		let mut loaded = loader.load(pos, &DimensionType::OVERWORLD).unwrap().unwrap();
		assert_eq!(loaded.block_entities().count(), 2, "the load keeps the block entities");
		loaded.set_block(2, -60, 1, AIR);
		loader.save(&loaded).unwrap();
		assert_eq!(loader.structure_starts(pos).unwrap(), Some(vec!["minecraft:village_plains".to_owned()]));

		let saved = RegionFile::open(dir.join("r.0.0.mca")).unwrap().read_chunk(0, 0).unwrap().unwrap();
		assert_eq!(saved.other.get("InhabitedTime"), Some(&NbtTag::Long(77)));
		assert_eq!(saved.block_entities.len(), 1);
		assert_eq!(saved.block_entities[0].get("x"), Some(&NbtTag::Int(1)));
		assert_eq!(saved.is_light_on, Some(false));
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn saves_heightmaps_and_block_ticks() {
		let dir = temp_dir("ticks");
		let pos = ChunkPos::new(2, -1);
		let mut chunk = flat_chunk(pos);
		let button = scaffolding_core::instance::block::default_state("stone_button").unwrap();
		chunk.set_block(3, -60, 4, button);
		chunk.set_block_ticks(vec![SavedBlockTick {
			x: 3,
			y: -60,
			z: 4,
			block: button,
			delay: 12,
		}]);
		let loader = AnvilChunkLoader::new(&dir, DimensionType::OVERWORLD);
		loader.save(&chunk).unwrap();
		assert_eq!(loader.stored_chunks().unwrap(), Some(vec![pos]));

		let saved = RegionFile::open(dir.join("r.0.-1.mca")).unwrap().read_chunk(pos.x, pos.z).unwrap().unwrap();
		assert_eq!(saved.heightmaps.len(), 4);
		assert_eq!(saved.is_light_on, Some(false), "no light data");
		let Some(NbtTag::List(ticks)) = saved.other.get(BLOCK_TICKS) else { panic!("no block ticks") };
		let NbtTag::Compound(tick) = &ticks.list[0] else { panic!("not a compound") };
		assert_eq!(tick.get("x"), Some(&NbtTag::Int(35)), "world positions");
		assert_eq!(tick.get_string("i").as_deref(), Some("minecraft:stone_button"));

		let loaded = loader.load(pos, &DimensionType::OVERWORLD).unwrap().unwrap();
		assert_eq!(loaded.block_ticks(), chunk.block_ticks());
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn unfinished_chunks_use_the_generator() {
		let dir = temp_dir("status");
		std::fs::create_dir_all(&dir).unwrap();
		let packet = ChunkDataUpdateLightPacket::new(0, 0, flat_chunk(ChunkPos::new(0, 0)).to_packet_data(), no_light(&DimensionType::OVERWORLD));
		let mut proto = anvil::Chunk::from_packet(
			&packet,
			&Dimension {
				min_section_y: -4,
				section_count: 24,
				biomes: vanilla_biomes(),
			},
		)
		.unwrap();
		proto.status = "minecraft:features".into();
		RegionFile::open(dir.join("r.0.0.mca")).unwrap().write_chunk(&proto, Compression::Zlib).unwrap();
		let loader = AnvilChunkLoader::new(&dir, DimensionType::OVERWORLD);
		assert!(loader.load(ChunkPos::new(0, 0), &DimensionType::OVERWORLD).unwrap().is_none());
		std::fs::remove_dir_all(&dir).unwrap();
	}
}
