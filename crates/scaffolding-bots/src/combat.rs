//! The fight behavior: how a bot chooses a target and fights it, in melee or with a bow.
//!
//! # Target
//!
//! The bot fights the target of an `Order::Attack` first. Else it chooses among the enemies that
//! it sees (`Relation::Enemy`) and the players and mobs that hurt it (if `Targets::retaliate`).
//! A near target, a weak target, a target that hurt the bot and the target of now get a better
//! score, so the bot does not change its target in each tick.
//!
//! # Melee
//!
//! The bot sees its target late by its reaction time, and with `Skill::prediction` it guesses
//! where the target is now. It hits only when its view ray touches the box of the target (a
//! bad aim misses and swings at the air) and the target is in reach.
//!
//! With the modern combat rules, the bot waits until its attack is charged to `Skill::charge`.
//! While it waits, it stays a little out of the reach of the target and strafes. A skilled bot
//! jumps for critical hits (it hits while it falls, with no sprint) and resets its sprint after
//! a hit (a W-tap), so that each hit gives sprint knockback. With the legacy rules, the bot
//! clicks at `Skill::clicks_per_second`.
//!
//! The bot does not walk off an edge into the void or into lava while it strafes or backs off.
//!
//! # Bow
//!
//! A bot with a bow and arrows shoots at targets that are far away or that it cannot reach. It
//! draws the bow fully, leads the target by the flight time of the arrow, and aims up for the
//! drop of the arrow.

use crate::Order;
use crate::brain::{Behavior, BotContext};
use crate::controls::{ItemAction, Look};
use crate::gear;
use crate::movement::{EYE_HEIGHT, look_direction, ray_box};
use crate::navigation::{Steer, horizontal_distance, safe_step};
use crate::perception::{Relation, eye_height, is_fightable, kinematics};
use scaffolding_core::entity::ai::bounding_box;
use scaffolding_core::{EntityRef, GameContext, Hand, Vec3};

/// The ticks that a bot keeps a target that it does not see before it gives up.
const LOST_TICKS: u64 = 160;
/// The ticks with no way to the target before the bot gives up.
const NO_PATH_TICKS: u32 = 60;
/// The distance from which a bot with a bow prefers it to melee.
const BOW_RANGE: f64 = 12.0;
/// The ticks of draw for a full shot.
const FULL_DRAW: u64 = 20;
/// The speed of an arrow of a fully drawn bow, in blocks for each tick.
const ARROW_SPEED: f64 = 3.0;

/// The state of a jump for a critical hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Crit {
	None,
	/// The bot jumped at this tick.
	Jumping(u64),
}

/// The fight behavior. See the module documentation.
#[derive(Debug, Clone)]
pub struct Fight {
	strafe: i8,
	strafe_until: u64,
	crit: Crit,
	next_click: u64,
	shield_until: u64,
	no_path: u32,
	retreat_until: u64,
	/// True while the bot uses the bow.
	archery: bool,
	/// The time of the last decision to block or not.
	shield_decided: u64,
}

impl Default for Fight {
	fn default() -> Self {
		Self {
			strafe: 1,
			strafe_until: 0,
			crit: Crit::None,
			next_click: 0,
			shield_until: 0,
			no_path: 0,
			retreat_until: 0,
			archery: false,
			shield_decided: 0,
		}
	}
}

/// True if the bot may fight this target now.
fn valid_target(bot: &BotContext, ctx: &GameContext, target: EntityRef) -> bool {
	if !is_fightable(ctx, target) || bot.memory.ignored.contains_key(&target) {
		return false;
	}
	if let EntityRef::Player(id) = target
		&& id == bot.player()
	{
		return false;
	}
	let Some((instance, position, _)) = kinematics(ctx, target) else { return false };
	if instance != bot.instance() {
		return false;
	}
	if let Order::Guard {
		center,
		radius,
	} = bot.order
		&& horizontal_distance(*center, position) > radius + 6.0
	{
		return false;
	}
	true
}

/// Choose the target of a bot. See the module documentation.
pub fn choose_target(bot: &BotContext, ctx: &GameContext) -> Option<EntityRef> {
	if let Some(forced) = bot.memory.forced_target
		&& valid_target(bot, ctx, forced)
	{
		return Some(forced);
	}
	let tick = bot.tick;
	let current = bot.memory.target;
	let mut best: Option<(EntityRef, f64)> = None;
	for seen in &bot.senses.seen {
		if seen.relation == Relation::Friend {
			continue;
		}
		let attacker = bot.targets.retaliate && bot.memory.hurt_recently_by(seen.target, tick, 300);
		let enemy = seen.relation == Relation::Enemy && (seen.in_sight || bot.targets.hunt || current == Some(seen.target));
		if !enemy && !attacker || seen.distance > bot.targets.range + 4.0 || !valid_target(bot, ctx, seen.target) {
			continue;
		}
		let mut score = -seen.distance;
		if attacker {
			score += 6.0;
		}
		if current == Some(seen.target) {
			score += 5.0;
		}
		if seen.in_sight {
			score += 3.0;
		}
		if seen.max_health > 0.0 {
			score += (1.0 - (seen.health / seen.max_health).clamp(0.0, 1.0) as f64) * 4.0;
		}
		if best.is_none_or(|(_, s)| score > s) {
			best = Some((seen.target, score));
		}
	}
	if let Some((target, _)) = best {
		return Some(target);
	}
	// Keep a target that went out of sight for a while: the bot looks for it.
	current.filter(|t| bot.memory.last_seen.get(t).is_some_and(|(seen, _)| tick.saturating_sub(*seen) < LOST_TICKS) && valid_target(bot, ctx, *t))
}

/// The pitch (degrees) that shoots an arrow from `from` to `to` with `speed`, and the ticks of
/// flight, from a simulation of the vanilla arrow (drag 0.99, gravity 0.05).
pub fn ballistic_pitch(from: Vec3, to: Vec3, speed: f64) -> Option<(f32, u32)> {
	let horizontal = horizontal_distance(from, to);
	let height = to.y - from.y;
	// The height of the arrow when it gets to the horizontal distance, for a pitch.
	let simulate = |pitch: f64| -> Option<(f64, u32)> {
		let (mut x, mut y) = (0.0f64, 0.0f64);
		let radians = (-pitch).to_radians();
		let (mut vx, mut vy) = (speed * radians.cos(), speed * radians.sin());
		for tick in 1..=200u32 {
			let (nx, ny) = (x + vx, y + vy);
			if nx >= horizontal {
				let t = if nx - x > 1e-9 {
					(horizontal - x) / (nx - x)
				} else {
					1.0
				};
				return Some((y + (ny - y) * t, tick));
			}
			x = nx;
			y = ny;
			vx *= 0.99;
			vy = vy * 0.99 - 0.05;
			if vx < 1e-3 {
				return None;
			}
		}
		None
	};
	// The arrow height grows as the pitch goes up (to about 45 degrees): a binary search.
	let (mut low, mut high) = (-45.0f64, 45.0f64);
	let top = simulate(-high)?;
	if top.0 < height {
		return None;
	}
	for _ in 0..30 {
		let mid = (low + high) / 2.0;
		match simulate(-mid) {
			Some((y, _)) if y >= height => high = mid,
			_ => low = mid,
		}
	}
	let pitch = -high;
	simulate(pitch).map(|(_, ticks)| (pitch as f32, ticks))
}

impl Fight {
	/// Melee one tick.
	fn melee(&mut self, bot: &mut BotContext, ctx: &mut GameContext, target: EntityRef, now_position: Vec3, perceived: Vec3, visible: bool) {
		let tick = bot.tick;
		let position = bot.position();
		let eye = bot.eye();
		let Some(real_box) = bounding_box(ctx, target) else { return };
		let shift = Vec3::new(perceived.x - now_position.x, perceived.y - now_position.y, perceived.z - now_position.z);
		let seen_box = real_box.offset(shift);
		let center = Vec3::new((seen_box.min.x + seen_box.max.x) / 2.0, 0.0, (seen_box.min.z + seen_box.max.z) / 2.0);
		let aim_y = (eye.y - 0.3).clamp(seen_box.min.y + 0.3, (seen_box.max.y - 0.15).max(seen_box.min.y + 0.3));
		let aim = Vec3::new(center.x, aim_y, center.z);
		bot.controls.look = Look::At(aim);

		let distance = horizontal_distance(position, Vec3::new(center.x, position.y, center.z));
		let reach = bot.skill.reach.min(crate::skill::VANILLA_REACH);
		let reaction_over = tick >= bot.memory.target_since + bot.skill.reaction_ticks as u64;
		let charge = bot.attack_charge(ctx);
		let modern = bot.combat_style() == gear::CombatStyle::Modern;
		let ready = if modern {
			charge >= bot.skill.charge
		} else {
			tick >= self.next_click
		};
		let hit_ray = ray_box(eye, look_direction(bot.view().0, bot.view().1), &real_box.inflate(0.1, 0.1, 0.1)).is_some_and(|t| t <= reach);
		let in_reach = crate::movement::box_distance(eye, &real_box) <= reach;
		let creeper = matches!(target, EntityRef::Entity(_)) && bot.senses.get(target).is_some_and(|s| s.entity_type.name() == "minecraft:creeper");

		// The shield: block while the attack charges and the enemy is near.
		let has_shield = ctx.players.get(bot.player()).is_some_and(gear::has_shield);
		if has_shield && modern && tick >= self.shield_decided + 10 {
			self.shield_decided = tick;
			if !ready && distance < 4.0 && bot.rng.chance(bot.skill.shielding as f64) {
				self.shield_until = tick + 8 + bot.rng.below(10) as u64;
			}
		}
		let blocking = has_shield && tick < self.shield_until && !ready;
		if blocking {
			bot.controls.item = ItemAction::Use(Hand::Off);
		} else if bot.is_using_item() {
			bot.controls.item = ItemAction::Release;
		}

		// The hit.
		let crit_wanted = modern && bot.skill.crits > 0.0 && self.crit != Crit::None;
		let falling = bot.falling_for_crit();
		let may_hit = visible && reaction_over && ready && in_reach && !blocking && !bot.is_using_item();
		let mut hit = false;
		if may_hit && (!crit_wanted || falling || bot.on_ground() && tick > self.crit_start() + 12) {
			if hit_ray {
				bot.controls.attack = Some(target);
				hit = true;
			} else {
				// A miss: the crosshair is not on the target. A player clicks anyway.
				bot.controls.swing = true;
			}
			self.crit = Crit::None;
			if modern {
				self.next_click = tick;
			} else {
				self.schedule_click(bot);
			}
		} else if !modern && ready && distance < reach + 1.5 && reaction_over && visible {
			// Legacy combat: players click also when the target is just out of reach.
			bot.controls.swing = true;
			self.schedule_click(bot);
		}
		if hit && creeper {
			self.retreat_until = tick + 20;
		}

		// The movement: get near when the hit is ready, keep the distance when it charges.
		// A spacing bot waits just out of reach while it charges; others stay near.
		let spacing = if creeper {
			3.5
		} else {
			1.8 + bot.skill.spacing.clamp(0.0, 1.0) as f64 * (reach + 0.4 - 1.8)
		};
		let ticks_left = if modern {
			bot.ticks_until_charged(ctx, bot.skill.charge)
		} else {
			0
		};
		let approach = !modern || ticks_left <= 4;
		let to_target = Vec3::new(center.x - position.x, 0.0, center.z - position.z);
		let mut wish = to_target;
		let mut forward = true;
		if tick < self.retreat_until {
			wish = Vec3::new(-to_target.x, 0.0, -to_target.z);
			forward = false;
		} else if distance < 1.2 || (!approach && distance < spacing - 0.4) {
			// Too near: back off a little.
			wish = Vec3::new(-to_target.x, 0.0, -to_target.z);
			forward = false;
		} else if !approach && distance < spacing + 0.6 {
			wish = Vec3::default();
		}

		// Strafe around the target: a side vector that changes direction now and then.
		if tick >= self.strafe_until {
			self.strafe = if bot.rng.chance(0.5) {
				1
			} else {
				-1
			};
			self.strafe_until = tick + 10 + bot.rng.below(30) as u64;
		}
		let length = to_target.x.hypot(to_target.z).max(1e-6);
		let side = Vec3::new(-to_target.z / length * self.strafe as f64, 0.0, to_target.x / length * self.strafe as f64);
		if distance < 6.0 && bot.skill.strafing > 0.0 {
			let amount = bot.skill.strafing as f64 * 1.5;
			wish = Vec3::new(wish.x / length + side.x * amount, 0.0, wish.z / length + side.z * amount);
		}

		// Edge safety: do not step into a hole, the void or lava.
		if let Some(instance) = ctx.instances.get(bot.instance())
			&& !safe_step(instance, position, wish, 1.2)
		{
			let other = Vec3::new(wish.x - side.x * 3.0, 0.0, wish.z - side.z * 3.0);
			if bot.skill.strafing > 0.0 && safe_step(instance, position, other, 1.2) {
				self.strafe = -self.strafe;
				wish = other;
			} else if safe_step(instance, position, to_target, 1.2) && forward {
				wish = to_target;
			} else {
				wish = Vec3::default();
			}
		}
		bot.controls.movement = if wish.x.abs() + wish.z.abs() > 1e-6 {
			crate::controls::Movement::Direction(wish)
		} else {
			crate::controls::Movement::Stop
		};

		// The sprint: always forward with sprint, as players do (the body stops it for crits).
		bot.controls.sprint = forward && distance > 1.0;

		// A jump for a critical hit, when the hit will be ready at the top of the jump.
		let crit_chance = bot.skill.crits as f64;
		if modern && self.crit == Crit::None && bot.on_ground() && visible && distance < reach + 0.8 && ticks_left <= 5 && !blocking && !creeper {
			// One decision for each charge.
			if tick >= self.next_click && bot.rng.chance(crit_chance) {
				self.crit = Crit::Jumping(tick);
				bot.controls.jump = true;
			}
			self.next_click = tick + ticks_left.max(1) + 1;
		}
		if let Crit::Jumping(since) = self.crit {
			// No sprint while it falls: a sprint hit is not a critical hit.
			if !bot.on_ground() {
				bot.controls.sprint = false;
			}
			if tick > since + 14 {
				self.crit = Crit::None;
			}
		}
		// Sprint-jump to close a big gap.
		if distance > 5.0 && bot.on_ground() && bot.controls.sprint && bot.rng.chance(0.3) {
			bot.controls.jump = true;
		}
		// Jump out of water, up blocks.
		if bot.in_water() || bot.collided() && bot.on_ground() {
			bot.controls.jump = true;
		}
	}

	fn crit_start(&self) -> u64 {
		match self.crit {
			Crit::Jumping(t) => t,
			Crit::None => 0,
		}
	}

	fn schedule_click(&mut self, bot: &mut BotContext) {
		let cps = bot.skill.clicks_per_second.clamp(1.0, 20.0) as f64;
		let interval = 20.0 / cps * bot.rng.range(0.7, 1.3);
		self.next_click = bot.tick + interval.round().max(1.0) as u64;
	}

	/// Bow one tick. Returns false if the bot cannot shoot now.
	fn shoot(&mut self, bot: &mut BotContext, ctx: &mut GameContext, target: EntityRef, perceived: Vec3, velocity: Vec3) -> bool {
		let Some(player) = ctx.players.get(bot.player()) else { return false };
		let Some(bow) = gear::bow_slot(player) else { return false };
		let held = player.held_slot();
		bot.stop_walking();
		if held != bow {
			bot.select_hotbar(bow);
			return true;
		}
		let from = Vec3::new(bot.position().x, bot.position().y + EYE_HEIGHT - 0.1, bot.position().z);
		let height = eye_height(ctx, target) * 0.6;
		let mut aim = Vec3::new(perceived.x, perceived.y + height, perceived.z);
		let mut solution = ballistic_pitch(from, aim, ARROW_SPEED);
		// Lead the target by the flight time (two passes are enough).
		for _ in 0..2 {
			if let Some((_, ticks)) = solution {
				let t = ticks as f64 * bot.skill.prediction as f64;
				aim = Vec3::new(perceived.x + velocity.x * t, perceived.y + height, perceived.z + velocity.z * t);
				solution = ballistic_pitch(from, aim, ARROW_SPEED);
			}
		}
		let Some((pitch, _)) = solution else { return false };
		let yaw = crate::movement::angles_to(from, aim).0;
		bot.controls.look = Look::Angles(yaw, pitch);
		bot.controls.item = ItemAction::Use(Hand::Main);
		let drawn = bot.item_use_ticks().unwrap_or(0);
		let (view_yaw, view_pitch) = bot.view();
		let on_target = scaffolding_core::entity::ai::wrap_degrees(view_yaw - yaw).abs() < 1.5 + bot.skill.aim_error && (view_pitch - pitch).abs() < 1.5 + bot.skill.aim_error;
		if drawn >= FULL_DRAW && on_target && bot.is_using_item() {
			bot.controls.item = ItemAction::Release;
		}
		true
	}
}

impl Behavior for Fight {
	fn name(&self) -> &str {
		"fight"
	}

	fn score(&mut self, bot: &BotContext, ctx: &GameContext) -> f32 {
		let Some(target) = choose_target(bot, ctx) else { return 0.0 };
		if bot.memory.forced_target == Some(target) {
			return 0.85;
		}
		let aggression = bot.personality.aggression.clamp(0.0, 1.0);
		let attacked = bot.memory.hurt_recently_by(target, bot.tick, 100);
		if !attacked && aggression < 0.05 && bot.senses.get(target).is_some_and(|s| s.is_player) {
			return 0.0;
		}
		0.55 + aggression * 0.25
			+ if attacked {
				0.1
			} else {
				0.0
			}
	}

	fn start(&mut self, bot: &mut BotContext, _ctx: &mut GameContext) {
		self.crit = Crit::None;
		self.no_path = 0;
		self.archery = false;
		self.next_click = bot.tick;
	}

	fn tick(&mut self, bot: &mut BotContext, ctx: &mut GameContext) {
		let tick = bot.tick;
		let Some(target) = choose_target(bot, ctx) else {
			bot.memory.target = None;
			return;
		};
		if bot.memory.target != Some(target) {
			bot.memory.target = Some(target);
			bot.memory.target_since = tick;
			bot.memory.track.clear();
			self.crit = Crit::None;
			self.no_path = 0;
			crate::events::queue_target_change(ctx, bot.id(), Some(target));
		}
		let Some((_, now_position, now_velocity)) = kinematics(ctx, target) else { return };
		let seen = bot.senses.get(target);
		let visible = seen.is_some_and(|s| s.in_sight);
		if visible || bot.targets.hunt || seen.is_some() && tick.saturating_sub(bot.memory.target_since) < 10 {
			bot.memory.track.record(target, tick, now_position, now_velocity);
			bot.memory.last_seen.insert(target, (tick, now_position));
		}
		let (perceived, velocity) = bot.memory.track.perceived(tick, bot.skill.reaction_ticks, bot.skill.prediction).unwrap_or((now_position, now_velocity));
		let position = bot.position();
		let distance = horizontal_distance(position, perceived);

		// The weapon: a bow from far away, else the best melee weapon.
		let has_bow = bot.skill.archery > 0.0 && ctx.players.get(bot.player()).is_some_and(|p| gear::bow_slot(p).is_some());
		let wants_bow = has_bow && visible && (distance > BOW_RANGE || self.no_path > 20 && distance > 4.0) && (self.archery || bot.rng.chance(bot.skill.archery as f64 * 0.2));
		if wants_bow {
			self.archery = true;
			if self.shoot(bot, ctx, target, perceived, velocity) {
				return;
			}
		}
		if self.archery {
			self.archery = false;
			if bot.is_using_item() {
				bot.controls.item = ItemAction::Release;
			}
		}
		if let Some(player) = ctx.players.get(bot.player())
			&& let Some(slot) = gear::best_weapon_slot(player, bot.combat_style())
			&& slot != player.held_slot()
			&& !bot.is_using_item()
		{
			bot.select_hotbar(slot);
		}

		let height_gap = (perceived.y - position.y).abs();
		if visible && distance < 6.0 && height_gap < 1.5 || visible && distance < 3.5 {
			self.no_path = 0;
			bot.stop_walking_path();
			self.melee(bot, ctx, target, now_position, perceived, visible);
			return;
		}

		// Far away, or out of sight: walk to it (or to where the bot saw it last).
		let goal = if visible {
			perceived
		} else {
			bot.memory.last_seen.get(&target).map_or(perceived, |(_, p)| *p)
		};
		if visible {
			let height = eye_height(ctx, target);
			bot.controls.look = Look::At(Vec3::new(perceived.x, perceived.y + height, perceived.z));
		}
		match bot.walk_to(ctx, goal, 1.5) {
			Steer::NoPath => {
				self.no_path += 1;
				if self.no_path > NO_PATH_TICKS && bot.memory.forced_target != Some(target) {
					bot.memory.ignore(target, tick + 200);
				}
			}
			Steer::Arrived if !visible => {
				// It is not where the bot saw it last.
				bot.memory.last_seen.remove(&target);
				if !bot.targets.hunt && bot.memory.forced_target != Some(target) {
					bot.memory.ignore(target, tick + 100);
				}
			}
			_ => self.no_path = 0,
		}
		bot.controls.sprint = distance > 3.0;
		if bot.controls.sprint && bot.on_ground() && distance > 8.0 && bot.rng.chance(0.15) {
			bot.controls.jump = true;
		}
		// Swing at the air now and then while it runs to a fight (players do).
		if !bot.is_using_item() && distance < 8.0 && bot.rng.chance(0.03) {
			bot.controls.swing = true;
		}
	}

	fn stop(&mut self, bot: &mut BotContext, ctx: &mut GameContext) {
		if bot.is_using_item() {
			bot.controls.item = ItemAction::Release;
		}
		if bot.memory.target.take().is_some() {
			crate::events::queue_target_change(ctx, bot.id(), None);
		}
		bot.memory.track.clear();
		self.archery = false;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_ballistic_pitch_aims_up_for_far_targets() {
		let from = Vec3::new(0.0, 1.5, 0.0);
		let (near, near_ticks) = ballistic_pitch(from, Vec3::new(10.0, 1.5, 0.0), ARROW_SPEED).unwrap();
		let (far, far_ticks) = ballistic_pitch(from, Vec3::new(40.0, 1.5, 0.0), ARROW_SPEED).unwrap();
		// Up is a negative pitch.
		assert!(near < 0.0 && far < near, "near {near} far {far}");
		assert!(far_ticks > near_ticks);
		// Too far away for an arrow.
		assert!(ballistic_pitch(from, Vec3::new(400.0, 1.5, 0.0), ARROW_SPEED).is_none());
		// A target below needs a lower aim.
		let (down, _) = ballistic_pitch(from, Vec3::new(10.0, -5.0, 0.0), ARROW_SPEED).unwrap();
		assert!(down > near);
	}
}
