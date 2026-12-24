//! Bees, bee nests and beehives (vanilla `Bee`, `BeehiveBlock` and `BeehiveBlockEntity`).
//!
//! - A bee with no hive looks for a bee nest or a beehive with fewer than 3 bees in 20 blocks
//!   each 200 ticks (`MobState::home`).
//! - In the day a bee with no nectar flies to a flower in 5 blocks (the vanilla tag `flowers`) and
//!   pollinates it: after 400 ticks at the flower it has nectar (`MobState::nectar`, the bee flag
//!   `HAS_NECTAR`).
//! - A bee with nectar grows the crops that it flies over (the vanilla `BeeGrowCropGoal`): with a
//!   chance of 1 in 30 in each tick, a crop at it or up to 2 blocks under it gets one age, at most 10 crops
//!   for each nectar.
//! - A bee with nectar, and all bees at night or in rain, go back to the hive and enter it. The
//!   bee leaves the hive after 2400 ticks (with nectar) or 600 ticks (without), in the day and
//!   with no rain, in front of the hive. A bee that had nectar adds 1 to the honey level of the
//!   hive (0 to 5).
//! - Shears on a full hive (honey level 5) drop 3 honeycombs, and a glass bottle fills a honey
//!   bottle. Then the bees come out and attack the player, unless a campfire is under the hive
//!   (5 blocks or less). A player that breaks a hive with bees also makes them angry.
//!
//! The bees in a hive are in memory (`Hives`) and in the `bees` list of the block entity, so they
//! stay with the world. `MobsPlugin` enables all of this.

use super::{MobKind, MobState, create, mob_state};
use crate::random_ticks;
use scaffolding_core::entity::ai::{Ai, Goal, GoalFlags, Random};
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::event::{BlockBreak, Cancellable, PlayerInteractBlock, ServerTick};
use scaffolding_core::instance::block::{block_name, property, with_property};
use scaffolding_core::instance::chunk::BlockEntity;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtList, NbtTag};
use scaffolding_core::ui::{Sound, SoundCategory};
use scaffolding_core::{BlockPos, EntityId, EntityRef, GameContext, InstanceId, ItemStack, PlayerId, Vec3};
use std::collections::HashMap;

/// Byte (`Bee`): 0x02 rolling, 0x04 stung, 0x08 has nectar.
pub const BEE_FLAGS: u8 = 18;
pub const BEE_HAS_STUNG: u8 = 0x04;
pub const BEE_HAS_NECTAR: u8 = 0x08;

/// The most bees in a hive.
pub const MAX_OCCUPANTS: usize = 3;
/// The ticks of pollination at a flower before a bee has nectar.
pub const POLLINATION_TICKS: u32 = 400;
/// The ticks in the hive of a bee with nectar, and without.
pub const HIVE_TICKS_NECTAR: i32 = 2400;
pub const HIVE_TICKS: i32 = 600;
/// The most crops that a bee grows for each nectar.
pub const MAX_CROPS_GROWN: u8 = 10;

fn block_pos(p: Vec3) -> BlockPos {
	BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32)
}

fn short(state: i32) -> &'static str {
	block_name(state).map_or("", |n| n.trim_start_matches("minecraft:"))
}

/// True for a bee nest or a beehive.
pub fn is_hive(state: i32) -> bool {
	matches!(short(state), "beehive" | "bee_nest")
}

/// True for the blocks of the vanilla tag `flowers` (the bee flowers).
pub fn is_flower(state: i32) -> bool {
	matches!(
		short(state),
		"dandelion"
			| "poppy" | "blue_orchid"
			| "allium" | "azure_bluet"
			| "red_tulip" | "orange_tulip"
			| "white_tulip" | "pink_tulip"
			| "oxeye_daisy" | "cornflower"
			| "lily_of_the_valley"
			| "torchflower" | "sunflower"
			| "lilac" | "rose_bush"
			| "peony" | "pitcher_plant"
			| "flowering_azalea_leaves"
			| "flowering_azalea"
			| "mangrove_propagule"
			| "cherry_leaves" | "pink_petals"
			| "chorus_flower" | "spore_blossom"
			| "wildflowers" | "cactus_flower"
			| "closed_eyeblossom"
			| "open_eyeblossom"
			| "wither_rose"
	)
}

/// The next age of a crop for a bee (the vanilla tag `bee_growables`), or `None` if it is fully
/// grown or not a crop.
pub fn grown(state: i32) -> Option<i32> {
	let max = match short(state) {
		"wheat" | "carrots" | "potatoes" | "melon_stem" | "pumpkin_stem" => 7,
		"beetroots" | "sweet_berry_bush" => 3,
		"pitcher_crop" => 4,
		"torchflower_crop" => 1,
		"cave_vines" | "cave_vines_plant" => {
			return (property(state, "berries") == Some("false")).then(|| with_property(state, "berries", "true")).flatten();
		}
		_ => return None,
	};
	let age: i32 = property(state, "age")?.parse().ok()?;
	(age < max).then(|| with_property(state, "age", &(age + 1).to_string())).flatten()
}

// ---------------------------------------------------------------------------------------------
// The bees in the hives
// ---------------------------------------------------------------------------------------------

/// A bee in a hive.
#[derive(Debug, Clone)]
pub struct HiveBee {
	pub state: MobState,
	pub health: f32,
	pub ticks_in_hive: i32,
	pub min_ticks: i32,
}

/// The bees in each hive of each instance (a resource).
#[derive(Default)]
pub struct Hives {
	pub bees: HashMap<(InstanceId, BlockPos), Vec<HiveBee>>,
}

fn read_bees(entity: &BlockEntity) -> Vec<HiveBee> {
	let Some(NbtTag::List(list)) = entity.data.get("bees") else { return Vec::new() };
	list.list
		.iter()
		.filter_map(|tag| {
			let NbtTag::Compound(c) = tag else { return None };
			let ticks = match c.get("ticks_in_hive") {
				Some(NbtTag::Int(t)) => *t,
				_ => 0,
			};
			let min_ticks = match c.get("min_ticks_in_hive") {
				Some(NbtTag::Int(t)) => *t,
				_ => HIVE_TICKS,
			};
			let Some(NbtTag::Compound(data)) = c.get("entity_data") else { return None };
			let state = data
				.get_string("scaffolding_mob")
				.and_then(|json| serde_json::from_str::<MobState>(&json).ok())
				.unwrap_or_else(|| MobState::new(MobKind::Bee));
			let health = match data.get("Health") {
				Some(NbtTag::Float(h)) => *h,
				_ => 10.0,
			};
			Some(HiveBee {
				state,
				health,
				ticks_in_hive: ticks,
				min_ticks,
			})
		})
		.collect()
}

fn write_bees(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, bees: &[HiveBee]) {
	let Some(world) = ctx.instances.get_mut(instance) else { return };
	let Some(mut entity) = world.block_entity(pos).cloned() else { return };
	let mut list = NbtList::new();
	for bee in bees {
		let mut data = NbtCompound::new_no_name();
		data.add("id", "minecraft:bee");
		data.add("Health", bee.health);
		if let Ok(json) = serde_json::to_string(&bee.state) {
			data.add("scaffolding_mob", json);
		}
		let mut c = NbtCompound::new_no_name();
		c.add("entity_data", data);
		c.add("ticks_in_hive", bee.ticks_in_hive);
		c.add("min_ticks_in_hive", bee.min_ticks);
		let _ = list.add(c);
	}
	entity.data.add("bees", list);
	world.set_block_entity(pos, entity);
}

/// The bees in a hive (and a hive with bees that is not in memory yet goes into memory).
pub fn occupants(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos) -> usize {
	load_hive(ctx, instance, pos);
	ctx.resources.get::<Hives>().and_then(|h| h.bees.get(&(instance, pos))).map_or(0, Vec::len)
}

fn load_hive(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos) {
	if ctx.resources.get::<Hives>().is_some_and(|h| h.bees.contains_key(&(instance, pos))) {
		return;
	}
	let bees = ctx.instances.get(instance).and_then(|w| w.block_entity(pos)).map(read_bees).unwrap_or_default();
	if !bees.is_empty() {
		ctx.resources.get_or_insert_with(Hives::default).bees.insert((instance, pos), bees);
	}
}

fn honey_level(state: i32) -> i32 {
	property(state, "honey_level").and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn set_honey_level(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, level: i32) {
	let Some(world) = ctx.instances.get_mut(instance) else { return };
	let Some(state) = world.get_block(pos) else { return };
	let Some(next) = with_property(state, "honey_level", &level.clamp(0, 5).to_string()) else { return };
	let entity = world.block_entity(pos).cloned();
	world.set_block(pos, next);
	if let Some(entity) = entity {
		world.set_block_entity(pos, entity);
	}
}

/// A bee enters a hive: the entity goes away and waits in the hive. Returns false if the hive is
/// full or not there.
pub fn enter_hive(ctx: &mut GameContext, bee: EntityId, instance: InstanceId, pos: BlockPos) -> bool {
	if !ctx.instances.get(instance).and_then(|w| w.get_block(pos)).is_some_and(is_hive) || occupants(ctx, instance, pos) >= MAX_OCCUPANTS {
		return false;
	}
	let Some(e) = ctx.entities.get(bee) else { return false };
	let Some(state) = e.get::<MobState>().cloned() else { return false };
	let health = e.health().map_or(10.0, |h| h.current());
	let min_ticks = if state.nectar {
		HIVE_TICKS_NECTAR
	} else {
		HIVE_TICKS
	};
	let occupant = HiveBee {
		state,
		health,
		ticks_in_hive: 0,
		min_ticks,
	};
	let bees = {
		let hives = ctx.resources.get_or_insert_with(Hives::default);
		let list = hives.bees.entry((instance, pos)).or_default();
		list.push(occupant);
		list.clone()
	};
	write_bees(ctx, instance, pos, &bees);
	ctx.remove_entity(bee);
	let at = Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
	ctx.play_sound(instance, at, &Sound::new("minecraft:block.beehive.enter").category(SoundCategory::Blocks));
	true
}

/// The position in front of a hive where a bee comes out, or `None` if the block in front is not
/// free.
fn exit_point(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> Option<Vec3> {
	let world = ctx.instances.get(instance)?;
	let state = world.get_block(pos)?;
	let (dx, dz) = match property(state, "facing") {
		Some("north") => (0, -1),
		Some("east") => (1, 0),
		Some("west") => (-1, 0),
		_ => (0, 1),
	};
	let front = pos.offset(dx, 0, dz);
	let free = world.get_block(front).is_some_and(|s| scaffolding_core::sandstone::protocol::game::world::block_physics::collision_shape(s).is_some_and(|c| c.is_empty()));
	free.then(|| Vec3::new(front.x as f64 + 0.5, front.y as f64 + 0.15, front.z as f64 + 0.5))
}

/// Release the bees of a hive that can go (or all of them with `all`), with `target` as their
/// target. Returns the released bees.
fn release(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, all: bool, target: Option<PlayerId>) -> Vec<EntityId> {
	let Some(list) = ctx.resources.get::<Hives>().and_then(|h| h.bees.get(&(instance, pos))).cloned() else { return Vec::new() };
	let at = exit_point(ctx, instance, pos);
	let mut keep = Vec::new();
	let mut out = Vec::new();
	let mut honey = 0;
	for mut bee in list {
		let ready = all || bee.ticks_in_hive >= bee.min_ticks;
		let Some(at) = at.filter(|_| ready) else {
			keep.push(bee);
			continue;
		};
		if bee.state.nectar {
			honey += 1;
			bee.state.nectar = false;
			bee.state.crops_grown = 0;
		}
		let mut entity = create(MobKind::Bee, at);
		bee.state.home = Some([pos.x, pos.y, pos.z]);
		bee.state.persistent = true;
		entity.attach(bee.state.clone());
		if let Some(h) = entity.health_mut() {
			h.set(bee.health.max(1.0));
		}
		set_flags_of(&mut entity);
		if let Some(id) = ctx.spawn_entity(instance, entity) {
			if let Some(player) = target
				&& let Some(e) = ctx.entities.get_mut(id)
				&& let Some(ai) = e.ai_mut()
			{
				ai.mob.set_target(Some(EntityRef::Player(player)));
			}
			out.push(id);
		}
	}
	if !out.is_empty() {
		let center = Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
		ctx.play_sound(instance, center, &Sound::new("minecraft:block.beehive.exit").category(SoundCategory::Blocks));
	}
	if honey > 0
		&& let Some(state) = ctx.instances.get(instance).and_then(|w| w.get_block(pos))
	{
		set_honey_level(ctx, instance, pos, honey_level(state) + honey);
	}
	if let Some(hives) = ctx.resources.get_mut::<Hives>() {
		if keep.is_empty() {
			hives.bees.remove(&(instance, pos));
		} else {
			hives.bees.insert((instance, pos), keep.clone());
		}
	}
	if !out.is_empty() {
		write_bees(ctx, instance, pos, &keep);
	}
	out
}

/// One tick of all hives with bees: the time in the hive goes up, and the bees that are ready
/// leave in the day and with no rain.
fn tick_hives(ctx: &mut GameContext) {
	let Some(hives) = ctx.resources.get_mut::<Hives>() else { return };
	let mut ready = Vec::new();
	for ((instance, pos), bees) in hives.bees.iter_mut() {
		for bee in bees.iter_mut() {
			bee.ticks_in_hive += 1;
		}
		if bees.iter().any(|b| b.ticks_in_hive >= b.min_ticks) {
			ready.push((*instance, *pos));
		}
	}
	let mut gone = Vec::new();
	for (instance, pos) in ready {
		let Some(world) = ctx.instances.get(instance) else {
			gone.push((instance, pos));
			continue;
		};
		match world.get_block(pos) {
			// The chunk is not loaded: wait.
			None => continue,
			Some(state) if !is_hive(state) => {
				gone.push((instance, pos));
				continue;
			}
			Some(_) => {}
		}
		let stay = !world.time().is_day() || world.weather().is_raining();
		if !stay {
			release(ctx, instance, pos, false, None);
		}
	}
	if let Some(hives) = ctx.resources.get_mut::<Hives>() {
		for key in gone {
			hives.bees.remove(&key);
		}
	}
}

/// A random tick of a hive: a hive with bees in its block entity goes into memory.
fn hive_random_tick(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, _state: i32, _random: &mut Random) {
	load_hive(ctx, instance, pos);
}

/// True if a campfire is under the hive (5 blocks or less), so that the bees stay calm (vanilla
/// `CampfireBlock.isSmokeyPos`).
fn smoked(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> bool {
	let Some(world) = ctx.instances.get(instance) else { return false };
	(1..=5).any(|dy| world.get_block(pos.offset(0, -dy, 0)).is_some_and(|s| matches!(short(s), "campfire" | "soul_campfire") && property(s, "lit") == Some("true")))
}

/// Shears or a glass bottle on a full hive.
fn harvest(ctx: &mut GameContext, e: &mut PlayerInteractBlock) {
	if !is_hive(e.block) || honey_level(e.block) < 5 {
		return;
	}
	let Some(item) = e.item.as_ref().map(|i| i.name()) else { return };
	let (instance, pos, player, hand) = (e.instance, e.position, e.player, e.hand);
	match item {
		"minecraft:shears" => {
			for _ in 0..3 {
				if let Some(comb) = ItemStack::of("honeycomb") {
					crate::death::spawn_item(ctx, instance, Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 1.0, pos.z as f64 + 0.5), comb, Vec3::new(0.0, 0.1, 0.0));
				}
			}
			ctx.play_sound(instance, Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5), &Sound::new("minecraft:block.beehive.shear"));
		}
		"minecraft:glass_bottle" => {
			super::use_hand_item(ctx, player, hand, ItemStack::of("honey_bottle"));
			ctx.play_sound(instance, Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5), &Sound::new("minecraft:item.bottle.fill"));
		}
		_ => return,
	}
	e.cancel();
	if let Some(p) = ctx.players.get_mut(player) {
		p.swing(hand);
	}
	set_honey_level(ctx, instance, pos, 0);
	if !smoked(ctx, instance, pos) {
		anger_bees(ctx, instance, pos, player);
	}
}

/// The bees of a hive come out and attack a player, and the bees near the hive that live there
/// attack it too (vanilla `BeehiveBlock.angerNearbyBees`).
pub fn anger_bees(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, player: PlayerId) {
	if ctx.players.get(player).is_some_and(|p| matches!(p.game_mode, GameMode::Creative | GameMode::Spectator)) {
		return;
	}
	occupants(ctx, instance, pos);
	release(ctx, instance, pos, true, Some(player));
	let center = Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
	let near: Vec<EntityId> = ctx
		.entities
		.in_instance(instance)
		.filter(|(_, e)| {
			let p = e.position();
			e.get::<MobState>().is_some_and(|s| s.kind == MobKind::Bee && s.home == Some([pos.x, pos.y, pos.z]))
				&& (p.x - center.x).abs() <= 8.0
				&& (p.y - center.y).abs() <= 6.0
				&& (p.z - center.z).abs() <= 8.0
		})
		.map(|(id, _)| id)
		.collect();
	for id in near {
		if let Some(ai) = ctx.entities.get_mut(id).and_then(|e| e.ai_mut()) {
			ai.mob.set_target(Some(EntityRef::Player(player)));
		}
	}
}

/// Enable the hives (from `MobsPlugin`). A second call does nothing.
pub(crate) fn enable(ctx: &mut GameContext) {
	if ctx.resources.get::<Hives>().is_some() {
		return;
	}
	ctx.resources.insert(Hives::default());
	random_ticks::register(ctx, "beehive", hive_random_tick);
	random_ticks::register(ctx, "bee_nest", hive_random_tick);
	ctx.events.on(|ctx, _: &mut ServerTick| tick_hives(ctx));
	ctx.events.listen::<PlayerInteractBlock>().handle(harvest);
	ctx.events.listen::<BlockBreak>().ignore_cancelled().handle(|ctx, e| {
		if is_hive(e.block) {
			anger_bees(ctx, e.instance, e.position, e.player);
			if let Some(h) = ctx.resources.get_mut::<Hives>() {
				h.bees.remove(&(e.instance, e.position));
			}
		}
	});
}

// ---------------------------------------------------------------------------------------------
// The bee
// ---------------------------------------------------------------------------------------------

/// Put the bee flags of the state in the metadata. Other mobs keep their metadata: index 18 has
/// other types on them (for example the Boolean "ignited" of a creeper).
pub fn set_flags_of(entity: &mut scaffolding_core::Entity) {
	let Some(s) = entity.get::<MobState>().filter(|s| s.kind == MobKind::Bee) else { return };
	let mut flags = 0;
	if s.has_stung {
		flags |= BEE_HAS_STUNG;
	}
	if s.nectar {
		flags |= BEE_HAS_NECTAR;
	}
	entity.metadata_mut().set(BEE_FLAGS, MetadataValue::Byte(flags));
}

fn set_nectar(ai: &mut Ai, nectar: bool) {
	if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
		if let Some(s) = e.get_mut::<MobState>() {
			s.nectar = nectar;
			s.crops_grown = 0;
		}
		set_flags_of(e);
	}
}

fn hive_of(ai: &Ai) -> Option<BlockPos> {
	mob_state(ai.ctx, ai.entity).and_then(|s| s.home).map(|[x, y, z]| BlockPos::new(x, y, z))
}

/// True if the bee wants to go home: at night, in rain, or with nectar.
fn wants_hive(ai: &Ai) -> bool {
	let Some(s) = mob_state(ai.ctx, ai.entity) else { return false };
	if s.has_stung || ai.target().is_some() {
		return false;
	}
	let Some(world) = ai.ctx.instances.get(ai.instance()) else { return false };
	s.nectar || !world.time().is_day() || world.weather().is_raining()
}

fn center(pos: BlockPos) -> Vec3 {
	Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5)
}

fn distance_sq(a: Vec3, b: Vec3) -> f64 {
	(a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)
}

/// Vanilla `BeeLocateHiveGoal`: a bee with no hive (or a hive that is gone) looks for the
/// nearest hive with room in 20 blocks, each 200 ticks.
#[derive(Debug, Default)]
pub struct LocateHive {
	cooldown: u32,
}

impl Goal for LocateHive {
	fn flags(&self) -> GoalFlags {
		GoalFlags::NONE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if self.cooldown > 0 {
			self.cooldown -= 1;
			return false;
		}
		self.cooldown = 200;
		let hive_ok = hive_of(ai).is_some_and(|pos| ai.ctx.instances.get(ai.instance()).and_then(|w| w.get_block(pos)).is_some_and(is_hive));
		!hive_ok
	}

	fn can_continue(&mut self, _ai: &mut Ai) -> bool {
		false
	}

	fn start(&mut self, ai: &mut Ai) {
		let instance = ai.instance();
		let at = block_pos(ai.position());
		let mut found: Vec<BlockPos> = Vec::new();
		if let Some(world) = ai.ctx.instances.get(instance) {
			for dx in -20..=20 {
				for dz in -20..=20 {
					for dy in -20..=20 {
						if dx * dx + dy * dy + dz * dz > 400 {
							continue;
						}
						let pos = at.offset(dx, dy, dz);
						if world.get_block(pos).is_some_and(is_hive) {
							found.push(pos);
						}
					}
				}
			}
		}
		found.sort_by_key(|p| (p.x - at.x).pow(2) + (p.y - at.y).pow(2) + (p.z - at.z).pow(2));
		let hive = found.into_iter().find(|pos| occupants(ai.ctx, instance, *pos) < MAX_OCCUPANTS);
		if let Some(s) = ai.ctx.entities.get_mut(ai.entity).and_then(|e| e.get_mut::<MobState>()) {
			s.home = hive.map(|p| [p.x, p.y, p.z]);
		}
	}
}

/// Vanilla `BeeGoToHiveGoal` and `BeeEnterHiveGoal`: a bee that wants to go home flies to its
/// hive and enters it.
#[derive(Debug, Default)]
pub struct GoToHive {
	ticks: u32,
}

impl Goal for GoToHive {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		hive_of(ai).is_some() && wants_hive(ai)
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		self.ticks < 2400 && hive_of(ai).is_some() && wants_hive(ai)
	}

	fn start(&mut self, _ai: &mut Ai) {
		self.ticks = 0;
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks += 1;
		let Some(hive) = hive_of(ai) else { return };
		let instance = ai.instance();
		let target = exit_point(ai.ctx, instance, hive).unwrap_or_else(|| center(hive));
		if distance_sq(ai.position(), target) <= 2.0 * 2.0 || distance_sq(ai.position(), center(hive)) <= 2.0 * 2.0 {
			if !enter_hive(ai.ctx, ai.entity, instance, hive) {
				// A full or broken hive: look for another one.
				if let Some(s) = ai.ctx.entities.get_mut(ai.entity).and_then(|e| e.get_mut::<MobState>()) {
					s.home = None;
				}
			}
			return;
		}
		if ai.mob.navigator.is_done() || self.ticks.is_multiple_of(40) {
			ai.walk_to_new(target, 1.0);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		if ai.ctx.entities.get(ai.entity).is_some() {
			ai.stop_walking();
		}
	}
}

/// Vanilla `BeePollinateGoal`: in the day, a bee with no nectar flies to a flower in 5 blocks and
/// stays at it for 400 ticks, then it has nectar. It gives up after 600 ticks.
#[derive(Debug, Default)]
pub struct Pollinate {
	flower: Option<BlockPos>,
	ticks: u32,
	at_flower: u32,
	cooldown: u32,
}

impl Pollinate {
	fn find_flower(ai: &Ai) -> Option<BlockPos> {
		let world = ai.ctx.instances.get(ai.instance())?;
		let at = block_pos(ai.position());
		let mut best: Option<(i32, BlockPos)> = None;
		for dx in -5..=5 {
			for dy in -5..=5 {
				for dz in -5..=5 {
					let pos = at.offset(dx, dy, dz);
					if world.get_block(pos).is_some_and(is_flower) {
						let d = dx * dx + dy * dy + dz * dz;
						if best.is_none_or(|(b, _)| d < b) {
							best = Some((d, pos));
						}
					}
				}
			}
		}
		best.map(|(_, p)| p)
	}
}

impl Goal for Pollinate {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if self.cooldown > 0 {
			self.cooldown -= 1;
			return false;
		}
		let Some(s) = mob_state(ai.ctx, ai.entity) else { return false };
		if s.nectar || s.has_stung || ai.target().is_some() || wants_hive(ai) || ai.random().below(5) != 0 {
			return false;
		}
		self.flower = Self::find_flower(ai);
		if self.flower.is_none() {
			self.cooldown = 60;
		}
		self.flower.is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		let flower_ok = self.flower.is_some_and(|f| ai.ctx.instances.get(ai.instance()).and_then(|w| w.get_block(f)).is_some_and(is_flower));
		flower_ok && self.ticks < 600 && ai.target().is_none() && mob_state(ai.ctx, ai.entity).is_some_and(|s| !s.nectar)
	}

	fn start(&mut self, _ai: &mut Ai) {
		self.ticks = 0;
		self.at_flower = 0;
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks += 1;
		let Some(flower) = self.flower else { return };
		let hover = Vec3::new(flower.x as f64 + 0.5, flower.y as f64 + 0.6, flower.z as f64 + 0.5);
		if distance_sq(ai.position(), hover) < 1.0 {
			self.at_flower += 1;
			ai.stop_walking();
			if self.at_flower >= POLLINATION_TICKS {
				set_nectar(ai, true);
			}
		} else if ai.mob.navigator.is_done() || self.ticks.is_multiple_of(20) {
			ai.walk_to_new(hover, 1.0);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.flower = None;
		self.cooldown = 20 + ai.random().below(40);
		ai.stop_walking();
	}
}

/// Vanilla `BeeGrowCropGoal`: a bee with nectar grows a crop up to 2 blocks under it (a chance of
/// 1 in 30 in each tick, at most 10 crops for each nectar).
#[derive(Debug, Default)]
pub struct GrowCrop;

impl Goal for GrowCrop {
	fn flags(&self) -> GoalFlags {
		GoalFlags::NONE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		mob_state(ai.ctx, ai.entity).is_some_and(|s| s.nectar && s.crops_grown < MAX_CROPS_GROWN) && ai.random().below(30) == 0
	}

	fn can_continue(&mut self, _ai: &mut Ai) -> bool {
		false
	}

	fn start(&mut self, ai: &mut Ai) {
		let at = block_pos(ai.position());
		let instance = ai.instance();
		for dy in 0..=2 {
			let pos = at.offset(0, -dy, 0);
			let Some(state) = ai.ctx.instances.get(instance).and_then(|w| w.get_block(pos)) else { return };
			if let Some(next) = grown(state) {
				if let Some(world) = ai.ctx.instances.get_mut(instance) {
					world.set_block(pos, next);
				}
				if let Some(s) = ai.ctx.entities.get_mut(ai.entity).and_then(|e| e.get_mut::<MobState>()) {
					s.crops_grown += 1;
				}
				return;
			}
		}
	}
}
