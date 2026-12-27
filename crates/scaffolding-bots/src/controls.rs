//! The controls of a bot for one tick: where it looks, where it moves, and what it does with its
//! hands. A behavior sets them, and the body of the bot turns them into the packets of a vanilla
//! client.
//!
//! The movement is a direction in the world, not keys: the body picks the movement keys (8
//! directions relative to the view, as on a keyboard) that come nearest to it. So a bot can look
//! at its target and walk around it at the same time, like a player.
//!
//! The aim is human: the view turns at a limited speed, with smoothing, a small error that
//! changes over time, and a small overshoot after a big turn (see `Aim`).

use crate::movement::{angles_to, look_direction};
use crate::skill::Skill;
use scaffolding_core::entity::ai::{Random, wrap_degrees};
use scaffolding_core::{EntityRef, Hand, Vec3};

/// Where the bot looks.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Look {
	/// Keep the view.
	#[default]
	Keep,
	/// Look at a point.
	At(Vec3),
	/// Look in a direction: yaw and pitch in degrees.
	Angles(f32, f32),
}

/// Where the bot moves.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Movement {
	/// No movement keys.
	#[default]
	Stop,
	/// Move in a direction of the world (X and Z; Y is not used). The body picks the keys.
	Direction(Vec3),
	/// Hold these keys: forward (1 forward, -1 back) and strafe (1 left, -1 right).
	Keys { forward: i8, strafe: i8 },
}

/// What the bot does with an item this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ItemAction {
	/// Keep using the item if it uses one, else nothing.
	#[default]
	Keep,
	/// Start to use the item in a hand (eat, draw a bow, raise a shield), or keep using it.
	Use(Hand),
	/// Stop using the item (shoot the arrow, lower the shield).
	Release,
}

/// The controls of one tick. The brain clears them before each tick, except the item use, which
/// stays until a behavior changes it. A look stays too: with `Look::Keep` the view keeps turning
/// to the last point that a behavior chose.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Controls {
	pub look: Look,
	pub movement: Movement,
	pub jump: bool,
	pub sprint: bool,
	pub sneak: bool,
	/// Attack this player or entity this tick (the attack packet and a swing). The body sends
	/// it only if the bot is near enough to the target.
	pub attack: Option<EntityRef>,
	/// Swing the arm with no target (a missed click).
	pub swing: bool,
	pub item: ItemAction,
	/// Select this hotbar slot (0 to 8).
	pub hotbar: Option<u8>,
	/// Send these chat messages (a message that starts with `/` runs a command).
	pub chat: Vec<String>,
	/// Look at the target with no aim error, for turns where the error makes no sense (for
	/// example the look along a path).
	pub precise: bool,
}

impl Controls {
	/// Clear the actions of the last tick. The item use stays.
	pub fn clear(&mut self) {
		let item = match self.item {
			ItemAction::Use(hand) => ItemAction::Use(hand),
			_ => ItemAction::Keep,
		};
		*self = Self {
			item,
			..Self::default()
		};
	}

	/// Move toward a point (only X and Z count).
	pub fn move_toward(&mut self, from: Vec3, to: Vec3) {
		let (dx, dz) = (to.x - from.x, to.z - from.z);
		if dx * dx + dz * dz < 1e-6 {
			self.movement = Movement::Stop;
		} else {
			self.movement = Movement::Direction(Vec3::new(dx, 0.0, dz));
		}
	}

	/// Move away from a point.
	pub fn move_away(&mut self, from: Vec3, threat: Vec3) {
		self.move_toward(from, Vec3::new(2.0 * from.x - threat.x, from.y, 2.0 * from.z - threat.z));
	}
}

/// The keys (forward, strafe) of the 8 keyboard directions, with their angle from the view
/// direction in degrees (positive to the left, as the yaw goes).
const KEY_DIRECTIONS: [(i8, i8, f32); 8] = [
	(1, 0, 0.0),
	(1, 1, 45.0),
	(0, 1, 90.0),
	(-1, 1, 135.0),
	(-1, 0, 180.0),
	(-1, -1, -135.0),
	(0, -1, -90.0),
	(1, -1, -45.0),
];

/// The keys that move nearest to `direction` (a world direction) for a view with `yaw`.
pub fn keys_for(direction: Vec3, yaw: f32) -> (i8, i8) {
	if direction.x * direction.x + direction.z * direction.z < 1e-9 {
		return (0, 0);
	}
	let wanted = scaffolding_core::entity::ai::yaw_of(direction.x, direction.z);
	// The yaw grows to the left of the view (yaw 0 looks to +Z, yaw 90 to -X; left of +Z is +X,
	// which is yaw -90). So a key direction to the left has a lower yaw.
	let relative = wrap_degrees(yaw - wanted);
	let (forward, strafe, _) = KEY_DIRECTIONS
		.iter()
		.min_by(|a, b| wrap_degrees(a.2 - relative).abs().total_cmp(&wrap_degrees(b.2 - relative).abs()))
		.copied()
		.unwrap_or((0, 0, 0.0));
	(forward, strafe)
}

/// The view of a bot and how it turns. See the module documentation.
#[derive(Debug, Clone)]
pub struct Aim {
	/// The error of the aim now, in degrees (yaw, pitch). It moves toward `error_goal`.
	error: (f32, f32),
	error_goal: (f32, f32),
	error_timer: u32,
	/// The last point that the bot looked at, to find big turns.
	last_goal: Option<(f32, f32)>,
	/// An extra turn after a big turn (the overshoot), in degrees.
	overshoot: (f32, f32),
	/// The last look that a behavior chose, and whether it was precise. `Look::Keep` turns to it.
	held: Option<(Look, bool)>,
}

impl Default for Aim {
	fn default() -> Self {
		Self {
			error: (0.0, 0.0),
			error_goal: (0.0, 0.0),
			error_timer: 0,
			last_goal: None,
			overshoot: (0.0, 0.0),
			held: None,
		}
	}
}

impl Aim {
	/// Turn the view (yaw and pitch) toward `look` for one tick. `eye` is the position of the
	/// eyes. Returns the new yaw and pitch.
	pub fn turn(&mut self, look: Look, precise: bool, eye: Vec3, view: (f32, f32), skill: &Skill, rng: &mut Random) -> (f32, f32) {
		let (yaw, pitch) = view;
		let (look, precise) = match look {
			Look::Keep => match self.held {
				Some(held) => held,
				None => return (yaw, pitch),
			},
			look => {
				self.held = Some((look, precise));
				(look, precise)
			}
		};
		let goal = match look {
			Look::Keep => return (yaw, pitch),
			Look::At(point) => angles_to(eye, point),
			Look::Angles(y, p) => (wrap_degrees(y), p.clamp(-90.0, 90.0)),
		};
		// The error changes to a new random value every 5 to 20 ticks, smoothly.
		if self.error_timer == 0 {
			let e = skill.aim_error as f64;
			self.error_goal = ((rng.range(-e, e)) as f32, (rng.range(-e, e) * 0.6) as f32);
			self.error_timer = 5 + rng.below(16);
		}
		self.error_timer -= 1;
		self.error.0 += (self.error_goal.0 - self.error.0) * 0.2;
		self.error.1 += (self.error_goal.1 - self.error.1) * 0.2;

		// A big change of the goal (a new target, a fast target) gives an overshoot.
		if let Some(last) = self.last_goal {
			let jump = wrap_degrees(goal.0 - last.0);
			if jump.abs() > 25.0 && !precise {
				let size = (skill.aim_error / 7.0).clamp(0.05, 1.0) * rng.range(0.05, 0.2) as f32;
				self.overshoot = (jump * size, wrap_degrees(goal.1 - last.1) * size);
			}
		}
		self.last_goal = Some(goal);
		self.overshoot = (self.overshoot.0 * 0.7, self.overshoot.1 * 0.7);

		let (error, overshoot) = if precise {
			((0.0, 0.0), (0.0, 0.0))
		} else {
			(self.error, self.overshoot)
		};
		let target_yaw = goal.0 + error.0 + overshoot.0;
		let target_pitch = (goal.1 + error.1 + overshoot.1).clamp(-90.0, 90.0);
		let dy = wrap_degrees(target_yaw - yaw);
		let dp = target_pitch - pitch;
		let smoothing = skill.aim_smoothing.clamp(0.05, 1.0);
		let max = skill.turn_speed.max(1.0);
		// Small differences close at once; big ones turn by a part of the difference each tick.
		let step = |d: f32| {
			if d.abs() < 0.4 {
				d
			} else {
				(d * smoothing).clamp(-max, max)
			}
		};
		let new_yaw = wrap_degrees(yaw + step(dy));
		let new_pitch = (pitch + step(dp)).clamp(-90.0, 90.0);
		(new_yaw, new_pitch)
	}

	/// Forget the held look: with `Look::Keep` the view stays where it is.
	pub fn release(&mut self) {
		self.held = None;
		self.last_goal = None;
	}
}

/// The angle in degrees between the view and the direction from `eye` to `point`.
pub fn angle_off(eye: Vec3, yaw: f32, pitch: f32, point: Vec3) -> f32 {
	let d = look_direction(yaw, pitch);
	let (x, y, z) = (point.x - eye.x, point.y - eye.y, point.z - eye.z);
	let length = (x * x + y * y + z * z).sqrt();
	if length < 1e-9 {
		return 0.0;
	}
	let cos = ((d.x * x + d.y * y + d.z * z) / length).clamp(-1.0, 1.0);
	cos.acos().to_degrees() as f32
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn keys_follow_the_view() {
		// Looking to +Z (yaw 0): +Z is forward, +X is left.
		assert_eq!(keys_for(Vec3::new(0.0, 0.0, 1.0), 0.0), (1, 0));
		assert_eq!(keys_for(Vec3::new(1.0, 0.0, 0.0), 0.0), (0, 1));
		assert_eq!(keys_for(Vec3::new(-1.0, 0.0, 0.0), 0.0), (0, -1));
		assert_eq!(keys_for(Vec3::new(0.0, 0.0, -1.0), 0.0), (-1, 0));
		assert_eq!(keys_for(Vec3::new(1.0, 0.0, 1.0), 0.0), (1, 1));
		// Looking to -X (yaw 90): -X is forward.
		assert_eq!(keys_for(Vec3::new(-1.0, 0.0, 0.0), 90.0), (1, 0));
		assert_eq!(keys_for(Vec3::default(), 90.0), (0, 0));
	}

	#[test]
	fn the_keys_move_in_the_wanted_direction() {
		for yaw in [-170.0f32, -90.0, -30.0, 0.0, 45.0, 120.0] {
			for wanted in [Vec3::new(1.0, 0.0, 0.3), Vec3::new(-0.2, 0.0, -1.0), Vec3::new(0.7, 0.0, -0.7)] {
				let (f, s) = keys_for(wanted, yaw);
				let v = crate::movement::relative_move(s as f64, f as f64, 1.0, yaw);
				let dot = (v.x * wanted.x + v.z * wanted.z) / (wanted.x.hypot(wanted.z) * v.x.hypot(v.z));
				// At most 22.5 degrees off.
				assert!(dot > 0.92, "yaw {yaw} wanted {wanted:?} keys {f} {s} dot {dot}");
			}
		}
	}

	#[test]
	fn the_aim_turns_at_a_limited_speed_and_settles() {
		let mut aim = Aim::default();
		let mut rng = Random::new(1);
		let skill = Skill {
			aim_error: 0.0,
			..Skill::skilled()
		};
		let (mut yaw, mut pitch) = (0.0f32, 0.0f32);
		let target = Vec3::new(-10.0, 1.62, 0.0);
		let (yaw2, _) = aim.turn(Look::At(target), false, Vec3::new(0.0, 1.62, 0.0), (yaw, pitch), &skill, &mut rng);
		assert!(yaw2.abs() <= skill.turn_speed + 1e-3, "the first turn is limited");
		for _ in 0..40 {
			(yaw, pitch) = aim.turn(Look::At(target), false, Vec3::new(0.0, 1.62, 0.0), (yaw, pitch), &skill, &mut rng);
		}
		assert!((yaw - 90.0).abs() < 1.0, "{yaw}");
		assert!(angle_off(Vec3::new(0.0, 1.62, 0.0), yaw, pitch, target) < 1.0);
	}
}
