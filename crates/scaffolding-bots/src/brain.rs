//! The brain of a bot: a list of behaviors, and a choice of one behavior in each tick.
//!
//! Each behavior gives a score from 0 to 1: how much the bot wants to do it now (a utility). The
//! brain runs the behavior with the highest score. The behavior that runs gets a small bonus,
//! so that the bot does not change between two behaviors with near scores in each tick.
//!
//! The built-in behaviors are, from the most urgent: `spectate` (the bot is a spectator), `eat`,
//! `flee`, `fight`, `order` (the order of a plugin: go, follow, guard, patrol), `collect` (items
//! on the ground) and `wander`. A plugin adds its own with `bots::add_behavior`: a behavior is
//! the way to program new activities (a minigame objective, a parkour, a build).
//!
//! A behavior reads the state of the bot and sets its controls through `BotContext`.

use crate::body::Body;
use crate::controls::{Controls, ItemAction, Look};
use crate::gear::{self, CombatStyle};
use crate::navigation::{Pathing, Steer};
use crate::perception::{Memory, Senses, Targets};
use crate::skill::{Personality, Skill};
use crate::{BotId, Order};
use scaffolding_core::entity::ai::Random;
use scaffolding_core::{EntityRef, GameContext, Hand, InstanceId, PlayerId, Vec3};

/// The bonus of the behavior that runs (see the module documentation).
const COMMITMENT: f32 = 0.1;

/// Something that a bot can do. See the module documentation.
pub trait Behavior: Send + 'static {
	/// A short name for logs and `/bot info`.
	fn name(&self) -> &str;

	/// How much the bot wants to do this now, from 0 (not at all) to 1. The brain calls it in
	/// each tick, so keep it cheap.
	fn score(&mut self, bot: &BotContext, ctx: &GameContext) -> f32;

	/// The behavior starts to run.
	fn start(&mut self, _bot: &mut BotContext, _ctx: &mut GameContext) {}

	/// One tick: set the controls of the bot.
	fn tick(&mut self, bot: &mut BotContext, ctx: &mut GameContext);

	/// Another behavior starts to run, or the bot leaves.
	fn stop(&mut self, _bot: &mut BotContext, _ctx: &mut GameContext) {}
}

/// The view of a behavior on its bot: the state, the senses, the memory and the controls.
pub struct BotContext<'a> {
	pub(crate) id: BotId,
	pub(crate) player: PlayerId,
	pub(crate) instance: InstanceId,
	pub(crate) body: &'a mut Body,
	pub(crate) pathing: &'a mut Pathing,
	pub(crate) style: CombatStyle,
	/// The players and mobs that the bot sees.
	pub senses: &'a Senses,
	/// What the bot remembers: attackers, its target, its home.
	pub memory: &'a mut Memory,
	/// The controls of this tick.
	pub controls: &'a mut Controls,
	pub skill: &'a Skill,
	pub personality: &'a Personality,
	pub targets: &'a Targets,
	/// The order of the bot (`bots::set_order`).
	pub order: &'a Order,
	/// The random numbers of the bot.
	pub rng: &'a mut Random,
	/// The tick now.
	pub tick: u64,
}

impl BotContext<'_> {
	pub fn id(&self) -> BotId {
		self.id
	}

	/// The player of the bot.
	pub fn player(&self) -> PlayerId {
		self.player
	}

	/// The instance of the bot.
	pub fn instance(&self) -> InstanceId {
		self.instance
	}

	/// The position of the feet (the position of the client of the bot).
	pub fn position(&self) -> Vec3 {
		self.body.motion.position
	}

	/// The position of the eyes.
	pub fn eye(&self) -> Vec3 {
		self.body.eye()
	}

	pub fn velocity(&self) -> Vec3 {
		self.body.motion.velocity
	}

	pub fn on_ground(&self) -> bool {
		self.body.motion.on_ground
	}

	pub fn in_water(&self) -> bool {
		self.body.motion.in_water()
	}

	/// True if a block stopped the last move on X or Z.
	pub fn collided(&self) -> bool {
		self.body.motion.horizontal_collision
	}

	/// The view: yaw and pitch in degrees.
	pub fn view(&self) -> (f32, f32) {
		(self.body.yaw, self.body.pitch)
	}

	pub fn is_flying(&self) -> bool {
		self.body.motion.flying
	}

	/// The combat rules that the bot plays with.
	pub fn combat_style(&self) -> CombatStyle {
		self.style
	}

	/// The health and the max health of the bot.
	pub fn health(&self, ctx: &GameContext) -> (f32, f32) {
		ctx.players.get(self.player).map_or((0.0, 20.0), |p| (p.health().current(), p.health().max()))
	}

	/// The health as a part of the max health (0 to 1).
	pub fn health_fraction(&self, ctx: &GameContext) -> f32 {
		let (health, max) = self.health(ctx);
		if max > 0.0 {
			(health / max).clamp(0.0, 1.0)
		} else {
			0.0
		}
	}

	pub fn food(&self, ctx: &GameContext) -> i32 {
		ctx.players.get(self.player).map_or(20, |p| p.food())
	}

	/// The attack strength that the server would count for a hit now (0 to 1).
	pub fn attack_charge(&self, ctx: &GameContext) -> f32 {
		let held = ctx.players.get(self.player).and_then(|p| p.item_in_hand(Hand::Main));
		gear::attack_strength(self.body.ticks_since_attack, held, self.style)
	}

	/// The ticks until the attack is charged to `charge` (0 if it is).
	pub fn ticks_until_charged(&self, ctx: &GameContext, charge: f32) -> u64 {
		let held = ctx.players.get(self.player).and_then(|p| p.item_in_hand(Hand::Main));
		let cooldown = gear::cooldown_ticks(held, self.style);
		let needed = (charge.clamp(0.0, 1.0) as f64 * cooldown - 0.5).max(0.0).ceil() as u64;
		needed.saturating_sub(self.body.ticks_since_attack)
	}

	/// True while the bot uses an item (eats, draws a bow, holds up a shield).
	pub fn is_using_item(&self) -> bool {
		self.body.using.is_some()
	}

	/// The ticks since the item use started.
	pub fn item_use_ticks(&self) -> Option<u64> {
		self.body.using.map(|(_, start)| self.tick.saturating_sub(start))
	}

	/// The last attack packet of the bot: its target and its tick.
	pub fn last_attack(&self) -> Option<(EntityRef, u64)> {
		self.body.last_attack
	}

	/// True if the server sees the bot fall now (an attack now is a critical hit if the bot does
	/// not sprint).
	pub fn falling_for_crit(&self) -> bool {
		self.body.server_sees_fall()
	}

	/// True if the server thinks that the bot sprints.
	pub fn server_sees_sprint(&self) -> bool {
		self.body.server_sees_sprint()
	}

	/// The tick of the last knockback that the bot took.
	pub fn last_knockback(&self) -> Option<u64> {
		self.body.last_knockback
	}

	/// Walk to a point, along a path if the way is not straight. Stops within `arrive` blocks.
	pub fn walk_to(&mut self, ctx: &mut GameContext, goal: Vec3, arrive: f64) -> Steer {
		self.pathing.steer(ctx, self.instance, &self.body.motion, goal, arrive, self.controls)
	}

	/// Stop walking and forget the path.
	pub fn stop_walking(&mut self) {
		self.pathing.stop();
		self.controls.movement = crate::controls::Movement::Stop;
	}

	/// Forget the path, but keep the movement of this tick.
	pub fn stop_walking_path(&mut self) {
		self.pathing.stop();
	}

	/// Look at a point.
	pub fn look_at(&mut self, point: Vec3) {
		self.controls.look = Look::At(point);
	}

	/// Look at the eyes of a player or an entity.
	pub fn look_at_target(&mut self, ctx: &GameContext, target: EntityRef) {
		if let Some((_, position, _)) = crate::perception::kinematics(ctx, target) {
			let height = crate::perception::eye_height(ctx, target);
			self.controls.look = Look::At(Vec3::new(position.x, position.y + height, position.z));
		}
	}

	/// Attack a player or an entity this tick (if it is in reach).
	pub fn attack(&mut self, target: EntityRef) {
		self.controls.attack = Some(target);
	}

	/// Start (or keep) using the item in a hand.
	pub fn use_item(&mut self, hand: Hand) {
		self.controls.item = ItemAction::Use(hand);
	}

	/// Stop using the item.
	pub fn release_item(&mut self) {
		self.controls.item = ItemAction::Release;
	}

	/// Select a hotbar slot (0 to 8).
	pub fn select_hotbar(&mut self, slot: u8) {
		if slot < 9 {
			self.controls.hotbar = Some(slot);
		}
	}

	/// Say something in the chat, or run a command (a message that starts with `/`).
	pub fn say(&mut self, message: impl Into<String>) {
		self.controls.chat.push(message.into());
	}

	/// Keep the menus that the server opens open (the body closes them otherwise).
	pub fn keep_menus_open(&mut self, keep: bool) {
		self.body.keep_menu = keep;
	}
}

/// The behaviors of a bot and the one that runs.
pub(crate) struct Brain {
	pub behaviors: Vec<Box<dyn Behavior>>,
	pub current: Option<usize>,
	pub scores: Vec<f32>,
}

impl Brain {
	pub fn new(behaviors: Vec<Box<dyn Behavior>>) -> Self {
		Self {
			behaviors,
			current: None,
			scores: Vec::new(),
		}
	}

	/// The name of the behavior that runs.
	pub fn current_name(&self) -> Option<String> {
		self.current.and_then(|i| self.behaviors.get(i)).map(|b| b.name().to_string())
	}

	/// Choose the behavior with the highest score and run it for one tick.
	pub fn tick(&mut self, bot: &mut BotContext, ctx: &mut GameContext) {
		self.scores.clear();
		for (i, behavior) in self.behaviors.iter_mut().enumerate() {
			let mut score = behavior.score(bot, ctx);
			if !score.is_finite() {
				score = 0.0;
			}
			if Some(i) == self.current && score > 0.0 {
				score += COMMITMENT;
			}
			self.scores.push(score);
		}
		let best = self.scores.iter().enumerate().filter(|(_, s)| **s > 0.0).max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i);
		if best != self.current {
			if let Some(old) = self.current.and_then(|i| self.behaviors.get_mut(i)) {
				old.stop(bot, ctx);
			}
			bot.pathing.stop();
			// A new behavior starts with no item use and no forced look.
			if bot.body.using.is_some() {
				bot.controls.item = ItemAction::Release;
			}
			self.current = best;
			if let Some(new) = best.and_then(|i| self.behaviors.get_mut(i)) {
				new.start(bot, ctx);
			}
		}
		if let Some(behavior) = self.current.and_then(|i| self.behaviors.get_mut(i)) {
			behavior.tick(bot, ctx);
		}
	}

	/// Stop the behavior that runs (the bot died or leaves).
	pub fn stop(&mut self, bot: &mut BotContext, ctx: &mut GameContext) {
		if let Some(old) = self.current.take().and_then(|i| self.behaviors.get_mut(i)) {
			old.stop(bot, ctx);
		}
	}
}
