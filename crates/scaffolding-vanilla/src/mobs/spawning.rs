//! Vanilla natural spawning and despawning of the mobs in `mobs`.
//!
//! In each tick (monsters, squid and fish) and each 400 ticks (creatures), for each instance with
//! players:
//!
//! 1. The chunks for spawning are the loaded chunks at most 8 chunks from a player (not a
//!    spectator). The mob cap of a category is `cap * chunks / 289` (vanilla: 70 monsters and 10
//!    creatures for one player).
//! 2. While the number of mobs of the category in the instance is less than the cap, each chunk
//!    gets one try: a random column, a random height from the bottom to the top block plus one,
//!    then 3 groups of up to 4 mobs near that point (each step moves up to 5 blocks on X and Z).
//!    The caps of squid (5) and fish (20) work the same way.
//! 3. A position is good when it is at least 24 and at most 128 blocks from the nearest player,
//!    the block below has a full top, the feet and head blocks have no collision and no liquid,
//!    the biome has the mob (`spawn_entries`), and the light is right: for monsters, no block
//!    light, a sky light test, and a light level (with the sky darken value of the instance, see
//!    `MobRules::sky_darkness_in`) of at most a random 0 to 7; for creatures, a grass block below and a raw light of more than 8.
//! 4. The mobs that spawn in water (`MobKind::spawns_in_water`) need water at the feet and no
//!    full block above, not a floor. Squid, dolphins and fish spawn from 13 blocks under the sea
//!    level up to the sea level, with water below and above (tropical fish also in the water of
//!    lush caves). Glow squid spawn in dark water (light 0) 33 blocks or more under the sea
//!    level, with their own cap of 5. A drowned needs the monster light, and then
//!    a chance of 1 in 15 in a river, or 1 in 40 at 5 blocks or more under the sea level in
//!    other biomes.
//!
//! Mobs that are not persistent despawn (`MobCategory::despawn_distances`): monsters and squid
//! at once more than 128 blocks from all players, fish more than 64 blocks; and with a chance
//! of 1 in 800 in each tick more than 32 blocks away. In peaceful difficulty all monsters of
//! this module go away and no monsters spawn.

use super::{MobCategory, MobKind, MobRules, MobState, create, difficulty};
use crate::survival::Difficulty;
use crate::survival::environment::is_water;
use scaffolding_core::entity::ai::Random;
use scaffolding_core::instance::block::block_name;
use scaffolding_core::instance::generator::biome_name;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::game::world::block_physics::collision_shape;
use scaffolding_core::{BlockPos, ChunkPos, GameContext, Instance, InstanceId, Vec3};

/// The vanilla mob cap is for 17 x 17 chunks (one player).
const CAP_CHUNKS: u32 = 289;
/// The chunk radius around each player for spawning.
const SPAWN_RADIUS: i32 = 8;
/// Creatures spawn each 400 ticks.
pub const CREATURE_INTERVAL: u64 = 400;

struct SpawnRandom(Random);

/// The mobs of a category in a biome with their weights (only the mobs of this module). Unknown
/// biomes use the plains lists.
pub fn spawn_entries(biome: &str, category: MobCategory) -> &'static [(MobKind, u32)] {
	const MONSTERS: &[(MobKind, u32)] = &[
		(MobKind::Spider, 100),
		(MobKind::Zombie, 95),
		(MobKind::ZombieVillager, 5),
		(MobKind::Skeleton, 100),
		(MobKind::Creeper, 100),
		(MobKind::Witch, 5),
	];
	// The husk and the stray take most of the zombie and skeleton weight in these biomes.
	const DESERT: &[(MobKind, u32)] = &[
		(MobKind::Spider, 100),
		(MobKind::Zombie, 19),
		(MobKind::ZombieVillager, 1),
		(MobKind::Husk, 80),
		(MobKind::Skeleton, 100),
		(MobKind::Creeper, 100),
		(MobKind::Witch, 5),
	];
	const FROZEN: &[(MobKind, u32)] = &[
		(MobKind::Spider, 100),
		(MobKind::Zombie, 95),
		(MobKind::ZombieVillager, 5),
		(MobKind::Skeleton, 20),
		(MobKind::Stray, 80),
		(MobKind::Creeper, 100),
		(MobKind::Witch, 5),
	];
	// The ocean and river monsters: the common monsters (they need land) and the drowned.
	const OCEAN: &[(MobKind, u32)] = &[
		(MobKind::Spider, 100),
		(MobKind::Zombie, 95),
		(MobKind::ZombieVillager, 5),
		(MobKind::Skeleton, 100),
		(MobKind::Creeper, 100),
		(MobKind::Witch, 5),
		(MobKind::Drowned, 5),
	];
	const RIVER: &[(MobKind, u32)] = &[
		(MobKind::Spider, 100),
		(MobKind::Zombie, 95),
		(MobKind::ZombieVillager, 5),
		(MobKind::Skeleton, 100),
		(MobKind::Creeper, 100),
		(MobKind::Witch, 5),
		(MobKind::Drowned, 100),
	];
	const CREATURES: &[(MobKind, u32)] = &[(MobKind::Sheep, 12), (MobKind::Pig, 10), (MobKind::Chicken, 10), (MobKind::Cow, 8)];
	const PLAINS: &[(MobKind, u32)] = &[
		(MobKind::Sheep, 12),
		(MobKind::Pig, 10),
		(MobKind::Chicken, 10),
		(MobKind::Cow, 8),
		(MobKind::Horse, 5),
		(MobKind::Donkey, 1),
	];
	const SAVANNA: &[(MobKind, u32)] = &[
		(MobKind::Sheep, 12),
		(MobKind::Pig, 10),
		(MobKind::Chicken, 10),
		(MobKind::Cow, 8),
		(MobKind::Horse, 1),
		(MobKind::Donkey, 1),
		(MobKind::Armadillo, 10),
	];
	const SAVANNA_PLATEAU: &[(MobKind, u32)] = &[
		(MobKind::Sheep, 12),
		(MobKind::Pig, 10),
		(MobKind::Chicken, 10),
		(MobKind::Cow, 8),
		(MobKind::Horse, 1),
		(MobKind::Donkey, 1),
		(MobKind::Llama, 8),
		(MobKind::Armadillo, 10),
	];
	const FOREST: &[(MobKind, u32)] = &[(MobKind::Sheep, 12), (MobKind::Pig, 10), (MobKind::Chicken, 10), (MobKind::Cow, 8), (MobKind::Wolf, 5)];
	const FLOWER_FOREST: &[(MobKind, u32)] = &[(MobKind::Sheep, 12), (MobKind::Pig, 10), (MobKind::Chicken, 10), (MobKind::Cow, 8), (MobKind::Rabbit, 4)];
	const TAIGA: &[(MobKind, u32)] = &[
		(MobKind::Sheep, 12),
		(MobKind::Pig, 10),
		(MobKind::Chicken, 10),
		(MobKind::Cow, 8),
		(MobKind::Wolf, 8),
		(MobKind::Rabbit, 4),
		(MobKind::Fox, 8),
	];
	const SNOWY: &[(MobKind, u32)] = &[(MobKind::Rabbit, 10), (MobKind::PolarBear, 1)];
	const GROVE: &[(MobKind, u32)] = &[(MobKind::Wolf, 8), (MobKind::Rabbit, 4), (MobKind::Fox, 8)];
	const SNOWY_SLOPES: &[(MobKind, u32)] = &[(MobKind::Rabbit, 4), (MobKind::Goat, 5)];
	const PEAKS: &[(MobKind, u32)] = &[(MobKind::Goat, 5)];
	const DESERT_CREATURES: &[(MobKind, u32)] = &[(MobKind::Rabbit, 4), (MobKind::Camel, 1)];
	const BADLANDS: &[(MobKind, u32)] = &[(MobKind::Armadillo, 6)];
	const JUNGLE: &[(MobKind, u32)] = &[
		(MobKind::Sheep, 12),
		(MobKind::Pig, 10),
		(MobKind::Chicken, 20),
		(MobKind::Cow, 8),
		(MobKind::Parrot, 40),
		(MobKind::Panda, 1),
		(MobKind::Ocelot, 2),
	];
	const BAMBOO_JUNGLE: &[(MobKind, u32)] = &[
		(MobKind::Sheep, 12),
		(MobKind::Pig, 10),
		(MobKind::Chicken, 20),
		(MobKind::Cow, 8),
		(MobKind::Parrot, 40),
		(MobKind::Panda, 80),
		(MobKind::Ocelot, 2),
	];
	const SWAMP: &[(MobKind, u32)] = &[(MobKind::Sheep, 12), (MobKind::Pig, 10), (MobKind::Chicken, 10), (MobKind::Cow, 8), (MobKind::Frog, 10)];
	const MANGROVE: &[(MobKind, u32)] = &[(MobKind::Frog, 10)];
	const MUSHROOM: &[(MobKind, u32)] = &[(MobKind::Mooshroom, 8)];
	const WINDSWEPT: &[(MobKind, u32)] = &[(MobKind::Sheep, 12), (MobKind::Pig, 10), (MobKind::Chicken, 10), (MobKind::Cow, 8), (MobKind::Llama, 5)];
	const BEACH: &[(MobKind, u32)] = &[(MobKind::Turtle, 5)];
	const MEADOW: &[(MobKind, u32)] = &[(MobKind::Donkey, 1), (MobKind::Rabbit, 2), (MobKind::Sheep, 2)];
	const CHERRY: &[(MobKind, u32)] = &[(MobKind::Pig, 1), (MobKind::Rabbit, 2), (MobKind::Sheep, 2)];
	let b = biome.trim_start_matches("minecraft:");
	let nether = matches!(b, "nether_wastes" | "soul_sand_valley" | "crimson_forest" | "warped_forest" | "basalt_deltas");
	let end = b == "the_end" || b.starts_with("end_") || b == "small_end_islands" || b == "the_void";
	if category == MobCategory::Creature && b == "mushroom_fields" {
		return MUSHROOM;
	}
	if nether || end || matches!(b, "deep_dark" | "mushroom_fields") {
		return &[];
	}
	let river = b == "river" || b == "frozen_river";
	let ocean = b.contains("ocean");
	match category {
		MobCategory::Misc => &[],
		MobCategory::Ambient => &[(MobKind::Bat, 10)],
		MobCategory::Axolotls => match b {
			"lush_caves" => &[(MobKind::Axolotl, 10)],
			_ => &[],
		},
		MobCategory::WaterCreature => match b {
			_ if river => &[(MobKind::Squid, 2)],
			"ocean" | "deep_ocean" => &[(MobKind::Squid, 1), (MobKind::Dolphin, 1)],
			"frozen_ocean" | "deep_frozen_ocean" => &[(MobKind::Squid, 1)],
			"cold_ocean" | "deep_cold_ocean" => &[(MobKind::Squid, 3)],
			"lukewarm_ocean" => &[(MobKind::Squid, 10), (MobKind::Dolphin, 2)],
			"deep_lukewarm_ocean" => &[(MobKind::Squid, 8), (MobKind::Dolphin, 2)],
			"warm_ocean" => &[(MobKind::Squid, 10), (MobKind::Dolphin, 2)],
			_ if ocean => &[(MobKind::Squid, 10)],
			_ => &[],
		},
		MobCategory::WaterAmbient => match b {
			_ if river => &[(MobKind::Salmon, 5)],
			"ocean" | "deep_ocean" => &[(MobKind::Cod, 10)],
			"cold_ocean" | "deep_cold_ocean" => &[(MobKind::Cod, 15), (MobKind::Salmon, 15)],
			"frozen_ocean" | "deep_frozen_ocean" => &[(MobKind::Salmon, 15)],
			"lukewarm_ocean" => &[(MobKind::Cod, 15), (MobKind::Pufferfish, 5), (MobKind::TropicalFish, 25)],
			"deep_lukewarm_ocean" => &[(MobKind::Cod, 8), (MobKind::Pufferfish, 5), (MobKind::TropicalFish, 25)],
			"warm_ocean" => &[(MobKind::Pufferfish, 15), (MobKind::TropicalFish, 25)],
			"mangrove_swamp" | "lush_caves" => &[(MobKind::TropicalFish, 25)],
			_ => &[],
		},
		// Vanilla `BiomeDefaultFeatures.caveSpawns`: glow squid in the overworld biomes.
		MobCategory::UndergroundWaterCreature => &[(MobKind::GlowSquid, 10)],
		MobCategory::Monster => match b {
			_ if river => RIVER,
			_ if ocean => OCEAN,
			"desert" => DESERT,
			"snowy_plains" | "ice_spikes" | "frozen_river" | "snowy_slopes" | "frozen_peaks" | "jagged_peaks" => FROZEN,
			_ => MONSTERS,
		},
		MobCategory::Creature => match b {
			"meadow" => MEADOW,
			"cherry_grove" => CHERRY,
			"plains" | "sunflower_plains" => PLAINS,
			"savanna" | "windswept_savanna" => SAVANNA,
			"savanna_plateau" => SAVANNA_PLATEAU,
			"forest" => FOREST,
			"flower_forest" => FLOWER_FOREST,
			"taiga" | "old_growth_pine_taiga" | "old_growth_spruce_taiga" | "snowy_taiga" => TAIGA,
			"snowy_plains" | "ice_spikes" | "frozen_ocean" | "deep_frozen_ocean" => SNOWY,
			"grove" => GROVE,
			"snowy_slopes" => SNOWY_SLOPES,
			"frozen_peaks" | "jagged_peaks" => PEAKS,
			"desert" => DESERT_CREATURES,
			"badlands" | "wooded_badlands" | "eroded_badlands" => BADLANDS,
			"jungle" | "sparse_jungle" => JUNGLE,
			"bamboo_jungle" => BAMBOO_JUNGLE,
			"swamp" => SWAMP,
			"mangrove_swamp" => MANGROVE,
			"windswept_hills" | "windswept_gravelly_hills" | "windswept_forest" => WINDSWEPT,
			"beach" => BEACH,
			_ if b.contains("ocean") || b.contains("river") || b.contains("beach") || b.starts_with("snowy") || b.contains("peaks") => &[],
			"stony_shore" | "dripstone_caves" | "lush_caves" => &[],
			_ => CREATURES,
		},
	}
}

/// One tick of spawning and despawning (from `MobsPlugin`).
pub(crate) fn tick(ctx: &mut GameContext, tick: u64) {
	let rules = MobRules::get(ctx);
	let peaceful = difficulty(ctx) == Difficulty::Peaceful;
	despawn(ctx, peaceful);
	if !rules.natural_spawning {
		return;
	}
	let instances: Vec<InstanceId> = ctx.instances.iter().map(|(id, _)| id).collect();
	for instance in instances {
		if !peaceful {
			spawn_category(ctx, instance, MobCategory::Monster, &rules);
		}
		spawn_category(ctx, instance, MobCategory::WaterCreature, &rules);
		spawn_category(ctx, instance, MobCategory::WaterAmbient, &rules);
		spawn_category(ctx, instance, MobCategory::Ambient, &rules);
		spawn_category(ctx, instance, MobCategory::Axolotls, &rules);
		spawn_category(ctx, instance, MobCategory::UndergroundWaterCreature, &rules);
		if tick.is_multiple_of(CREATURE_INTERVAL) {
			spawn_category(ctx, instance, MobCategory::Creature, &rules);
		}
	}
}

fn random(ctx: &mut GameContext) -> &mut Random {
	&mut ctx.resources.get_or_insert_with(|| SpawnRandom(Random::from_counter())).0
}

/// The positions of the players that count for spawning (not spectators, alive).
fn players(ctx: &GameContext, instance: InstanceId) -> Vec<Vec3> {
	ctx.players
		.in_instance(instance)
		.filter(|p| p.game_mode != GameMode::Spectator && !p.is_dead())
		.map(|p| p.position)
		.collect()
}

fn nearest_sq(players: &[Vec3], p: Vec3) -> f64 {
	players.iter().map(|q| (q.x - p.x).powi(2) + (q.y - p.y).powi(2) + (q.z - p.z).powi(2)).fold(f64::INFINITY, f64::min)
}

/// Remove the mobs that despawn (see the module documentation).
fn despawn(ctx: &mut GameContext, peaceful: bool) {
	let mut remove = Vec::new();
	let mut checks = Vec::new();
	for (id, e) in ctx.entities.iter() {
		let Some(s) = e.get::<MobState>() else { continue };
		if e.is_dead() {
			continue;
		}
		let category = s.kind.category();
		if peaceful && category == MobCategory::Monster {
			remove.push(id);
		} else if !s.persistent
			&& let Some(distances) = category.despawn_distances()
		{
			checks.push((id, e.instance(), e.position(), distances));
		}
	}
	for (id, instance, position, (far, near_limit)) in checks {
		let near = players(ctx, instance);
		if near.is_empty() {
			continue;
		}
		let d = nearest_sq(&near, position);
		if d > far * far || (d > near_limit * near_limit && random(ctx).below(800) == 0) {
			remove.push(id);
		}
	}
	for id in remove {
		ctx.remove_entity(id);
	}
}

/// The number of mobs of a category in an instance.
pub fn count(ctx: &GameContext, instance: InstanceId, category: MobCategory) -> u32 {
	ctx.entities
		.in_instance(instance)
		.filter(|(_, e)| !e.is_dead() && e.get::<MobState>().is_some_and(|s| s.kind.category() == category))
		.count() as u32
}

/// The chunks for spawning: loaded, at most 8 chunks from a player, and inside the world border
/// (vanilla `canSpawnEntitiesInChunk`).
fn spawn_chunks(world: &Instance, players: &[Vec3]) -> Vec<ChunkPos> {
	let centers: Vec<ChunkPos> = players.iter().map(|p| ChunkPos::of_block(p.x.floor() as i32, p.z.floor() as i32)).collect();
	world
		.loaded_chunks()
		.map(|c| c.pos())
		.filter(|pos| centers.iter().any(|c| (c.x - pos.x).abs() <= SPAWN_RADIUS && (c.z - pos.z).abs() <= SPAWN_RADIUS))
		.filter(|pos| world.world_border().contains_chunk(*pos))
		.collect()
}

fn spawn_category(ctx: &mut GameContext, instance: InstanceId, category: MobCategory, rules: &MobRules) {
	let near = players(ctx, instance);
	if near.is_empty() {
		return;
	}
	let Some(world) = ctx.instances.get(instance) else { return };
	let mut chunks = spawn_chunks(world, &near);
	let cap = rules.cap(category) * chunks.len() as u32 / CAP_CHUNKS;
	let mut current = count(ctx, instance, category);
	// A random order, so that no chunk is always first.
	for i in (1..chunks.len()).rev() {
		let j = random(ctx).below(i as u32 + 1) as usize;
		chunks.swap(i, j);
	}
	for chunk in chunks {
		if current >= cap {
			break;
		}
		current += spawn_in_chunk(ctx, instance, chunk, category, &near, rules);
	}
}

/// The Y of the block above the highest block that is not air in a column.
fn column_top(world: &Instance, x: i32, z: i32) -> Option<i32> {
	let chunk = world.chunk(ChunkPos::of_block(x, z))?;
	let (lx, lz) = ((x & 15) as u8, (z & 15) as u8);
	for (i, section) in chunk.sections().iter().enumerate().rev() {
		if section.is_empty() {
			continue;
		}
		let base = chunk.min_y() + i as i32 * 16;
		for y in (base..base + 16).rev() {
			if chunk.block(lx, y, lz).is_some_and(|s| s != 0 && !block_name(s).is_some_and(|n| n.ends_with(":air"))) {
				return Some(y + 1);
			}
		}
	}
	None
}

/// One spawn try in a chunk. Returns the number of mobs that spawned.
fn spawn_in_chunk(ctx: &mut GameContext, instance: InstanceId, chunk: ChunkPos, category: MobCategory, players: &[Vec3], rules: &MobRules) -> u32 {
	let (x, z) = (chunk.x * 16 + random(ctx).below(16) as i32, chunk.z * 16 + random(ctx).below(16) as i32);
	let Some(world) = ctx.instances.get(instance) else { return 0 };
	let Some(top) = column_top(world, x, z) else { return 0 };
	let min_y = world.dimension_type.min_y;
	let y = min_y + random(ctx).below((top - min_y + 1).max(1) as u32) as i32;
	// Vanilla: no spawn in a full block.
	if ctx.instances.get(instance).and_then(|w| w.get_block(BlockPos::new(x, y, z))).is_some_and(is_full) {
		return 0;
	}
	let mut spawned = 0;
	for _ in 0..3 {
		let (mut cx, mut cz) = (x, z);
		let mut kind: Option<MobKind> = None;
		let tries = 1 + random(ctx).below(4);
		for _ in 0..tries {
			let r = random(ctx);
			cx += r.below(6) as i32 - r.below(6) as i32;
			cz += r.below(6) as i32 - r.below(6) as i32;
			let pos = BlockPos::new(cx, y, cz);
			let at = Vec3::new(cx as f64 + 0.5, y as f64, cz as f64 + 0.5);
			let d = nearest_sq(players, at);
			if !(24.0 * 24.0..=128.0 * 128.0).contains(&d) {
				continue;
			}
			let Some(world) = ctx.instances.get(instance) else { return spawned };
			if kind.is_none() {
				let biome = world.biome(pos).and_then(biome_name).unwrap_or("minecraft:plains");
				let entries = spawn_entries(biome, category);
				let total: u32 = entries.iter().map(|e| e.1).sum();
				if total == 0 {
					break;
				}
				let mut n = random(ctx).below(total);
				kind = entries
					.iter()
					.find(|e| {
						if n < e.1 {
							true
						} else {
							n -= e.1;
							false
						}
					})
					.map(|e| e.0);
			}
			let Some(k) = kind else { break };
			if !can_spawn_at(ctx, instance, pos, k, rules) {
				continue;
			}
			let baby = k.is_zombie() && random(ctx).below(100) < 5;
			let mut entity = if baby {
				super::create_baby(k, at)
			} else {
				create(k, at)
			};
			let level = difficulty(ctx);
			super::equip_randomly(&mut entity, k, level, random(ctx));
			let mut door_random = Random::new(random(ctx).next_u64());
			super::roll_door_breaking(ctx, instance, &mut entity, &mut door_random);
			super::assign_variant(ctx, instance, &mut entity, &mut door_random);
			if let Some(s) = entity.get_mut::<MobState>() {
				s.persistent = category == MobCategory::Creature;
			}
			if ctx.spawn_entity(instance, entity).is_some() {
				spawned += 1;
				if spawned >= 4 {
					return spawned;
				}
			}
		}
	}
	spawned
}

/// True if the state has a full collision box (a solid block).
fn is_full(state: i32) -> bool {
	collision_shape(state).is_some_and(|s| s.iter().any(|b| b[0] <= 0.0 && b[1] <= 0.0 && b[2] <= 0.0 && b[3] >= 1.0 && b[4] >= 1.0 && b[5] >= 1.0))
}

/// The block has no collision and is not a liquid.
fn is_free(state: i32) -> bool {
	collision_shape(state).is_some_and(|s| s.is_empty()) && !is_water(state) && block_name(state) != Some("minecraft:lava")
}

/// The spawn rules of one position for a mob (see the module documentation).
pub fn can_spawn_at(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, kind: MobKind, rules: &MobRules) -> bool {
	if kind.spawns_in_water() {
		return can_spawn_in_water(ctx, instance, pos, kind, rules);
	}
	let Some(world) = ctx.instances.get(instance) else { return false };
	let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
	let head = BlockPos::new(pos.x, pos.y + 1, pos.z);
	let (Some(floor), Some(feet), Some(top)) = (world.get_block(below), world.get_block(pos), world.get_block(head)) else {
		return false;
	};
	let floor_ok = collision_shape(floor).is_some_and(|s| s.iter().any(|b| b[4] >= 1.0)) && block_name(floor) != Some("minecraft:bedrock");
	if !floor_ok || !is_free(feet) || !is_free(top) {
		return false;
	}
	let (Some(sky), Some(block)) = (world.sky_light(pos), world.block_light(pos)) else { return false };
	match kind.category() {
		MobCategory::Monster => dark_enough(ctx, instance, sky, block, rules),
		MobCategory::Creature => block_name(floor).is_some_and(|f| spawns_on(kind, f)) && sky.max(block) > 8,
		MobCategory::Ambient => {
			// Vanilla `Bat.checkBatSpawnRules`: under the sea level, in the dark.
			let sea = world.dimension_type.sea_level;
			pos.y < sea && (sky.max(block) as u32) <= random(ctx).below(4)
		}
		MobCategory::WaterCreature | MobCategory::WaterAmbient | MobCategory::Axolotls | MobCategory::UndergroundWaterCreature | MobCategory::Misc => false,
	}
}

/// The blocks that an animal spawns on (the vanilla tags `animals_spawnable_on`,
/// `rabbits_spawnable_on`, `goats_spawnable_on` and the others).
pub fn spawns_on(kind: MobKind, floor: &str) -> bool {
	let f = floor.trim_start_matches("minecraft:");
	let snow = matches!(f, "snow" | "snow_block" | "powder_snow");
	match kind {
		MobKind::Rabbit => matches!(f, "grass_block" | "sand") || snow,
		MobKind::PolarBear => matches!(f, "grass_block" | "ice" | "packed_ice") || snow,
		MobKind::Goat => matches!(f, "stone" | "packed_ice" | "gravel" | "grass_block") || snow,
		MobKind::Fox => matches!(f, "grass_block" | "podzol" | "coarse_dirt") || snow,
		MobKind::Parrot => f == "grass_block" || f.ends_with("_leaves") || f.ends_with("_log"),
		MobKind::Ocelot => f == "grass_block" || f.ends_with("_leaves"),
		MobKind::Mooshroom => f == "mycelium",
		MobKind::Frog => matches!(f, "grass_block" | "mud" | "mangrove_roots" | "muddy_mangrove_roots"),
		MobKind::Camel | MobKind::Turtle => f == "sand",
		MobKind::Armadillo => matches!(f, "grass_block" | "red_sand" | "coarse_dirt") || f.ends_with("terracotta"),
		_ => f == "grass_block",
	}
}

/// The vanilla monster light rule (`Monster.isDarkEnoughToSpawn`): no block light, a sky light
/// test, and a light level of at most a random 0 to 7.
fn dark_enough(ctx: &mut GameContext, instance: InstanceId, sky: u8, block: u8, rules: &MobRules) -> bool {
	if sky as u32 > random(ctx).below(32) || block > 0 {
		return false;
	}
	let level = sky.saturating_sub(rules.sky_darkness_in(ctx, instance)).max(block);
	level as u32 <= random(ctx).below(8)
}

/// The spawn rules of the mobs that spawn in water (see the module documentation).
fn can_spawn_in_water(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, kind: MobKind, rules: &MobRules) -> bool {
	let Some(world) = ctx.instances.get(instance) else { return false };
	let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
	let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
	let (Some(floor), Some(feet), Some(top)) = (world.get_block(below), world.get_block(pos), world.get_block(above)) else {
		return false;
	};
	if !is_water(feet) || is_full(top) {
		return false;
	}
	let sea = world.dimension_type.sea_level;
	if kind == MobKind::Axolotl {
		// Vanilla `Axolotl.checkAxolotlSpawnRules`: clay below.
		return block_name(floor) == Some("minecraft:clay");
	}
	if kind == MobKind::GlowSquid {
		// Vanilla `GlowSquid.checkGlowSquidSpawnRules`: 33 blocks or more under the sea level, in
		// the dark.
		let (Some(sky), Some(block)) = (world.sky_light(pos), world.block_light(pos)) else { return false };
		return pos.y <= sea - 33 && sky.max(block) == 0;
	}
	let lush = world.biome(pos).and_then(biome_name).is_some_and(|b| b.ends_with("lush_caves"));
	if kind == MobKind::TropicalFish && lush {
		// Vanilla `TropicalFish.checkTropicalFishSpawnRules`: also in the water of lush caves.
		return is_water(floor) && is_water(top);
	}
	if kind != MobKind::Drowned {
		// Vanilla `WaterAnimal.checkSurfaceWaterAnimalSpawnRules`.
		return (sea - 13..=sea).contains(&pos.y) && is_water(floor) && is_water(top);
	}
	let river = world.biome(pos).and_then(biome_name).is_some_and(|b| b.ends_with("river"));
	let (Some(sky), Some(block)) = (world.sky_light(pos), world.block_light(pos)) else { return false };
	if !dark_enough(ctx, instance, sky, block, rules) {
		return false;
	}
	if river {
		random(ctx).below(15) == 0
	} else {
		random(ctx).below(40) == 0 && pos.y < sea - 5
	}
}
