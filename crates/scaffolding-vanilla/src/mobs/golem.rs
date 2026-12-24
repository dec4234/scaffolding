//! The vanilla iron golem and snow golem (milestone 15).
//!
//! | Mob | Goals |
//! |---|---|
//! | Iron golem | attack (7.5 to 21.5 damage, the target flies up), stroll near villagers, offer a poppy to a villager, look; targets: a player that hurts a villager near it (not a golem that a player made), its attacker, monsters (not creepers); an iron ingot heals it by 25 |
//! | Snow golem | throw snowballs at monsters, stroll, look; it leaves snow where it walks in cold biomes, melts in hot biomes and takes damage in water and rain; shears take its pumpkin |

use super::passive::{Melee, is_solid};
use super::{MobKind, MobRules, MobState, is_day, mob_state};
use crate::survival::environment::is_water;
use scaffolding_core::entity::ai::goals::standable;
use scaffolding_core::entity::ai::{
	Ai, AiBehavior, Goal, GoalFlags, HurtByTarget, LookAtPlayer, NearestAttackableTarget, RandomLookAround, RandomStroll, RangedAttack, TargetFilter, eye_position, set_mob_target,
};
use scaffolding_core::entity::damage::{DamageSource, DamageType};
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::event::{EntityDamage, TargetReason};
use scaffolding_core::instance::block::block_name;
use scaffolding_core::instance::generator::biome_name;
use scaffolding_core::sandstone::protocol::game::world::block_states::SNOW;
use scaffolding_core::sandstone::protocol::packets::packet_parts::entity::EntityStatusEnum;
use scaffolding_core::ui::{Sound, SoundCategory};
use scaffolding_core::{BlockPos, EntityId, EntityRef, EntityType, GameContext, Hand, PlayerId, Vec3};

/// Byte (`IronGolem`): 0x01 made by a player.
pub const IRON_GOLEM_FLAGS: u8 = 16;
/// Byte (`SnowGolem`): 0x10 has a pumpkin.
pub const SNOW_GOLEM_FLAGS: u8 = 16;
/// The snow golem flag "has a pumpkin".
pub const PUMPKIN: u8 = 0x10;

/// The monsters that golems attack (vanilla `Enemy`), but not the creeper.
pub const ENEMIES: &[&str] = &[
	"zombie",
	"husk",
	"drowned",
	"zombie_villager",
	"zombified_piglin",
	"skeleton",
	"stray",
	"bogged",
	"wither_skeleton",
	"spider",
	"cave_spider",
	"witch",
	"enderman",
	"endermite",
	"silverfish",
	"slime",
	"magma_cube",
	"blaze",
	"ghast",
	"phantom",
	"guardian",
	"elder_guardian",
	"shulker",
	"pillager",
	"vindicator",
	"evoker",
	"illusioner",
	"vex",
	"ravager",
	"hoglin",
	"zoglin",
	"piglin_brute",
	"breeze",
	"creaking",
];

/// A player whose reputation with a villager within 16 blocks of it is -100 or lower (vanilla
/// `DefendVillageTargetGoal`).
fn bad_reputation(ctx: &GameContext, target: EntityRef) -> bool {
	let EntityRef::Player(player) = target else { return false };
	let Some(p) = ctx.players.get(player) else { return false };
	if matches!(p.game_mode, scaffolding_core::player::gamemode::GameMode::Creative | scaffolding_core::player::gamemode::GameMode::Spectator) {
		return false;
	}
	let (uuid, at, instance) = (p.uuid, p.position, p.instance());
	ctx.entities.in_instance(instance).any(|(_, e)| {
		let q = e.position();
		e.get::<MobState>().is_some_and(|s| s.kind == MobKind::Villager && super::trading::reputation(s, uuid) <= -100) && (q.x - at.x).powi(2) + (q.z - at.z).powi(2) <= 256.0
	})
}

fn enemies() -> TargetFilter {
	TargetFilter::types(ENEMIES.iter().filter_map(|n| EntityType::from_name(n)))
}

/// The goals of the iron golem and the snow golem.
pub(crate) fn goals(kind: MobKind, ai: AiBehavior) -> AiBehavior {
	match kind {
		MobKind::IronGolem => ai
			.goal(1, Melee::new(1.0, golem_damage).with_hit(golem_hit))
			.goal(4, StrollNearVillagers::new(0.6))
			.goal(5, OfferFlower::default())
			.goal(7, LookAtPlayer::new(6.0))
			.goal(8, RandomLookAround::new())
			.target_goal(2, HurtByTarget::new())
			.target_goal(3, NearestAttackableTarget::new(enemies(), 16.0).with_must_see(false).with_interval(5))
			.target_goal(3, NearestAttackableTarget::new(TargetFilter::players().with(bad_reputation), 10.0).with_interval(10)),
		MobKind::SnowGolem => ai
			.goal(1, RangedAttack::new(1.25, 20, 10.0, throw_snowball))
			.goal(2, RandomStroll::new(1.0))
			.goal(3, LookAtPlayer::new(6.0))
			.goal(4, RandomLookAround::new())
			.target_goal(1, NearestAttackableTarget::new(enemies(), 16.0)),
		_ => ai,
	}
}

/// The vanilla damage of an iron golem: half of its attack damage (15) plus a random 0 to 14.
fn golem_damage(ai: &mut Ai, _target: EntityRef) -> f32 {
	7.5 + ai.random().below(15) as f32
}

/// After a hit, the target flies up (vanilla `IronGolem.doHurtTarget`), and the clients see the
/// arm swing of the golem.
fn golem_hit(ai: &mut Ai, target: EntityRef) {
	if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
		e.send_status(EntityStatusEnum::EvokerFangsHoglinIronGolemRavagerWardenZoglin4);
	}
	match target {
		EntityRef::Entity(id) => {
			if let Some(e) = ai.ctx.entities.get_mut(id) {
				let v = e.velocity();
				e.set_velocity(Vec3::new(v.x, v.y + 0.4, v.z));
			}
		}
		EntityRef::Player(id) => {
			// The player gets the knockback as its new velocity: give it again, with the lift.
			let g = ai.position();
			if let Some(p) = ai.ctx.players.get_mut(id) {
				let (dx, dz) = (p.position.x - g.x, p.position.z - g.z);
				let length = dx.hypot(dz).max(1.0e-5);
				p.set_velocity(Vec3::new(dx / length * 0.4, 0.8, dz / length * 0.4));
			}
		}
	}
	let pitch = 0.8 + ai.random().float() as f32 * 0.4;
	ai.ctx
		.play_sound_from(ai.entity, &Sound::new("minecraft:entity.iron_golem.attack").category(SoundCategory::Neutral).pitch(pitch));
}

/// Throw a snowball at the target like a vanilla snow golem: from the eyes, at a speed of 1.6
/// with an inaccuracy of 12.
fn throw_snowball(ai: &mut Ai, target: EntityRef, _power: f32) {
	let (Some(eye), Some(target_eye)) = (eye_position(ai.ctx, ai.entity.into()), eye_position(ai.ctx, target)) else {
		return;
	};
	let from = Vec3::new(eye.x, eye.y - 0.1, eye.z);
	let (dx, dz) = (target_eye.x - from.x, target_eye.z - from.z);
	let dy = target_eye.y - 1.1 - from.y;
	let up = (dx * dx + dz * dz).sqrt() * 0.2;
	let direction = Vec3::new(dx, dy + up, dz);
	let length = (direction.x * direction.x + direction.y * direction.y + direction.z * direction.z).sqrt().max(1.0e-6);
	let spread = 0.0075 * 12.0;
	let r = ai.random();
	let gaussian = |r: &mut scaffolding_core::entity::ai::Random| (r.float() + r.float() + r.float() - 1.5) * 1.15;
	let (gx, gy, gz) = (gaussian(r), gaussian(r), gaussian(r));
	let velocity = Vec3::new(
		(direction.x / length + gx * spread) * 1.6,
		(direction.y / length + gy * spread) * 1.6,
		(direction.z / length + gz * spread) * 1.6,
	);
	crate::pvp::projectile::throw_snowball(ai.ctx, ai.entity, from, velocity);
	let pitch = 0.4 / (ai.random().float() as f32 * 0.4 + 0.8);
	ai.ctx
		.play_sound_from(ai.entity, &Sound::new("minecraft:entity.snow_golem.shoot").category(SoundCategory::Neutral).pitch(pitch));
}

/// The biomes where a snow golem melts (the vanilla tag `snow_golem_melts`).
pub fn melts_in(biome: &str) -> bool {
	let b = biome.trim_start_matches("minecraft:");
	b.contains("badlands")
		|| b.starts_with("savanna")
		|| matches!(
			b,
			"desert" | "windswept_savanna" | "nether_wastes" | "soul_sand_valley" | "crimson_forest" | "warped_forest" | "basalt_deltas"
		)
}

/// True in the biomes where a snow golem leaves snow (a temperature of less than 0.8).
pub fn leaves_snow_in(biome: &str) -> bool {
	let b = biome.trim_start_matches("minecraft:");
	let warm = melts_in(b)
		|| b.contains("jungle")
		|| matches!(
			b,
			"plains" | "sunflower_plains" | "beach" | "swamp" | "mangrove_swamp" | "mushroom_fields" | "stony_peaks" | "dripstone_caves" | "deep_dark" | "warm_ocean"
		);
	!warm
}

/// The snow golem in each tick (vanilla `SnowGolem.aiStep`): damage in a hot biome and in water,
/// and snow on the ground where it walks.
pub(crate) fn tick_snow_golem(ai: &mut Ai) {
	let p = ai.position();
	let at = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
	let Some(world) = ai.ctx.instances.get(ai.instance()) else { return };
	let biome = world.biome(at).and_then(biome_name).unwrap_or("minecraft:plains");
	let melts = melts_in(biome);
	let snow = leaves_snow_in(biome);
	let wet = world.get_block(at).is_some_and(is_water) || ai.ctx.entities.get(ai.entity).and_then(|e| e.physics()).is_some_and(|ph| ph.in_water());
	if melts {
		ai.ctx.damage(ai.entity, 1.0, DamageSource::new(DamageType::ON_FIRE));
	}
	if wet {
		ai.ctx.damage(ai.entity, 1.0, DamageSource::new(DamageType::DROWN));
	}
	if !snow || !MobRules::get(ai.ctx).mob_griefing {
		return;
	}
	let instance = ai.instance();
	for i in 0..4 {
		let x = (p.x + ((i % 2) * 2 - 1) as f64 * 0.25).floor() as i32;
		let z = (p.z + ((i / 2 % 2) * 2 - 1) as f64 * 0.25).floor() as i32;
		let pos = BlockPos::new(x, at.y, z);
		let Some(world) = ai.ctx.instances.get_mut(instance) else { return };
		let air = world.get_block(pos).and_then(block_name) == Some("minecraft:air");
		let floor = world.get_block(BlockPos::new(x, at.y - 1, z)).is_some_and(is_solid);
		if air && floor {
			world.set_block(pos, SNOW);
		}
	}
}

/// Shears take the pumpkin of a snow golem, and an iron ingot heals an iron golem by 25.
/// Returns true if the click did something.
pub(crate) fn interact(ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand) -> bool {
	let Some(item) = ctx.players.get(player).and_then(|p| p.item_in_hand(hand)).map(|i| i.name()) else {
		return false;
	};
	let Some(s) = mob_state(ctx, entity).cloned() else { return false };
	match (s.kind, item) {
		(MobKind::SnowGolem, "minecraft:shears") if !s.sheared => {
			if let Some(e) = ctx.entities.get_mut(entity) {
				e.metadata_mut().set(SNOW_GOLEM_FLAGS, MetadataValue::Byte(0));
				if let Some(st) = e.get_mut::<MobState>() {
					st.sheared = true;
				}
			}
			super::passive::drop_item(ctx, entity, "carved_pumpkin", 1);
			if let Some(p) = ctx.players.get_mut(player) {
				p.swing(hand);
			}
			true
		}
		(MobKind::IronGolem, "minecraft:iron_ingot") if ctx.health(entity).is_some_and(|h| h.current() < h.max()) => {
			ctx.heal(entity, 25.0);
			super::use_hand_item(ctx, player, hand, None);
			ctx.play_sound_from(entity, &Sound::new("minecraft:entity.iron_golem.repair").category(SoundCategory::Neutral));
			true
		}
		_ => false,
	}
}

/// Mark an iron golem as made by a player: it does not attack players for the villagers.
pub fn set_player_created(ctx: &mut GameContext, entity: EntityId, created: bool) -> bool {
	let Some(e) = ctx.entities.get_mut(entity) else { return false };
	let Some(s) = e.get_mut::<MobState>().filter(|s| s.kind == MobKind::IronGolem) else {
		return false;
	};
	s.player_created = created;
	e.metadata_mut().set(IRON_GOLEM_FLAGS, MetadataValue::Byte(u8::from(created)));
	true
}

/// A player hurts a villager (or a wandering trader): the iron golems within 16 blocks that a
/// player did not make attack the player (vanilla `DefendVillageTargetGoal`, with the gossip of
/// the villagers made simple).
pub(crate) fn defend_villagers(ctx: &mut GameContext, e: &mut EntityDamage) {
	let (EntityRef::Entity(victim), Some(EntityRef::Player(player))) = (e.target, e.source.attacker) else {
		return;
	};
	if mob_state(ctx, victim).is_none_or(|s| !matches!(s.kind, MobKind::Villager | MobKind::WanderingTrader)) {
		return;
	}
	let Some(at) = ctx.entities.get(victim).map(|v| v.position()) else { return };
	let golems: Vec<EntityId> = ctx
		.entities
		.in_instance(e.instance)
		.filter(|(_, g)| {
			let p = g.position();
			g.get::<MobState>().is_some_and(|s| s.kind == MobKind::IronGolem && !s.player_created) && (p.x - at.x).powi(2) + (p.z - at.z).powi(2) <= 16.0 * 16.0 && (p.y - at.y).abs() <= 16.0
		})
		.map(|(id, _)| id)
		.collect();
	for golem in golems {
		set_mob_target(ctx, golem, Some(EntityRef::Player(player)), TargetReason::Custom);
	}
}

/// An iron golem strolls, and now and then walks to a villager within 32 blocks (vanilla
/// `GolemRandomStrollInVillageGoal`).
#[derive(Debug, Clone)]
pub struct StrollNearVillagers {
	pub speed: f64,
	point: Option<Vec3>,
}

impl StrollNearVillagers {
	pub fn new(speed: f64) -> Self {
		Self {
			speed,
			point: None,
		}
	}
}

impl Goal for StrollNearVillagers {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if ai.random().below(120) != 0 {
			return false;
		}
		let p = ai.position();
		let villagers: Vec<Vec3> = ai
			.ctx
			.entities
			.in_instance(ai.instance())
			.filter(|(_, e)| e.get::<MobState>().is_some_and(|s| s.kind == MobKind::Villager))
			.map(|(_, e)| e.position())
			.filter(|v| (v.x - p.x).powi(2) + (v.z - p.z).powi(2) <= 32.0 * 32.0)
			.collect();
		let center = if !villagers.is_empty() && ai.random().below(2) == 0 {
			villagers[ai.random().below(villagers.len() as u32) as usize]
		} else {
			p
		};
		let (dx, dz) = (ai.random().spread(10), ai.random().spread(10));
		self.point = standable(ai, center.x.floor() as i32 + dx, center.y.floor() as i32, center.z.floor() as i32 + dz, 7);
		self.point.is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		!ai.mob.navigator.is_done()
	}

	fn start(&mut self, ai: &mut Ai) {
		if let Some(point) = self.point {
			ai.walk_to_new(point, self.speed);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		ai.stop_walking();
	}
}

/// In the day, an iron golem now and then holds out a poppy to a villager within 6 blocks for
/// 400 ticks (vanilla `OfferFlowerGoal`).
#[derive(Debug, Clone, Default)]
pub struct OfferFlower {
	villager: Option<EntityId>,
	ticks: u32,
}

impl Goal for OfferFlower {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if !is_day(ai.ctx, ai.instance()) || ai.random().below(8000) != 0 {
			return false;
		}
		let p = ai.position();
		self.villager = ai
			.ctx
			.entities
			.in_instance(ai.instance())
			.filter(|(_, e)| e.get::<MobState>().is_some_and(|s| s.kind == MobKind::Villager))
			.find(|(_, e)| {
				let v = e.position();
				(v.x - p.x).powi(2) + (v.y - p.y).powi(2) + (v.z - p.z).powi(2) <= 36.0
			})
			.map(|(id, _)| id);
		self.villager.is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		self.ticks > 0 && self.villager.is_some_and(|v| ai.ctx.entities.get(v).is_some())
	}

	fn start(&mut self, ai: &mut Ai) {
		self.ticks = 400;
		ai.stop_walking();
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			e.send_status(EntityStatusEnum::IronGolem11);
		}
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks = self.ticks.saturating_sub(1);
		if let Some(v) = self.villager {
			ai.look_at_entity(v.into(), 30.0, 30.0);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.villager = None;
		self.ticks = 0;
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			e.send_status(EntityStatusEnum::IronGolem34);
		}
	}
}
