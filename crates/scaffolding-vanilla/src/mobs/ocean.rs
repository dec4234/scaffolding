//! The ocean mobs of milestone 15: tropical fish, pufferfish, dolphins and glow squid.
//!
//! | Mob | What it does |
//! |---|---|
//! | Tropical fish | the fish goals; a natural fish gets one of the 22 common variants (90 %) or a random pattern and colors (`TropicalFishVariant`); spawns in warm oceans, lukewarm oceans, mangrove swamps and lush caves |
//! | Pufferfish | the fish goals; it puffs up when a player (not in creative or spectator mode) or a mob that is not a water mob comes within 2 blocks: state 1 at once, state 2 after 40 ticks; it goes down 60 and 100 ticks after the threat leaves; a puffed fish hurts what it touches (1 + state) and gives poison (60 ticks for each state) |
//! | Dolphin | breathes air (4800 ticks, it swims up below 140), dries out out of water (2400 ticks), swims with players and gives them dolphin's grace, jumps out of the water, attacks its attacker (3) with the other dolphins; raw cod or salmon makes it lead the player to an ocean ruin or a shipwreck |
//! | Glow squid | the squid swim; it glows, and goes dark for 100 ticks after damage; spawns in dark water 33 blocks or more under the sea level |
//!
//! The vanilla metadata indexes are in `meta`.

use super::water::{SquidSwim, mob_in_water};
use super::{MobKind, MobState, mob_state};
use crate::effects::{Effect, EffectType, add_effect};
use crate::survival::environment::is_water;
use scaffolding_core::entity::ai::{Ai, Goal, GoalFlags, HurtByTarget, LookAtPlayer, Random, RandomLookAround, RandomStroll, TargetFilter};
use scaffolding_core::entity::damage::{DamageSource, DamageType};
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::instance::block::block_name;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::packets::packet_parts::GameEventType;
use scaffolding_core::sandstone::protocol::packets::{GameEventPacket, Packet};
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::ui::{Sound, SoundCategory};
use scaffolding_core::{BlockPos, EntityId, EntityRef, EntityType, GameContext, Hand, PlayerId, Vec3};
use std::sync::{Arc, Mutex};

/// The metadata indexes of the ocean mobs (Java Edition 26.3).
pub mod meta {
	/// Boolean (`AbstractFish`): the fish came from a bucket (it does not despawn).
	pub const FISH_FROM_BUCKET: u8 = 16;
	/// VarInt (`TropicalFish`): the packed variant (`TropicalFishVariant::packed`).
	pub const TROPICAL_FISH_VARIANT: u8 = 17;
	/// VarInt (`Pufferfish`): 0 small, 1 half puffed, 2 fully puffed.
	pub const PUFF_STATE: u8 = 17;
	/// Boolean (`Dolphin`): it ate a fish and leads to treasure.
	pub const DOLPHIN_GOT_FISH: u8 = 18;
	/// VarInt (`Dolphin`): the ticks before it dries out.
	pub const DOLPHIN_MOISTNESS: u8 = 19;
	/// VarInt (`GlowSquid`): the ticks that it stays dark.
	pub const GLOW_SQUID_DARK_TICKS: u8 = 18;
}

/// The air of a dolphin: 4800 ticks.
pub const DOLPHIN_AIR: i32 = 4800;
/// The moistness of a dolphin in water or rain: 2400 ticks.
pub const DOLPHIN_MOISTNESS: i32 = 2400;
/// The ticks that a hurt glow squid stays dark.
pub const GLOW_SQUID_DARK_TICKS: i32 = 100;

fn block_pos(p: Vec3) -> BlockPos {
	BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32)
}

fn state_mut<'a>(ai: &'a mut Ai) -> Option<&'a mut MobState> {
	ai.ctx.entities.get_mut(ai.entity)?.get_mut::<MobState>()
}

fn set_meta(ctx: &mut GameContext, entity: EntityId, index: u8, value: MetadataValue) {
	if let Some(e) = ctx.entities.get_mut(entity) {
		e.metadata_mut().set(index, value);
	}
}

fn play(ctx: &mut GameContext, entity: EntityId, sound: &str, random: &mut Random) {
	let pitch = 0.8 + random.float() as f32 * 0.4;
	ctx.play_sound_from(entity, &Sound::new(sound).category(SoundCategory::Neutral).pitch(pitch));
}

// ---------------------------------------------------------------------------------------------
// Tropical fish
// ---------------------------------------------------------------------------------------------

/// The 12 tropical fish patterns, in the vanilla order: 6 small (`kob` to `spotty`), then 6
/// large (`flopper` to `clayfish`).
pub const TROPICAL_FISH_PATTERNS: [&str; 12] = ["kob", "sunstreak", "snooper", "dasher", "brinely", "spotty", "flopper", "stripey", "glitter", "blockfish", "betty", "clayfish"];

/// The vanilla tropical fish variant: a pattern (an index in `TROPICAL_FISH_PATTERNS`) with a base
/// color and a pattern color (dye colors, 0 to 15).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TropicalFishVariant {
	pub pattern: u8,
	pub base_color: u8,
	pub pattern_color: u8,
}

/// The dye colors that the common variants use.
const WHITE: u8 = 0;
const ORANGE: u8 = 1;
const LIGHT_BLUE: u8 = 3;
const YELLOW: u8 = 4;
const LIME: u8 = 5;
const PINK: u8 = 6;
const GRAY: u8 = 7;
const CYAN: u8 = 9;
const PURPLE: u8 = 10;
const BLUE: u8 = 11;
const RED: u8 = 14;

const fn tf(pattern: u8, base_color: u8, pattern_color: u8) -> TropicalFishVariant {
	TropicalFishVariant {
		pattern,
		base_color,
		pattern_color,
	}
}

/// The 22 common variants of the vanilla `TropicalFish.COMMON_VARIANTS`, in order.
pub const COMMON_TROPICAL_FISH: [TropicalFishVariant; 22] = [
	tf(7, ORANGE, GRAY),
	tf(6, GRAY, GRAY),
	tf(6, GRAY, BLUE),
	tf(11, WHITE, GRAY),
	tf(1, BLUE, GRAY),
	tf(0, ORANGE, WHITE),
	tf(5, PINK, LIGHT_BLUE),
	tf(9, PURPLE, YELLOW),
	tf(11, WHITE, RED),
	tf(5, WHITE, YELLOW),
	tf(8, WHITE, GRAY),
	tf(11, WHITE, ORANGE),
	tf(3, CYAN, PINK),
	tf(4, LIME, LIGHT_BLUE),
	tf(10, RED, WHITE),
	tf(2, GRAY, RED),
	tf(9, RED, WHITE),
	tf(6, WHITE, YELLOW),
	tf(0, RED, WHITE),
	tf(1, GRAY, WHITE),
	tf(3, CYAN, YELLOW),
	tf(6, YELLOW, YELLOW),
];

impl TropicalFishVariant {
	/// The vanilla packed form (`TropicalFish.packVariant`): the size (0 small, 1 large) and the
	/// pattern index of the size in the low 16 bits, then the base color and the pattern color.
	pub fn packed(self) -> i32 {
		let pattern = self.pattern.min(11) as i32;
		let pattern_id = (pattern / 6) | ((pattern % 6) << 8);
		(pattern_id & 0xFFFF) | ((self.base_color as i32 & 0xFF) << 16) | ((self.pattern_color as i32 & 0xFF) << 24)
	}

	/// The variant from its packed form. An unknown pattern gives `kob`.
	pub fn from_packed(packed: i32) -> Self {
		let size = packed & 0xFF;
		let index = (packed >> 8) & 0xFF;
		let pattern = if (0..2).contains(&size) && (0..6).contains(&index) {
			(size * 6 + index) as u8
		} else {
			0
		};
		Self {
			pattern,
			base_color: ((packed >> 16) & 0x0F) as u8,
			pattern_color: ((packed >> 24) & 0x0F) as u8,
		}
	}

	/// A natural variant (vanilla `TropicalFish.finalizeSpawn`): a common variant with a chance of
	/// 90 %, or else a random pattern and two random colors.
	pub fn random(random: &mut Random) -> Self {
		if random.float() < 0.9 {
			COMMON_TROPICAL_FISH[random.below(COMMON_TROPICAL_FISH.len() as u32) as usize]
		} else {
			Self {
				pattern: random.below(12) as u8,
				base_color: random.below(16) as u8,
				pattern_color: random.below(16) as u8,
			}
		}
	}
}

/// The variant of a tropical fish entity, from its metadata.
pub fn tropical_fish_variant(ctx: &GameContext, entity: EntityId) -> Option<TropicalFishVariant> {
	match ctx.entities.get(entity)?.metadata().get(meta::TROPICAL_FISH_VARIANT) {
		Some(MetadataValue::VarInt(v)) => Some(TropicalFishVariant::from_packed(v.0)),
		_ => None,
	}
}

/// Give a tropical fish a variant.
pub fn set_tropical_fish_variant(entity: &mut scaffolding_core::Entity, variant: TropicalFishVariant) {
	entity.metadata_mut().set(meta::TROPICAL_FISH_VARIANT, MetadataValue::VarInt(VarInt(variant.packed())));
	if let Some(s) = entity.get_mut::<MobState>() {
		s.variant = variant.packed();
	}
}

// ---------------------------------------------------------------------------------------------
// Goals
// ---------------------------------------------------------------------------------------------

/// The goals of an ocean mob (see the module documentation).
pub(crate) fn goals(kind: MobKind, ai: scaffolding_core::entity::ai::AiBehavior) -> scaffolding_core::entity::ai::AiBehavior {
	use super::goals::Panic;
	use scaffolding_core::entity::ai::Flee;
	match kind {
		MobKind::TropicalFish => ai
			.goal(0, Panic::new(1.25))
			.goal(2, Flee::new(TargetFilter::players(), 8.0, 1.6, 1.4))
			.goal(4, RandomStroll::new(1.0).with_interval(40)),
		MobKind::Pufferfish => ai
			.goal(0, Panic::new(1.25))
			.goal(1, PufferfishPuff)
			.goal(4, RandomStroll::new(1.0).with_interval(40)),
		MobKind::GlowSquid => ai.goal(0, SquidSwim::new()),
		MobKind::Dolphin => ai
			.goal(0, BreatheAir::default())
			.goal(0, FindWater)
			.goal(1, SwimToTreasure::default())
			.goal(2, SwimWithPlayer::new(4.0))
			.goal(4, RandomStroll::new(1.0).with_interval(10))
			.goal(4, RandomLookAround::new())
			.goal(5, LookAtPlayer::new(6.0))
			.goal(5, DolphinJump::default())
			.goal(6, passive_melee())
			.goal(9, scaffolding_core::entity::ai::Flee::new(TargetFilter::types(EntityType::from_name("guardian")), 8.0, 1.0, 1.0))
			.target_goal(1, HurtByTarget::new().alerting_others()),
		_ => ai,
	}
}

fn passive_melee() -> super::passive::Melee {
	super::passive::Melee::new(1.2, |_, _| 3.0)
}

/// The state of each tick of an ocean mob (from `MobTick`).
pub(crate) fn tick(ai: &mut Ai, s: &MobState) {
	match s.kind {
		MobKind::TropicalFish => super::water::tick_water_animal(ai, s),
		MobKind::Pufferfish => {
			super::water::tick_water_animal(ai, s);
			tick_pufferfish(ai);
		}
		MobKind::GlowSquid => {
			super::water::tick_water_animal(ai, s);
			if s.timer > 0 {
				let left = s.timer - 1;
				if let Some(st) = state_mut(ai) {
					st.timer = left;
				}
				set_meta(ai.ctx, ai.entity, meta::GLOW_SQUID_DARK_TICKS, MetadataValue::VarInt(VarInt(left)));
			}
		}
		MobKind::Dolphin => tick_dolphin(ai, s),
		_ => {}
	}
}

// ---------------------------------------------------------------------------------------------
// Pufferfish
// ---------------------------------------------------------------------------------------------

/// The puff state of a pufferfish (0 to 2).
pub fn puff_state(ctx: &GameContext, entity: EntityId) -> i32 {
	match ctx.entities.get(entity).and_then(|e| e.metadata().get(meta::PUFF_STATE)) {
		Some(MetadataValue::VarInt(v)) => v.0,
		_ => 0,
	}
}

/// The vanilla bounding box scale of a puff state.
fn puff_scale(state: i32) -> f64 {
	match state {
		0 => 0.5,
		1 => 0.7,
		_ => 1.0,
	}
}

fn set_puff_state(ai: &mut Ai, state: i32) {
	set_meta(ai.ctx, ai.entity, meta::PUFF_STATE, MetadataValue::VarInt(VarInt(state)));
	let (w, h) = EntityType::from_name("pufferfish").map_or((0.7, 0.7), |t| t.size());
	let scale = puff_scale(state);
	if let Some(p) = ai.ctx.entities.get_mut(ai.entity).and_then(|e| e.physics_mut()) {
		p.width = w * scale;
		p.height = h * scale;
	}
}

/// The vanilla `Pufferfish.tick` inflate counters, in `MobState::timer` (the inflate counter)
/// and `MobState::calm` (the deflate timer).
fn tick_pufferfish(ai: &mut Ai) {
	let Some(s) = mob_state(ai.ctx, ai.entity).cloned() else { return };
	let state = puff_state(ai.ctx, ai.entity);
	let p = ai.position();
	let mut random = Random::new(ai.ctx.tick ^ p.x.to_bits() ^ p.z.to_bits().rotate_left(17));
	if s.timer > 0 {
		if state == 0 {
			play(ai.ctx, ai.entity, "minecraft:entity.puffer_fish.blow_up", &mut random);
			set_puff_state(ai, 1);
		} else if s.timer > 40 && state == 1 {
			play(ai.ctx, ai.entity, "minecraft:entity.puffer_fish.blow_up", &mut random);
			set_puff_state(ai, 2);
		}
		if let Some(st) = state_mut(ai) {
			st.timer += 1;
		}
	} else if state != 0 {
		if s.calm > 60 && state == 2 {
			play(ai.ctx, ai.entity, "minecraft:entity.puffer_fish.blow_out", &mut random);
			set_puff_state(ai, 1);
		} else if s.calm > 100 && state == 1 {
			play(ai.ctx, ai.entity, "minecraft:entity.puffer_fish.blow_out", &mut random);
			set_puff_state(ai, 0);
		}
		if let Some(st) = state_mut(ai) {
			st.calm += 1;
		}
	}
	let state = puff_state(ai.ctx, ai.entity);
	if state > 0 {
		sting_touching(ai.ctx, ai.entity, state);
	}
}

/// The box of an entity, grown by `grow` on all sides.
fn entity_box(ctx: &GameContext, target: EntityRef, grow: f64) -> Option<(scaffolding_core::InstanceId, [f64; 6])> {
	let (instance, p) = ctx.position_of(target)?;
	let (w, h) = match target {
		EntityRef::Player(_) => (0.6, 1.8),
		EntityRef::Entity(id) => {
			let e = ctx.entities.get(id)?;
			e.physics().map_or(e.entity_type().size(), |p| (p.width, p.height))
		}
	};
	let r = w / 2.0 + grow;
	Some((instance, [p.x - r, p.y - grow, p.z - r, p.x + r, p.y + h + grow, p.z + r]))
}

fn boxes_touch(a: &[f64; 6], b: &[f64; 6]) -> bool {
	a[0] < b[3] && a[3] > b[0] && a[1] < b[4] && a[4] > b[1] && a[2] < b[5] && a[5] > b[2]
}

/// True for a target that scares a pufferfish (vanilla `Pufferfish.SCARY_MOB`): a player not in
/// creative or spectator mode, or a living mob that is not a water mob (an axolotl counts).
fn scares_pufferfish(ctx: &GameContext, target: EntityRef) -> bool {
	match target {
		EntityRef::Player(id) => ctx.players.get(id).is_some_and(|p| !p.is_dead() && !matches!(p.game_mode, GameMode::Creative | GameMode::Spectator)),
		EntityRef::Entity(id) => {
			let Some(e) = ctx.entities.get(id) else { return false };
			if e.is_dead() || e.health().is_none() {
				return false;
			}
			let name = e.entity_type().name();
			let name = name.trim_start_matches("minecraft:");
			name == "axolotl" || !matches!(name, "cod" | "salmon" | "tropical_fish" | "pufferfish" | "squid" | "glow_squid" | "dolphin" | "guardian" | "elder_guardian" | "tadpole")
		}
	}
}

/// The players and mobs that touch the box of the pufferfish grown by `grow`.
fn touching(ctx: &GameContext, entity: EntityId, grow: f64) -> Vec<EntityRef> {
	let Some((instance, me)) = entity_box(ctx, EntityRef::Entity(entity), grow) else { return Vec::new() };
	let mut out: Vec<EntityRef> = ctx.players.iter().filter(|(_, p)| p.instance() == instance).map(|(id, _)| EntityRef::Player(id)).collect();
	out.extend(ctx.entities.in_instance(instance).filter(|(id, _)| *id != entity).map(|(id, _)| EntityRef::Entity(id)));
	out.retain(|t| entity_box(ctx, *t, 0.0).is_some_and(|(_, b)| boxes_touch(&me, &b)));
	out
}

/// A puffed pufferfish hurts what touches it (vanilla `Pufferfish.touch` and `playerTouch`):
/// `1 + state` damage and poison for `60 * state` ticks.
fn sting_touching(ctx: &mut GameContext, entity: EntityId, state: i32) {
	for target in touching(ctx, entity, 0.3) {
		if !scares_pufferfish(ctx, target) {
			continue;
		}
		let source = DamageSource::entity(DamageType::MOB_ATTACK, EntityRef::Entity(entity));
		if ctx.damage(target, 1.0 + state as f32, source).is_none() {
			continue;
		}
		add_effect(ctx, target, Effect::new(EffectType::POISON, 60 * state, 0));
		match target {
			EntityRef::Player(id) => {
				if let Some(p) = ctx.players.get(id) {
					p.connection.send(Packet::GameEvent(GameEventPacket::new(GameEventType::PlayPufferfishStingSound, 0.0)));
				}
			}
			EntityRef::Entity(_) => {
				ctx.play_sound_from(entity, &Sound::new("minecraft:entity.puffer_fish.sting").category(SoundCategory::Neutral));
			}
		}
	}
}

/// Vanilla `Pufferfish.PufferfishPuffGoal`: while a scary player or mob is within 2 blocks, the
/// inflate counter runs.
#[derive(Debug, Default)]
pub struct PufferfishPuff;

impl PufferfishPuff {
	fn threat_near(ai: &Ai) -> bool {
		touching(ai.ctx, ai.entity, 2.0).into_iter().any(|t| scares_pufferfish(ai.ctx, t))
	}
}

impl Goal for PufferfishPuff {
	fn flags(&self) -> GoalFlags {
		GoalFlags::NONE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		Self::threat_near(ai)
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		Self::threat_near(ai)
	}

	fn start(&mut self, ai: &mut Ai) {
		if let Some(s) = state_mut(ai) {
			s.timer = 1;
			s.calm = 0;
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		if let Some(s) = state_mut(ai) {
			s.timer = 0;
		}
	}
}

// ---------------------------------------------------------------------------------------------
// Glow squid
// ---------------------------------------------------------------------------------------------

/// A hurt glow squid goes dark for 100 ticks (vanilla `GlowSquid.hurtServer`). Called from the
/// damage listener of `MobsPlugin`.
pub(crate) fn glow_squid_hurt(ctx: &mut GameContext, entity: EntityId) {
	if mob_state(ctx, entity).is_none_or(|s| s.kind != MobKind::GlowSquid) {
		return;
	}
	if let Some(s) = ctx.entities.get_mut(entity).and_then(|e| e.get_mut::<MobState>()) {
		s.timer = GLOW_SQUID_DARK_TICKS;
	}
	set_meta(ctx, entity, meta::GLOW_SQUID_DARK_TICKS, MetadataValue::VarInt(VarInt(GLOW_SQUID_DARK_TICKS)));
}

// ---------------------------------------------------------------------------------------------
// Dolphin
// ---------------------------------------------------------------------------------------------

/// True if the eyes of the mob are in water.
fn eyes_in_water(ai: &Ai) -> bool {
	let eye = ai.eye_position();
	ai.ctx.instances.get(ai.instance()).and_then(|w| w.get_block(block_pos(eye))).is_some_and(is_water)
}

fn rain_at(ai: &Ai) -> bool {
	let Some(world) = ai.ctx.instances.get(ai.instance()) else { return false };
	let p = block_pos(ai.position());
	world.weather().is_raining() && world.sky_light(p) == Some(15)
}

/// The air and the moistness of a dolphin (vanilla `Dolphin.tick` and `handleAirSupply`): the air
/// goes down while its eyes are in water and comes back at once in the air; with no air it takes
/// 2 drown damage each 20 ticks. Out of water and rain it dries: 1 damage in each tick with no
/// moistness, and it flops on the ground.
fn tick_dolphin(ai: &mut Ai, s: &MobState) {
	let underwater = eyes_in_water(ai);
	let air = if underwater {
		s.air - 1
	} else {
		DOLPHIN_AIR
	};
	let drown = air <= -20;
	let wet = mob_in_water(ai) || rain_at(ai);
	let moist = if wet {
		DOLPHIN_MOISTNESS
	} else {
		(s.calm - 1).max(0)
	};
	if let Some(st) = state_mut(ai) {
		st.air = if drown {
			0
		} else {
			air
		};
		st.calm = moist;
	}
	if s.calm != moist && (wet || moist % 20 == 0) {
		set_meta(ai.ctx, ai.entity, meta::DOLPHIN_MOISTNESS, MetadataValue::VarInt(VarInt(moist)));
	}
	if drown {
		ai.ctx.damage(ai.entity, 2.0, DamageSource::new(DamageType::DROWN));
	}
	if !wet && moist <= 0 {
		ai.ctx.damage(ai.entity, 1.0, DamageSource::new(DamageType::DRY_OUT));
	}
	if !wet && ai.ctx.entities.get(ai.entity).is_some_and(|e| e.on_ground()) {
		let (dx, dz) = ((ai.random().float() * 2.0 - 1.0) * 0.2, (ai.random().float() * 2.0 - 1.0) * 0.2);
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			e.set_velocity(Vec3::new(dx, 0.5, dz));
			e.set_on_ground(false);
		}
	}
}

/// Vanilla `BreathAirGoal`: a dolphin with less than 140 ticks of air swims up to the air.
#[derive(Debug, Default)]
pub struct BreatheAir {
	goal: Option<Vec3>,
}

impl BreatheAir {
	fn air(ai: &Ai) -> i32 {
		mob_state(ai.ctx, ai.entity).map_or(DOLPHIN_AIR, |s| s.air)
	}

	/// The nearest open air above water within 16 blocks up (vanilla `findAirPosition`).
	fn air_above(ai: &Ai) -> Option<Vec3> {
		let p = ai.position();
		let world = ai.ctx.instances.get(ai.instance())?;
		let base = block_pos(p);
		for dy in 0..16 {
			let at = base.offset(0, dy, 0);
			let state = world.get_block(at)?;
			if block_name(state) == Some("minecraft:air") {
				return Some(Vec3::new(p.x, at.y as f64, p.z));
			}
			if !is_water(state) {
				return None;
			}
		}
		None
	}
}

impl Goal for BreatheAir {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		Self::air(ai) < 140
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		Self::air(ai) < DOLPHIN_AIR - 100 && eyes_in_water(ai)
	}

	fn is_interruptible(&self) -> bool {
		false
	}

	fn start(&mut self, ai: &mut Ai) {
		self.goal = Self::air_above(ai);
		match self.goal {
			Some(goal) => ai.walk_to_new(goal, 1.0),
			None => ai.stop_walking(),
		}
	}

	fn tick(&mut self, ai: &mut Ai) {
		// Swim straight up when there is no path.
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			let v = e.velocity();
			e.set_velocity(Vec3::new(v.x, v.y.max(0.02) + 0.02, v.z));
		}
		if self.goal.is_none() {
			self.goal = Self::air_above(ai);
			if let Some(goal) = self.goal {
				ai.walk_to_new(goal, 1.0);
			}
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.goal = None;
		ai.stop_walking();
	}
}

/// Vanilla `TryFindWaterGoal`: a dolphin on land walks to water in 2 blocks.
#[derive(Debug, Default)]
pub struct FindWater;

impl Goal for FindWater {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		!mob_in_water(ai) && ai.ctx.entities.get(ai.entity).is_some_and(|e| e.on_ground())
	}

	fn can_continue(&mut self, _ai: &mut Ai) -> bool {
		false
	}

	fn start(&mut self, ai: &mut Ai) {
		let at = block_pos(ai.position());
		let Some(world) = ai.ctx.instances.get(ai.instance()) else { return };
		let mut best = None;
		for dx in -2..=2 {
			for dy in -2..=2 {
				for dz in -2..=2 {
					let pos = at.offset(dx, dy, dz);
					if world.get_block(pos).is_some_and(is_water) {
						best = Some(Vec3::new(pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5));
					}
				}
			}
		}
		if let Some(goal) = best {
			ai.walk_to_new(goal, 1.0);
		}
	}
}

/// Vanilla `DolphinSwimWithPlayerGoal`: a dolphin swims with a swimming player in 10 blocks and
/// gives it dolphin's grace (100 ticks, again with a chance of 1 in 6 in each tick).
#[derive(Debug)]
pub struct SwimWithPlayer {
	speed: f64,
	player: Option<PlayerId>,
}

impl SwimWithPlayer {
	pub fn new(speed: f64) -> Self {
		Self {
			speed,
			player: None,
		}
	}

	fn swimming_player(ai: &Ai) -> Option<PlayerId> {
		let id = ai.nearest_player(10.0)?;
		let p = ai.ctx.players.get(id)?;
		let in_water = ai.ctx.instances.get(p.instance()).and_then(|w| w.get_block(block_pos(p.position))).is_some_and(is_water);
		(in_water && p.game_mode != GameMode::Spectator).then_some(id)
	}
}

impl Goal for SwimWithPlayer {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		self.player = Self::swimming_player(ai);
		self.player.is_some() && mob_in_water(ai)
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		let Some(id) = self.player else { return false };
		ai.distance_sq(EntityRef::Player(id)).is_some_and(|d| d < 256.0) && Self::swimming_player(ai) == Some(id)
	}

	fn start(&mut self, ai: &mut Ai) {
		if let Some(id) = self.player {
			add_effect(ai.ctx, id, Effect::new(EffectType::DOLPHINS_GRACE, 100, 0));
		}
	}

	fn tick(&mut self, ai: &mut Ai) {
		let Some(id) = self.player else { return };
		ai.look_at_entity(EntityRef::Player(id), 10.0, 40.0);
		let Some(p) = ai.ctx.players.get(id).map(|p| p.position) else { return };
		if ai.distance_sq(EntityRef::Player(id)).is_some_and(|d| d < 6.25) {
			ai.stop_walking();
		} else {
			ai.walk_to(p, self.speed);
		}
		if ai.random().below(6) == 0 {
			add_effect(ai.ctx, id, Effect::new(EffectType::DOLPHINS_GRACE, 100, 0));
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.player = None;
		ai.stop_walking();
	}
}

/// Vanilla `DolphinJumpGoal`: a dolphin at the surface jumps out of the water now and then (a
/// chance of 1 in 10 for each 10 ticks), with water or air in front.
#[derive(Debug, Default)]
pub struct DolphinJump {
	breached: bool,
}

impl Goal for DolphinJump {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::JUMP
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if ai.random().below(100) != 0 || !mob_in_water(ai) {
			return false;
		}
		let p = ai.position();
		let Some(world) = ai.ctx.instances.get(ai.instance()) else { return false };
		let above = block_pos(Vec3::new(p.x, p.y + 1.0, p.z));
		let above2 = above.offset(0, 1, 0);
		world.get_block(above).is_some_and(is_water) && world.get_block(above2).and_then(block_name) == Some("minecraft:air")
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		let v = ai.ctx.entities.get(ai.entity).map_or(0.0, |e| e.velocity().y);
		!(v * v < 0.03 && self.breached) && !ai.ctx.entities.get(ai.entity).is_some_and(|e| e.on_ground())
	}

	fn start(&mut self, ai: &mut Ai) {
		self.breached = false;
		let yaw = ai.ctx.entities.get(ai.entity).map_or(0.0, |e| e.yaw() as f64).to_radians();
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			e.set_velocity(Vec3::new(-yaw.sin() * 0.6, 0.7, yaw.cos() * 0.6));
		}
		ai.stop_walking();
	}

	fn tick(&mut self, ai: &mut Ai) {
		let wet = mob_in_water(ai);
		if !self.breached && !wet {
			self.breached = true;
		}
		if self.breached && wet {
			ai.ctx.play_sound_from(ai.entity, &Sound::new("minecraft:entity.dolphin.jump").category(SoundCategory::Neutral));
		}
	}
}

/// A treasure search for a fed dolphin, on a worker thread: the vanilla dolphin finds the nearest
/// ocean ruin or shipwreck in 50 chunks (`StructureTags.DOLPHIN_LOCATED`).
type TreasureSearch = Arc<Mutex<Option<Option<Vec3>>>>;

/// Vanilla `DolphinSwimToTreasureGoal`: a dolphin that ate a fish swims to the nearest ocean ruin
/// or shipwreck, then forgets the fish. With no structure (or no generator that can find one)
/// it forgets the fish at once.
#[derive(Debug, Default)]
pub struct SwimToTreasure {
	search: Option<TreasureSearch>,
	goal: Option<Vec3>,
	ticks: u32,
}

impl SwimToTreasure {
	fn got_fish(ai: &Ai) -> bool {
		mob_state(ai.ctx, ai.entity).is_some_and(|s| s.has_egg)
	}

	fn start_search(ai: &Ai) -> Option<TreasureSearch> {
		let world = ai.ctx.instances.get(ai.instance())?;
		let runtime = tokio::runtime::Handle::try_current().ok()?;
		let generator = world.generator();
		let loader = world.loader();
		let p = ai.position();
		let origin = [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
		let out: TreasureSearch = Arc::new(Mutex::new(None));
		let result = out.clone();
		runtime.spawn_blocking(move || {
			let names = ["minecraft:ocean_ruin_cold", "minecraft:ocean_ruin_warm", "minecraft:shipwreck", "minecraft:shipwreck_beached"];
			let found = generator
				.locate_structure(&names, origin, loader.as_deref())
				.ok()
				.flatten()
				.filter(|hit| (hit.position[0] - origin[0]).abs() <= 50 * 16 && (hit.position[2] - origin[2]).abs() <= 50 * 16)
				.map(|hit| Vec3::new(hit.position[0] as f64 + 0.5, hit.position[1] as f64, hit.position[2] as f64 + 0.5));
			if let Ok(mut slot) = result.lock() {
				*slot = Some(found);
			}
		});
		Some(out)
	}

	fn forget_fish(ai: &mut Ai) {
		if let Some(s) = state_mut(ai) {
			s.has_egg = false;
		}
		set_meta(ai.ctx, ai.entity, meta::DOLPHIN_GOT_FISH, MetadataValue::Boolean(false));
	}
}

impl Goal for SwimToTreasure {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		Self::got_fish(ai) && mob_in_water(ai) && mob_state(ai.ctx, ai.entity).is_some_and(|s| s.air >= 100)
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		Self::got_fish(ai) && self.ticks < 1200 && mob_state(ai.ctx, ai.entity).is_some_and(|s| s.air >= 100)
	}

	fn start(&mut self, ai: &mut Ai) {
		self.ticks = 0;
		self.goal = None;
		self.search = Self::start_search(ai);
		if self.search.is_none() {
			Self::forget_fish(ai);
		}
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks += 1;
		if self.goal.is_none()
			&& let Some(search) = &self.search
		{
			let result = search.lock().ok().and_then(|mut slot| slot.take());
			match result {
				Some(Some(goal)) => self.goal = Some(goal),
				Some(None) => {
					self.search = None;
					Self::forget_fish(ai);
					return;
				}
				None => return,
			}
		}
		let Some(goal) = self.goal else { return };
		let p = ai.position();
		let d = (goal.x - p.x).powi(2) + (goal.z - p.z).powi(2);
		if d < 16.0 * 16.0 {
			Self::forget_fish(ai);
			return;
		}
		// Swim toward the treasure in steps of 16 blocks.
		let (dx, dz) = (goal.x - p.x, goal.z - p.z);
		let len = d.sqrt().max(1.0);
		let step = Vec3::new(p.x + dx / len * 16.0, p.y.min(goal.y.max(p.y - 4.0)), p.z + dz / len * 16.0);
		if ai.mob.navigator.is_done() {
			ai.walk_to_new(step, 1.3);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.search = None;
		self.goal = None;
		ai.stop_walking();
	}
}

/// Raw cod or salmon makes a dolphin lead to treasure (vanilla `Dolphin.mobInteract`). Returns
/// true if the dolphin ate the fish.
pub(crate) fn feed_dolphin(ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand) -> bool {
	let Some(item) = ctx.players.get(player).and_then(|p| p.item_in_hand(hand)).map(|i| i.name()) else { return false };
	if !matches!(item, "minecraft:cod" | "minecraft:salmon") || mob_state(ctx, entity).is_none_or(|s| s.kind != MobKind::Dolphin) {
		return false;
	}
	if let Some(s) = ctx.entities.get_mut(entity).and_then(|e| e.get_mut::<MobState>()) {
		s.has_egg = true;
		s.persistent = true;
	}
	set_meta(ctx, entity, meta::DOLPHIN_GOT_FISH, MetadataValue::Boolean(true));
	ctx.play_sound_from(entity, &Sound::new("minecraft:entity.dolphin.eat").category(SoundCategory::Neutral));
	super::use_hand_item(ctx, player, hand, None);
	if let Some(p) = ctx.players.get_mut(player) {
		p.swing(hand);
	}
	true
}

/// The initial metadata and state of an ocean mob (from `create`).
pub(crate) fn init(kind: MobKind, entity: &mut scaffolding_core::Entity, random: &mut Random) {
	match kind {
		MobKind::TropicalFish => set_tropical_fish_variant(entity, TropicalFishVariant::random(random)),
		MobKind::Pufferfish => {
			entity.metadata_mut().set(meta::PUFF_STATE, MetadataValue::VarInt(VarInt(0)));
			if let Some(p) = entity.physics_mut() {
				p.width *= puff_scale(0);
				p.height *= puff_scale(0);
			}
		}
		MobKind::Dolphin => {
			entity.metadata_mut().set(meta::DOLPHIN_MOISTNESS, MetadataValue::VarInt(VarInt(DOLPHIN_MOISTNESS)));
			if let Some(s) = entity.get_mut::<MobState>() {
				s.air = DOLPHIN_AIR;
				s.calm = DOLPHIN_MOISTNESS;
			}
		}
		MobKind::GlowSquid => entity.metadata_mut().set(meta::GLOW_SQUID_DARK_TICKS, MetadataValue::VarInt(VarInt(0))),
		_ => {}
	}
}
