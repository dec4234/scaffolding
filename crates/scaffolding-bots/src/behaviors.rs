//! The built-in behaviors other than the fight (see `combat`): eat, flee, orders, collect items,
//! wander and spectate. And `manage_gear`, which puts on armor like a player that shift-clicks
//! it.

use crate::Order;
use crate::brain::{Behavior, BotContext};
use crate::controls::{ItemAction, Look, Movement};
use crate::gear;
use crate::movement::EYE_HEIGHT;
use crate::navigation::{Steer, horizontal_distance, safe_ground, safe_step};
use crate::perception::{Relation, kinematics};
use scaffolding_core::inventory::slot;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::{EntityRef, GameContext, Hand, PlayerId, Vec3};

/// Eat food: when hungry and safe, or a golden apple when hurt in a fight.
#[derive(Debug, Default)]
pub struct Eat {
	started: u64,
	/// The food level at the start, to see when the server finished the eat.
	food_before: i32,
	cooldown_until: u64,
}

impl Eat {
	fn wants(bot: &BotContext, ctx: &GameContext) -> Option<(u8, f32)> {
		let player = ctx.players.get(bot.player())?;
		if !matches!(player.game_mode, GameMode::Survival | GameMode::Adventure) {
			return None;
		}
		let health = bot.health_fraction(ctx);
		let threat_near = bot.senses.enemies_within(5.0) > 0;
		if health < 0.5
			&& let Some(slot) = gear::food_slot(player, true).filter(|s| player.inventory().get(slot::hotbar(*s)).is_some_and(gear::is_healing_food))
		{
			return Some((
				slot,
				if threat_near {
					0.82
				} else {
					0.9
				},
			));
		}
		let food = player.food();
		if food <= 6 && !threat_near || food <= 14 && bot.senses.enemies_within(12.0) == 0 || food <= 17 && health < 0.9 && bot.senses.enemies_within(16.0) == 0 {
			let slot = gear::food_slot(player, false)?;
			return Some((
				slot,
				if food <= 6 {
					0.8
				} else {
					0.5
				},
			));
		}
		None
	}
}

impl Behavior for Eat {
	fn name(&self) -> &str {
		"eat"
	}

	fn score(&mut self, bot: &BotContext, ctx: &GameContext) -> f32 {
		if bot.tick < self.cooldown_until {
			return 0.0;
		}
		Self::wants(bot, ctx).map_or(0.0, |(_, score)| score)
	}

	fn start(&mut self, bot: &mut BotContext, ctx: &mut GameContext) {
		self.started = bot.tick;
		self.food_before = bot.food(ctx);
	}

	fn tick(&mut self, bot: &mut BotContext, ctx: &mut GameContext) {
		let Some((slot, _)) = Self::wants(bot, ctx) else { return };
		let held = ctx.players.get(bot.player()).map_or(0, |p| p.held_slot());
		if held != slot {
			bot.select_hotbar(slot);
			return;
		}
		bot.controls.item = ItemAction::Use(Hand::Main);
		// Back off from threats while it eats.
		if let Some(threat) = bot.senses.nearest(|s| s.relation == Relation::Enemy && s.distance < 10.0) {
			let from = bot.position();
			bot.controls.move_away(from, threat.position);
			if let Some(instance) = ctx.instances.get(bot.instance())
				&& let Movement::Direction(d) = bot.controls.movement
				&& !safe_step(instance, from, d, 1.0)
			{
				bot.controls.movement = Movement::Stop;
			}
		}
		// The server ends the eat after 32 ticks. Stop when it did, or after too long.
		let ticks = bot.tick.saturating_sub(self.started);
		let done = ticks > 34 && bot.item_use_ticks().is_none();
		if done || ticks > 60 {
			bot.controls.item = ItemAction::Release;
			self.cooldown_until = bot.tick + 10;
		}
	}

	fn stop(&mut self, bot: &mut BotContext, _ctx: &mut GameContext) {
		if bot.is_using_item() {
			bot.controls.item = ItemAction::Release;
		}
	}
}

/// Run from enemies when the health is low.
#[derive(Debug, Default)]
pub struct Flee {
	started: u64,
	cooldown_until: u64,
	direction: Option<Vec3>,
}

impl Behavior for Flee {
	fn name(&self) -> &str {
		"flee"
	}

	fn score(&mut self, bot: &BotContext, ctx: &GameContext) -> f32 {
		if bot.tick < self.cooldown_until || bot.memory.forced_target.is_some() {
			return 0.0;
		}
		let health = bot.health_fraction(ctx);
		if health >= bot.personality.flee_health {
			return 0.0;
		}
		let enemies = bot.senses.enemies_within(10.0);
		let attacked = bot.memory.last_hurt.is_some_and(|t| bot.tick.saturating_sub(t) < 100);
		if enemies == 0 && !attacked {
			return 0.0;
		}
		// The fewer the health, the more the bot wants to run; brave bots run less.
		0.7 + (1.0 - health / bot.personality.flee_health.max(0.01)) * 0.25 - bot.personality.aggression * 0.1
	}

	fn start(&mut self, bot: &mut BotContext, _ctx: &mut GameContext) {
		self.started = bot.tick;
		self.direction = None;
	}

	fn tick(&mut self, bot: &mut BotContext, ctx: &mut GameContext) {
		let position = bot.position();
		// Away from the mean position of the threats.
		let threats: Vec<Vec3> = bot
			.senses
			.seen
			.iter()
			.filter(|s| s.relation == Relation::Enemy && s.distance < 16.0 || bot.memory.hurt_recently_by(s.target, bot.tick, 200))
			.map(|s| s.position)
			.collect();
		let away = if threats.is_empty() {
			self.direction.unwrap_or(Vec3::new(1.0, 0.0, 0.0))
		} else {
			let n = threats.len() as f64;
			let (x, z) = threats.iter().fold((0.0, 0.0), |(x, z), p| (x + p.x / n, z + p.z / n));
			Vec3::new(position.x - x, 0.0, position.z - z)
		};
		let mut direction = away;
		if let Some(instance) = ctx.instances.get(bot.instance()) {
			// Try the way straight away, then ways to the sides.
			let candidates = [0.0f64, 35.0, -35.0, 70.0, -70.0, 110.0, -110.0];
			let base = away.z.atan2(away.x);
			direction = candidates
				.iter()
				.map(|deg| {
					let a = base + deg.to_radians();
					Vec3::new(a.cos(), 0.0, a.sin())
				})
				.find(|d| safe_step(instance, position, *d, 2.0))
				.unwrap_or_default();
		}
		self.direction = Some(direction);
		if direction.x.abs() + direction.z.abs() < 1e-6 {
			bot.controls.movement = Movement::Stop;
			return;
		}
		bot.controls.movement = Movement::Direction(direction);
		bot.controls.sprint = true;
		bot.controls.look = Look::At(Vec3::new(position.x + direction.x * 8.0, position.y + EYE_HEIGHT - 0.2, position.z + direction.z * 8.0));
		if bot.on_ground() && (bot.collided() || bot.rng.chance(0.2)) || bot.in_water() {
			bot.controls.jump = true;
		}
		// Players do not run forever: after a while, the bot fights again for some time.
		if bot.tick.saturating_sub(self.started) > 120 {
			self.cooldown_until = bot.tick + 200;
		}
	}
}

/// Do what the order of the bot says. See `Order`.
#[derive(Debug, Default)]
pub struct FollowOrder {
	patrol_index: usize,
	look_around_at: u64,
}

impl Behavior for FollowOrder {
	fn name(&self) -> &str {
		"order"
	}

	fn score(&mut self, bot: &BotContext, ctx: &GameContext) -> f32 {
		match bot.order {
			Order::None | Order::Attack(_) => 0.0,
			Order::Idle | Order::GoTo(_) | Order::Patrol(_) => 0.5,
			Order::Follow(target) => {
				if kinematics(ctx, *target).is_some_and(|(i, p, _)| i == bot.instance() && horizontal_distance(p, bot.position()) > 2.5) {
					0.5
				} else {
					0.15
				}
			}
			Order::Guard {
				center,
				..
			} => {
				if horizontal_distance(*center, bot.position()) > 2.0 {
					0.5
				} else {
					0.15
				}
			}
		}
	}

	fn tick(&mut self, bot: &mut BotContext, ctx: &mut GameContext) {
		let position = bot.position();
		match bot.order.clone() {
			Order::Idle => {
				bot.stop_walking();
				look_around(bot, ctx, &mut self.look_around_at);
			}
			Order::GoTo(goal) => {
				if bot.walk_to(ctx, goal, 0.8) == Steer::Arrived {
					look_around(bot, ctx, &mut self.look_around_at);
				}
				bot.controls.sprint = horizontal_distance(position, goal) > 6.0;
			}
			Order::Follow(target) => {
				let Some((_, goal, _)) = kinematics(ctx, target) else { return };
				let distance = horizontal_distance(position, goal);
				if distance > 2.5 {
					bot.walk_to(ctx, goal, 2.0);
					bot.controls.sprint = distance > 5.0;
				} else {
					bot.stop_walking();
				}
				bot.look_at_target(ctx, target);
			}
			Order::Guard {
				center,
				..
			} => {
				if bot.walk_to(ctx, center, 1.0) == Steer::Arrived {
					look_around(bot, ctx, &mut self.look_around_at);
				}
			}
			Order::Patrol(points) => {
				if points.is_empty() {
					return;
				}
				let index = self.patrol_index % points.len();
				let goal = points[index];
				match bot.walk_to(ctx, goal, 1.0) {
					Steer::Arrived | Steer::NoPath => self.patrol_index = (index + 1) % points.len(),
					_ => {}
				}
			}
			Order::None | Order::Attack(_) => {}
		}
	}
}

/// Look at the players near the bot, or around, now and then (an idle player).
fn look_around(bot: &mut BotContext, ctx: &GameContext, next: &mut u64) {
	if bot.tick < *next {
		return;
	}
	*next = bot.tick + 20 + bot.rng.below(60) as u64;
	let player = bot.senses.nearest(|s| s.is_player && s.distance < 10.0 && s.relation != Relation::Enemy).map(|s| s.target);
	if let Some(target) = player.filter(|_| bot.rng.chance(0.6)) {
		bot.look_at_target(ctx, target);
	} else {
		let (yaw, _) = bot.view();
		let new_yaw = yaw + bot.rng.range(-70.0, 70.0) as f32;
		let pitch = bot.rng.range(-15.0, 20.0) as f32;
		bot.controls.look = Look::Angles(new_yaw, pitch);
	}
}

/// Pick up the items on the ground near the bot.
#[derive(Debug, Default)]
pub struct Collect {
	/// The item that the bot walks to, and when it started.
	goal: Option<(scaffolding_core::EntityId, u64)>,
	ignored: Vec<(scaffolding_core::EntityId, u64)>,
}

impl Behavior for Collect {
	fn name(&self) -> &str {
		"collect"
	}

	fn score(&mut self, bot: &BotContext, _ctx: &GameContext) -> f32 {
		self.ignored.retain(|(_, until)| *until > bot.tick);
		if bot.senses.enemies_within(10.0) > 0 || matches!(bot.order, Order::Idle | Order::Guard { .. } | Order::Patrol(_)) {
			return 0.0;
		}
		let wanted = bot
			.senses
			.items
			.iter()
			.any(|(id, p)| horizontal_distance(*p, bot.position()) < 10.0 && !self.ignored.iter().any(|(i, _)| i == id));
		if wanted {
			0.3
		} else {
			0.0
		}
	}

	fn tick(&mut self, bot: &mut BotContext, ctx: &mut GameContext) {
		let position = bot.position();
		let Some(&(id, item)) = bot.senses.items.iter().find(|(id, _)| !self.ignored.iter().any(|(i, _)| i == id)) else {
			return;
		};
		if self.goal.is_none_or(|(g, _)| g != id) {
			self.goal = Some((id, bot.tick));
		}
		let started = self.goal.map_or(bot.tick, |(_, t)| t);
		let result = bot.walk_to(ctx, item, 0.4);
		if result == Steer::NoPath || bot.tick.saturating_sub(started) > 200 || result == Steer::Arrived && bot.tick.saturating_sub(started) > 40 {
			self.ignored.push((id, bot.tick + 600));
			self.goal = None;
		}
		bot.controls.look = Look::At(item);
		bot.controls.sprint = horizontal_distance(position, item) > 6.0;
	}
}

/// Walk around the home of the bot, stand, look at players and fidget, like an idle player.
#[derive(Debug, Default)]
pub struct Wander {
	goal: Option<Vec3>,
	/// The tick until which the bot stands.
	rest_until: u64,
	look_at: u64,
	sneak_until: u64,
}

impl Behavior for Wander {
	fn name(&self) -> &str {
		"wander"
	}

	fn score(&mut self, _bot: &BotContext, _ctx: &GameContext) -> f32 {
		0.1
	}

	fn tick(&mut self, bot: &mut BotContext, ctx: &mut GameContext) {
		let tick = bot.tick;
		let fidget = bot.personality.fidget.clamp(0.0, 1.0) as f64;
		// Small fidgets: a jump, a sneak, a swing.
		if bot.on_ground() && bot.rng.chance(0.004 * fidget) {
			bot.controls.jump = true;
		}
		if tick >= self.sneak_until && bot.rng.chance(0.002 * fidget) {
			self.sneak_until = tick + 2 + bot.rng.below(6) as u64;
		}
		bot.controls.sneak = tick < self.sneak_until;
		if bot.rng.chance(0.002 * fidget) {
			bot.controls.swing = true;
		}

		if tick < self.rest_until {
			bot.stop_walking();
			look_around(bot, ctx, &mut self.look_at);
			return;
		}
		let range = bot.personality.wander_range.max(0.0);
		if range < 0.5 {
			bot.stop_walking();
			look_around(bot, ctx, &mut self.look_at);
			return;
		}
		let home = bot.memory.home.filter(|(i, _)| *i == bot.instance()).map_or(bot.position(), |(_, p)| p);
		if self.goal.is_none() {
			self.goal = pick_wander_goal(bot, ctx, home, range);
			if self.goal.is_none() {
				self.rest_until = tick + 40;
				return;
			}
		}
		let Some(goal) = self.goal else { return };
		match bot.walk_to(ctx, goal, 0.8) {
			Steer::Arrived | Steer::NoPath => {
				self.goal = None;
				self.rest_until = tick + 40 + bot.rng.below(160) as u64;
			}
			_ => {}
		}
		// Sometimes the bot looks at a player while it walks.
		if bot.rng.chance(0.01) {
			look_around(bot, ctx, &mut self.look_at);
		}
	}

	fn stop(&mut self, _bot: &mut BotContext, _ctx: &mut GameContext) {
		self.goal = None;
	}
}

/// A random point near `home` with safe ground, or `None`.
fn pick_wander_goal(bot: &mut BotContext, ctx: &GameContext, home: Vec3, range: f64) -> Option<Vec3> {
	let instance = ctx.instances.get(bot.instance())?;
	for _ in 0..8 {
		let angle = bot.rng.range(0.0, std::f64::consts::TAU);
		let distance = bot.rng.range(2.0, range.max(2.5));
		let point = Vec3::new(home.x + angle.cos() * distance, home.y, home.z + angle.sin() * distance);
		// Find the floor near the height of home.
		for dy in [0.0, 1.0, -1.0, 2.0, -2.0] {
			let p = Vec3::new(point.x.floor() + 0.5, (home.y + dy).floor(), point.z.floor() + 0.5);
			if safe_ground(instance, p, 1.0) && crate::navigation::walkable_line(instance, p, p, &crate::navigation::player_path_options()) {
				return Some(p);
			}
		}
	}
	None
}

/// Float around the players of a match while the bot is a spectator.
#[derive(Debug, Default)]
pub struct Spectate {
	watched: Option<EntityRef>,
	until: u64,
}

impl Behavior for Spectate {
	fn name(&self) -> &str {
		"spectate"
	}

	fn score(&mut self, bot: &BotContext, ctx: &GameContext) -> f32 {
		if crate::is_spectator(ctx, bot.player()) {
			1.0
		} else {
			0.0
		}
	}

	fn tick(&mut self, bot: &mut BotContext, ctx: &mut GameContext) {
		let tick = bot.tick;
		if tick >= self.until || self.watched.is_none_or(|t| kinematics(ctx, t).is_none_or(|(i, _, _)| i != bot.instance())) {
			let players: Vec<PlayerId> = ctx
				.players
				.iter()
				.filter(|(id, p)| *id != bot.player() && p.instance() == bot.instance() && !crate::is_spectator(ctx, *id) && !p.is_dead())
				.map(|(id, _)| id)
				.collect();
			self.watched = if players.is_empty() {
				None
			} else {
				let i = bot.rng.below(players.len() as u32) as usize;
				Some(EntityRef::Player(players[i]))
			};
			self.until = tick + 200 + bot.rng.below(400) as u64;
		}
		let Some(target) = self.watched else {
			bot.stop_walking();
			return;
		};
		let Some((_, p, _)) = kinematics(ctx, target) else { return };
		bot.look_at_target(ctx, target);
		// Stay 4 to 8 blocks away and a little above.
		let position = bot.position();
		let distance = horizontal_distance(position, p);
		if distance > 8.0 {
			bot.controls.move_toward(position, p);
		} else if distance < 4.0 {
			bot.controls.move_away(position, p);
		} else {
			bot.controls.movement = Movement::Stop;
		}
		if bot.is_flying() {
			bot.controls.jump = position.y < p.y + 2.0;
			bot.controls.sneak = position.y > p.y + 5.0;
		}
	}
}

/// Put on the best armor and a shield from the inventory, one item at a time, like a player
/// that shift-clicks them. Returns true if it moved an item.
pub(crate) fn manage_gear(ctx: &mut GameContext, player: PlayerId) -> bool {
	let Some(p) = ctx.players.get_mut(player) else { return false };
	if p.window_id() != 0 || p.is_dead() || p.inventory().cursor().is_some() {
		return false;
	}
	let inventory = p.inventory_mut();
	// The best armor piece that is better than the one that the bot wears.
	let mut best: Option<(usize, usize, f64)> = None;
	for (index, item) in inventory.iter() {
		if [slot::HEAD, slot::CHEST, slot::LEGS, slot::FEET].contains(&index) {
			continue;
		}
		let Some((armor_slot, points)) = gear::armor(item) else { continue };
		let worn = inventory.get(armor_slot).and_then(gear::armor).map_or(0.0, |(_, p)| p);
		let gain = points - worn;
		if gain > 0.0 && best.is_none_or(|(_, _, g)| gain > g) {
			best = Some((index, armor_slot, gain));
		}
	}
	if let Some((from, to, _)) = best {
		let item = inventory.take(from);
		let old = inventory.set(to, item);
		if let Some(old) = old {
			inventory.set(from, old);
		}
		return true;
	}
	let shield = inventory.iter().find(|(i, item)| *i != slot::OFF_HAND && gear::is_shield(item)).map(|(i, _)| i);
	if inventory.off_hand().is_none()
		&& let Some(index) = shield
	{
		let item = inventory.take(index);
		inventory.set(slot::OFF_HAND, item);
		return true;
	}
	false
}
