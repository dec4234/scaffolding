//! The egg blocks of the mobs: turtle eggs, frogspawn and sniffer eggs.
//!
//! - A turtle that bred lays 1 to 4 eggs on sand (`turtle_egg`, vanilla `TurtleLayEggGoal`). A
//!   random tick of an egg on sand cracks it (`hatch` 0 to 2) with a chance of 1 in 500, or
//!   always between 0.65 and 0.69 of the day (late at night, about 21050 to 22000 ticks); a
//!   random tick at `hatch` 2
//!   breaks the block and hatches baby turtles with the egg position as their home (vanilla
//!   `TurtleEggBlock.randomTick`).
//! - A frog that bred lays frogspawn on water (vanilla `TryLaySpawnOnWaterNearLand`). It hatches
//!   2 to 5 tadpoles 3600 to 12000 ticks later (vanilla `FrogspawnBlock`, a scheduled tick).
//! - Two sniffers that breed drop a sniffer egg item (vanilla `Sniffer.spawnChildFromBreeding`).
//!   A placed egg cracks in 3 steps and hatches a baby sniffer: 24000 ticks in all, or 12000 on a
//!   moss block (vanilla `SnifferEggBlock`, scheduled ticks).
//!
//! Frogspawn and sniffer eggs that have no scheduled tick (placed by a player, or loaded from a
//! world) get one at their next random tick. `MobsPlugin` enables all of this.

use super::{MobKind, MobState, create, create_baby};
use crate::random_ticks;
use crate::survival::environment::is_water;
use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::BlockTick;
use scaffolding_core::instance::block::{block_name, default_state, property, with_property};
use scaffolding_core::sandstone::protocol::game::world::block_states::AIR;
use scaffolding_core::ui::{Sound, SoundCategory};
use scaffolding_core::{BlockPos, GameContext, InstanceId, Vec3};

/// The vanilla hatch time of a sniffer egg, and on a moss block.
pub const SNIFFER_HATCH_TICKS: u32 = 24000;
pub const SNIFFER_BOOSTED_HATCH_TICKS: u32 = 12000;

fn name(state: i32) -> &'static str {
	block_name(state).map_or("", |n| n.trim_start_matches("minecraft:"))
}

fn block(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> Option<i32> {
	ctx.instances.get(instance)?.get_block(pos)
}

fn sound_at(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, sound: &str, volume: f32, random: &mut Random) {
	let pitch = 0.9 + random.float() as f32 * 0.2;
	let at = Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
	ctx.play_sound(instance, at, &Sound::new(sound).category(SoundCategory::Blocks).volume(volume).pitch(pitch));
}

fn int_property(state: i32, key: &str) -> i32 {
	property(state, key).and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// Add the random ticks and the scheduled ticks of the egg blocks. A second call does nothing.
pub(crate) fn enable(ctx: &mut GameContext) {
	if ctx.resources.get::<EggsEnabled>().is_some() {
		return;
	}
	ctx.resources.insert(EggsEnabled);
	random_ticks::register(ctx, "turtle_egg", turtle_egg_tick);
	random_ticks::register(ctx, "frogspawn", ensure_scheduled);
	random_ticks::register(ctx, "sniffer_egg", ensure_scheduled);
	ctx.events.on(|ctx, e: &mut BlockTick| match name(e.block) {
		"frogspawn" => hatch_frogspawn(ctx, e.instance, e.position),
		"sniffer_egg" => crack_sniffer_egg(ctx, e.instance, e.position, e.block),
		_ => {}
	});
}

struct EggsEnabled;

// ---------------------------------------------------------------------------------------------
// Turtle eggs
// ---------------------------------------------------------------------------------------------

/// Vanilla `TurtleEggBlock.shouldUpdateHatchLevel`: always between 0.65 and 0.69 of the day,
/// else with a chance of 1 in 500. `time_of_day` is in ticks (0 to 23999).
pub fn turtle_egg_should_hatch(time_of_day: i64, random: &mut Random) -> bool {
	let f = celestial_angle(time_of_day);
	(f > 0.65 && f < 0.69) || random.below(500) == 0
}

/// The vanilla `DimensionType.timeOfDay` fraction of a time of day.
pub fn celestial_angle(time_of_day: i64) -> f64 {
	let d = ((time_of_day.rem_euclid(24000)) as f64 / 24000.0 - 0.25).rem_euclid(1.0);
	let e = 0.5 - (d * std::f64::consts::PI).cos() / 2.0;
	(d * 2.0 + e) / 3.0
}

fn on_sand(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> bool {
	block(ctx, instance, pos.offset(0, -1, 0)).is_some_and(|b| matches!(name(b), "sand" | "red_sand" | "suspicious_sand"))
}

/// The random tick of a turtle egg (see the module documentation).
pub fn turtle_egg_tick(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, state: i32, random: &mut Random) {
	let time = ctx.instances.get(instance).map_or(0, |w| w.time().time_of_day());
	if !turtle_egg_should_hatch(time, random) || !on_sand(ctx, instance, pos) {
		return;
	}
	let hatch = int_property(state, "hatch");
	if hatch < 2 {
		sound_at(ctx, instance, pos, "minecraft:entity.turtle.egg_crack", 0.7, random);
		if let Some(next) = with_property(state, "hatch", &(hatch + 1).to_string())
			&& let Some(world) = ctx.instances.get_mut(instance)
		{
			world.set_block(pos, next);
		}
		return;
	}
	sound_at(ctx, instance, pos, "minecraft:entity.turtle.egg_hatch", 0.7, random);
	if let Some(world) = ctx.instances.get_mut(instance) {
		world.set_block(pos, AIR);
	}
	for i in 0..int_property(state, "eggs").max(1) {
		let at = Vec3::new(pos.x as f64 + 0.3 + i as f64 * 0.2, pos.y as f64, pos.z as f64 + 0.3);
		let mut baby = create_baby(MobKind::Turtle, at);
		if let Some(s) = baby.get_mut::<MobState>() {
			s.home = Some([pos.x, pos.y, pos.z]);
		}
		ctx.spawn_entity(instance, baby);
	}
}

/// Place 1 to 4 turtle eggs at `pos` (on sand). Returns false if the place is not free.
pub fn lay_turtle_eggs(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, random: &mut Random) -> bool {
	if !block(ctx, instance, pos).is_some_and(|b| name(b) == "air") || !on_sand(ctx, instance, pos) {
		return false;
	}
	let eggs = 1 + random.below(4);
	let Some(state) = default_state("turtle_egg").and_then(|s| with_property(s, "eggs", &eggs.to_string())) else { return false };
	sound_at(ctx, instance, pos, "minecraft:entity.turtle.lay_egg", 0.3, random);
	ctx.instances.get_mut(instance).is_some_and(|w| w.set_block(pos, state))
}

// ---------------------------------------------------------------------------------------------
// Frogspawn and sniffer eggs
// ---------------------------------------------------------------------------------------------

/// The delay of the hatch tick of a block: frogspawn 3600 to 12000 ticks, a sniffer egg a third
/// of its hatch time (each of 3 steps) with up to 300 ticks of difference.
fn hatch_delay(ctx: &GameContext, instance: InstanceId, pos: BlockPos, state: i32, random: &mut Random) -> u32 {
	match name(state) {
		"frogspawn" => 3600 + random.below(8401),
		_ => {
			let boosted = block(ctx, instance, pos.offset(0, -1, 0)).is_some_and(|b| name(b) == "moss_block");
			let time = if boosted {
				SNIFFER_BOOSTED_HATCH_TICKS
			} else {
				SNIFFER_HATCH_TICKS
			};
			(time / 3 + random.below(601)).saturating_sub(300).max(1)
		}
	}
}

/// A random tick of frogspawn or a sniffer egg: schedule its hatch tick if it has none.
fn ensure_scheduled(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, state: i32, random: &mut Random) {
	if !ctx.has_block_tick(instance, pos) {
		let delay = hatch_delay(ctx, instance, pos, state, random);
		ctx.schedule_block_tick(instance, pos, delay);
	}
}

/// Place frogspawn on the water at `pos` (the air block above the water) and schedule its hatch.
/// Returns false if the place is not right.
pub fn lay_frogspawn(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, random: &mut Random) -> bool {
	let water_below = block(ctx, instance, pos.offset(0, -1, 0)).is_some_and(is_water);
	if !water_below || !block(ctx, instance, pos).is_some_and(|b| name(b) == "air") {
		return false;
	}
	let Some(state) = default_state("frogspawn") else { return false };
	if !ctx.instances.get_mut(instance).is_some_and(|w| w.set_block(pos, state)) {
		return false;
	}
	sound_at(ctx, instance, pos, "minecraft:entity.frog.lay_spawn", 1.0, random);
	let delay = hatch_delay(ctx, instance, pos, state, random);
	ctx.schedule_block_tick(instance, pos, delay);
	true
}

/// Frogspawn hatches 2 to 5 tadpoles in the water below it.
fn hatch_frogspawn(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos) {
	let mut random = Random::new(ctx.tick ^ (pos.x as u64).rotate_left(21) ^ pos.z as u64);
	if let Some(world) = ctx.instances.get_mut(instance) {
		world.set_block(pos, AIR);
	}
	sound_at(ctx, instance, pos, "minecraft:block.frogspawn.hatch", 1.0, &mut random);
	for _ in 0..2 + random.below(4) {
		let at = Vec3::new(pos.x as f64 + 0.2 + random.float() * 0.6, pos.y as f64 - 0.8, pos.z as f64 + 0.2 + random.float() * 0.6);
		ctx.spawn_entity(instance, create(MobKind::Tadpole, at));
	}
}

/// A step of a sniffer egg: crack it, or hatch a baby sniffer at the last step.
fn crack_sniffer_egg(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, state: i32) {
	let mut random = Random::new(ctx.tick ^ (pos.x as u64).rotate_left(29) ^ pos.z as u64);
	let hatch = int_property(state, "hatch");
	if hatch < 2 {
		sound_at(ctx, instance, pos, "minecraft:block.sniffer_egg.crack", 0.7, &mut random);
		let Some(next) = with_property(state, "hatch", &(hatch + 1).to_string()) else { return };
		if let Some(world) = ctx.instances.get_mut(instance) {
			world.set_block(pos, next);
		}
		let delay = hatch_delay(ctx, instance, pos, next, &mut random);
		ctx.schedule_block_tick(instance, pos, delay);
		return;
	}
	sound_at(ctx, instance, pos, "minecraft:block.sniffer_egg.hatch", 0.7, &mut random);
	if let Some(world) = ctx.instances.get_mut(instance) {
		world.set_block(pos, AIR);
	}
	let baby = create_baby(MobKind::Sniffer, Vec3::new(pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5));
	ctx.spawn_entity(instance, baby);
}
