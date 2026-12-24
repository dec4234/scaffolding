//! Raids, patrols and the omens (vanilla `Raid`, `Raids` and `PatrolSpawner`).
//!
//! - Patrols: each 12000 to 13200 ticks of each instance, in the day, after day 5, with a chance
//!   of 1 in 5, a patrol of pillagers (1 + the difficulty level, some vindicators in hard) comes
//!   24 to 48 blocks from a random player, away from villages. The first one is the captain with
//!   the ominous banner; it walks to a far point and the others follow it.
//! - A captain that dies outside a raid drops an ominous bottle (level 1 to 5). A player who
//!   drinks it gets Bad Omen for 100 minutes.
//! - A player with Bad Omen in a village (a villager with a bed within 32 blocks) gets Raid Omen
//!   in its place for 30 seconds; at the end, a raid starts there.
//! - A raid has 3 waves in easy, 5 in normal and 7 in hard, and one more for an omen level of 2
//!   or more. The raiders of each wave (vanilla `RaiderType`) come about 32 blocks from the
//!   center, with a horn sound, and walk to the center; the first one is a captain. The boss bar
//!   shows the health of the wave. 300 ticks after a wave ends, the next one comes.
//! - A ravager of the wave of the normal wave count (5) carries a pillager; in the waves from the
//!   hard wave count (7), the first ravager carries an evoker and the others a vindicator
//!   (vanilla `Raid.spawnGroup`). The rider is a raider of the wave, and it attacks from its seat.
//! - A witch of a raid throws a potion at a hurt raider near it now and then: healing for a raider
//!   with 4 health or less, else regeneration (vanilla `NearestHealableRaiderTargetGoal`).
//! - The raid is won when the last wave dies: the players of the raid get Hero of the Village
//!   for 40 minutes (the level of the omen). It is lost when no villager is near the center (the
//!   raiders celebrate), and it stops after 48000 ticks. Peaceful has no raids.

use super::illagers::{self, is_raider};
use super::{MobKind, MobState, mob_state};
use crate::effects::{self, Effect, EffectType};
use crate::survival::Difficulty;
use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::ServerTick;
use scaffolding_core::ui::{BossBar, BossBarColor, BossBarId, BossBarStyle, Sound};
use scaffolding_core::{BlockPos, EntityId, GameContext, InstanceId, PlayerId, Vec3};
use std::collections::HashSet;

/// The ticks of Raid Omen before the raid starts: 600.
pub const RAID_OMEN_TICKS: i32 = 600;
/// The ticks of Bad Omen from an ominous bottle: 120000.
pub const BAD_OMEN_TICKS: i32 = 120000;
/// The ticks between two waves: 300.
pub const WAVE_COOLDOWN: u32 = 300;
/// The longest raid: 48000 ticks.
pub const MAX_RAID_TICKS: u64 = 48000;
/// The distance of the raid from its center, for the players and the villagers: 96 blocks.
pub const RAID_RADIUS: f64 = 96.0;

/// The raiders of each wave (vanilla `Raid.RaiderType`; index 0 is not used).
const WAVES: [(MobKind, [u32; 8]); 5] = [
	(MobKind::Vindicator, [0, 0, 2, 0, 1, 4, 2, 5]),
	(MobKind::Evoker, [0, 0, 0, 0, 0, 1, 1, 2]),
	(MobKind::Pillager, [0, 4, 3, 3, 4, 4, 4, 2]),
	(MobKind::Witch, [0, 0, 0, 0, 3, 0, 0, 1]),
	(MobKind::Ravager, [0, 0, 0, 1, 0, 1, 0, 2]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RaidStatus {
	Ongoing,
	Victory,
	Loss,
	Stopped,
}

/// A raid.
#[derive(Debug, Clone)]
pub struct Raid {
	pub id: u32,
	pub instance: InstanceId,
	pub center: BlockPos,
	pub omen_level: u8,
	/// The waves that came, and all waves.
	pub wave: u32,
	pub waves: u32,
	pub raiders: Vec<EntityId>,
	pub status: RaidStatus,
	pub ticks: u64,
	/// The ticks before the next wave, or of the end of a won or lost raid.
	pub cooldown: u32,
	/// The health of all raiders of the wave when it came.
	pub wave_health: f32,
	pub heroes: HashSet<PlayerId>,
	pub bar: Option<BossBarId>,
}

/// The raids, the omens and the patrol timers (a resource).
#[derive(Default)]
pub struct Raids {
	pub raids: Vec<Raid>,
	next_id: u32,
	/// The players with Raid Omen: the tick when it started, the level and the position.
	omens: Vec<(PlayerId, u64, u8, InstanceId, BlockPos)>,
	/// The tick of the next patrol try of each instance.
	patrols: Vec<(InstanceId, u64)>,
}

/// The center of a raid.
pub fn center(ctx: &GameContext, id: u32) -> Option<BlockPos> {
	ctx.resources.get::<Raids>()?.raids.iter().find(|r| r.id == id && r.status == RaidStatus::Ongoing).map(|r| r.center)
}

fn block_of(p: Vec3) -> BlockPos {
	BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32)
}

fn difficulty(ctx: &GameContext) -> Difficulty {
	super::difficulty(ctx)
}

/// The number of waves of a raid (vanilla `Raid.getNumGroups`), without the bonus wave.
pub fn waves_for(difficulty: Difficulty) -> u32 {
	match difficulty {
		Difficulty::Easy => 3,
		Difficulty::Normal => 5,
		Difficulty::Hard => 7,
		_ => 0,
	}
}

/// True if a position is in a village: a villager with a bed within 32 blocks.
pub fn in_village(ctx: &GameContext, instance: InstanceId, at: Vec3) -> bool {
	ctx.entities.in_instance(instance).any(|(_, e)| {
		let q = e.position();
		e.get::<MobState>().is_some_and(|s| s.kind == MobKind::Villager && s.home.is_some()) && (q.x - at.x).powi(2) + (q.z - at.z).powi(2) <= 32.0 * 32.0 && (q.y - at.y).abs() <= 32.0
	})
}

/// The top of the ground at a column near a height, with two free blocks above it.
fn surface(ctx: &GameContext, instance: InstanceId, x: i32, z: i32, near: i32) -> Option<i32> {
	use scaffolding_core::sandstone::protocol::game::world::block_physics::collision_shape;
	let world = ctx.instances.get(instance)?;
	let free = |y: i32| world.get_block(BlockPos::new(x, y, z)).is_some_and(|s| collision_shape(s).is_some_and(|c| c.is_empty()) && !crate::survival::environment::is_water(s));
	for dy in 0..48 {
		for y in [near + dy, near - dy] {
			let below = world.get_block(BlockPos::new(x, y - 1, z));
			if below.is_some_and(|s| collision_shape(s).is_some_and(|c| !c.is_empty())) && free(y) && free(y + 1) {
				return Some(y);
			}
		}
	}
	None
}

// ---------------------------------------------------------------------------------------------
// Omens
// ---------------------------------------------------------------------------------------------

/// A player drank an ominous bottle (from the food code): Bad Omen of its level.
pub fn drink_ominous_bottle(ctx: &mut GameContext, player: PlayerId, amplifier: u8) {
	effects::add_effect(ctx, player, Effect::new(EffectType::BAD_OMEN, BAD_OMEN_TICKS, amplifier.min(4)));
	ctx.play_sound_from(player, &Sound::new("minecraft:item.ominous_bottle.dispose"));
}

fn tick_omens(ctx: &mut GameContext) {
	if !ctx.tick.is_multiple_of(20) {
		// The Raid Omen starts are checked each tick below; Bad Omen each second.
	} else {
		let players: Vec<(PlayerId, InstanceId, Vec3)> = ctx.players.iter().map(|(id, p)| (id, p.instance(), p.position)).collect();
		for (player, instance, at) in players {
			let Some(level) = effects::amplifier(ctx, player, EffectType::BAD_OMEN) else { continue };
			if difficulty(ctx) == Difficulty::Peaceful || !in_village(ctx, instance, at) {
				continue;
			}
			effects::remove_effect(ctx, player, EffectType::BAD_OMEN);
			effects::add_effect(ctx, player, Effect::new(EffectType::RAID_OMEN, RAID_OMEN_TICKS, level));
			let tick = ctx.tick;
			ctx.resources.get_or_insert_with(Raids::default).omens.push((player, tick, level, instance, block_of(at)));
		}
	}
	let tick = ctx.tick;
	let Some(raids) = ctx.resources.get_mut::<Raids>() else { return };
	let (due, wait): (Vec<_>, Vec<_>) = raids.omens.drain(..).partition(|(_, start, ..)| tick >= start + RAID_OMEN_TICKS as u64);
	raids.omens = wait;
	for (player, _, level, instance, at) in due {
		effects::remove_effect(ctx, player, EffectType::RAID_OMEN);
		start_raid(ctx, instance, at, level + 1, Some(player));
	}
}

/// Start a raid at a position with an omen level (1 to 5), or raise the level of a raid that is
/// already near. Returns the raid ID, or `None` in peaceful difficulty.
pub fn start_raid(ctx: &mut GameContext, instance: InstanceId, at: BlockPos, omen_level: u8, player: Option<PlayerId>) -> Option<u32> {
	let base = waves_for(difficulty(ctx));
	if base == 0 {
		return None;
	}
	let raids = ctx.resources.get_or_insert_with(Raids::default);
	if let Some(r) = raids.raids.iter_mut().find(|r| {
		r.instance == instance && r.status == RaidStatus::Ongoing && ((r.center.x - at.x).pow(2) + (r.center.z - at.z).pow(2)) as f64 <= RAID_RADIUS * RAID_RADIUS
	}) {
		r.omen_level = (r.omen_level + omen_level).min(5);
		if r.omen_level > 1 && r.waves == base {
			r.waves += 1;
		}
		return Some(r.id);
	}
	raids.next_id += 1;
	let id = raids.next_id;
	let level = omen_level.clamp(1, 5);
	let raid = Raid {
		id,
		instance,
		center: at,
		omen_level: level,
		wave: 0,
		waves: base + u32::from(level > 1),
		raiders: Vec::new(),
		status: RaidStatus::Ongoing,
		ticks: 0,
		cooldown: WAVE_COOLDOWN,
		wave_health: 0.0,
		heroes: player.into_iter().collect(),
		bar: None,
	};
	raids.raids.push(raid);
	let bar = ctx.boss_bars.add(BossBar::new(scaffolding_core::text::TextComponent::translatable("event.minecraft.raid")).color(BossBarColor::Red).style(BossBarStyle::TenNotches).progress(0.0));
	if let Some(r) = ctx.resources.get_mut::<Raids>().and_then(|r| r.raids.iter_mut().find(|r| r.id == id)) {
		r.bar = Some(bar);
	}
	Some(id)
}

// ---------------------------------------------------------------------------------------------
// Raid ticks
// ---------------------------------------------------------------------------------------------

fn villagers_near(ctx: &GameContext, raid: &Raid) -> usize {
	let c = raid.center;
	ctx.entities
		.in_instance(raid.instance)
		.filter(|(_, e)| {
			let q = e.position();
			!e.is_dead() && e.get::<MobState>().is_some_and(|s| s.kind == MobKind::Villager) && (q.x - c.x as f64).powi(2) + (q.z - c.z as f64).powi(2) <= RAID_RADIUS * RAID_RADIUS
		})
		.count()
}

fn tick_raids(ctx: &mut GameContext) {
	let Some(list) = ctx.resources.get_mut::<Raids>().map(|r| std::mem::take(&mut r.raids)) else { return };
	let mut keep = Vec::new();
	for mut raid in list {
		if tick_raid(ctx, &mut raid) {
			keep.push(raid);
		} else if let Some(bar) = raid.bar {
			ctx.boss_bars.remove(bar);
		}
	}
	if let Some(r) = ctx.resources.get_mut::<Raids>() {
		keep.append(&mut r.raids);
		r.raids = keep;
	}
}

/// One tick of a raid. Returns false when the raid is over.
fn tick_raid(ctx: &mut GameContext, raid: &mut Raid) -> bool {
	raid.ticks += 1;
	let c = Vec3::new(raid.center.x as f64 + 0.5, raid.center.y as f64, raid.center.z as f64 + 0.5);
	// The players near see the bar and take part.
	let near: Vec<PlayerId> = ctx
		.players
		.iter()
		.filter(|(_, p)| p.instance() == raid.instance && (p.position.x - c.x).powi(2) + (p.position.z - c.z).powi(2) <= RAID_RADIUS * RAID_RADIUS)
		.map(|(id, _)| id)
		.collect();
	if let Some(bar) = raid.bar.and_then(|b| ctx.boss_bars.get_mut(b)) {
		bar.clear_viewers();
		for p in &near {
			bar.add_viewer(*p);
		}
	}
	raid.raiders.retain(|id| ctx.entities.get(*id).is_some_and(|e| !e.is_dead()));
	match raid.status {
		RaidStatus::Victory | RaidStatus::Loss => {
			raid.cooldown = raid.cooldown.saturating_sub(1);
			return raid.cooldown > 0;
		}
		RaidStatus::Stopped => return false,
		RaidStatus::Ongoing => {}
	}
	if !near.is_empty() {
		raid.heroes.extend(near.iter().copied());
	}
	if raid.ticks > MAX_RAID_TICKS || difficulty(ctx) == Difficulty::Peaceful {
		raid.status = RaidStatus::Stopped;
		return false;
	}
	if villagers_near(ctx, raid) == 0 {
		raid.status = RaidStatus::Loss;
		raid.cooldown = 600;
		for id in raid.raiders.clone() {
			illagers::set_celebrating(ctx, id, true);
		}
		set_bar(ctx, raid, "event.minecraft.raid.defeat", 0.0);
		return true;
	}
	if raid.raiders.is_empty() {
		if raid.wave >= raid.waves {
			win(ctx, raid);
			return true;
		}
		raid.cooldown = raid.cooldown.saturating_sub(1);
		let progress = 1.0 - raid.cooldown as f32 / WAVE_COOLDOWN as f32;
		set_bar(ctx, raid, "event.minecraft.raid", progress);
		if raid.cooldown == 0 {
			spawn_wave(ctx, raid);
			raid.cooldown = WAVE_COOLDOWN;
		}
		return true;
	}
	let health: f32 = raid.raiders.iter().filter_map(|id| ctx.health(*id)).map(|h| h.current()).sum();
	let progress = if raid.wave_health > 0.0 { (health / raid.wave_health).clamp(0.0, 1.0) } else { 0.0 };
	set_bar(ctx, raid, "event.minecraft.raid", progress);
	true
}

fn set_bar(ctx: &mut GameContext, raid: &Raid, title: &str, progress: f32) {
	if let Some(bar) = raid.bar.and_then(|b| ctx.boss_bars.get_mut(b)) {
		bar.set_title(scaffolding_core::text::TextComponent::translatable(title));
		bar.set_progress(progress);
	}
}

fn win(ctx: &mut GameContext, raid: &mut Raid) {
	raid.status = RaidStatus::Victory;
	raid.cooldown = 600;
	set_bar(ctx, raid, "event.minecraft.raid.victory", 1.0);
	let amplifier = raid.omen_level.saturating_sub(1);
	for player in raid.heroes.clone() {
		if ctx.players.get(player).is_some_and(|p| p.instance() == raid.instance) {
			effects::add_effect(ctx, player, Effect::new(EffectType::HERO_OF_THE_VILLAGE, 48000, amplifier));
		}
	}
}

/// The raiders of a wave (with the vanilla bonus raiders of each difficulty).
pub fn wave_raiders(wave: u32, difficulty: Difficulty, random: &mut Random) -> Vec<MobKind> {
	let index = (wave as usize).clamp(1, 7);
	let mut out = Vec::new();
	for (kind, counts) in WAVES {
		let mut n = counts[index];
		// Vanilla `getPotentialBonusSpawns`.
		n += match (kind, difficulty) {
			(MobKind::Vindicator | MobKind::Pillager, Difficulty::Easy) => random.below(2),
			(MobKind::Vindicator | MobKind::Pillager, Difficulty::Normal) => 1,
			(MobKind::Vindicator | MobKind::Pillager, Difficulty::Hard) => 2,
			(MobKind::Witch, Difficulty::Normal | Difficulty::Hard) if index > 2 && random.below(2) == 0 => 1,
			_ => 0,
		};
		out.extend(std::iter::repeat_n(kind, n as usize));
	}
	out
}

/// The rider of a ravager of a wave (vanilla `Raid.spawnGroup`): a pillager in the wave of the
/// normal wave count (5), and from the wave of the hard wave count (7) an evoker on the first
/// ravager and a vindicator on the others. `index` counts the ravagers of the wave from 0.
pub fn ravager_rider(wave: u32, index: u32) -> Option<MobKind> {
	if wave == waves_for(Difficulty::Normal) {
		Some(MobKind::Pillager)
	} else if wave >= waves_for(Difficulty::Hard) {
		Some(if index == 0 { MobKind::Evoker } else { MobKind::Vindicator })
	} else {
		None
	}
}

fn spawn_wave(ctx: &mut GameContext, raid: &mut Raid) {
	raid.wave += 1;
	let mut random = Random::new(ctx.tick ^ (raid.id as u64) << 20 ^ raid.center.x as u64);
	let kinds = wave_raiders(raid.wave, difficulty(ctx), &mut random);
	// The spawn point: about 32 blocks from the center, on the ground.
	let mut at = None;
	for attempt in 0..20 {
		let angle = random.float() * std::f64::consts::TAU;
		let distance = 32.0 - attempt as f64;
		let x = raid.center.x + (angle.cos() * distance) as i32;
		let z = raid.center.z + (angle.sin() * distance) as i32;
		if let Some(y) = surface(ctx, raid.instance, x, z, raid.center.y) {
			at = Some(Vec3::new(x as f64 + 0.5, y as f64, z as f64 + 0.5));
			break;
		}
	}
	let Some(at) = at else { return };
	let mut health = 0.0;
	let mut ravagers = 0;
	for (i, kind) in kinds.into_iter().enumerate() {
		let p = Vec3::new(at.x + random.spread(2) as f64, at.y, at.z + random.spread(2) as f64);
		let mut e = super::create(kind, p);
		if let Some(s) = e.get_mut::<MobState>() {
			s.raid = Some(raid.id);
			s.persistent = true;
		}
		if i == 0 && kind != MobKind::Witch && kind != MobKind::Ravager {
			illagers::make_captain(&mut e);
		}
		health += e.health().map_or(0.0, |h| h.max());
		let Some(id) = ctx.spawn_entity(raid.instance, e) else { continue };
		raid.raiders.push(id);
		if kind != MobKind::Ravager {
			continue;
		}
		let rider = ravager_rider(raid.wave, ravagers);
		ravagers += 1;
		let Some(rider) = rider else { continue };
		let mut r = super::create(rider, p);
		if let Some(s) = r.get_mut::<MobState>() {
			s.raid = Some(raid.id);
			s.persistent = true;
		}
		health += r.health().map_or(0.0, |h| h.max());
		if let Some(rid) = ctx.spawn_entity(raid.instance, r) {
			raid.raiders.push(rid);
			ctx.mount(id, rid);
		}
	}
	raid.wave_health = health;
	for p in ctx.players.iter().filter(|(_, p)| p.instance() == raid.instance).map(|(id, _)| id).collect::<Vec<_>>() {
		if let Some(pl) = ctx.players.get(p) {
			let pos = pl.position;
			if (pos.x - at.x).powi(2) + (pos.z - at.z).powi(2) <= RAID_RADIUS * RAID_RADIUS {
				// The horn comes from the direction of the raiders.
				let d = ((at.x - pos.x).powi(2) + (at.z - pos.z).powi(2)).sqrt().max(1.0);
				let from = Vec3::new(pos.x + (at.x - pos.x) / d * 13.0, pos.y, pos.z + (at.z - pos.z) / d * 13.0);
				ctx.play_sound(raid.instance, from, &Sound::new("minecraft:event.raid.horn").volume(64.0));
			}
		}
	}
}

// ---------------------------------------------------------------------------------------------
// Patrols
// ---------------------------------------------------------------------------------------------

fn tick_patrols(ctx: &mut GameContext) {
	let tick = ctx.tick;
	let instances: Vec<InstanceId> = ctx.instances.iter().map(|(id, _)| id).collect();
	for instance in instances {
		let raids = ctx.resources.get_or_insert_with(Raids::default);
		let next = match raids.patrols.iter_mut().find(|(i, _)| *i == instance) {
			Some((_, next)) => next,
			None => {
				raids.patrols.push((instance, tick + 12000));
				continue;
			}
		};
		if tick < *next {
			continue;
		}
		let mut random = Random::new(tick ^ 0x5EED);
		*next = tick + 12000 + random.below(1200) as u64;
		try_patrol(ctx, instance, &mut random);
	}
}

/// Try to spawn a patrol near a random player of an instance (vanilla `PatrolSpawner.tick`).
/// Returns the number of patrol members.
pub fn try_patrol(ctx: &mut GameContext, instance: InstanceId, random: &mut Random) -> usize {
	if !super::MobRules::get(ctx).patrols || difficulty(ctx) == Difficulty::Peaceful {
		return 0;
	}
	let Some(world) = ctx.instances.get(instance) else { return 0 };
	if !world.time().is_day() || world.time().day() < 5 || random.below(5) != 0 {
		return 0;
	}
	spawn_patrol(ctx, instance, random)
}

/// Spawn a patrol near a random player of an instance, with no checks of the time. Returns the
/// number of patrol members.
pub fn spawn_patrol(ctx: &mut GameContext, instance: InstanceId, random: &mut Random) -> usize {
	let players: Vec<Vec3> = ctx
		.players
		.in_instance(instance)
		.filter(|p| p.game_mode != scaffolding_core::player::gamemode::GameMode::Spectator)
		.map(|p| p.position)
		.collect();
	if players.is_empty() {
		return 0;
	}
	let at = players[random.below(players.len() as u32) as usize];
	let sign = |r: &mut Random| if r.below(2) == 0 { -1 } else { 1 };
	let x = at.x as i32 + (24 + random.below(24) as i32) * sign(random);
	let z = at.z as i32 + (24 + random.below(24) as i32) * sign(random);
	let Some(y) = surface(ctx, instance, x, z, at.y as i32) else { return 0 };
	let spot = Vec3::new(x as f64 + 0.5, y as f64, z as f64 + 0.5);
	if in_village(ctx, instance, spot) {
		return 0;
	}
	let biome = ctx.instances.get(instance).and_then(|w| w.biome(BlockPos::new(x, y, z))).and_then(scaffolding_core::instance::generator::biome_name).unwrap_or("");
	if biome.contains("mushroom") {
		return 0;
	}
	let level = match difficulty(ctx) {
		Difficulty::Easy => 1,
		Difficulty::Normal => 2,
		_ => 3,
	};
	let count = level + 1;
	let target = [x + random.spread(500), y, z + random.spread(500)];
	let mut made = 0;
	for i in 0..count {
		let kind = if difficulty(ctx) == Difficulty::Hard && i > 0 && random.below(5) == 0 { MobKind::Vindicator } else { MobKind::Pillager };
		let p = Vec3::new(spot.x + random.spread(2) as f64, spot.y, spot.z + random.spread(2) as f64);
		let mut e = super::create(kind, p);
		if let Some(s) = e.get_mut::<MobState>() {
			s.patrolling = true;
		}
		if i == 0 {
			illagers::make_captain(&mut e);
			if let Some(s) = e.get_mut::<MobState>() {
				s.patrol_target = Some(target);
			}
		}
		if ctx.spawn_entity(instance, e).is_some() {
			made += 1;
		}
	}
	made
}

/// The drop of a dead raider: a captain outside a raid drops an ominous bottle (vanilla 26.3).
pub(crate) fn death_drops(state: &MobState, random: &mut Random) -> Option<scaffolding_core::ItemStack> {
	if !state.captain || state.raid.is_some() || !is_raider(state.kind) {
		return None;
	}
	use scaffolding_core::sandstone::protocol::game::player::inventory::components::StructuredComponent;
	use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
	let amplifier = random.below(5) as i32;
	Some(scaffolding_core::ItemStack::of("ominous_bottle")?.with_component(StructuredComponent::OminousBottleAmplifier(VarInt(amplifier))))
}

/// Enable the raids, the omens and the patrols (from `MobsPlugin`).
pub(crate) fn enable(ctx: &mut GameContext) {
	if ctx.resources.get::<Raids>().is_none() {
		ctx.resources.insert(Raids::default());
	}
	ctx.events.on(|ctx, _: &mut ServerTick| {
		tick_omens(ctx);
		tick_raids(ctx);
		tick_patrols(ctx);
	});
}

/// The raid of a raider, if it has one.
pub fn raid_of(ctx: &GameContext, entity: EntityId) -> Option<u32> {
	mob_state(ctx, entity).and_then(|s| s.raid)
}
