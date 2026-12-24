//! Vanilla random block ticks (`ServerLevel.tickChunk`): in each tick, each section of each chunk
//! near a player gets `RandomTicks::speed` random blocks (the game rule `random_tick_speed`,
//! vanilla 3). A block with a handler (`register`) gets a call.
//!
//! The chunks that tick are the loaded chunks at most 8 chunks from a player that is not a
//! spectator (the vanilla spawning distance), and inside the world border. Sections with only
//! air do not tick.
//!
//! `enable` adds the resource and the tick listener (the plugins that use random ticks call it;
//! a second call does nothing).

use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::ServerTick;
use scaffolding_core::instance::block::block_by_name;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::{BlockPos, ChunkPos, GameContext, InstanceId};

/// A random tick handler: the instance, the position and the state of the block, and a random
/// source.
pub type RandomTickFn = fn(&mut GameContext, InstanceId, BlockPos, i32, &mut Random);

/// The chunk radius around each player.
const TICK_RADIUS: i32 = 8;

/// The random tick rules and handlers (a resource).
pub struct RandomTicks {
	/// The blocks that each section gets in each tick (the vanilla game rule
	/// `random_tick_speed`, 3). 0 stops random ticks.
	pub speed: u32,
	/// `(first state, last state, handler)` of each registered block.
	handlers: Vec<(i32, i32, RandomTickFn)>,
	random: Random,
}

impl Default for RandomTicks {
	fn default() -> Self {
		Self {
			speed: 3,
			handlers: Vec::new(),
			random: Random::from_counter(),
		}
	}
}

impl RandomTicks {
	/// The handler of a state, if its block has one.
	pub fn handler(&self, state: i32) -> Option<RandomTickFn> {
		self.handlers.iter().find(|(first, last, _)| (*first..=*last).contains(&state)).map(|(_, _, f)| *f)
	}

	fn has_handlers(&self) -> bool {
		!self.handlers.is_empty()
	}
}

/// Add the random tick resource and its tick listener. A second call does nothing.
pub fn enable(ctx: &mut GameContext) {
	if ctx.resources.get::<RandomTicks>().is_some() {
		return;
	}
	ctx.resources.insert(RandomTicks::default());
	ctx.events.on(|ctx, _: &mut ServerTick| tick(ctx));
}

/// Call `handler` for random ticks of a block (`minecraft:turtle_egg` or `turtle_egg`), in all
/// its states. A second handler for the same block replaces the first. Returns false for an
/// unknown block. Calls `enable`.
pub fn register(ctx: &mut GameContext, block: &str, handler: RandomTickFn) -> bool {
	enable(ctx);
	let Some(info) = block_by_name(block) else { return false };
	let count: i32 = info.properties.iter().map(|(_, values)| values.len() as i32).product();
	let (first, last) = (info.first_id, info.first_id + count.max(1) - 1);
	let Some(ticks) = ctx.resources.get_mut::<RandomTicks>() else { return false };
	ticks.handlers.retain(|(f, _, _)| *f != first);
	ticks.handlers.push((first, last, handler));
	true
}

/// Set the random tick speed (the game rule `random_tick_speed`). Calls `enable`.
pub fn set_speed(ctx: &mut GameContext, speed: u32) {
	enable(ctx);
	if let Some(ticks) = ctx.resources.get_mut::<RandomTicks>() {
		ticks.speed = speed;
	}
}

/// One tick of random ticks in all instances.
pub fn tick(ctx: &mut GameContext) {
	let Some(ticks) = ctx.resources.get_mut::<RandomTicks>() else { return };
	if ticks.speed == 0 || !ticks.has_handlers() {
		return;
	}
	let speed = ticks.speed;
	let mut random = Random::new(ticks.random.next_u64());
	let mut hits: Vec<(InstanceId, BlockPos, i32, RandomTickFn)> = Vec::new();
	for (instance, world) in ctx.instances.iter() {
		let centers: Vec<ChunkPos> = ctx
			.players
			.in_instance(instance)
			.filter(|p| p.game_mode != GameMode::Spectator)
			.map(|p| ChunkPos::of_block(p.position.x.floor() as i32, p.position.z.floor() as i32))
			.collect();
		if centers.is_empty() {
			continue;
		}
		let Some(ticks) = ctx.resources.get::<RandomTicks>() else { return };
		for chunk in world.loaded_chunks() {
			let pos = chunk.pos();
			if !centers.iter().any(|c| (c.x - pos.x).abs() <= TICK_RADIUS && (c.z - pos.z).abs() <= TICK_RADIUS) || !world.world_border().contains_chunk(pos) {
				continue;
			}
			for (i, section) in chunk.sections().iter().enumerate() {
				if section.is_empty() {
					continue;
				}
				let base = chunk.min_y() + i as i32 * 16;
				for _ in 0..speed {
					let n = random.below(4096);
					let (x, y, z) = ((n & 15) as u8, base + ((n >> 8) & 15) as i32, ((n >> 4) & 15) as u8);
					let Some(state) = chunk.block(x, y, z) else { continue };
					if let Some(handler) = ticks.handler(state) {
						hits.push((instance, BlockPos::new(pos.x * 16 + x as i32, y, pos.z * 16 + z as i32), state, handler));
					}
				}
			}
		}
	}
	for (instance, pos, state, handler) in hits {
		// An earlier handler can change the block.
		if ctx.instances.get(instance).and_then(|w| w.get_block(pos)) != Some(state) {
			continue;
		}
		handler(ctx, instance, pos, state, &mut random);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::instance::block::default_state;
	use scaffolding_core::instance::dimension::DimensionType;
	use scaffolding_core::instance::generator::{FlatGenerator, FlatLayer};
	use scaffolding_core::sandstone::protocol::game::world::block_states::{BEDROCK, STONE};
	use scaffolding_core::testing;
	use scaffolding_core::{Instance, Lighting, Vec3};
	use std::sync::atomic::{AtomicU32, Ordering};

	static TICKED: AtomicU32 = AtomicU32::new(0);

	fn count(_: &mut GameContext, _: InstanceId, _: BlockPos, _: i32, _: &mut Random) {
		TICKED.fetch_add(1, Ordering::Relaxed);
	}

	#[test]
	fn blocks_near_players_get_random_ticks() {
		let mut ctx = testing::context();
		let ty = DimensionType::OVERWORLD;
		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(STONE, 3)];
		let mut instance = Instance::new(ty, FlatGenerator::new(&ty, &layers, "minecraft:plains")).with_lighting(Lighting::FullBright);
		instance.load_chunk(ChunkPos::new(0, 0));
		instance.load_chunk(ChunkPos::new(20, 0));
		let id = ctx.instances.add(instance);
		let sponge = default_state("sponge").unwrap();
		let world = ctx.instances.get_mut(id).unwrap();
		// A section full of sponges near the player, and one far away.
		for x in 0..16 {
			for z in 0..16 {
				for y in 0..16 {
					world.set_block(BlockPos::new(x, y, z), sponge);
					world.set_block(BlockPos::new(320 + x, y, z), sponge);
				}
			}
		}
		let (_player, _client) = testing::add_player(&mut ctx, "Steve", id, Vec3::new(0.5, 20.0, 0.5), GameMode::Creative);
		assert!(register(&mut ctx, "sponge", count));
		assert!(!register(&mut ctx, "not_a_block", count));
		TICKED.store(0, Ordering::Relaxed);
		for _ in 0..100 {
			tick(&mut ctx);
		}
		// 100 ticks * 3 blocks in the full section near the player, and none from the far chunk.
		assert_eq!(TICKED.load(Ordering::Relaxed), 300);
		set_speed(&mut ctx, 0);
		tick(&mut ctx);
		assert_eq!(TICKED.load(Ordering::Relaxed), 300);
	}
}
