//! What a bot knows: the players and mobs that its client shows (`Senses`), who hurt it and who
//! it fights (`Memory`), and the movement of its target as the bot saw it (`Track`).
//!
//! A bot sees only what its client has: a player that the server hides from it (for example a
//! spectator), or that is out of its view distance, is not in its senses. The bot also sees its
//! target late, by its reaction time (see `Track::perceived`).

use crate::movement::EYE_HEIGHT;
use scaffolding_core::entity::ai::line_of_sight;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::{ChunkPos, EntityId, EntityRef, EntityType, GameContext, InstanceId, PlayerId, Vec3};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// What a bot thinks of another player or a mob.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Relation {
	/// A teammate: the bot never attacks it.
	Friend,
	/// The bot fights it only when it attacks the bot (if `Targets::retaliate`) or on an order.
	Neutral,
	/// The bot fights it when it sees it.
	Enemy,
}

/// A function that decides the relation of a bot to a player or a mob, or `None` to let the
/// next function (and at last the default rules) decide. See `BotsPlugin::relation`.
pub type RelationFn = Arc<dyn Fn(&GameContext, PlayerId, EntityRef) -> Option<Relation> + Send + Sync>;

/// Who a bot fights by itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Targets {
	/// Fight the players that are not on the scoreboard team of the bot.
	pub players: bool,
	/// Fight hostile mobs (zombies, skeletons, creepers and the other monsters).
	pub monsters: bool,
	/// Fight the players and mobs that hurt the bot.
	pub retaliate: bool,
	/// The range in which the bot looks for enemies, in blocks.
	pub range: f64,
	/// Know where the enemies are also when they are behind blocks (for small arenas, where
	/// players know where the others are). Without it, the bot fights only the enemies that it
	/// saw.
	pub hunt: bool,
}

impl Default for Targets {
	fn default() -> Self {
		Self {
			players: false,
			monsters: false,
			retaliate: true,
			range: 24.0,
			hunt: false,
		}
	}
}

impl Targets {
	/// Fight all players and monsters.
	pub fn everyone() -> Self {
		Self {
			players: true,
			monsters: true,
			..Self::default()
		}
	}

	/// Fight hostile mobs only.
	pub fn monsters() -> Self {
		Self {
			monsters: true,
			..Self::default()
		}
	}

	/// Fight back only.
	pub fn peaceful() -> Self {
		Self::default()
	}
}

/// The vanilla monsters: the mobs that attack players.
pub fn is_hostile(entity_type: EntityType) -> bool {
	matches!(
		entity_type.name().trim_start_matches("minecraft:"),
		"zombie"
			| "husk"
			| "drowned"
			| "zombie_villager"
			| "skeleton"
			| "stray"
			| "bogged"
			| "wither_skeleton"
			| "creeper"
			| "spider"
			| "cave_spider"
			| "witch"
			| "slime"
			| "magma_cube"
			| "blaze"
			| "ghast"
			| "phantom"
			| "pillager"
			| "vindicator"
			| "evoker"
			| "ravager"
			| "vex"
			| "silverfish"
			| "endermite"
			| "guardian"
			| "elder_guardian"
			| "piglin_brute"
			| "hoglin"
			| "zoglin"
			| "warden"
			| "breeze"
			| "creaking"
			| "shulker"
	)
}

/// A player or a mob that the client of the bot shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
	pub target: EntityRef,
	/// The position of the feet.
	pub position: Vec3,
	/// The velocity, in blocks for each tick.
	pub velocity: Vec3,
	/// The distance from the bot, in blocks.
	pub distance: f64,
	pub health: f32,
	pub max_health: f32,
	pub relation: Relation,
	/// No block is between the eyes of the bot and the target.
	pub in_sight: bool,
	pub is_player: bool,
	/// A vanilla monster.
	pub hostile: bool,
	pub entity_type: EntityType,
}

/// The players and mobs near a bot, from the last scan.
#[derive(Debug, Clone, Default)]
pub struct Senses {
	/// The living players and mobs near the bot, nearest first.
	pub seen: Vec<Seen>,
	/// The item entities on the ground near the bot.
	pub items: Vec<(EntityId, Vec3)>,
	/// The tick of the last scan.
	pub scanned: u64,
}

impl Senses {
	pub fn get(&self, target: EntityRef) -> Option<&Seen> {
		self.seen.iter().find(|s| s.target == target)
	}

	/// The nearest that matches a test.
	pub fn nearest(&self, test: impl Fn(&Seen) -> bool) -> Option<&Seen> {
		self.seen.iter().find(|s| test(s))
	}

	/// The nearest enemy that the bot can see.
	pub fn nearest_enemy(&self) -> Option<&Seen> {
		self.nearest(|s| s.relation == Relation::Enemy && s.in_sight)
	}

	/// The number of enemies within `range` blocks.
	pub fn enemies_within(&self, range: f64) -> usize {
		self.seen.iter().filter(|s| s.relation == Relation::Enemy && s.distance <= range).count()
	}
}

/// The health of a player or a living entity: (current, max).
pub fn health_of(ctx: &GameContext, target: EntityRef) -> Option<(f32, f32)> {
	ctx.health(target).map(|h| (h.current(), h.max()))
}

/// True if a player or an entity is a target that a bot can fight now: alive, in survival or
/// adventure mode for a player, and able to take damage.
pub fn is_fightable(ctx: &GameContext, target: EntityRef) -> bool {
	match target {
		EntityRef::Player(id) => ctx.players.get(id).is_some_and(|p| !p.is_dead() && matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)),
		EntityRef::Entity(id) => ctx.entities.get(id).is_some_and(|e| !e.is_dead() && !e.is_invulnerable() && e.health().is_some()),
	}
}

/// The velocity of a player from its last two movement samples.
fn player_velocity(ctx: &GameContext, id: PlayerId) -> Vec3 {
	let Some(p) = ctx.players.get(id) else { return Vec3::default() };
	let mut samples = p.movement_samples().rev();
	let (Some(last), Some(before)) = (samples.next(), samples.next()) else { return Vec3::default() };
	if last.teleport || last.tick <= before.tick || ctx.tick.saturating_sub(last.tick) > 4 {
		return Vec3::default();
	}
	let ticks = (last.tick - before.tick) as f64;
	Vec3::new(
		(last.position.x - before.position.x) / ticks,
		(last.position.y - before.position.y) / ticks,
		(last.position.z - before.position.z) / ticks,
	)
}

/// The position and the velocity of a player or an entity now.
pub fn kinematics(ctx: &GameContext, target: EntityRef) -> Option<(InstanceId, Vec3, Vec3)> {
	match target {
		EntityRef::Player(id) => {
			let p = ctx.players.get(id)?;
			Some((p.instance(), p.position, player_velocity(ctx, id)))
		}
		EntityRef::Entity(id) => {
			let e = ctx.entities.get(id)?;
			Some((e.instance(), e.position(), e.velocity()))
		}
	}
}

/// The eye height of a player or an entity.
pub fn eye_height(ctx: &GameContext, target: EntityRef) -> f64 {
	match target {
		EntityRef::Player(_) => EYE_HEIGHT,
		EntityRef::Entity(id) => ctx.entities.get(id).map_or(1.0, |e| scaffolding_core::entity::ai::eye_height(e.entity_type())),
	}
}

/// Scan the players and mobs near a bot. `relation` decides the relation of each one.
pub(crate) fn scan(ctx: &GameContext, bot: PlayerId, range: f64, relation: &dyn Fn(EntityRef) -> Relation) -> Senses {
	let mut senses = Senses {
		scanned: ctx.tick,
		..Senses::default()
	};
	let Some(me) = ctx.players.get(bot) else { return senses };
	let instance_id = me.instance();
	let Some(instance) = ctx.instances.get(instance_id) else { return senses };
	let eye = me.eye_position();
	let position = me.position;
	let range_sq = range * range;
	let distance = |p: Vec3| ((p.x - position.x).powi(2) + (p.y - position.y).powi(2) + (p.z - position.z).powi(2)).sqrt();

	let consider = |target: EntityRef, senses: &mut Senses| {
		let Some((inst, pos, velocity)) = kinematics(ctx, target) else { return };
		if inst != instance_id {
			return;
		}
		let d = distance(pos);
		if d * d > range_sq || !me.can_see(target) {
			return;
		}
		let alive = match target {
			EntityRef::Player(id) => ctx.players.get(id).is_some_and(|p| !p.is_dead()),
			EntityRef::Entity(_) => is_fightable(ctx, target),
		};
		if !alive {
			return;
		}
		let (health, max_health) = health_of(ctx, target).unwrap_or((0.0, 0.0));
		let (is_player, entity_type) = match target {
			EntityRef::Player(_) => (true, EntityType::player()),
			EntityRef::Entity(id) => (false, ctx.entities.get(id).map_or_else(EntityType::player, |e| e.entity_type())),
		};
		if !is_player && max_health <= 0.0 {
			return;
		}
		let target_eye = Vec3::new(pos.x, pos.y + eye_height(ctx, target), pos.z);
		senses.seen.push(Seen {
			target,
			position: pos,
			velocity,
			distance: d,
			health,
			max_health,
			relation: relation(target),
			in_sight: line_of_sight(instance, eye, target_eye),
			is_player,
			hostile: !is_player && is_hostile(entity_type),
			entity_type,
		});
	};

	for (id, p) in ctx.players.iter() {
		if id != bot && p.instance() == instance_id && p.game_mode != GameMode::Spectator {
			consider(EntityRef::Player(id), &mut senses);
		}
	}
	let center = ChunkPos::new((position.x.floor() as i32) >> 4, (position.z.floor() as i32) >> 4);
	let radius = ((range / 16.0).ceil() as i32).clamp(1, 8);
	for target in instance.entity_grid().near(center, radius) {
		let EntityRef::Entity(id) = target else { continue };
		let Some(e) = ctx.entities.get(id) else { continue };
		if e.entity_type().name() == "minecraft:item" {
			let p = e.position();
			if distance(p) <= 12.0 && me.can_see(target) {
				senses.items.push((id, p));
			}
			continue;
		}
		consider(target, &mut senses);
	}
	senses.seen.sort_by(|a, b| a.distance.total_cmp(&b.distance));
	senses.items.sort_by(|a, b| distance(a.1).total_cmp(&distance(b.1)));
	senses
}

/// A hit on the bot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Threat {
	/// The tick of the last hit.
	pub last_tick: u64,
	/// The damage of the recent hits. It goes down over time.
	pub damage: f32,
}

/// The positions of the target of a bot in the last ticks, oldest first.
#[derive(Debug, Clone, Default)]
pub struct Track {
	target: Option<EntityRef>,
	samples: VecDeque<(u64, Vec3, Vec3)>,
}

/// The number of ticks that a track keeps.
const TRACK_TICKS: usize = 24;

impl Track {
	/// Add the position of the target now. A new target clears the old positions.
	pub fn record(&mut self, target: EntityRef, tick: u64, position: Vec3, velocity: Vec3) {
		if self.target != Some(target) {
			self.target = Some(target);
			self.samples.clear();
		}
		if self.samples.back().is_some_and(|s| s.0 == tick) {
			return;
		}
		self.samples.push_back((tick, position, velocity));
		while self.samples.len() > TRACK_TICKS {
			self.samples.pop_front();
		}
	}

	pub fn clear(&mut self) {
		self.target = None;
		self.samples.clear();
	}

	pub fn target(&self) -> Option<EntityRef> {
		self.target
	}

	/// Where the bot thinks that the target is now: the position that it saw `reaction` ticks
	/// ago, moved by the velocity of that time for `prediction` of the reaction time. With a
	/// prediction of 1 it is about the position now; with 0 it is late by the reaction time.
	pub fn perceived(&self, now: u64, reaction: u32, prediction: f32) -> Option<(Vec3, Vec3)> {
		let wanted = now.saturating_sub(reaction as u64);
		let (tick, position, velocity) = self.samples.iter().rev().find(|s| s.0 <= wanted).or_else(|| self.samples.front()).copied()?;
		let ahead = now.saturating_sub(tick) as f64 * prediction as f64;
		Some((
			Vec3::new(position.x + velocity.x * ahead, position.y + velocity.y.max(-0.5) * ahead.min(2.0), position.z + velocity.z * ahead),
			velocity,
		))
	}
}

/// What a bot remembers between ticks.
#[derive(Debug, Clone, Default)]
pub struct Memory {
	/// The players and mobs that hurt the bot.
	pub attackers: HashMap<EntityRef, Threat>,
	/// The target that the bot fights now.
	pub target: Option<EntityRef>,
	/// The tick when the bot chose its target.
	pub target_since: u64,
	/// The target of an `Order::Attack`.
	pub forced_target: Option<EntityRef>,
	/// The targets that the bot does not fight until a tick (for example after it could not get
	/// to them).
	pub ignored: HashMap<EntityRef, u64>,
	/// The movement of the target.
	pub track: Track,
	/// The tick of the last damage to the bot.
	pub last_hurt: Option<u64>,
	/// The last player or mob that the bot hit, and the tick.
	pub last_hit: Option<(EntityRef, u64)>,
	/// Where the bot lives: it wanders around this point. The join position, or the position of
	/// the last respawn.
	pub home: Option<(InstanceId, Vec3)>,
	/// The last positions where the bot saw players and mobs (for the hunt and for the fights
	/// behind corners).
	pub last_seen: HashMap<EntityRef, (u64, Vec3)>,
}

impl Memory {
	/// Remember a hit on the bot.
	pub fn hurt_by(&mut self, attacker: Option<EntityRef>, amount: f32, tick: u64) {
		self.last_hurt = Some(tick);
		if let Some(attacker) = attacker {
			let threat = self.attackers.entry(attacker).or_insert(Threat {
				last_tick: tick,
				damage: 0.0,
			});
			threat.last_tick = tick;
			threat.damage += amount.max(0.5);
		}
	}

	/// Forget old hits, ignored targets and sightings.
	pub fn decay(&mut self, tick: u64) {
		self.attackers.retain(|_, t| tick.saturating_sub(t.last_tick) < 400);
		for t in self.attackers.values_mut() {
			t.damage *= 0.995;
		}
		self.ignored.retain(|_, until| *until > tick);
		self.last_seen.retain(|_, (t, _)| tick.saturating_sub(*t) < 200);
	}

	/// True if the target hurt the bot in the last `ticks` ticks.
	pub fn hurt_recently_by(&self, target: EntityRef, tick: u64, ticks: u64) -> bool {
		self.attackers.get(&target).is_some_and(|t| tick.saturating_sub(t.last_tick) <= ticks)
	}

	/// Do not fight a target for some ticks.
	pub fn ignore(&mut self, target: EntityRef, until: u64) {
		self.ignored.insert(target, until);
		if self.target == Some(target) {
			self.target = None;
			self.track.clear();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_track_is_late_by_the_reaction_time() {
		let mut track = Track::default();
		let target = EntityRef::Player(PlayerId::default());
		for t in 0..20u64 {
			track.record(target, t, Vec3::new(t as f64 * 0.2, 0.0, 0.0), Vec3::new(0.2, 0.0, 0.0));
		}
		let (late, _) = track.perceived(19, 5, 0.0).unwrap();
		assert!((late.x - 14.0 * 0.2).abs() < 1e-9);
		let (predicted, _) = track.perceived(19, 5, 1.0).unwrap();
		assert!((predicted.x - 19.0 * 0.2).abs() < 1e-9);
		// A new target clears the old positions.
		track.record(EntityRef::Entity(EntityId::default()), 20, Vec3::default(), Vec3::default());
		assert_eq!(track.perceived(20, 5, 0.0).unwrap().0, Vec3::default());
	}

	#[test]
	fn memory_forgets_old_threats() {
		let mut memory = Memory::default();
		let attacker = EntityRef::Player(PlayerId::default());
		memory.hurt_by(Some(attacker), 4.0, 10);
		assert!(memory.hurt_recently_by(attacker, 50, 100));
		memory.decay(500);
		assert!(memory.attackers.is_empty());
	}
}
