//! The block entities of generated blocks: the block entity type of each block, and the data that
//! the features and structures give them (loot tables, spawners, gateway exits). The type of each
//! block is in `scaffolding_core::instance::block_entity`.

use sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtTag};

pub use scaffolding_core::instance::block_entity::{BLOCK_ENTITY_BLOCKS, block_entity_type, default_block_entity};

/// The data of a container with a loot table (`RandomizableContainer.setLootTable`):
/// `LootTable` and, if the seed is not 0, `LootTableSeed`.
pub fn loot_data(table: &str, seed: i64) -> NbtCompound {
	let mut data = NbtCompound::new_no_name();
	add_loot(&mut data, table, seed);
	data
}

/// Add a loot table and its seed to block entity or entity data.
pub fn add_loot(data: &mut NbtCompound, table: &str, seed: i64) {
	data.add("LootTable", table);
	if seed != 0 {
		data.add("LootTableSeed", NbtTag::Long(seed));
	}
}

/// A bee in a nest (`BeehiveBlockEntity.Occupant.create`): it leaves after 600 ticks in the
/// nest.
pub fn bee_occupant(ticks_in_hive: i32) -> NbtCompound {
	let mut entity = NbtCompound::new_no_name();
	entity.add("id", "minecraft:bee");
	let mut bee = NbtCompound::new_no_name();
	bee.add("entity_data", entity);
	bee.add("ticks_in_hive", NbtTag::Int(ticks_in_hive));
	bee.add("min_ticks_in_hive", NbtTag::Int(600));
	bee
}

/// `BlockPos.asLong`: a block position packed in a long (26 bits X, 26 bits Z, 12 bits Y).
pub fn block_pos_as_long(x: i32, y: i32, z: i32) -> i64 {
	((i64::from(x) & 0x3FF_FFFF) << 38) | ((i64::from(z) & 0x3FF_FFFF) << 12) | (i64::from(y) & 0xFFF)
}

/// The data of a spawner of one entity type (`BaseSpawner.setEntityId`): `SpawnData` with the
/// entity, and the default delays and ranges that vanilla saves.
pub fn spawner_data(entity: &str) -> NbtCompound {
	let mut entity_tag = NbtCompound::new_no_name();
	entity_tag.add("id", entity);
	let mut spawn_data = NbtCompound::new_no_name();
	spawn_data.add("entity", entity_tag);
	let mut data = NbtCompound::new_no_name();
	data.add("SpawnData", spawn_data);
	data.add("SpawnPotentials", NbtTag::List(sandstone::protocol_types::datatypes::nbt::NbtList::new()));
	for (name, value) in [
		("Delay", 20),
		("MinSpawnDelay", 200),
		("MaxSpawnDelay", 800),
		("SpawnCount", 4),
		("MaxNearbyEntities", 6),
		("RequiredPlayerRange", 16),
		("SpawnRange", 4),
	] {
		data.add(name, NbtTag::Short(value));
	}
	data
}
