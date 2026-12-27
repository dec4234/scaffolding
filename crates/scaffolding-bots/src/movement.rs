//! The movement of the client of a bot: the vanilla player movement (`LocalPlayer.aiStep` and
//! `LivingEntity.travel`) on top of the physics step of the core. The server does not move
//! players, so the bot moves itself, like a vanilla client, and sends its position.
//!
//! - Walking: the movement speed is 0.1 (0.13 when sprinting). On the ground the acceleration
//!   is `speed * 0.216 / friction^3`, in the air 0.02 (0.026 when sprinting). The keys give at
//!   most a vector of length 1, times 0.98. Sneaking multiplies the input by 0.3, and an item in
//!   use (food, a bow, a shield) by 0.2.
//! - Jumping: 0.42 up, and 0.2 forward when sprinting. Holding the jump key jumps again at most
//!   every 10 ticks. In water and lava the jump key swims up, and on a ladder it climbs.
//! - Flying (creative mode, spectator mode, or a player that may fly): no gravity, the jump and
//!   sneak keys move up and down by 0.15, and the drag is 0.6 on Y.

use scaffolding_core::entity::physics::{self, Physics};
use scaffolding_core::entity::{Aabb, EntityType};
use scaffolding_core::{Instance, Vec3};

/// The movement speed attribute of a player.
pub const WALK_SPEED: f64 = 0.1;
/// The jump velocity of a player.
pub const JUMP_VELOCITY: f64 = 0.42;
/// The flying speed of a player (the abilities default).
pub const FLY_SPEED: f64 = 0.05;
/// The width of the bounding box of a player.
pub const PLAYER_WIDTH: f64 = 0.6;
/// The height of the bounding box of a standing player.
pub const PLAYER_HEIGHT: f64 = 1.8;
/// The eye height of a standing player.
pub const EYE_HEIGHT: f64 = 1.62;

/// The keys of one tick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MoveInput {
	/// 1 forward, -1 backward.
	pub forward: f32,
	/// 1 left, -1 right (the vanilla sign).
	pub strafe: f32,
	pub jump: bool,
	pub sprint: bool,
	pub sneak: bool,
	/// An item is in use (eating, a bow, a shield): the movement is slower.
	pub using_item: bool,
}

/// The movement state of the client of a bot.
#[derive(Debug, Clone)]
pub struct Motion {
	pub position: Vec3,
	pub velocity: Vec3,
	pub on_ground: bool,
	/// A block stopped the last move on X or Z.
	pub horizontal_collision: bool,
	/// The player flies (see the module documentation).
	pub flying: bool,
	/// The player moves through blocks (spectator mode).
	pub no_clip: bool,
	physics: Physics,
	boxes: Vec<Aabb>,
	jump_delay: u8,
}

impl Motion {
	pub fn new(position: Vec3) -> Self {
		let mut physics = Physics::for_type(EntityType::player());
		physics.width = PLAYER_WIDTH;
		physics.height = PLAYER_HEIGHT;
		physics.pushable = false;
		Self {
			position,
			velocity: Vec3::default(),
			on_ground: false,
			horizontal_collision: false,
			flying: false,
			no_clip: false,
			physics,
			boxes: Vec::new(),
			jump_delay: 0,
		}
	}

	/// The position of the eyes.
	pub fn eye(&self) -> Vec3 {
		Vec3::new(self.position.x, self.position.y + EYE_HEIGHT, self.position.z)
	}

	pub fn in_water(&self) -> bool {
		self.physics.in_water()
	}

	pub fn in_lava(&self) -> bool {
		self.physics.in_lava()
	}

	pub fn is_climbing(&self) -> bool {
		self.physics.is_climbing()
	}

	/// The server moved the player (a teleport): the new position and velocity.
	pub fn teleport(&mut self, position: Vec3, velocity: Vec3) {
		self.position = position;
		self.velocity = velocity;
		self.physics.set_fall_distance(0.0);
		self.jump_delay = 0;
	}

	/// One tick of movement with the keys `input` and the look direction `yaw` (degrees).
	/// Returns false if the chunks around the player are not loaded: then the player does not
	/// move.
	pub fn tick(&mut self, instance: &Instance, input: &MoveInput, yaw: f32) -> bool {
		if self.flying {
			return self.fly(instance, input, yaw);
		}
		let mut velocity = self.velocity;

		// The vanilla jump: on the ground, at most every 10 ticks while the key is held.
		self.jump_delay = self.jump_delay.saturating_sub(1);
		let in_fluid = self.physics.in_water() || self.physics.in_lava();
		if input.jump {
			if self.on_ground && !in_fluid && self.jump_delay == 0 {
				velocity.y = JUMP_VELOCITY;
				if input.sprint && input.forward > 0.0 {
					let r = (yaw as f64).to_radians();
					velocity.x -= r.sin() * 0.2;
					velocity.z += r.cos() * 0.2;
				}
				self.jump_delay = 10;
			}
		} else {
			self.jump_delay = 0;
		}
		self.physics.jumping = input.jump;

		let mut forward = input.forward.clamp(-1.0, 1.0) as f64;
		let mut strafe = input.strafe.clamp(-1.0, 1.0) as f64;
		if input.sneak {
			forward *= 0.3;
			strafe *= 0.3;
		}
		if input.using_item {
			forward *= 0.2;
			strafe *= 0.2;
		}
		let sprinting = input.sprint && input.forward > 0.0 && !input.sneak && !input.using_item;
		let speed = if in_fluid {
			0.02
		} else if self.on_ground {
			let friction = physics::friction(instance, self.position);
			WALK_SPEED
				* if sprinting {
					1.3
				} else {
					1.0
				}
				* (0.216 / (friction * friction * friction))
		} else if sprinting {
			0.026
		} else {
			0.02
		};
		let input_vector = relative_move(strafe * 0.98, forward * 0.98, speed, yaw);
		velocity.x += input_vector.x;
		velocity.z += input_vector.z;

		let Some(step) = physics::step(instance, &mut self.physics, self.position, velocity, self.on_ground, &mut self.boxes) else {
			return false;
		};
		self.position = step.position;
		self.velocity = step.velocity;
		self.on_ground = step.on_ground;
		self.horizontal_collision = self.physics.collided_horizontally();
		true
	}

	/// The vanilla creative flight.
	fn fly(&mut self, instance: &Instance, input: &MoveInput, yaw: f32) -> bool {
		let mut velocity = self.velocity;
		if input.sneak {
			velocity.y -= FLY_SPEED * 3.0;
		}
		if input.jump {
			velocity.y += FLY_SPEED * 3.0;
		}
		let speed = FLY_SPEED
			* if input.sprint {
				2.0
			} else {
				1.0
			};
		let v = relative_move(input.strafe.clamp(-1.0, 1.0) as f64 * 0.98, input.forward.clamp(-1.0, 1.0) as f64 * 0.98, speed, yaw);
		velocity.x += v.x;
		velocity.z += v.z;
		let movement = Vec3::new(velocity.x.clamp(-10.0, 10.0), velocity.y.clamp(-10.0, 10.0), velocity.z.clamp(-10.0, 10.0));
		let moved = if self.no_clip {
			movement
		} else {
			let aabb = Aabb::of_entity(self.position, PLAYER_WIDTH, PLAYER_HEIGHT);
			if !physics::collect_boxes(instance, &aabb.expand_towards(movement), &mut self.boxes) {
				return false;
			}
			physics::collide(&self.boxes, &aabb, movement)
		};
		self.horizontal_collision = (moved.x - movement.x).abs() > 1e-5 || (moved.z - movement.z).abs() > 1e-5;
		self.on_ground = moved.y != movement.y && movement.y < 0.0;
		self.position = Vec3::new(self.position.x + moved.x, self.position.y + moved.y, self.position.z + moved.z);
		self.velocity = Vec3::new(
			if moved.x != movement.x {
				0.0
			} else {
				velocity.x * 0.91
			},
			if moved.y != movement.y {
				0.0
			} else {
				velocity.y * 0.6
			},
			if moved.z != movement.z {
				0.0
			} else {
				velocity.z * 0.91
			},
		);
		true
	}
}

/// The vanilla `Entity.getInputVector`: the keys `(strafe, forward)` as a world vector of
/// length `speed` at most, turned by `yaw`.
pub fn relative_move(strafe: f64, forward: f64, speed: f64, yaw: f32) -> Vec3 {
	let length_sq = strafe * strafe + forward * forward;
	if length_sq < 1.0e-7 {
		return Vec3::default();
	}
	let (mut x, mut z) = (strafe, forward);
	if length_sq > 1.0 {
		let length = length_sq.sqrt();
		x /= length;
		z /= length;
	}
	x *= speed;
	z *= speed;
	let r = (yaw as f64).to_radians();
	let (sin, cos) = (r.sin(), r.cos());
	Vec3::new(x * cos - z * sin, 0.0, z * cos + x * sin)
}

/// The unit direction of a look (yaw and pitch in degrees, the Minecraft convention).
pub fn look_direction(yaw: f32, pitch: f32) -> Vec3 {
	let (y, p) = ((yaw as f64).to_radians(), (pitch as f64).to_radians());
	Vec3::new(-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos())
}

/// The yaw and the pitch from `from` to `to`.
pub fn angles_to(from: Vec3, to: Vec3) -> (f32, f32) {
	let (dx, dy, dz) = (to.x - from.x, to.y - from.y, to.z - from.z);
	let horizontal = (dx * dx + dz * dz).sqrt();
	let yaw = scaffolding_core::entity::ai::yaw_of(dx, dz);
	let pitch = -(dy.atan2(horizontal).to_degrees()) as f32;
	(scaffolding_core::entity::ai::wrap_degrees(yaw), pitch.clamp(-90.0, 90.0))
}

/// The distance along the ray from `origin` in the unit direction `dir` to the box, or `None` if
/// the ray misses it. An origin in the box gives 0.
pub fn ray_box(origin: Vec3, dir: Vec3, b: &Aabb) -> Option<f64> {
	let mut near = 0.0f64;
	let mut far = f64::INFINITY;
	for (o, d, min, max) in [(origin.x, dir.x, b.min.x, b.max.x), (origin.y, dir.y, b.min.y, b.max.y), (origin.z, dir.z, b.min.z, b.max.z)] {
		if d.abs() < 1e-12 {
			if o < min || o > max {
				return None;
			}
			continue;
		}
		let (mut t0, mut t1) = ((min - o) / d, (max - o) / d);
		if t0 > t1 {
			std::mem::swap(&mut t0, &mut t1);
		}
		near = near.max(t0);
		far = far.min(t1);
		if near > far {
			return None;
		}
	}
	Some(near)
}

/// The distance from a point to the nearest point of a box (0 inside it).
pub fn box_distance(point: Vec3, b: &Aabb) -> f64 {
	let dx = (b.min.x - point.x).max(0.0).max(point.x - b.max.x);
	let dy = (b.min.y - point.y).max(0.0).max(point.y - b.max.y);
	let dz = (b.min.z - point.z).max(0.0).max(point.z - b.max.z);
	(dx * dx + dy * dy + dz * dz).sqrt()
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::instance::dimension::DimensionType;
	use scaffolding_core::instance::generator::{FlatGenerator, FlatLayer};
	use scaffolding_core::sandstone::protocol::game::world::block_states::STONE;
	use scaffolding_core::{BlockPos, ChunkPos};

	/// Stone up to y = -1, so the ground top is y = 0.
	fn world() -> Instance {
		let dim = DimensionType::OVERWORLD;
		let mut instance = Instance::new(dim, FlatGenerator::new(&dim, &[FlatLayer::new(STONE, 64)], "minecraft:plains"));
		for x in -2..2 {
			for z in -2..2 {
				instance.load_chunk(ChunkPos::new(x, z));
			}
		}
		instance
	}

	fn walk(instance: &Instance, motion: &mut Motion, input: MoveInput, ticks: usize) {
		for _ in 0..ticks {
			assert!(motion.tick(instance, &input, 0.0));
		}
	}

	#[test]
	fn walking_and_sprinting_reach_the_vanilla_speeds() {
		let instance = world();
		let mut motion = Motion::new(Vec3::new(0.5, 0.0, 0.5));
		motion.on_ground = true;
		let input = MoveInput {
			forward: 1.0,
			..Default::default()
		};
		walk(&instance, &mut motion, input, 40);
		let before = motion.position.z;
		walk(&instance, &mut motion, input, 20);
		let walk_speed = (motion.position.z - before) / 20.0;
		// Vanilla: 4.317 blocks each second.
		assert!((walk_speed - 0.2158).abs() < 0.003, "{walk_speed}");
		assert_eq!(motion.position.y, 0.0);
		assert!(motion.on_ground);

		let sprint = MoveInput {
			sprint: true,
			..input
		};
		walk(&instance, &mut motion, sprint, 40);
		let before = motion.position.z;
		walk(&instance, &mut motion, sprint, 20);
		let sprint_speed = (motion.position.z - before) / 20.0;
		// Vanilla: 5.612 blocks each second.
		assert!((sprint_speed - 0.2806).abs() < 0.004, "{sprint_speed}");
	}

	#[test]
	fn a_jump_goes_up_one_block_and_a_quarter_and_lands() {
		let instance = world();
		let mut motion = Motion::new(Vec3::new(0.5, 0.0, 0.5));
		motion.on_ground = true;
		let mut top: f64 = 0.0;
		let jump = MoveInput {
			jump: true,
			..Default::default()
		};
		assert!(motion.tick(&instance, &jump, 0.0));
		for _ in 0..20 {
			assert!(motion.tick(&instance, &MoveInput::default(), 0.0));
			top = top.max(motion.position.y);
		}
		assert!((top - 1.2522).abs() < 0.01, "{top}");
		assert_eq!(motion.position.y, 0.0);
		assert!(motion.on_ground);
	}

	#[test]
	fn walls_stop_the_player_and_steps_are_climbed() {
		let mut instance = world();
		for x in -2..3 {
			instance.set_block(BlockPos::new(x, 0, 3), STONE);
			instance.set_block(BlockPos::new(x, 1, 3), STONE);
		}
		let mut motion = Motion::new(Vec3::new(0.5, 0.0, 0.5));
		motion.on_ground = true;
		let input = MoveInput {
			forward: 1.0,
			..Default::default()
		};
		walk(&instance, &mut motion, input, 30);
		assert!((motion.position.z - 2.7).abs() < 1e-6, "{}", motion.position.z);
		assert!(motion.horizontal_collision);
	}

	#[test]
	fn the_input_vector_follows_the_yaw() {
		// Yaw 0 looks to +Z, yaw 90 to -X.
		let v = relative_move(0.0, 1.0, 1.0, 0.0);
		assert!((v.z - 1.0).abs() < 1e-9 && v.x.abs() < 1e-9);
		let v = relative_move(0.0, 1.0, 1.0, 90.0);
		assert!((v.x + 1.0).abs() < 1e-9 && v.z.abs() < 1e-9);
		// Left (positive strafe) at yaw 0 is +X.
		let v = relative_move(1.0, 0.0, 1.0, 0.0);
		assert!((v.x - 1.0).abs() < 1e-9);
		let d = look_direction(90.0, 0.0);
		assert!((d.x + 1.0).abs() < 1e-9);
		let (yaw, pitch) = angles_to(Vec3::default(), Vec3::new(-1.0, 0.0, 0.0));
		assert!((yaw - 90.0).abs() < 1e-4 && pitch.abs() < 1e-4);
	}

	#[test]
	fn rays_hit_boxes() {
		let b = Aabb::of_entity(Vec3::new(0.0, 0.0, 3.0), 0.6, 1.8);
		assert!(ray_box(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0), &b).is_some_and(|d| (d - 2.7).abs() < 1e-9));
		assert!(ray_box(Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 0.0, 0.0), &b).is_none());
		assert!((box_distance(Vec3::new(0.0, 1.0, 0.0), &b) - 2.7).abs() < 1e-9);
	}
}
