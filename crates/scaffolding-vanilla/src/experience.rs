//! Vanilla experience: the level and the bar of each player, and experience orbs.
//!
//! - `Experience` is an attachment on a player: the level, the points in the level, and the
//!   total. `give_experience` adds points (the level goes up with the vanilla costs) and sends
//!   the bar to the client. `set_experience` sets all values.
//! - `spawn_orbs` splits an amount into orbs with the vanilla sizes (2477, 1237, ..., 3, 1) and
//!   spawns them. An orb flies to the nearest player in 8 blocks, and the player picks it up
//!   when the boxes touch. An orb despawns after 6000 ticks.
//! - `mob_experience` gives the vanilla experience of a mob kill (5 for a monster and 1 to 3 for
//!   an animal, more for each piece of equipment).
//!
//! `MobsPlugin` drops the orbs of mobs that a player killed, and `DeathPlugin` drops the orbs of
//! a dead player (7 for each level, at most 100) when it does not keep its inventory.
//!
//! `enable` (`MobsPlugin` and `DeathPlugin` call it) saves the experience with the player data
//! (the attachment `EXPERIENCE_KEY`; `LevelPlugin` also writes the vanilla tags `XpLevel`, `XpP`
//! and `XpTotal`), and sends the bar again when a player joins and after a respawn: the client
//! makes a new player with no experience, and a player that kept its inventory keeps its
//! experience too.

use sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtTag};
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::entity::physics::Aabb;
use scaffolding_core::event::{PlayerJoin, PlayerRespawn};
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::player::store::SavedAttachment;
use scaffolding_core::sandstone::protocol::packets::{Packet, PickupItemPacket, SetExperiencePacket};
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::ui::sound::Sound;
use scaffolding_core::{Entity, EntityBehavior, EntityId, EntityType, GameContext, InstanceId, PlayerId, Vec3};

/// The metadata index of the orb value (VarInt).
pub const ORB_VALUE_INDEX: u8 = 8;
/// The vanilla orb lifetime: 6000 ticks (5 minutes).
pub const ORB_LIFETIME: u32 = 6000;
/// The vanilla range in which an orb flies to a player.
pub const ORB_FOLLOW_RANGE: f64 = 8.0;

/// The experience of a player (an attachment).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Experience {
	pub level: i32,
	/// The points in the current level (from 0 to `points_for_level(level) - 1`).
	pub points: i32,
	/// All points that the player got since the last death.
	pub total: i32,
}

impl Experience {
	/// The part of the bar that is full, from 0 to 1.
	pub fn progress(&self) -> f32 {
		(self.points as f32 / points_for_level(self.level) as f32).clamp(0.0, 1.0)
	}

	/// Add points. The level goes up when the bar is full.
	pub fn add(&mut self, amount: i32) {
		if amount <= 0 {
			return;
		}
		self.total = self.total.saturating_add(amount);
		self.points = self.points.saturating_add(amount);
		while self.points >= points_for_level(self.level) {
			self.points -= points_for_level(self.level);
			self.level += 1;
		}
	}

	/// Add or remove points, as the vanilla `/xp add <amount> points`. The level goes up or
	/// down to match. If the points go below level 0, all values become 0. The total changes by
	/// `amount` and stays at 0 or more.
	pub fn add_points(&mut self, amount: i32) {
		let all = points_to_reach(self.level) + i64::from(self.points.max(0)) + i64::from(amount);
		if all < 0 {
			*self = Self::default();
			return;
		}
		// The highest level whose start is not more than `all`.
		let (mut low, mut high) = (0, MAX_LEVEL);
		while low < high {
			let middle = low + (high - low + 1) / 2;
			if points_to_reach(middle) <= all {
				low = middle;
			} else {
				high = middle - 1;
			}
		}
		self.level = low;
		self.points = i32::try_from(all - points_to_reach(low)).unwrap_or(i32::MAX).min(points_for_level(low) - 1);
		self.total = self.total.saturating_add(amount).max(0);
	}

	/// Add or remove levels, as the vanilla `/xp add <amount> levels`. The bar keeps its
	/// progress. Below level 0, all values become 0.
	pub fn add_levels(&mut self, amount: i32) {
		let level = i64::from(self.level) + i64::from(amount);
		if level < 0 {
			*self = Self::default();
			return;
		}
		let progress = f64::from(self.points.max(0)) / f64::from(points_for_level(self.level));
		self.level = i32::try_from(level).unwrap_or(MAX_LEVEL).min(MAX_LEVEL);
		let cost = points_for_level(self.level);
		self.points = ((progress * f64::from(cost)).floor() as i32).clamp(0, cost - 1);
	}

	/// Set the level, as the vanilla `/xp set <amount> levels`. The bar keeps its progress.
	pub fn set_level(&mut self, level: i32) {
		let difference = i64::from(level.max(0)) - i64::from(self.level);
		self.add_levels(i32::try_from(difference).unwrap_or(if difference < 0 { i32::MIN } else { i32::MAX }));
	}

	/// Set the points in the current level, as the vanilla `/xp set <amount> points`. Returns
	/// false (and changes nothing) if the points are negative or fill the bar of the level.
	pub fn set_points(&mut self, points: i32) -> bool {
		if points < 0 || points >= points_for_level(self.level) {
			return false;
		}
		self.points = points;
		true
	}

	fn packet(&self) -> Packet {
		Packet::SetExperience(SetExperiencePacket::new(self.progress(), VarInt(self.level), VarInt(self.total)))
	}
}

/// The key of the saved experience in the player data.
pub const EXPERIENCE_KEY: &str = "scaffolding:experience";

impl SavedAttachment for Experience {
	const KEY: &'static str = EXPERIENCE_KEY;

	fn to_nbt(&self) -> NbtTag {
		let mut nbt = NbtCompound::new_no_name();
		nbt.add("level", self.level);
		nbt.add("points", self.points);
		nbt.add("total", self.total);
		NbtTag::Compound(nbt)
	}

	fn from_nbt(tag: &NbtTag) -> anyhow::Result<Self> {
		let NbtTag::Compound(nbt) = tag else { anyhow::bail!("the experience is not a compound") };
		let int = |name: &str| match nbt.get(name) {
			Some(NbtTag::Int(v)) => Ok(*v),
			_ => Err(anyhow::anyhow!("the experience has no int {name}")),
		};
		let level = int("level")?.max(0);
		let points = int("points")?.clamp(0, (points_for_level(level) - 1).max(0));
		let total = int("total")?.max(0);
		Ok(Self {
			level,
			points,
			total,
		})
	}
}

/// Save the experience with the player data, and send the bar when a player joins and after a
/// respawn (see the module documentation). It does this one time; a second call does nothing.
pub fn enable(ctx: &mut GameContext) {
	struct Enabled;
	if ctx.resources.get::<Enabled>().is_some() {
		return;
	}
	ctx.resources.insert(Enabled);
	ctx.saved_attachments.register::<Experience>();
	ctx.events.on(|ctx: &mut GameContext, e: &mut PlayerJoin| send_bar(ctx, e.player));
	// The client gets Respawn after the event, so send the bar in the next tick.
	ctx.events.on(|ctx: &mut GameContext, e: &mut PlayerRespawn| {
		let player = e.player;
		ctx.scheduler.run_later(1, move |ctx| send_bar(ctx, player));
	});
}

/// Send the experience bar of a player to its client.
pub fn send_bar(ctx: &GameContext, player: PlayerId) {
	if let Some(p) = ctx.players.get(player) {
		p.connection.send(experience(ctx, player).packet());
	}
}

/// The highest level: the points for the next level of a higher level are more than `i32::MAX`.
pub const MAX_LEVEL: i32 = 30 + (i32::MAX - 112) / 9;

/// The vanilla points to go from `level` to the next level. The value stays at `i32::MAX` or
/// less.
pub fn points_for_level(level: i32) -> i32 {
	if level >= 30 {
		112i32.saturating_add((level - 30).saturating_mul(9))
	} else if level >= 15 {
		37 + (level - 15) * 5
	} else {
		7 + level.max(0) * 2
	}
}

/// The vanilla points to go from level 0 to the start of `level`.
pub fn points_to_reach(level: i32) -> i64 {
	let level = i64::from(level.max(0));
	if level >= 31 {
		(9 * level * level - 325 * level + 4440) / 2
	} else if level >= 16 {
		(5 * level * level - 81 * level + 720) / 2
	} else {
		level * level + 6 * level
	}
}

/// The experience of a player (zero if it has none).
pub fn experience(ctx: &GameContext, player: PlayerId) -> Experience {
	ctx.players.get(player).and_then(|p| p.get::<Experience>()).copied().unwrap_or_default()
}

/// Set the experience of a player and send the bar to the client.
pub fn set_experience(ctx: &mut GameContext, player: PlayerId, value: Experience) -> bool {
	let Some(p) = ctx.players.get_mut(player) else { return false };
	p.attach(value);
	p.connection.send(value.packet());
	true
}

/// Give points to a player (see `Experience::add`) and send the bar to the client.
pub fn give_experience(ctx: &mut GameContext, player: PlayerId, amount: i32) -> bool {
	let mut value = experience(ctx, player);
	value.add(amount);
	set_experience(ctx, player, value)
}

/// The vanilla orb size for an amount: the largest of 2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3
/// and 1 that is not more than the amount.
pub fn orb_size(amount: i32) -> i32 {
	const SIZES: [i32; 11] = [2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3, 1];
	SIZES.into_iter().find(|s| amount >= *s).unwrap_or(1)
}

/// Spawn orbs for `amount` points at a position, with small random velocities. Returns the
/// orbs.
pub fn spawn_orbs(ctx: &mut GameContext, instance: InstanceId, position: Vec3, amount: i32) -> Vec<EntityId> {
	let mut random = scaffolding_core::entity::ai::Random::new(ctx.tick ^ position.x.to_bits() ^ position.z.to_bits().rotate_left(7));
	let mut left = amount;
	let mut orbs = Vec::new();
	while left > 0 {
		let value = orb_size(left);
		left -= value;
		let velocity = Vec3::new((random.float() * 0.2 - 0.1) * 2.0, random.float() * 0.2 * 2.0, (random.float() * 0.2 - 0.1) * 2.0);
		if let Some(id) = spawn_orb(ctx, instance, position, value, velocity) {
			orbs.push(id);
		}
	}
	orbs
}

/// Spawn one orb with a value.
pub fn spawn_orb(ctx: &mut GameContext, instance: InstanceId, position: Vec3, value: i32, velocity: Vec3) -> Option<EntityId> {
	let ty = EntityType::from_name("experience_orb")?;
	let mut entity = Entity::new(ty, position).with_physics(scaffolding_core::entity::Physics::for_type(ty)).with_behavior(Orb {
		value,
		age: 0,
		target: None,
	});
	entity.metadata_mut().set(ORB_VALUE_INDEX, MetadataValue::VarInt(VarInt(value)));
	entity.set_velocity(velocity);
	ctx.spawn_entity(instance, entity)
}

/// The value of an orb entity.
pub fn orb_value(ctx: &GameContext, orb: EntityId) -> Option<i32> {
	match ctx.entities.get(orb)?.metadata().get(ORB_VALUE_INDEX)? {
		MetadataValue::VarInt(v) => Some(v.0),
		_ => None,
	}
}

/// The behavior of an orb: it flies to the nearest player and gives it the points.
#[derive(Debug)]
struct Orb {
	value: i32,
	age: u32,
	target: Option<PlayerId>,
}

impl EntityBehavior for Orb {
	fn tick(&mut self, ctx: &mut GameContext, entity: EntityId) {
		self.age += 1;
		let Some(e) = ctx.entities.get(entity) else { return };
		let (instance, position) = (e.instance(), e.position());
		if self.age >= ORB_LIFETIME {
			ctx.remove_entity(entity);
			return;
		}
		let alive = |ctx: &GameContext, id: PlayerId| {
			ctx.players
				.get(id)
				.filter(|p| p.instance() == instance && !p.is_dead() && p.game_mode != GameMode::Spectator)
				.map(|p| p.position)
		};
		let near = |p: Vec3| (p.x - position.x).powi(2) + (p.y - position.y).powi(2) + (p.z - position.z).powi(2) <= ORB_FOLLOW_RANGE * ORB_FOLLOW_RANGE;
		if self.age % 20 == 1 || self.target.and_then(|t| alive(ctx, t)).is_none_or(|p| !near(p)) {
			self.target = ctx
				.players
				.in_instance(instance)
				.filter(|p| !p.is_dead() && p.game_mode != GameMode::Spectator && near(p.position))
				.min_by(|a, b| {
					let d = |p: Vec3| (p.x - position.x).powi(2) + (p.y - position.y).powi(2) + (p.z - position.z).powi(2);
					d(a.position).total_cmp(&d(b.position))
				})
				.map(|p| p.id);
		}
		let Some(target) = self.target else { return };
		let Some(player) = alive(ctx, target) else { return };
		// The vanilla pull: stronger near the player, to the middle of its body.
		let (dx, dy, dz) = (player.x - position.x, player.y + 0.81 - position.y, player.z - position.z);
		let distance = (dx * dx + dy * dy + dz * dz).sqrt();
		if distance > 1.0e-4 && distance < ORB_FOLLOW_RANGE {
			let pull = 1.0 - distance / ORB_FOLLOW_RANGE;
			let k = pull * pull * 0.1 / distance;
			if let Some(e) = ctx.entities.get_mut(entity) {
				let v = e.velocity();
				e.set_velocity(Vec3::new(v.x + dx * k, v.y + dy * k, v.z + dz * k));
			}
		}
		let orb_box = Aabb::of_entity(position, 0.5, 0.5);
		let player_box = Aabb::of_entity(player, 0.6, 1.8).inflate(1.0, 0.5, 1.0);
		if orb_box.intersects(&player_box) {
			pick_up(ctx, entity, target, self.value);
		}
	}
}

/// The player takes the orb: the points, the pickup animation and the sound.
fn pick_up(ctx: &mut GameContext, orb: EntityId, player: PlayerId, value: i32) {
	let Some(network_id) = ctx.entities.get(orb).map(|e| e.network_id()) else { return };
	let Some(collector) = ctx.players.get(player).map(|p| p.entity_id()) else { return };
	let Some(instance) = ctx.players.get(player).map(|p| p.instance()) else { return };
	let packet = Packet::PickupItem(PickupItemPacket::new(VarInt(network_id), VarInt(collector), VarInt(1)));
	for p in ctx.players.in_instance(instance) {
		p.connection.send(packet.clone());
	}
	give_experience(ctx, player, value);
	let pitch = 0.55 + (ctx.tick % 7) as f32 * 0.1;
	ctx.play_sound_from(player, &Sound::new("minecraft:entity.experience_orb.pickup").volume(0.1).pitch(pitch));
	ctx.remove_entity(orb);
}

/// The experience that a dead player drops: 7 for each level, at most 100 (vanilla).
pub fn death_drop(value: &Experience) -> i32 {
	(value.level * 7).clamp(0, 100)
}

/// Drop the experience of a dead player as orbs and clear it (vanilla, with no `keep_inventory`).
pub fn drop_player_experience(ctx: &mut GameContext, player: PlayerId) {
	let Some(p) = ctx.players.get(player) else { return };
	let (instance, position) = (p.instance(), p.position);
	let value = experience(ctx, player);
	let amount = death_drop(&value);
	set_experience(ctx, player, Experience::default());
	if amount > 0 {
		spawn_orbs(ctx, instance, position, amount);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn points_to_reach_is_the_sum_of_the_costs() {
		let mut sum = 0i64;
		for level in 0..200 {
			assert_eq!(points_to_reach(level), sum, "level {level}");
			sum += i64::from(points_for_level(level));
		}
		assert_eq!(points_to_reach(30), 1395);
		assert_eq!(points_for_level(MAX_LEVEL), 112 + (MAX_LEVEL - 30) * 9);
		assert_eq!(points_for_level(i32::MAX), i32::MAX);
	}

	#[test]
	fn signed_points_and_levels_match_vanilla() {
		let mut xp = Experience::default();
		xp.add_points(17);
		assert_eq!((xp.level, xp.points, xp.total), (2, 1, 17));
		xp.add_points(-2);
		assert_eq!((xp.level, xp.points, xp.total), (1, 8, 15));
		xp.add_points(-100);
		assert_eq!(xp, Experience::default());

		// Extreme values do not overflow or loop for a long time.
		xp.add_points(i32::MAX);
		assert_eq!(points_to_reach(xp.level) + i64::from(xp.points), i64::from(i32::MAX));
		xp.add_levels(i32::MAX);
		assert_eq!(xp.level, MAX_LEVEL);
		assert!(xp.points < points_for_level(MAX_LEVEL));
		xp.add_levels(i32::MIN);
		assert_eq!(xp, Experience::default());

		xp.set_level(10);
		assert!(xp.set_points(26));
		assert!(!xp.set_points(27));
		xp.set_level(20);
		assert_eq!((xp.level, xp.points), (20, 62 * 26 / 27));
	}

	#[test]
	fn levels_use_the_vanilla_costs() {
		assert_eq!(points_for_level(0), 7);
		assert_eq!(points_for_level(15), 37);
		assert_eq!(points_for_level(30), 112);
		let mut xp = Experience::default();
		xp.add(7);
		assert_eq!((xp.level, xp.points), (1, 0));
		xp.add(10);
		assert_eq!((xp.level, xp.points, xp.total), (2, 1, 17));
		assert!((xp.progress() - 1.0 / 11.0).abs() < 1e-6);
		// The vanilla total for level 30 is 1395.
		let mut xp = Experience::default();
		xp.add(1395);
		assert_eq!((xp.level, xp.points), (30, 0));
	}

	#[test]
	fn orbs_have_the_vanilla_sizes() {
		assert_eq!(orb_size(5), 3);
		assert_eq!(orb_size(1), 1);
		assert_eq!(orb_size(2500), 2477);
		assert_eq!(
			death_drop(&Experience {
				level: 3,
				..Default::default()
			}),
			21
		);
		assert_eq!(
			death_drop(&Experience {
				level: 30,
				..Default::default()
			}),
			100
		);
	}
}
