//! The illagers and their allies: the pillager, the vindicator, the evoker, the vex and the
//! ravager (vanilla `Pillager`, `Vindicator`, `Evoker`, `Vex` and `Ravager`).
//!
//! | Mob | Goals |
//! |---|---|
//! | Pillager | float, shoot a crossbow (8 blocks), stroll, look; targets: last attacker, players, villagers, iron golems |
//! | Vindicator | float, break doors, hit with an iron axe (13 damage), stroll, look; targets the same |
//! | Evoker | float, keep 8 blocks from players, cast spells: fangs (6 damage each, every 100 ticks) and 3 vexes (every 340 ticks, at most 8 near), stroll, look; targets the same |
//! | Vex | fly, hit (5.5 damage), the target of its evoker; it dies after 30 to 120 seconds |
//! | Ravager | float, hit (12 damage, strong knockback), stroll, look; targets the target of its rider, then the same |
//!
//! The illagers do not spawn by themselves: patrols and raids (`raids`) make them. A patrol
//! captain and the first raider of each raid wave carry the ominous banner on the head. An
//! illager on a ravager keeps its attack goals and attacks from its seat; the ravager walks.

use super::passive::Melee;
use super::{MobKind, MobState, mob_state};
use scaffolding_core::entity::ai::{Ai, AiBehavior, Flee, Goal, GoalFlags, HurtByTarget, LookAtPlayer, NearestAttackableTarget, RandomLookAround, RandomStroll, RangedAttack, TargetFilter};
use scaffolding_core::entity::damage::{DamageSource, DamageType};
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::entity::{EntityType, EquipmentSlot, NavMode};
use scaffolding_core::event::ServerTick;
use scaffolding_core::sandstone::protocol::packets::packet_parts::entity::EntityStatusEnum;
use scaffolding_core::ui::Sound;
use scaffolding_core::{Entity, EntityId, EntityRef, GameContext, InstanceId, ItemStack, Vec3};

/// Boolean (`Raider`): the raider celebrates (the raid failed).
pub const IS_CELEBRATING: u8 = 16;
/// Boolean (`Pillager`): the pillager charges its crossbow.
pub const PILLAGER_CHARGING: u8 = 17;
/// Byte (`SpellcasterIllager`): 0 none, 1 summon vex, 2 fangs.
pub const SPELL: u8 = 17;

/// True for the raiders: the illagers, the ravager and the witch.
pub fn is_raider(kind: MobKind) -> bool {
	matches!(kind, MobKind::Pillager | MobKind::Vindicator | MobKind::Evoker | MobKind::Ravager | MobKind::Witch)
}

fn targets() -> [TargetFilter; 2] {
	let villagers = TargetFilter::types(["villager", "wandering_trader"].iter().filter_map(|n| EntityType::from_name(n)));
	let golems = TargetFilter::types(["iron_golem"].iter().filter_map(|n| EntityType::from_name(n)));
	[villagers, golems]
}

/// The ominous banner (the banner of a captain).
pub fn ominous_banner() -> Option<ItemStack> {
	Some(ItemStack::of("white_banner")?.with_item_name(scaffolding_core::text::TextComponent::translatable("block.minecraft.ominous_banner")))
}

/// The equipment of a new illager.
pub(crate) fn equip(kind: MobKind, entity: &mut Entity) {
	let item = match kind {
		MobKind::Pillager => "crossbow",
		MobKind::Vindicator => "iron_axe",
		MobKind::Vex => "iron_sword",
		_ => return,
	};
	entity.set_equipment(EquipmentSlot::MainHand, ItemStack::of(item));
}

/// Make a raider a captain: the ominous banner on its head.
pub fn make_captain(entity: &mut Entity) {
	entity.set_equipment(EquipmentSlot::Head, ominous_banner());
	if let Some(s) = entity.get_mut::<MobState>() {
		s.captain = true;
		s.persistent = true;
	}
}

/// The movement of the vex (it flies).
pub(crate) fn configure(kind: MobKind, ai: &mut AiBehavior) {
	if kind == MobKind::Vex {
		ai.mob.navigator.options.mode = NavMode::Fly;
	}
}

pub(crate) fn configure_physics(kind: MobKind, entity: &mut Entity) {
	if kind == MobKind::Vex
		&& let Some(p) = entity.physics_mut()
	{
		*p = p.clone().with_flying();
	}
}

fn shoot_crossbow(ai: &mut Ai, target: EntityRef, power: f32) {
	if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
		e.metadata_mut().set(PILLAGER_CHARGING, MetadataValue::Boolean(false));
	}
	super::goals::shoot_bow(ai, target, power);
	ai.ctx.play_sound_from(ai.entity, &Sound::new("minecraft:item.crossbow.shoot"));
}

/// The goals of a kind of this module.
pub(crate) fn goals(kind: MobKind, ai: AiBehavior) -> AiBehavior {
	let [villagers, golems] = targets();
	let raider_targets = |ai: AiBehavior| {
		ai.target_goal(1, HurtByTarget::new().alerting_others())
			.target_goal(2, NearestAttackableTarget::players(16.0))
			.target_goal(3, NearestAttackableTarget::new(villagers.clone(), 16.0).with_must_see(false))
			.target_goal(3, NearestAttackableTarget::new(golems.clone(), 16.0))
	};
	match kind {
		MobKind::Pillager => raider_targets(
			ai.goal(0, super::goals::Float)
				.goal(2, Patrol::default())
				.goal(3, RangedAttack::new(1.0, 30, 8.0, shoot_crossbow))
				.goal(4, MoveTowardsRaid::default())
				.goal(8, RandomStroll::new(0.6))
				.goal(9, LookAtPlayer::new(15.0))
				.goal(10, RandomLookAround::new()),
		),
		MobKind::Vindicator => raider_targets(
			ai.with_open_doors(true)
				.goal(0, super::goals::Float)
				.goal(1, super::goals::BreakDoor::new())
				.goal(2, Patrol::default())
				.goal(3, Melee::new(1.0, |_, _| 13.0))
				.goal(4, MoveTowardsRaid::default())
				.goal(8, RandomStroll::new(0.6))
				.goal(9, LookAtPlayer::new(15.0))
				.goal(10, RandomLookAround::new()),
		),
		MobKind::Evoker => raider_targets(
			ai.goal(0, super::goals::Float)
				.goal(1, Cast::default())
				.goal(2, Flee::new(TargetFilter::players(), 8.0, 0.6, 1.0))
				.goal(3, Patrol::default())
				.goal(4, MoveTowardsRaid::default())
				.goal(8, RandomStroll::new(0.6))
				.goal(9, LookAtPlayer::new(15.0)),
		),
		MobKind::Ravager => raider_targets(
			ai.target_goal(0, CopyRiderTarget)
				.goal(0, super::goals::Float)
				.goal(3, Melee::new(1.0, |_, _| 12.0).with_knockback(1.5).with_hit(ravager_hit))
				.goal(4, MoveTowardsRaid::default())
				.goal(5, RandomStroll::new(0.4))
				.goal(6, LookAtPlayer::new(6.0))
				.goal(10, RandomLookAround::new()),
		),
		MobKind::Vex => ai
			.goal(0, super::goals::Float)
			.goal(4, Melee::new(1.0, |_, _| 5.5))
			.goal(8, RandomStroll::new(1.0))
			.goal(9, LookAtPlayer::new(3.0))
			.target_goal(1, HurtByTarget::new())
			.target_goal(2, CopyOwnerTarget),
		_ => ai,
	}
}

fn ravager_hit(ai: &mut Ai, _target: EntityRef) {
	ai.ctx.play_sound_from(ai.entity, &Sound::new("minecraft:entity.ravager.attack"));
}

/// One tick of a mob of this module: a vex loses its life.
pub(crate) fn tick(ai: &mut Ai, s: &MobState) {
	if s.kind == MobKind::Vex && s.timer > 0 {
		let left = s.timer - 1;
		if let Some(st) = ai.ctx.entities.get_mut(ai.entity).and_then(|e| e.get_mut::<MobState>()) {
			st.timer = left;
		}
		if left == 0 {
			ai.ctx.damage(ai.entity, 1.0, DamageSource::new(DamageType::STARVE));
			if let Some(st) = ai.ctx.entities.get_mut(ai.entity).and_then(|e| e.get_mut::<MobState>()) {
				st.timer = 20;
			}
		}
	}
}

/// A ravager attacks the target of the mob that rides it. In vanilla the rider steers its
/// vehicle (they share the navigation); here the ravager walks, so it goes after the target of
/// its rider, for example the player that a pillager on it shoots at.
#[derive(Debug, Default)]
pub struct CopyRiderTarget;

impl CopyRiderTarget {
	fn rider_target(ai: &mut Ai) -> Option<EntityRef> {
		let rider = ai.ctx.entities.get(ai.entity)?.passengers().first().copied()?;
		let EntityRef::Entity(rider) = rider else { return None };
		ai.ctx.entities.get_mut(rider)?.ai_mut()?.mob.target()
	}
}

impl Goal for CopyRiderTarget {
	fn flags(&self) -> GoalFlags {
		GoalFlags::TARGET
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		Self::rider_target(ai).is_some_and(|t| ai.target() != Some(t))
	}

	fn can_continue(&mut self, _ai: &mut Ai) -> bool {
		false
	}

	fn start(&mut self, ai: &mut Ai) {
		let target = Self::rider_target(ai);
		ai.set_target(target);
	}
}

/// A vex attacks the target of the evoker that summoned it (vanilla `VexCopyOwnerTargetGoal`).
#[derive(Debug, Default)]
pub struct CopyOwnerTarget;

impl CopyOwnerTarget {
	fn owner_target(ai: &mut Ai) -> Option<EntityRef> {
		let owner = mob_state(ai.ctx, ai.entity)?.vex_owner?;
		let owner = ai.ctx.entities.by_network_id(owner)?;
		ai.ctx.entities.get_mut(owner)?.ai_mut()?.mob.target()
	}
}

impl Goal for CopyOwnerTarget {
	fn flags(&self) -> GoalFlags {
		GoalFlags::TARGET
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		Self::owner_target(ai).is_some_and(|t| ai.target() != Some(t))
	}

	fn can_continue(&mut self, _ai: &mut Ai) -> bool {
		false
	}

	fn start(&mut self, ai: &mut Ai) {
		let target = Self::owner_target(ai);
		ai.set_target(target);
	}
}

// ---------------------------------------------------------------------------------------------
// Evoker spells
// ---------------------------------------------------------------------------------------------

/// The evoker fangs that wait to bite (a resource).
#[derive(Default)]
pub struct Fangs {
	pub list: Vec<Fang>,
}

/// One evoker fang: it bites after `warmup` ticks and goes away 20 ticks later.
#[derive(Debug, Clone, Copy)]
pub struct Fang {
	pub entity: EntityId,
	pub instance: InstanceId,
	pub owner: EntityId,
	pub warmup: i32,
}

/// The spells of an evoker (vanilla `EvokerSummonSpellGoal` and `EvokerAttackSpellGoal`): with a
/// target, it casts fangs each 100 ticks and summons 3 vexes each 340 ticks (if fewer than 8 vexes
/// are within 16 blocks). A spell takes 20 ticks (40 for the vexes).
#[derive(Debug, Default)]
pub struct Cast {
	spell: u8,
	ticks: u32,
	fang_cooldown: u32,
	vex_cooldown: u32,
}

impl Cast {
	fn vexes_near(ai: &Ai) -> usize {
		let p = ai.position();
		ai.ctx
			.entities
			.in_instance(ai.instance())
			.filter(|(_, e)| {
				let q = e.position();
				e.get::<MobState>().is_some_and(|s| s.kind == MobKind::Vex) && (q.x - p.x).powi(2) + (q.y - p.y).powi(2) + (q.z - p.z).powi(2) <= 256.0
			})
			.count()
	}

	fn set_spell(ai: &mut Ai, spell: u8) {
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			e.metadata_mut().set(SPELL, MetadataValue::Byte(spell));
		}
	}
}

impl Goal for Cast {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		self.fang_cooldown = self.fang_cooldown.saturating_sub(1);
		self.vex_cooldown = self.vex_cooldown.saturating_sub(1);
		if ai.target().is_none() {
			return false;
		}
		if self.vex_cooldown == 0 && Self::vexes_near(ai) < 8 {
			self.spell = 1;
			true
		} else if self.fang_cooldown == 0 {
			self.spell = 2;
			true
		} else {
			false
		}
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		ai.target().is_some() && self.ticks < if self.spell == 1 { 40 } else { 20 }
	}

	fn start(&mut self, ai: &mut Ai) {
		self.ticks = 0;
		Self::set_spell(ai, self.spell);
		let sound = if self.spell == 1 { "minecraft:entity.evoker.prepare_summon" } else { "minecraft:entity.evoker.prepare_attack" };
		ai.ctx.play_sound_from(ai.entity, &Sound::new(sound));
		ai.stop_walking();
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks += 1;
		ai.stop_walking();
		if let Some(t) = ai.target()
			&& let Some((_, p)) = ai.ctx.position_of(t)
		{
			ai.look_at(p);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		let done = self.ticks >= if self.spell == 1 { 40 } else { 20 };
		Self::set_spell(ai, 0);
		if !done {
			return;
		}
		match self.spell {
			1 => {
				summon_vexes(ai);
				self.vex_cooldown = 340;
			}
			_ => {
				cast_fangs(ai);
				self.fang_cooldown = 100;
			}
		}
	}
}

fn summon_vexes(ai: &mut Ai) {
	let p = ai.position();
	let instance = ai.instance();
	let owner = ai.ctx.entities.get(ai.entity).map(|e| e.network_id());
	for _ in 0..3 {
		let at = Vec3::new(p.x + ai.random().spread(2) as f64, p.y + 1.0, p.z + ai.random().spread(2) as f64);
		let mut vex = super::create(MobKind::Vex, at);
		let life = 20 * (30 + ai.random().below(90) as i32);
		if let Some(s) = vex.get_mut::<MobState>() {
			s.vex_owner = owner;
			s.timer = life;
		}
		ai.ctx.spawn_entity(instance, vex);
	}
	ai.ctx.play_sound_from(ai.entity, &Sound::new("minecraft:entity.evoker.cast_spell"));
}

/// Fangs in a line to the target (vanilla: 16 fangs), or in two circles around the evoker if the
/// target is within 3 blocks.
fn cast_fangs(ai: &mut Ai) {
	let Some(target) = ai.target() else { return };
	let Some((_, t)) = ai.ctx.position_of(target) else { return };
	let p = ai.position();
	let instance = ai.instance();
	let mut spots = Vec::new();
	let angle = (t.z - p.z).atan2(t.x - p.x);
	if (t.x - p.x).powi(2) + (t.z - p.z).powi(2) < 9.0 {
		for i in 0..5 {
			let a = angle + i as f64 * std::f64::consts::PI * 0.4;
			spots.push((p.x + a.cos() * 1.5, p.z + a.sin() * 1.5, 0));
		}
		for i in 0..8 {
			let a = angle + i as f64 * std::f64::consts::PI * 2.0 / 8.0 + std::f64::consts::PI * 2.0 / 5.0;
			spots.push((p.x + a.cos() * 2.5, p.z + a.sin() * 2.5, 3));
		}
	} else {
		for i in 0..16 {
			let d = 1.25 * (i + 1) as f64;
			spots.push((p.x + angle.cos() * d, p.z + angle.sin() * d, i));
		}
	}
	let Some(ty) = EntityType::from_name("evoker_fangs") else { return };
	for (x, z, delay) in spots {
		let y = ground_y(ai.ctx, instance, x, z, p.y.min(t.y) - 1.0, p.y.max(t.y) + 1.0).unwrap_or(p.y);
		let fang = Entity::new(ty, Vec3::new(x, y, z)).with_rotation(angle.to_degrees() as f32 - 90.0, 0.0);
		if let Some(id) = ai.ctx.spawn_entity(instance, fang) {
			let owner = ai.entity;
			ai.ctx.resources.get_or_insert_with(Fangs::default).list.push(Fang {
				entity: id,
				instance,
				owner,
				warmup: 6 + delay,
			});
		}
	}
	ai.ctx.play_sound_from(ai.entity, &Sound::new("minecraft:entity.evoker.cast_spell"));
}

/// The top of the highest solid block from `max` down to `min` at a column.
fn ground_y(ctx: &GameContext, instance: InstanceId, x: f64, z: f64, min: f64, max: f64) -> Option<f64> {
	let world = ctx.instances.get(instance)?;
	let (bx, bz) = (x.floor() as i32, z.floor() as i32);
	let mut y = max.floor() as i32;
	while y >= min.floor() as i32 {
		let below = world.get_block(scaffolding_core::BlockPos::new(bx, y - 1, bz))?;
		let solid = scaffolding_core::sandstone::protocol::game::world::block_physics::collision_shape(below).is_some_and(|c| !c.is_empty());
		if solid {
			return Some(y as f64);
		}
		y -= 1;
	}
	None
}

/// One tick of the fangs: a fang bites the living entities on it (6 magic damage, not the
/// evoker and its allies) and goes away 20 ticks later.
fn tick_fangs(ctx: &mut GameContext) {
	let Some(fangs) = ctx.resources.get_mut::<Fangs>() else { return };
	if fangs.list.is_empty() {
		return;
	}
	let mut list = std::mem::take(&mut fangs.list);
	for fang in &mut list {
		fang.warmup -= 1;
		if fang.warmup == 0 {
			bite(ctx, fang);
		}
		if fang.warmup <= -20 {
			ctx.remove_entity(fang.entity);
		}
	}
	list.retain(|f| f.warmup > -20);
	if let Some(fangs) = ctx.resources.get_mut::<Fangs>() {
		fangs.list.extend(list);
	}
}

fn bite(ctx: &mut GameContext, fang: &Fang) {
	let Some(at) = ctx.entities.get(fang.entity).map(|e| e.position()) else { return };
	if let Some(e) = ctx.entities.get_mut(fang.entity) {
		e.send_status(EntityStatusEnum::EvokerFangsHoglinIronGolemRavagerWardenZoglin4);
	}
	let near = |p: Vec3| (p.x - at.x).abs() <= 0.8 && (p.z - at.z).abs() <= 0.8 && p.y >= at.y - 1.0 && p.y <= at.y + 0.8;
	let mut hit: Vec<EntityRef> = ctx
		.entities
		.in_instance(fang.instance)
		.filter(|(id, e)| *id != fang.owner && e.health().is_some() && !e.is_dead() && near(e.position()) && e.get::<MobState>().is_none_or(|s| !is_raider(s.kind) && s.kind != MobKind::Vex))
		.map(|(id, _)| EntityRef::Entity(id))
		.collect();
	hit.extend(ctx.players.in_instance(fang.instance).filter(|p| near(p.position)).map(|p| EntityRef::Player(p.id)));
	for target in hit {
		ctx.damage(target, 6.0, DamageSource::indirect(DamageType::INDIRECT_MAGIC, fang.entity, Some(EntityRef::Entity(fang.owner))));
	}
	ctx.play_sound_from(fang.entity, &Sound::new("minecraft:entity.evoker_fangs.attack"));
}

/// Enable the fangs (from `MobsPlugin`).
pub(crate) fn enable(ctx: &mut GameContext) {
	ctx.resources.insert(Fangs::default());
	ctx.events.on(|ctx, _: &mut ServerTick| tick_fangs(ctx));
}

// ---------------------------------------------------------------------------------------------
// Patrols and raids
// ---------------------------------------------------------------------------------------------

/// A patrol walks to a far point: the captain leads and the others follow it (vanilla
/// `PatrolGoal`).
#[derive(Debug, Default)]
pub struct Patrol {
	cooldown: u32,
}

impl Patrol {
	fn leader(ai: &Ai, s: &MobState) -> Option<Vec3> {
		if s.captain {
			return s.patrol_target.map(|[x, y, z]| Vec3::new(x as f64 + 0.5, y as f64, z as f64 + 0.5));
		}
		let p = ai.position();
		ai.ctx
			.entities
			.in_instance(ai.instance())
			.filter(|(_, e)| e.get::<MobState>().is_some_and(|o| o.captain && o.patrol_target.is_some() && o.raid.is_none()))
			.map(|(_, e)| e.position())
			.filter(|q| (q.x - p.x).powi(2) + (q.z - p.z).powi(2) <= 32.0 * 32.0)
			.min_by(|a, b| ((a.x - p.x).powi(2) + (a.z - p.z).powi(2)).total_cmp(&((b.x - p.x).powi(2) + (b.z - p.z).powi(2))))
	}
}

impl Goal for Patrol {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if self.cooldown > 0 {
			self.cooldown -= 1;
			return false;
		}
		let Some(s) = mob_state(ai.ctx, ai.entity).cloned() else { return false };
		s.raid.is_none() && ai.target().is_none() && (s.captain && s.patrol_target.is_some() || s.patrolling) && Self::leader(ai, &s).is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		ai.target().is_none() && !ai.mob.navigator.is_done()
	}

	fn start(&mut self, ai: &mut Ai) {
		let Some(s) = mob_state(ai.ctx, ai.entity).cloned() else { return };
		let Some(to) = Self::leader(ai, &s) else { return };
		let p = ai.position();
		if s.captain && (to.x - p.x).powi(2) + (to.z - p.z).powi(2) < 100.0 {
			// The captain is there: a new point.
			let next = [to.x as i32 + ai.random().spread(500), to.y as i32, to.z as i32 + ai.random().spread(500)];
			if let Some(st) = ai.ctx.entities.get_mut(ai.entity).and_then(|e| e.get_mut::<MobState>()) {
				st.patrol_target = Some(next);
			}
			return;
		}
		// Walk 10 blocks toward the point at a time.
		let d = ((to.x - p.x).powi(2) + (to.z - p.z).powi(2)).sqrt().max(1.0);
		let step = d.min(10.0);
		let at = Vec3::new(p.x + (to.x - p.x) / d * step, p.y, p.z + (to.z - p.z) / d * step);
		let at = ground_y(ai.ctx, ai.instance(), at.x, at.z, p.y - 8.0, p.y + 8.0).map_or(at, |y| Vec3::new(at.x, y, at.z));
		let speed = if s.captain { 0.7 } else { 0.8 };
		ai.walk_to_new(at, speed);
	}

	fn stop(&mut self, _ai: &mut Ai) {
		self.cooldown = 40;
	}
}

/// A raider with no target walks to the center of its raid (vanilla
/// `PathfindToRaidGoal`).
#[derive(Debug, Default)]
pub struct MoveTowardsRaid {
	ticks: u32,
}

impl Goal for MoveTowardsRaid {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if ai.target().is_some() {
			return false;
		}
		let Some(center) = mob_state(ai.ctx, ai.entity).and_then(|s| s.raid).and_then(|id| super::raids::center(ai.ctx, id)) else { return false };
		let p = ai.position();
		(center.x as f64 - p.x).powi(2) + (center.z as f64 - p.z).powi(2) > 25.0
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		self.ticks < 200 && self.can_start(ai)
	}

	fn start(&mut self, _ai: &mut Ai) {
		self.ticks = 0;
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks += 1;
		if !ai.mob.navigator.is_done() && !self.ticks.is_multiple_of(40) {
			return;
		}
		let Some(center) = mob_state(ai.ctx, ai.entity).and_then(|s| s.raid).and_then(|id| super::raids::center(ai.ctx, id)) else { return };
		let p = ai.position();
		let d = ((center.x as f64 - p.x).powi(2) + (center.z as f64 - p.z).powi(2)).sqrt().max(1.0);
		let step = d.min(15.0);
		let x = p.x + (center.x as f64 + 0.5 - p.x) / d * step;
		let z = p.z + (center.z as f64 + 0.5 - p.z) / d * step;
		let y = ground_y(ai.ctx, ai.instance(), x, z, p.y - 8.0, p.y + 8.0).unwrap_or(p.y);
		ai.walk_to_new(Vec3::new(x, y, z), 1.0);
	}
}

/// A witch of a raid targets a raider to heal (vanilla `NearestHealableRaiderTargetGoal`): at
/// most once in 200 ticks, with a chance of 1 in 2 for each try, the nearest raider that it sees
/// within 16 blocks (not a witch). The potion attack then throws a healing or regeneration potion
/// at it (`goals::throw_potion`) and forgets the target.
#[derive(Debug, Default)]
pub struct HealRaiders {
	cooldown: u32,
	found: Option<EntityId>,
}

impl HealRaiders {
	fn in_raid(ai: &Ai) -> bool {
		mob_state(ai.ctx, ai.entity).and_then(|s| s.raid).is_some_and(|id| super::raids::center(ai.ctx, id).is_some())
	}

	fn nearest(ai: &mut Ai) -> Option<EntityId> {
		let p = ai.position();
		let mut near: Vec<(EntityId, f64)> = ai
			.ctx
			.entities
			.in_instance(ai.instance())
			.filter(|(id, e)| *id != ai.entity && !e.is_dead() && e.get::<MobState>().is_some_and(|s| is_raider(s.kind) && s.kind != MobKind::Witch))
			.map(|(id, e)| (id, (e.position().x - p.x).powi(2) + (e.position().y - p.y).powi(2) + (e.position().z - p.z).powi(2)))
			.filter(|(_, d)| *d <= 16.0 * 16.0)
			.collect();
		near.sort_by(|a, b| a.1.total_cmp(&b.1));
		near.into_iter().map(|(id, _)| id).find(|id| ai.can_see(EntityRef::Entity(*id)))
	}
}

impl Goal for HealRaiders {
	fn flags(&self) -> GoalFlags {
		GoalFlags::TARGET
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if self.cooldown > 0 {
			self.cooldown -= 1;
			return false;
		}
		if ai.random().below(2) != 0 || !Self::in_raid(ai) {
			return false;
		}
		self.found = Self::nearest(ai);
		self.found.is_some()
	}

	fn can_continue(&mut self, _ai: &mut Ai) -> bool {
		false
	}

	fn start(&mut self, ai: &mut Ai) {
		self.cooldown = 200;
		if let Some(id) = self.found.take() {
			ai.set_target(Some(EntityRef::Entity(id)));
		}
	}
}

/// True if a target is a raider: a witch heals it instead of hurting it.
pub fn is_raider_target(ctx: &GameContext, target: EntityRef) -> bool {
	match target {
		EntityRef::Entity(id) => ctx.entities.get(id).and_then(|e| e.get::<MobState>()).is_some_and(|s| is_raider(s.kind)),
		EntityRef::Player(_) => false,
	}
}

/// Set the celebration of a raider (the clients show it).
pub fn set_celebrating(ctx: &mut GameContext, entity: EntityId, on: bool) {
	if let Some(e) = ctx.entities.get_mut(entity) {
		e.metadata_mut().set(IS_CELEBRATING, MetadataValue::Boolean(on));
	}
}
