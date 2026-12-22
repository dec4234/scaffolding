//! The water mobs out of water, the vanilla squid swim, and the drowned at night.
//!
//! - Fish, squid and tadpoles out of water lose air (vanilla `WaterAnimal.handleAirSupply`): 300
//!   ticks of air, then 2 drown damage each 20 ticks. They do not swim on land, and a fish on
//!   the ground flops (`tick_water_animal`).
//! - The squid swims in pulses (vanilla `Squid.aiStep` and `SquidRandomMovementGoal`): a new
//!   random direction with a chance of 1 in 25 in each tick, a push when the tentacles close,
//!   and a slow stop between pushes. It stops when no player is in 32 blocks for 100 ticks, and
//!   it swims away from an attacker (`SquidFleeGoal`). Out of water it falls straight down.
//! - The drowned swims up at night (`DrownedSwimUpGoal`) and walks out to a beach
//!   (`DrownedGoToBeachGoal`).

use super::{MobKind, MobState, is_day, mob_state};
use crate::survival::environment::is_water;
use scaffolding_core::entity::ai::{Ai, Goal, GoalFlags};
use scaffolding_core::entity::damage::{DamageSource, DamageType};
use scaffolding_core::instance::block::block_name;
use scaffolding_core::sandstone::protocol::game::world::block_physics::collision_shape;
use scaffolding_core::ui::{Sound, SoundCategory};
use scaffolding_core::{BlockPos, Vec3};
use std::f64::consts::PI;

/// The air of a water mob: 300 ticks.
pub const WATER_MOB_AIR: i32 = 300;

fn block_pos(p: Vec3) -> BlockPos {
	BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32)
}

/// True if the mob touches water (the physics state, or water at the feet).
pub(crate) fn mob_in_water(ai: &Ai) -> bool {
	let Some(e) = ai.ctx.entities.get(ai.entity) else { return false };
	e.physics().is_some_and(|p| p.in_water()) || ai.ctx.instances.get(e.instance()).and_then(|w| w.get_block(block_pos(e.position()))).is_some_and(is_water)
}

/// The air, the flop and the speed of a fish, a squid or a tadpole (see the module
/// documentation). Called by `MobTick` in each tick.
pub(crate) fn tick_water_animal(ai: &mut Ai, s: &MobState) {
	let in_water = mob_in_water(ai);
	// Vanilla `FishMoveControl`: no move out of water.
	ai.mob.movement_speed = if in_water {
		s.kind.entity_type().movement_speed()
	} else {
		0.0
	};
	let air = if in_water {
		WATER_MOB_AIR
	} else {
		s.air - 1
	};
	let drown = air <= -20;
	if let Some(st) = ai.ctx.entities.get_mut(ai.entity).and_then(|e| e.get_mut::<MobState>()) {
		st.air = if drown {
			0
		} else {
			air
		};
	}
	if drown {
		ai.ctx.damage(ai.entity, 2.0, DamageSource::new(DamageType::DROWN));
	}
	if in_water || !matches!(s.kind, MobKind::Cod | MobKind::Salmon | MobKind::Tadpole) {
		return;
	}
	// Vanilla `AbstractFish.aiStep`: a fish on the ground jumps.
	let on_ground = ai.ctx.entities.get(ai.entity).is_some_and(|e| e.on_ground());
	if !on_ground {
		return;
	}
	let (dx, dz) = (ai.random().float() * 2.0 - 1.0, ai.random().float() * 2.0 - 1.0);
	if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
		let v = e.velocity();
		e.set_velocity(Vec3::new(v.x + dx * 0.05, v.y + 0.4, v.z + dz * 0.05));
	}
	let sound = match s.kind {
		MobKind::Cod => "minecraft:entity.cod.flop",
		MobKind::Salmon => "minecraft:entity.salmon.flop",
		_ => "minecraft:entity.tadpole.flop",
	};
	let pitch = 0.8 + ai.random().float() as f32 * 0.4;
	ai.ctx.play_sound_from(ai.entity, &Sound::new(sound).category(SoundCategory::Neutral).pitch(pitch));
}

// ---------------------------------------------------------------------------------------------
// The squid
// ---------------------------------------------------------------------------------------------

/// The swim of a squid (vanilla `Squid.aiStep`, `SquidRandomMovementGoal` and `SquidFleeGoal`).
/// It sets the velocity of the squid in each tick, with no navigator.
#[derive(Debug, Clone)]
pub struct SquidSwim {
	tentacle_movement: f64,
	tentacle_speed: f64,
	/// The direction of the next push (vanilla `movementVector`), in blocks for each tick.
	movement: Vec3,
	/// The velocity of the squid (vanilla `deltaMovement`).
	velocity: Vec3,
	/// The ticks with no player in 32 blocks (vanilla `noActionTime`).
	no_action: u32,
	flee_ticks: u32,
}

impl Default for SquidSwim {
	fn default() -> Self {
		Self::new()
	}
}

impl SquidSwim {
	pub fn new() -> Self {
		Self {
			tentacle_movement: 0.0,
			tentacle_speed: 0.0,
			movement: Vec3::default(),
			velocity: Vec3::default(),
			no_action: 0,
			flee_ticks: 0,
		}
	}

	fn new_tentacle_speed(ai: &mut Ai) -> f64 {
		1.0 / (ai.random().float() + 1.0) * 0.2
	}

	/// Vanilla `SquidRandomMovementGoal.tick`.
	fn random_movement(&mut self, ai: &mut Ai, in_water: bool) {
		if self.no_action > 100 {
			self.movement = Vec3::default();
		} else if ai.random().below(25) == 0 || !in_water || self.movement == Vec3::default() {
			let angle = ai.random().float() * PI * 2.0;
			let y = -0.1 + ai.random().float() * 0.2;
			self.movement = Vec3::new(angle.cos() * 0.2, y, angle.sin() * 0.2);
		}
	}

	/// Vanilla `SquidFleeGoal`: away from the attacker of the last 100 ticks in 10 blocks, faster
	/// when it is near.
	fn flee(&mut self, ai: &mut Ai, in_water: bool) {
		let attacker = ai
			.ctx
			.health(ai.entity)
			.and_then(|h| h.last_attacker())
			.filter(|(_, tick)| ai.ctx.tick.saturating_sub(*tick) < 100)
			.map(|(a, _)| a);
		let Some(attacker) = attacker.filter(|_| in_water) else {
			self.flee_ticks = 0;
			return;
		};
		let Some((instance, a)) = ai.ctx.position_of(attacker) else { return };
		let p = ai.position();
		let mut v = Vec3::new(p.x - a.x, p.y - a.y, p.z - a.z);
		let distance = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
		if instance != ai.instance() || distance >= 10.0 {
			self.flee_ticks = 0;
			return;
		}
		self.flee_ticks += 1;
		let next = ai.ctx.instances.get(instance).and_then(|w| w.get_block(block_pos(Vec3::new(p.x + v.x, p.y + v.y, p.z + v.z))));
		let air = next.and_then(block_name) == Some("minecraft:air");
		if !next.is_some_and(is_water) && !air {
			return;
		}
		if distance > 0.0 {
			let mut scale = 3.0;
			if distance > 5.0 {
				scale -= (distance - 5.0) / 5.0;
			}
			let scale = if scale > 0.0 {
				scale / distance
			} else {
				1.0 / distance
			};
			v = Vec3::new(v.x * scale, v.y * scale, v.z * scale);
		}
		if air {
			v.y = 0.0;
		}
		self.movement = Vec3::new(v.x / 20.0, v.y / 20.0, v.z / 20.0);
	}
}

impl Goal for SquidSwim {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, _ai: &mut Ai) -> bool {
		true
	}

	fn start(&mut self, ai: &mut Ai) {
		if self.tentacle_speed == 0.0 {
			self.tentacle_speed = Self::new_tentacle_speed(ai);
		}
		ai.stop_walking();
	}

	fn tick(&mut self, ai: &mut Ai) {
		let p = ai.position();
		let instance = ai.instance();
		let near_player = ai
			.ctx
			.players
			.in_instance(instance)
			.any(|pl| (pl.position.x - p.x).powi(2) + (pl.position.y - p.y).powi(2) + (pl.position.z - p.z).powi(2) <= 32.0 * 32.0);
		self.no_action = if near_player {
			0
		} else {
			self.no_action.saturating_add(1)
		};
		let in_water = mob_in_water(ai);
		self.random_movement(ai, in_water);
		self.flee(ai, in_water);

		self.tentacle_movement += self.tentacle_speed;
		if self.tentacle_movement > PI * 2.0 {
			self.tentacle_movement -= PI * 2.0;
			if ai.random().below(10) == 0 {
				self.tentacle_speed = Self::new_tentacle_speed(ai);
			}
		}
		let Some(e) = ai.ctx.entities.get_mut(ai.entity) else { return };
		if in_water {
			if self.tentacle_movement < PI {
				if self.tentacle_movement / PI > 0.75 {
					self.velocity = self.movement;
				}
			} else {
				self.velocity = Vec3::new(self.velocity.x * 0.9, self.velocity.y * 0.9, self.velocity.z * 0.9);
			}
			e.set_velocity(self.velocity);
			let horizontal = self.velocity.x.hypot(self.velocity.z);
			if horizontal > 1.0e-4 {
				let yaw = scaffolding_core::entity::ai::yaw_of(self.velocity.x, self.velocity.z);
				let body = e.yaw() + scaffolding_core::entity::ai::wrap_degrees(yaw - e.yaw()) * 0.1;
				e.set_rotation(body, 0.0);
				e.set_head_yaw(body);
			}
		} else {
			// Out of water: no move on X and Z, and the physics makes it fall.
			let v = e.velocity();
			self.velocity = Vec3::new(0.0, v.y, 0.0);
			e.set_velocity(self.velocity);
		}
	}
}

// ---------------------------------------------------------------------------------------------
// The drowned at night
// ---------------------------------------------------------------------------------------------

fn sea_level(ai: &Ai) -> i32 {
	ai.ctx.instances.get(ai.instance()).map_or(63, |w| w.dimension_type.sea_level)
}

fn set_land_goal(ai: &mut Ai, goal: Option<Vec3>) {
	if let Some(st) = ai.ctx.entities.get_mut(ai.entity).and_then(|e| e.get_mut::<MobState>()) {
		st.land_goal = goal;
	}
}

/// A drowned in water swims up to the surface at night (vanilla `DrownedSwimUpGoal`): while it
/// is more than 2 blocks under the sea level. `MobTick` pushes it up (`MobState::land_goal`).
#[derive(Debug, Clone)]
pub struct DrownedSwimUp {
	pub speed: f64,
}

impl DrownedSwimUp {
	pub fn new(speed: f64) -> Self {
		Self {
			speed,
		}
	}
}

impl Goal for DrownedSwimUp {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		!is_day(ai.ctx, ai.instance()) && mob_in_water(ai) && ai.position().y < (sea_level(ai) - 2) as f64
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		!is_day(ai.ctx, ai.instance()) && mob_in_water(ai) && ai.position().y < (sea_level(ai) - 1) as f64
	}

	fn start(&mut self, ai: &mut Ai) {
		let p = ai.position();
		let goal = Vec3::new(p.x, (sea_level(ai) - 1) as f64, p.z);
		set_land_goal(ai, Some(goal));
	}

	fn tick(&mut self, ai: &mut Ai) {
		// Vanilla: a point at most 4 blocks away in the direction of the surface.
		if ai.mob.navigator.is_done() {
			let p = ai.position();
			let (dx, dz) = (ai.random().range(-4.0, 4.0), ai.random().range(-4.0, 4.0));
			let y = (sea_level(ai) - 1) as f64;
			ai.walk_to_new(Vec3::new(p.x + dx, y.min(p.y + 8.0), p.z + dz), self.speed);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		set_land_goal(ai, None);
		ai.stop_walking();
	}
}

/// A drowned in water near the surface walks out to land at night (vanilla
/// `DrownedGoToBeachGoal`, a `MoveToBlockGoal` with a range of 8 blocks): to the nearest block
/// with a full top and two blocks of air above it.
#[derive(Debug, Clone)]
pub struct DrownedGoToBeach {
	pub speed: f64,
	target: Option<BlockPos>,
	cooldown: u32,
	ticks: u32,
}

impl DrownedGoToBeach {
	pub fn new(speed: f64) -> Self {
		Self {
			speed,
			target: None,
			cooldown: 0,
			ticks: 0,
		}
	}

	fn valid(ai: &Ai, pos: BlockPos) -> bool {
		let Some(world) = ai.ctx.instances.get(ai.instance()) else { return false };
		let air = |y: i32| world.get_block(BlockPos::new(pos.x, y, pos.z)).and_then(block_name) == Some("minecraft:air");
		let floor = world
			.get_block(pos)
			.is_some_and(|state| collision_shape(state).is_some_and(|shapes| shapes.iter().any(|b| b[4] >= 1.0 && b[0] <= 0.0 && b[3] >= 1.0)));
		floor && air(pos.y + 1) && air(pos.y + 2)
	}

	/// The nearest valid block (vanilla `MoveToBlockGoal.findNearestBlock`).
	fn find(ai: &Ai) -> Option<BlockPos> {
		let at = block_pos(ai.position());
		let mut best: Option<(BlockPos, i32)> = None;
		for dy in [-1, 0, -2, 1, -3] {
			for dx in -8..=8 {
				for dz in -8..=8 {
					let pos = BlockPos::new(at.x + dx, at.y + dy, at.z + dz);
					let d = dx * dx + dz * dz + dy * dy;
					if best.is_some_and(|(_, bd)| bd <= d) {
						continue;
					}
					if Self::valid(ai, pos) {
						best = Some((pos, d));
					}
				}
			}
		}
		best.map(|(pos, _)| pos)
	}

	fn goal_point(pos: BlockPos) -> Vec3 {
		Vec3::new(pos.x as f64 + 0.5, (pos.y + 1) as f64, pos.z as f64 + 0.5)
	}
}

impl Goal for DrownedGoToBeach {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if self.cooldown > 0 {
			self.cooldown -= 1;
			return false;
		}
		self.cooldown = 100 + ai.random().below(100);
		if is_day(ai.ctx, ai.instance()) || !mob_in_water(ai) || ai.position().y < (sea_level(ai) - 3) as f64 {
			return false;
		}
		self.target = Self::find(ai);
		self.target.is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		let Some(target) = self.target else { return false };
		let p = ai.position();
		let goal = Self::goal_point(target);
		let arrived = (goal.x - p.x).powi(2) + (goal.z - p.z).powi(2) < 1.0 && (goal.y - p.y).abs() < 1.0;
		!is_day(ai.ctx, ai.instance()) && self.ticks <= 1200 && !arrived && Self::valid(ai, target)
	}

	fn start(&mut self, ai: &mut Ai) {
		self.ticks = 0;
		set_land_goal(ai, self.target.map(Self::goal_point));
		if let Some(target) = self.target {
			ai.walk_to_new(Self::goal_point(target), self.speed);
		}
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks += 1;
		if self.ticks.is_multiple_of(40)
			&& let Some(target) = self.target
		{
			ai.walk_to(Self::goal_point(target), self.speed);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.target = None;
		set_land_goal(ai, None);
		ai.stop_walking();
	}
}

/// The drowned swims up to a target that is higher, and at night to the surface or a beach
/// (vanilla `DrownedMoveControl`): in water it goes up when the point is higher, and to a beach
/// it swims in its direction.
pub(crate) fn tick_drowned(ai: &mut Ai) {
	let target = ai.target().and_then(|t| ai.ctx.position_of(t)).map(|(_, t)| t);
	let land = mob_state(ai.ctx, ai.entity).and_then(|s| s.land_goal);
	let Some(goal) = target.or(land) else { return };
	let Some(e) = ai.ctx.entities.get_mut(ai.entity) else { return };
	if !e.physics().is_some_and(|p| p.in_water()) {
		return;
	}
	let p = e.position();
	let mut v = e.velocity();
	if goal.y > p.y + 0.5 {
		v.y = v.y.max(0.0) + 0.04;
	}
	if target.is_none() {
		let (dx, dz) = (goal.x - p.x, goal.z - p.z);
		let length = dx.hypot(dz);
		if length > 0.5 {
			v.x += dx / length * 0.01;
			v.z += dz / length * 0.01;
		}
	}
	e.set_velocity(v);
}
