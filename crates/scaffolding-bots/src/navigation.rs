//! How a bot walks to a point: straight when the way is clear and short, else along a path of
//! the core pathfinder (`Navigator`). The bot jumps up blocks, climbs ladders, swims across
//! water, and tries a jump, then a new path, when it is stuck.
//!
//! `safe_ground` tells whether a point has a floor that a fall does not hurt and that is not
//! dangerous (lava, magma, cactus, fire), so that strafing and fleeing bots do not walk off
//! edges into the void.

use crate::controls::{Controls, Look, Movement};
use crate::movement::{EYE_HEIGHT, Motion, PLAYER_HEIGHT, PLAYER_WIDTH};
use scaffolding_core::entity::Navigator;
use scaffolding_core::entity::path::{NodeKind, PathOptions, node_floor, wants_jump};
use scaffolding_core::instance::block::block_name;
use scaffolding_core::sandstone::protocol::game::world::block_physics::collision_shape;
use scaffolding_core::{BlockPos, GameContext, Instance, InstanceId, Vec3};

/// The result of one tick of `Pathing::steer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Steer {
	/// The bot moves to the goal.
	Moving,
	/// The bot is at the goal.
	Arrived,
	/// The search for a path runs. The bot waits.
	Searching,
	/// No way to the goal.
	NoPath,
}

/// The path options of a player.
pub fn player_path_options() -> PathOptions {
	PathOptions::new(PLAYER_WIDTH, PLAYER_HEIGHT)
		.with_climbing(true)
		.with_float(true)
		.with_max_distance(80.0)
		.with_max_nodes(6_000)
}

/// The path state of a bot.
#[derive(Debug, Clone)]
pub struct Pathing {
	nav: Navigator,
	/// The goal of the last `steer`.
	goal: Option<Vec3>,
	/// The ticks with no progress to the goal.
	stuck: u32,
	best_distance: f64,
	/// The ticks of the last stuck recovery: a new search waits for them.
	recovered_at: u64,
}

impl Default for Pathing {
	fn default() -> Self {
		let mut nav = Navigator::new(player_path_options());
		nav.stuck_ticks = 40;
		Self {
			nav,
			goal: None,
			stuck: 0,
			best_distance: f64::INFINITY,
			recovered_at: 0,
		}
	}
}

impl Pathing {
	/// Stop walking and forget the path.
	pub fn stop(&mut self) {
		self.nav.stop();
		self.goal = None;
		self.stuck = 0;
		self.best_distance = f64::INFINITY;
	}

	/// The goal of the walk.
	pub fn goal(&self) -> Option<Vec3> {
		self.goal
	}

	/// The path options (the bot size and its moves).
	pub fn options(&self) -> &PathOptions {
		&self.nav.options
	}

	/// Walk one tick to `goal`, and stop within `arrive` blocks (on X and Z). Sets the movement
	/// and the jump of `controls`, and the look along the way if the look is `Look::Keep`.
	pub fn steer(&mut self, ctx: &mut GameContext, instance_id: InstanceId, motion: &Motion, goal: Vec3, arrive: f64, controls: &mut Controls) -> Steer {
		let position = motion.position;
		if self.goal.is_none_or(|g| distance_sq(g, goal) > 0.25) {
			if self.goal.is_none_or(|g| distance_sq(g, goal) > 16.0) {
				self.stuck = 0;
				self.best_distance = f64::INFINITY;
			}
			self.goal = Some(goal);
		}
		let horizontal = horizontal_distance(position, goal);
		if horizontal <= arrive.max(0.3) && (position.y - goal.y).abs() < 1.6 {
			self.nav.stop();
			self.stuck = 0;
			self.best_distance = f64::INFINITY;
			controls.movement = Movement::Stop;
			return Steer::Arrived;
		}

		// Progress: the bot gets nearer to the goal, or it is stuck.
		let distance = distance_sq(position, goal).sqrt();
		if distance < self.best_distance - 0.15 {
			self.best_distance = distance;
			self.stuck = 0;
		} else {
			self.stuck += 1;
		}
		let now = ctx.tick;
		if self.stuck > 100 && now.saturating_sub(self.recovered_at) > 100 {
			// A new search from here.
			self.nav.stop();
			self.recovered_at = now;
			self.stuck = 0;
			self.best_distance = distance;
		}

		let Some(instance) = ctx.instances.get(instance_id) else {
			return Steer::NoPath;
		};
		let options = self.nav.options.clone();
		let in_fluid = motion.in_water() || motion.in_lava();

		// A short, clear way: walk straight, with no path.
		if horizontal < 8.0 && (goal.y - position.y).abs() < 1.3 && walkable_line(instance, position, goal, &options) {
			self.nav.stop();
			controls.move_toward(position, goal);
			controls.jump = in_fluid || wants_jump(instance, position, goal, &options) || (motion.horizontal_collision && motion.on_ground) || self.stuck > 20 && motion.on_ground;
			look_along(controls, goal);
			return Steer::Moving;
		}

		self.nav.set_goal(goal);
		let point = self.nav.tick_at(ctx, instance_id, position);
		let Some(instance) = ctx.instances.get(instance_id) else {
			return Steer::NoPath;
		};
		match point {
			Some(point) => {
				let kind = self.nav.next_node().map(|n| n.kind);
				controls.move_toward(position, point);
				let near = horizontal_distance(position, point) < 1.3;
				controls.jump = wants_jump(instance, position, point, &options)
					|| (kind == Some(NodeKind::Jump) && near)
					|| (kind == Some(NodeKind::Climb) && point.y > position.y + 0.1)
					|| (in_fluid && point.y > position.y - 0.4)
					|| (motion.horizontal_collision && motion.on_ground && point.y > position.y + 0.4)
					|| (self.stuck > 30 && motion.on_ground && motion.horizontal_collision);
				look_along(controls, point);
				Steer::Moving
			}
			None if self.nav.is_searching() => {
				controls.movement = Movement::Stop;
				controls.jump = in_fluid;
				Steer::Searching
			}
			None if self.nav.has_failed() || self.nav.path().is_some_and(|p| !p.reached_goal() && self.nav.next_index() >= p.len()) => {
				controls.jump = in_fluid;
				Steer::NoPath
			}
			None => {
				controls.jump = in_fluid;
				Steer::Searching
			}
		}
	}
}

/// Look where the bot walks, if no behavior set the look: at the point, at eye height, a
/// little down.
fn look_along(controls: &mut Controls, point: Vec3) {
	if controls.look == Look::Keep {
		controls.look = Look::At(Vec3::new(point.x, point.y + EYE_HEIGHT - 0.3, point.z));
		controls.precise = true;
	}
}

fn distance_sq(a: Vec3, b: Vec3) -> f64 {
	(a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)
}

/// The distance on X and Z.
pub fn horizontal_distance(a: Vec3, b: Vec3) -> f64 {
	(a.x - b.x).hypot(a.z - b.z)
}

/// True if a player can walk in a straight line from `from` to `to`: each point of the line has
/// a node (a floor and space) at most one block up or down from the one before.
pub fn walkable_line(instance: &Instance, from: Vec3, to: Vec3, options: &PathOptions) -> bool {
	let length = horizontal_distance(from, to);
	let steps = (length / 0.4).ceil().max(1.0) as usize;
	let mut floor = from.y;
	for i in 1..=steps {
		let t = i as f64 / steps as f64;
		let (x, z) = (from.x + (to.x - from.x) * t, from.z + (to.z - from.z) * t);
		let (bx, bz) = (x.floor() as i32, z.floor() as i32);
		let by = floor.floor() as i32;
		let found = [0, 1, -1]
			.into_iter()
			.find_map(|dy| node_floor(instance, BlockPos::new(bx, by + dy, bz), options).filter(|f| (f - floor).abs() <= 1.13));
		match found {
			Some(f) => floor = f,
			None => return false,
		}
	}
	true
}

/// True if a block hurts or burns a player that stands in it or on it.
pub fn is_dangerous(state: i32) -> bool {
	block_name(state).is_some_and(|name| {
		matches!(
			name.trim_start_matches("minecraft:"),
			"lava" | "magma_block" | "cactus" | "fire" | "soul_fire" | "campfire" | "soul_campfire" | "sweet_berry_bush" | "wither_rose" | "powder_snow"
		)
	})
}

/// True if the block has a collision box.
pub fn is_solid(state: i32) -> bool {
	const FULL: &[[f64; 6]] = &[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
	!collision_shape(state).unwrap_or(FULL).is_empty()
}

/// True if a player at `point` would stand on a safe floor at most `max_drop` blocks below,
/// with no dangerous block on the way.
pub fn safe_ground(instance: &Instance, point: Vec3, max_drop: f64) -> bool {
	let (x, z) = (point.x.floor() as i32, point.z.floor() as i32);
	let top = (point.y + 0.5).floor() as i32;
	let bottom = (point.y - max_drop).floor() as i32;
	let mut y = top;
	while y >= bottom {
		let Some(state) = instance.get_block(BlockPos::new(x, y, z)) else { return false };
		if is_dangerous(state) {
			return false;
		}
		if y < top && is_solid(state) {
			return true;
		}
		if block_name(state).is_some_and(|n| n == "minecraft:water") {
			return true;
		}
		y -= 1;
	}
	false
}

/// True if a step of `distance` blocks from `position` in `direction` (X and Z) leads to safe
/// ground.
pub fn safe_step(instance: &Instance, position: Vec3, direction: Vec3, distance: f64) -> bool {
	let length = direction.x.hypot(direction.z);
	if length < 1e-9 {
		return true;
	}
	let (dx, dz) = (direction.x / length, direction.z / length);
	[0.5, distance.max(0.6)]
		.into_iter()
		.all(|d| safe_ground(instance, Vec3::new(position.x + dx * d, position.y, position.z + dz * d), 3.0))
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::ChunkPos;
	use scaffolding_core::instance::dimension::DimensionType;
	use scaffolding_core::instance::generator::{FlatGenerator, FlatLayer};
	use scaffolding_core::sandstone::protocol::game::world::block_states::{AIR, LAVA, STONE};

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

	#[test]
	fn safe_ground_finds_holes_and_lava() {
		let mut instance = world();
		assert!(safe_ground(&instance, Vec3::new(0.5, 0.0, 0.5), 3.0));
		for y in -10..0 {
			instance.set_block(BlockPos::new(2, y, 0), AIR);
		}
		assert!(!safe_ground(&instance, Vec3::new(2.5, 0.0, 0.5), 3.0), "a deep hole");
		instance.set_block(BlockPos::new(3, -1, 0), LAVA);
		instance.set_block(BlockPos::new(3, 0, 0), AIR);
		assert!(!safe_ground(&instance, Vec3::new(3.5, 0.0, 0.5), 3.0), "lava");
		assert!(!safe_step(&instance, Vec3::new(1.5, 0.0, 0.5), Vec3::new(1.0, 0.0, 0.0), 1.0));
		assert!(safe_step(&instance, Vec3::new(1.5, 0.0, 0.5), Vec3::new(-1.0, 0.0, 0.0), 1.0));
	}

	#[test]
	fn straight_lines_stop_at_walls_and_holes() {
		let mut instance = world();
		let options = player_path_options();
		assert!(walkable_line(&instance, Vec3::new(0.5, 0.0, 0.5), Vec3::new(6.5, 0.0, 0.5), &options));
		for y in 0..3 {
			instance.set_block(BlockPos::new(3, y, 0), STONE);
		}
		assert!(!walkable_line(&instance, Vec3::new(0.5, 0.0, 0.5), Vec3::new(6.5, 0.0, 0.5), &options));
		// One block up is a jump, so the line is still walkable.
		instance.set_block(BlockPos::new(1, 0, 5), STONE);
		assert!(walkable_line(&instance, Vec3::new(0.5, 0.0, 5.5), Vec3::new(1.5, 1.0, 5.5), &options));
	}
}
