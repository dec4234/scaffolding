//! The vanilla villager day (milestone 15) and the wandering trader.
//!
//! A villager follows the vanilla schedule of the time of day (`activity`): an adult works from
//! 2000 to 9000, meets the other villagers at the bell from 9000 to 11000, and sleeps from 12000
//! to the morning; a baby plays from 3000 to 6000 and from 10000 to 12000. The rest of the day
//! it strolls.
//!
//! - It claims a free bed, a job site block and a bell within 16 blocks (`FindPoi`; vanilla uses
//!   48 blocks and the POI manager). The job site gives the profession (a composter makes a
//!   farmer), and the clients see it. A villager loses the profession when the block goes.
//! - `Sleep`: at night it walks to its bed and sleeps in it (the bed is occupied, the clients see
//!   the villager lie down). It wakes up in the morning or when it takes damage.
//! - `Work`: it walks to its job site and stays near it; a farmer harvests and plants the ripe
//!   crops near it.
//! - `Meet`: it walks around near the bell.
//! - It picks up the food on the ground near it (vanilla `Villager.wantsToPickUp`): bread (4
//!   food), carrots, potatoes and beetroots (1 food each), and a farmer picks up wheat too (3
//!   wheat make 1 bread). It walks to such an item within 4 blocks (`GoToWantedItem`), up to 64
//!   food. Seeds and bone meal stay on the ground: villagers have no inventory here. With
//!   `MobRules::mob_griefing` off, villagers pick up nothing.
//! - It runs from zombies and illagers, and panics when it takes damage. When three or more
//!   villagers near each other see a zombie and no iron golem is near, they make an iron golem
//!   (vanilla `Villager.spawnGolemIfNeeded`), at most once in 600 ticks.
//!
//! The wandering trader runs from zombies and illagers, panics, strolls, and goes away after
//! 48000 ticks.

use super::passive::SeekBlock;
use super::{MobKind, MobState, mob_state};
use scaffolding_core::entity::ai::goals::standable;
use scaffolding_core::entity::ai::{Ai, AiBehavior, CloseDoors, Flee, Goal, GoalFlags, LookAtPlayer, RandomLookAround, RandomStroll, TargetFilter};
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::instance::block::{block_name, property, with_property};
use scaffolding_core::instance::generator::biome_name;
use scaffolding_core::sandstone::protocol::game::entity::{Pose, VillagerData};
use scaffolding_core::sandstone::protocol::serialization::serializer_types::PrefixedOptional;
use scaffolding_core::sandstone::protocol_types::datatypes::game_types::Position;
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::{BlockPos, EntityId, EntityType, InstanceId, Vec3};

/// VarInt (`AbstractVillager`): the head shake ticks.
pub const UNHAPPY: u8 = 18;
/// VillagerData (`Villager`): the type, the profession and the level.
pub const VILLAGER_DATA: u8 = 19;

/// The ticks that a wandering trader stays: 48000.
pub const TRADER_DESPAWN_DELAY: i32 = 48000;

/// The vanilla villager schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
	Idle,
	Work,
	Meet,
	Rest,
	Play,
}

/// The activity of a villager at a time of day (vanilla `Schedule.VILLAGER_DEFAULT` and
/// `VILLAGER_BABY`).
pub fn activity(time_of_day: i64, baby: bool) -> Activity {
	let t = time_of_day.rem_euclid(24000);
	if baby {
		match t {
			10..3000 => Activity::Idle,
			3000..6000 => Activity::Play,
			6000..10000 => Activity::Idle,
			10000..12000 => Activity::Play,
			_ => Activity::Rest,
		}
	} else {
		match t {
			10..2000 => Activity::Idle,
			2000..9000 => Activity::Work,
			9000..11000 => Activity::Meet,
			11000..12000 => Activity::Idle,
			_ => Activity::Rest,
		}
	}
}

fn current_activity(ai: &Ai) -> Activity {
	let time = ai.ctx.instances.get(ai.instance()).map_or(6000, |w| w.time().time_of_day());
	activity(time, mob_state(ai.ctx, ai.entity).is_some_and(|s| s.is_baby()))
}

/// The professions (the vanilla registry order) and their job site blocks.
pub const PROFESSIONS: [(&str, &[&str]); 15] = [
	("none", &[]),
	("armorer", &["minecraft:blast_furnace"]),
	("butcher", &["minecraft:smoker"]),
	("cartographer", &["minecraft:cartography_table"]),
	("cleric", &["minecraft:brewing_stand"]),
	("farmer", &["minecraft:composter"]),
	("fisherman", &["minecraft:barrel"]),
	("fletcher", &["minecraft:fletching_table"]),
	(
		"leatherworker",
		&["minecraft:cauldron", "minecraft:water_cauldron", "minecraft:lava_cauldron", "minecraft:powder_snow_cauldron"],
	),
	("librarian", &["minecraft:lectern"]),
	("mason", &["minecraft:stonecutter"]),
	("nitwit", &[]),
	("shepherd", &["minecraft:loom"]),
	("toolsmith", &["minecraft:smithing_table"]),
	("weaponsmith", &["minecraft:grindstone"]),
];

/// The farmer profession.
pub const FARMER: i32 = 5;

/// The profession of a job site block, or `None`.
pub fn profession_of(block: &str) -> Option<i32> {
	PROFESSIONS.iter().position(|(_, blocks)| blocks.contains(&block)).map(|i| i as i32)
}

/// The vanilla villager type of a biome (the registry order: desert, jungle, plains, savanna,
/// snow, swamp, taiga).
pub fn villager_type(biome: &str) -> i32 {
	let b = biome.trim_start_matches("minecraft:");
	if b.contains("desert") || b.contains("badlands") {
		0
	} else if b.contains("jungle") {
		1
	} else if b.contains("savanna") {
		3
	} else if b.starts_with("snowy") || b.starts_with("frozen") || b == "ice_spikes" || b == "grove" || b.ends_with("_peaks") {
		4
	} else if b.contains("swamp") {
		5
	} else if b.contains("taiga") {
		6
	} else {
		2
	}
}

fn pos(p: [i32; 3]) -> BlockPos {
	BlockPos::new(p[0], p[1], p[2])
}

fn block_pos(p: Vec3) -> BlockPos {
	BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32)
}

fn state(ai: &Ai) -> Option<MobState> {
	mob_state(ai.ctx, ai.entity).cloned()
}

fn state_mut<'a>(ai: &'a mut Ai) -> Option<&'a mut MobState> {
	ai.ctx.entities.get_mut(ai.entity)?.get_mut::<MobState>()
}

fn name_at(ai: &Ai, at: BlockPos) -> Option<&'static str> {
	ai.ctx.instances.get(ai.instance())?.get_block(at).and_then(block_name)
}

fn is_bed_head(ai: &Ai, at: BlockPos) -> bool {
	ai.ctx
		.instances
		.get(ai.instance())
		.and_then(|w| w.get_block(at))
		.is_some_and(|s| block_name(s).is_some_and(|n| n.ends_with("_bed")) && property(s, "part") == Some("head"))
}

fn is_job_site(ai: &Ai, at: BlockPos, profession: i32) -> bool {
	name_at(ai, at).and_then(profession_of) == Some(profession)
}

fn send_data(ai: &mut Ai, _s: &MobState) {
	if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
		apply_data(e);
	}
}

/// Put the type, the profession and the level of a villager in its metadata.
pub fn apply_data(e: &mut scaffolding_core::Entity) {
	let Some(s) = e.get::<MobState>() else { return };
	if s.kind != MobKind::Villager {
		return;
	}
	let data = VillagerData {
		villager_type: VarInt(s.variant),
		profession: VarInt(s.profession),
		level: VarInt(super::trading::level(s)),
	};
	e.metadata_mut().set(VILLAGER_DATA, MetadataValue::VillagerData(data));
}

const HOSTILES: &[&str] = &[
	"zombie",
	"husk",
	"drowned",
	"zombie_villager",
	"zombified_piglin",
	"pillager",
	"vindicator",
	"evoker",
	"illusioner",
	"vex",
	"ravager",
	"zoglin",
];

/// The goals of the villager and the wandering trader.
pub(crate) fn goals(kind: MobKind, ai: AiBehavior) -> AiBehavior {
	let hostiles = TargetFilter::types(HOSTILES.iter().filter_map(|n| EntityType::from_name(n)));
	match kind {
		MobKind::Villager => ai
			.with_open_doors(true)
			.goal(0, super::goals::Float)
			.goal(1, TradeWithPlayer)
			.goal(1, Flee::new(hostiles, 8.0, 0.6, 0.7))
			.goal(2, super::goals::Panic::new(0.7))
			.goal(2, Sleep::default())
			.goal(2, GoToWantedItem::default())
			.goal(3, CloseDoors::new())
			.goal(3, Work::default())
			.goal(4, Meet::default())
			.goal(5, FindPoi::default())
			.goal(6, RandomStroll::new(0.6))
			.goal(7, LookAtPlayer::new(8.0))
			.goal(8, RandomLookAround::new()),
		MobKind::WanderingTrader => ai
			.goal(0, super::goals::Float)
			.goal(1, TradeWithPlayer)
			.goal(1, Flee::new(hostiles, 8.0, 0.5, 0.5))
			.goal(1, super::goals::Panic::new(0.5))
			.goal(8, RandomStroll::new(0.35))
			.goal(9, LookAtPlayer::new(8.0))
			.goal(10, RandomLookAround::new()),
		_ => ai,
	}
}

/// The villager and the wandering trader in each tick (from `MobTick`): the villager type from
/// the biome, the golem summon, and the trader despawn.
pub(crate) fn tick(ai: &mut Ai, s: &MobState) {
	if s.kind == MobKind::WanderingTrader {
		let left = s.timer - 1;
		if let Some(st) = state_mut(ai) {
			st.timer = left;
		}
		if left <= 0 {
			ai.ctx.remove_entity(ai.entity);
		}
		return;
	}
	// Gossip loses value each day.
	let day = ai.ctx.instances.get(ai.instance()).map_or(0, |w| w.time().day());
	if day != s.gossip_day
		&& let Some(st) = state_mut(ai)
	{
		if st.gossip_day != 0 {
			for _ in 0..(day - st.gossip_day).clamp(0, 10) {
				super::trading::decay_gossip(st);
			}
		}
		st.gossip_day = day;
	}
	if !s.initialized {
		let at = block_pos(ai.position());
		let biome = ai.ctx.instances.get(ai.instance()).and_then(|w| w.biome(at)).and_then(biome_name).unwrap_or("minecraft:plains");
		let ty = villager_type(biome);
		let Some(st) = state_mut(ai) else { return };
		st.initialized = true;
		st.variant = ty;
		let st = st.clone();
		send_data(ai, &st);
	}
	// A villager that was saved while it slept wakes up when it cannot go on with its sleep (it is
	// day, its bed is gone, or another goal walks it). Else it walks around in the sleeping pose.
	// While the `Sleep` goal sleeps, it holds the move flag and stops the navigator.
	if s.sleeping && (!Sleep::wants(ai) || Sleep::bed(ai).is_none() || !ai.mob.navigator.is_done()) {
		wake_up(ai);
	}
	if s.timer > 0 {
		if let Some(st) = state_mut(ai) {
			st.timer -= 1;
		}
	} else if ai.random().below(100) == 0 {
		summon_golem(ai);
	}
	pick_up_items(ai);
}

/// The most food that a villager keeps.
pub const MAX_FOOD: i32 = 64;

/// The number of items of a stack that a villager takes now (vanilla `Villager.wantsToPickUp`,
/// with the food points of `Villager.FOOD_POINTS`), or 0 if it does not want them.
pub fn wanted_count(s: &MobState, item: &str, count: i32) -> i32 {
	if s.kind != MobKind::Villager {
		return 0;
	}
	let room = (MAX_FOOD - s.food).max(0);
	let n = match item.trim_start_matches("minecraft:") {
		"bread" => room / 4,
		"carrot" | "potato" | "beetroot" => room,
		// A farmer makes bread from 3 wheat at once.
		"wheat" if s.profession == FARMER => ((room / 4) * 3 - s.wheat).max(0),
		_ => 0,
	};
	n.min(count).max(0)
}

/// The villager takes the items: food, or wheat that makes bread.
fn take_items(s: &mut MobState, item: &str, count: i32) {
	match item.trim_start_matches("minecraft:") {
		"bread" => s.food += 4 * count,
		"wheat" => {
			s.wheat += count;
			while s.wheat >= 3 && s.food + 4 <= MAX_FOOD {
				s.wheat -= 3;
				s.food += 4;
			}
		}
		_ => s.food += count,
	}
	s.food = s.food.min(MAX_FOOD);
}

/// The items on the ground that a villager wants and that `near` accepts: the item entity, its
/// position and the count that the villager takes. Items with a pickup delay are not wanted.
fn wanted_items(ai: &Ai, s: &MobState, near: impl Fn(&scaffolding_core::Entity) -> bool) -> Vec<(EntityId, Vec3, i32)> {
	ai.ctx
		.entities
		.in_instance(ai.instance())
		.filter_map(|(id, e)| {
			let item = e.dropped_item().filter(|d| d.pickup_delay() == 0)?;
			let n = wanted_count(s, item.stack().name(), item.stack().count());
			(n > 0 && !e.is_dead() && near(e)).then(|| (id, e.position(), n))
		})
		.collect()
}

/// A villager picks up the wanted items that touch its box made larger by 1 to the sides
/// (vanilla `Mob.aiStep` with the pickup reach of a villager).
fn pick_up_items(ai: &mut Ai) {
	if !super::MobRules::get(ai.ctx).mob_griefing {
		return;
	}
	let Some(s) = state(ai) else { return };
	let Some(reach) = ai.ctx.entities.get(ai.entity).map(|e| e.bounding_box().inflate(1.0, 0.0, 1.0)) else { return };
	for (item, _, n) in wanted_items(ai, &s, |e| reach.intersects(&e.bounding_box())) {
		let Some(s) = state(ai) else { return };
		let Some(name) = ai.ctx.entities.get(item).and_then(|e| e.dropped_item()).map(|d| d.stack().name().to_string()) else { continue };
		let n = wanted_count(&s, &name, n);
		if n <= 0 {
			continue;
		}
		let Some(taken) = ai.ctx.collect_item(ai.entity, item, n) else { continue };
		if let Some(st) = state_mut(ai) {
			take_items(st, &name, taken.count());
		}
	}
}

/// A villager walks to a wanted item within 4 blocks (vanilla `GoToWantedItem`), at 0.5 times
/// its speed, for up to 100 ticks. It checks for items each 10 ticks.
#[derive(Debug, Default)]
pub struct GoToWantedItem {
	item: Option<EntityId>,
	ticks: u32,
	wait: u32,
}

impl Goal for GoToWantedItem {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if self.wait > 0 {
			self.wait -= 1;
			return false;
		}
		self.wait = 10;
		let Some(s) = state(ai) else { return false };
		if s.sleeping || !super::MobRules::get(ai.ctx).mob_griefing {
			return false;
		}
		let p = ai.position();
		let distance = |q: Vec3| (q.x - p.x).powi(2) + (q.y - p.y).powi(2) + (q.z - p.z).powi(2);
		self.item = wanted_items(ai, &s, |e| distance(e.position()) <= 16.0).into_iter().min_by(|a, b| distance(a.1).total_cmp(&distance(b.1))).map(|(id, _, _)| id);
		self.item.is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		let p = ai.position();
		self.ticks < 100
			&& self
				.item
				.and_then(|id| ai.ctx.entities.get(id))
				.is_some_and(|e| e.dropped_item().is_some() && (e.position().x - p.x).powi(2) + (e.position().z - p.z).powi(2) <= 36.0)
	}

	fn start(&mut self, _ai: &mut Ai) {
		self.ticks = 0;
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks += 1;
		if !self.ticks.is_multiple_of(10) && !ai.mob.navigator.is_done() {
			return;
		}
		if let Some(at) = self.item.and_then(|id| ai.ctx.entities.get(id)).map(|e| e.position()) {
			ai.walk_to(at, 0.5);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.item = None;
		ai.stop_walking();
	}
}

/// Make an iron golem when three or more villagers within 10 blocks see a zombie or an illager
/// within 8 blocks and no iron golem is within 16 blocks.
fn summon_golem(ai: &mut Ai) {
	let p = ai.position();
	let instance = ai.instance();
	let hostiles: Vec<EntityType> = HOSTILES.iter().filter_map(|n| EntityType::from_name(n)).collect();
	let golem = EntityType::from_name("iron_golem");
	let near = |q: Vec3, r: f64| (q.x - p.x).powi(2) + (q.y - p.y).powi(2) + (q.z - p.z).powi(2) <= r * r;
	let mut villagers = Vec::new();
	let mut threat = false;
	for (id, e) in ai.ctx.entities.in_instance(instance) {
		let q = e.position();
		if e.is_dead() {
			continue;
		}
		if Some(e.entity_type()) == golem && near(q, 16.0) {
			return;
		}
		if hostiles.contains(&e.entity_type()) && near(q, 8.0) {
			threat = true;
		}
		if e.get::<MobState>().is_some_and(|s| s.kind == MobKind::Villager && !s.is_baby()) && near(q, 10.0) {
			villagers.push(id);
		}
	}
	if !threat || villagers.len() < 3 {
		return;
	}
	for id in &villagers {
		if let Some(s) = ai.ctx.entities.get_mut(*id).and_then(|e| e.get_mut::<MobState>()) {
			s.timer = 600;
		}
	}
	for _ in 0..10 {
		let (dx, dz) = (ai.random().spread(8), ai.random().spread(8));
		if let Some(at) = standable(ai, p.x.floor() as i32 + dx, p.y.floor() as i32, p.z.floor() as i32 + dz, 6)
			&& space_for_golem(ai, instance, at)
		{
			super::spawn(ai.ctx, instance, MobKind::IronGolem, at);
			return;
		}
	}
}

/// True if the 3 blocks above the point have no collision (an iron golem is 2.7 blocks high).
fn space_for_golem(ai: &Ai, instance: InstanceId, at: Vec3) -> bool {
	let Some(world) = ai.ctx.instances.get(instance) else { return false };
	let base = block_pos(at);
	(0..3).all(|dy| {
		world
			.get_block(BlockPos::new(base.x, base.y + dy, base.z))
			.is_some_and(|s| scaffolding_core::sandstone::protocol::game::world::block_physics::collision_shape(s).is_some_and(|c| c.is_empty()))
	})
}

/// The beds, job sites and bells that other villagers in the instance claimed.
fn claimed(ai: &Ai) -> Vec<[i32; 3]> {
	ai.ctx
		.entities
		.in_instance(ai.instance())
		.filter(|(id, _)| *id != ai.entity)
		.filter_map(|(_, e)| e.get::<MobState>())
		.filter(|s| s.kind == MobKind::Villager)
		.flat_map(|s| [s.home, s.job_site])
		.flatten()
		.collect()
}

/// A villager claims a bed, a job site and a bell near it, each 100 to 200 ticks, and forgets
/// the ones that are gone (vanilla `AcquirePoi` and `ValidateNearbyPoi`). It has no flags.
#[derive(Debug, Clone, Default)]
pub struct FindPoi {
	cooldown: u32,
}

impl Goal for FindPoi {
	fn flags(&self) -> GoalFlags {
		GoalFlags::NONE
	}

	fn can_start(&mut self, _ai: &mut Ai) -> bool {
		true
	}

	fn tick(&mut self, ai: &mut Ai) {
		if self.cooldown > 0 {
			self.cooldown -= 1;
			return;
		}
		self.cooldown = 100 + ai.random().below(100);
		let Some(mut s) = state(ai) else { return };
		let before = s.clone();
		if s.home.is_some_and(|h| !is_bed_head(ai, pos(h))) {
			s.home = None;
		}
		// Vanilla: a villager that traded keeps its profession when its job site goes.
		let keeps = s.villager_xp > 0;
		if let Some(j) = s.job_site
			&& !is_job_site(ai, pos(j), s.profession)
		{
			s.job_site = None;
			if !keeps {
				s.profession = 0;
			}
		}
		if s.meeting_point.is_some_and(|m| name_at(ai, pos(m)) != Some("minecraft:bell")) {
			s.meeting_point = None;
		}
		let taken = claimed(ai);
		if s.home.is_none() {
			s.home = SeekBlock::find(ai, 16, 4, |ai, p| !taken.contains(&[p.x, p.y, p.z]) && is_bed_head(ai, p)).map(|p| [p.x, p.y, p.z]);
		}
		if s.job_site.is_none()
			&& !s.is_baby()
			&& s.profession != 11
			&& let Some(p) = SeekBlock::find(ai, 16, 4, |ai, p| {
				!taken.contains(&[p.x, p.y, p.z]) && name_at(ai, p).and_then(profession_of).is_some_and(|f| !keeps || f == s.profession)
			})
		{
			s.job_site = Some([p.x, p.y, p.z]);
			s.profession = name_at(ai, p).and_then(profession_of).unwrap_or(0);
		}
		if s.meeting_point.is_none() {
			s.meeting_point = SeekBlock::find(ai, 16, 4, |ai, p| name_at(ai, p) == Some("minecraft:bell")).map(|p| [p.x, p.y, p.z]);
		}
		let profession_changed = before.profession != s.profession;
		if let Some(st) = state_mut(ai) {
			st.home = s.home;
			st.job_site = s.job_site;
			st.profession = s.profession;
			st.meeting_point = s.meeting_point;
		}
		if profession_changed {
			if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
				e.detach::<super::trading::Offers>();
			}
			send_data(ai, &s);
		}
	}
}

/// At night, a villager walks to its bed and sleeps in it (vanilla `SleepInBed`). It wakes up
/// in the morning or when it takes damage.
#[derive(Debug, Clone, Default)]
pub struct Sleep {
	sleeping: bool,
	ticks: u32,
}

impl Sleep {
	fn bed(ai: &Ai) -> Option<BlockPos> {
		state(ai)?.home.map(pos).filter(|p| is_bed_head(ai, *p))
	}

	fn wants(ai: &Ai) -> bool {
		current_activity(ai) == Activity::Rest && !ai.ctx.health(ai.entity).and_then(|h| h.last_attacker()).is_some_and(|(_, t)| ai.ctx.tick.saturating_sub(t) < 100)
	}

	fn set_occupied(ai: &mut Ai, bed: BlockPos, occupied: bool) {
		let instance = ai.instance();
		let Some(world) = ai.ctx.instances.get_mut(instance) else { return };
		let Some(head) = world.get_block(bed) else { return };
		let value = if occupied {
			"true"
		} else {
			"false"
		};
		if let Some(next) = with_property(head, "occupied", value) {
			world.set_block(bed, next);
		}
		// The foot half is next to the head, opposite the facing.
		let facing = property(head, "facing").unwrap_or("north");
		let (dx, dz) = match facing {
			"north" => (0, 1),
			"south" => (0, -1),
			"west" => (1, 0),
			_ => (-1, 0),
		};
		let foot = BlockPos::new(bed.x + dx, bed.y, bed.z + dz);
		if let Some(state) = world.get_block(foot)
			&& let Some(next) = with_property(state, "occupied", value)
		{
			world.set_block(foot, next);
		}
	}

	fn lie_down(&mut self, ai: &mut Ai, bed: BlockPos) {
		self.sleeping = true;
		Self::set_occupied(ai, bed, true);
		if let Some(st) = state_mut(ai) {
			st.sleeping = true;
		}
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			let (yaw, pitch) = (e.yaw(), e.pitch());
			e.teleport(Vec3::new(bed.x as f64 + 0.5, bed.y as f64 + 0.6875, bed.z as f64 + 0.5), yaw, pitch);
			e.metadata_mut().set(scaffolding_core::entity::meta::index::POSE, MetadataValue::Pose(Pose::Sleeping));
			e.metadata_mut().set(
				scaffolding_core::entity::meta::index::SLEEPING_POSITION,
				MetadataValue::OptionalPosition(PrefixedOptional::new(Some(Position::new(bed.x as i64, bed.y as i64, bed.z as i64)))),
			);
		}
		hold_still(ai);
	}

	fn wake_up(&mut self, ai: &mut Ai) {
		self.sleeping = false;
		wake_up(ai);
	}
}

/// A sleeping villager does not move and other entities do not push it (vanilla
/// `LivingEntity.isImmobile` and `isPushable`).
fn hold_still(ai: &mut Ai) {
	ai.stop_walking();
	if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
		e.set_velocity(Vec3::default());
		if let Some(p) = e.physics_mut() {
			p.pushable = false;
		}
	}
}

/// Wake a sleeping villager: free its bed, stand it up next to the bed, and let other entities
/// push it again. The bed is the one in the sleeping position, so that a villager that was saved
/// while it slept also wakes up correctly. Does nothing if the villager does not sleep.
fn wake_up(ai: &mut Ai) {
	let Some(s) = state(ai) else { return };
	let slept_at = ai.ctx.entities.get(ai.entity).and_then(|e| match e.metadata().get(scaffolding_core::entity::meta::index::SLEEPING_POSITION) {
		Some(MetadataValue::OptionalPosition(p)) => p.value().map(|p| BlockPos::new(p.x() as i32, p.y() as i32, p.z() as i32)),
		_ => None,
	});
	let posed = ai.ctx.entities.get(ai.entity).is_some_and(|e| e.metadata().pose() == Pose::Sleeping);
	if !s.sleeping && !posed && slept_at.is_none() {
		return;
	}
	let bed = slept_at.or_else(|| Sleep::bed(ai));
	if let Some(bed) = bed
		&& is_bed_head(ai, bed)
	{
		Sleep::set_occupied(ai, bed, false);
	}
	if let Some(st) = state_mut(ai) {
		st.sleeping = false;
	}
	let stand = bed.and_then(|b| (0..8).find_map(|i| standable(ai, b.x + [1, -1, 0, 0, 1, -1, 1, -1][i], b.y, b.z + [0, 0, 1, -1, 1, 1, -1, -1][i], 1)));
	if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
		e.metadata_mut().set(scaffolding_core::entity::meta::index::POSE, MetadataValue::Pose(Pose::Standing));
		e.metadata_mut()
			.set(scaffolding_core::entity::meta::index::SLEEPING_POSITION, MetadataValue::OptionalPosition(PrefixedOptional::new(None)));
		if let Some(p) = e.physics_mut() {
			p.pushable = true;
		}
		if let Some(stand) = stand {
			let (yaw, pitch) = (e.yaw(), e.pitch());
			e.teleport(stand, yaw, pitch);
		}
	}
}

impl Goal for Sleep {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK | GoalFlags::JUMP
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		Self::wants(ai) && Self::bed(ai).is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		Self::wants(ai) && Self::bed(ai).is_some() && (self.sleeping || self.ticks < 1200)
	}

	fn start(&mut self, ai: &mut Ai) {
		self.ticks = 0;
		// A villager that was saved while it slept goes on with its sleep.
		self.sleeping = state(ai).is_some_and(|s| s.sleeping);
		if !self.sleeping
			&& let Some(bed) = Self::bed(ai)
		{
			ai.walk_to_new(Vec3::new(bed.x as f64 + 0.5, bed.y as f64, bed.z as f64 + 0.5), 0.5);
		}
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks += 1;
		let Some(bed) = Self::bed(ai) else { return };
		if self.sleeping {
			hold_still(ai);
			return;
		}
		let p = ai.position();
		let (dx, dz) = (bed.x as f64 + 0.5 - p.x, bed.z as f64 + 0.5 - p.z);
		if dx * dx + dz * dz <= 2.25 && (bed.y as f64 - p.y).abs() <= 1.5 {
			ai.stop_walking();
			self.lie_down(ai, bed);
		} else if self.ticks.is_multiple_of(40) || ai.mob.navigator.is_done() {
			ai.walk_to(Vec3::new(bed.x as f64 + 0.5, bed.y as f64, bed.z as f64 + 0.5), 0.5);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.wake_up(ai);
		ai.stop_walking();
	}

	fn is_interruptible(&self) -> bool {
		!self.sleeping
	}
}

/// In the work time, a villager walks to its job site and stays near it (vanilla
/// `WorkAtPoi`). A farmer harvests the ripe crops near it and plants them again (vanilla
/// `HarvestFarmland`).
#[derive(Debug, Clone, Default)]
pub struct Work {
	ticks: u32,
	crop: Option<BlockPos>,
}

impl Work {
	fn site(ai: &Ai) -> Option<(BlockPos, i32)> {
		let s = state(ai)?;
		let site = pos(s.job_site?);
		is_job_site(ai, site, s.profession).then_some((site, s.profession))
	}

	fn ripe(ai: &Ai, at: BlockPos) -> bool {
		ai.ctx.instances.get(ai.instance()).and_then(|w| w.get_block(at)).is_some_and(|s| {
			let age = property(s, "age");
			match block_name(s) {
				Some("minecraft:wheat" | "minecraft:carrots" | "minecraft:potatoes") => age == Some("7"),
				Some("minecraft:beetroots") => age == Some("3"),
				_ => false,
			}
		})
	}
}

impl Goal for Work {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		current_activity(ai) == Activity::Work && Self::site(ai).is_some()
	}

	fn start(&mut self, _ai: &mut Ai) {
		self.ticks = 0;
		self.crop = None;
	}

	fn tick(&mut self, ai: &mut Ai) {
		let Some((site, profession)) = Self::site(ai) else { return };
		self.ticks += 1;
		let p = ai.position();
		if let Some(crop) = self.crop {
			let (dx, dz) = (crop.x as f64 + 0.5 - p.x, crop.z as f64 + 0.5 - p.z);
			if !Self::ripe(ai, crop) {
				self.crop = None;
			} else if dx * dx + dz * dz <= 2.0 {
				// Harvest and plant again (the villager keeps the crop).
				let instance = ai.instance();
				if let Some(world) = ai.ctx.instances.get_mut(instance)
					&& let Some(state) = world.get_block(crop)
					&& let Some(next) = with_property(state, "age", "0")
				{
					world.set_block(crop, next);
				}
				if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
					e.swing(scaffolding_core::Hand::Main);
				}
				// The farmer keeps the crop as food (for breeding and to share).
				if let Some(st) = state_mut(ai) {
					st.food = (st.food + 2).min(64);
				}
				self.crop = None;
			} else if self.ticks.is_multiple_of(20) {
				ai.walk_to(Vec3::new(crop.x as f64 + 0.5, crop.y as f64, crop.z as f64 + 0.5), 0.5);
			}
			return;
		}
		if profession == FARMER && self.ticks.is_multiple_of(40) {
			let near = SeekBlock::find(ai, 6, 1, Self::ripe);
			if let Some(crop) = near {
				self.crop = Some(crop);
				ai.walk_to_new(Vec3::new(crop.x as f64 + 0.5, crop.y as f64, crop.z as f64 + 0.5), 0.5);
				return;
			}
		}
		let (dx, dz) = (site.x as f64 + 0.5 - p.x, site.z as f64 + 0.5 - p.z);
		if dx * dx + dz * dz > 4.0 {
			if ai.mob.navigator.is_done() || self.ticks.is_multiple_of(40) {
				let target = standable(ai, site.x - dx.signum() as i32, site.y, site.z, 2).unwrap_or(Vec3::new(site.x as f64 + 0.5, site.y as f64, site.z as f64 + 0.5));
				ai.walk_to(target, 0.5);
			}
		} else {
			ai.stop_walking();
			ai.look_at(Vec3::new(site.x as f64 + 0.5, site.y as f64 + 0.5, site.z as f64 + 0.5));
			if self.ticks.is_multiple_of(100) {
				super::trading::restock(ai.ctx, ai.entity);
			}
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		ai.stop_walking();
	}
}

/// In the meeting time, a villager walks around near the bell (vanilla `SocializeAtBell`).
#[derive(Debug, Clone, Default)]
pub struct Meet {
	ticks: u32,
}

impl Meet {
	fn bell(ai: &Ai) -> Option<BlockPos> {
		state(ai)?.meeting_point.map(pos).filter(|p| name_at(ai, *p) == Some("minecraft:bell"))
	}
}

impl Goal for Meet {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		current_activity(ai) == Activity::Meet && Self::bell(ai).is_some()
	}

	fn start(&mut self, _ai: &mut Ai) {
		self.ticks = 0;
	}

	fn tick(&mut self, ai: &mut Ai) {
		let Some(bell) = Self::bell(ai) else { return };
		self.ticks += 1;
		if self.ticks.is_multiple_of(100) {
			meet_neighbor(ai);
		}
		if ai.mob.navigator.is_done() && (self.ticks == 1 || ai.random().below(100) == 0) {
			let (dx, dz) = (ai.random().spread(4), ai.random().spread(4));
			if let Some(point) = standable(ai, bell.x + dx, bell.y, bell.z + dz, 3) {
				ai.walk_to_new(point, 0.5);
			}
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		ai.stop_walking();
	}
}

/// The food that makes a villager willing to breed (vanilla: 12).
pub const BREED_FOOD: i32 = 12;

/// A villager at the bell meets the nearest villager within 5 blocks: they share their gossip, a
/// villager with much food gives half of it to one with little, and two willing adults with a
/// free bed near make a baby (vanilla `GossipToEachOther`, `ShareItems` and `VillagerMakeLove`).
fn meet_neighbor(ai: &mut Ai) {
	let Some(me) = state(ai) else { return };
	let p = ai.position();
	let other = ai
		.ctx
		.entities
		.in_instance(ai.instance())
		.filter(|(id, e)| *id != ai.entity && !e.is_dead() && e.get::<MobState>().is_some_and(|s| s.kind == MobKind::Villager && !s.sleeping))
		.map(|(id, e)| (id, (e.position().x - p.x).powi(2) + (e.position().y - p.y).powi(2) + (e.position().z - p.z).powi(2)))
		.filter(|(_, d)| *d <= 25.0)
		.min_by(|a, b| a.1.total_cmp(&b.1))
		.map(|(id, _)| id);
	let Some(other) = other else { return };
	let Some(them) = mob_state(ai.ctx, other).cloned() else { return };
	let mut mine = me.clone();
	let mut theirs = them.clone();
	super::trading::share_gossip(&me, &mut theirs);
	super::trading::share_gossip(&them, &mut mine);
	if mine.food >= 2 * BREED_FOOD && theirs.food < BREED_FOOD {
		let half = mine.food / 2;
		mine.food -= half;
		theirs.food += half;
	}
	let willing = |s: &MobState| !s.is_baby() && s.age == 0 && s.food >= BREED_FOOD;
	let breed = willing(&mine) && willing(&theirs) && free_bed(ai);
	if breed {
		mine.food -= BREED_FOOD;
		theirs.food -= BREED_FOOD;
		mine.age = super::BREED_COOLDOWN;
		theirs.age = super::BREED_COOLDOWN;
	}
	if let Some(st) = state_mut(ai) {
		st.gossips = mine.gossips;
		st.food = mine.food;
		st.age = mine.age;
	}
	if let Some(st) = ai.ctx.entities.get_mut(other).and_then(|e| e.get_mut::<MobState>()) {
		st.gossips = theirs.gossips;
		st.food = theirs.food;
		st.age = theirs.age;
	}
	if breed {
		let instance = ai.instance();
		let baby = super::create_baby(MobKind::Villager, p);
		if let Some(id) = ai.ctx.spawn_entity(instance, baby) {
			for e in [ai.entity, other, id] {
				if let Some(e) = ai.ctx.entities.get_mut(e) {
					e.send_status(scaffolding_core::sandstone::protocol::packets::packet_parts::entity::EntityStatusEnum::Villager12);
				}
			}
		}
	}
}

/// True if a bed head within 16 blocks has no villager (vanilla needs a free bed for a baby).
fn free_bed(ai: &Ai) -> bool {
	let taken = claimed(ai);
	SeekBlock::find(ai, 16, 4, |ai, p| !taken.contains(&[p.x, p.y, p.z]) && is_bed_head(ai, p)).is_some()
}

/// A merchant that trades with a player stands still and looks at the player (vanilla
/// `TradeWithPlayerGoal` and `LookAtTradingPlayerGoal`).
#[derive(Debug, Default)]
pub struct TradeWithPlayer;

impl Goal for TradeWithPlayer {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		super::trading::trading_player(ai.ctx, ai.entity).is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		self.can_start(ai)
	}

	fn tick(&mut self, ai: &mut Ai) {
		ai.stop_walking();
		if let Some(player) = super::trading::trading_player(ai.ctx, ai.entity) {
			ai.look_at_entity(player.into(), 30.0, 30.0);
		}
	}
}

/// The entity is a sleeping villager.
pub fn is_sleeping(ctx: &scaffolding_core::GameContext, entity: EntityId) -> bool {
	mob_state(ctx, entity).is_some_and(|s| s.sleeping)
}
