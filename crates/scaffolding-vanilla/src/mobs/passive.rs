//! The vanilla goals of the passive and neutral mobs (milestone 15): pets, farm animals, wild
//! animals, flying mobs and amphibians. The golems are in `golem`, the villager and the
//! wandering trader in `villager`.
//!
//! | Mob | Goals |
//! |---|---|
//! | Mooshroom | the cow goals; a bowl gives mushroom stew, shears make it a cow (5 red mushrooms) |
//! | Rabbit | float, panic, breed, tempt (carrots, golden carrots, dandelions), avoid players, wolves and monsters, eat carrot crops, stroll; it hops |
//! | Horse, donkey, mule | float, panic, tempt (golden carrots and apples), follow the parent, stroll, look; food heals them and makes babies grow |
//! | Llama, trader llama | float, spit at wolves and attackers, panic, tempt (hay bales), follow the parent, stroll, look |
//! | Goat | float, panic, breed, tempt (wheat), follow the parent, ram other mobs and players now and then, stroll; a bucket gives milk |
//! | Wolf | float, sit, avoid llamas, leap and bite (4), follow the owner, breed (tame), beg, stroll; targets: the attacker of the owner, the target of the owner, its attacker (alerts the pack); a wild wolf hunts sheep, rabbits, foxes and baby turtles, all wolves hunt skeletons |
//! | Cat, ocelot | float, panic, sit, tempt (raw cod and salmon), follow the owner, leap and attack (3), breed, stroll; a wild cat and an untrusting ocelot avoid players; they hunt rabbits, chickens (ocelot) and baby turtles |
//! | Fox | float, panic, breed (berries), avoid players, wolves and polar bears, hunt chickens, rabbits and fish at night (2), sleep in the shade in the day, eat sweet berries from bushes, stroll |
//! | Polar bear | float, attack (6, it stands up), panic (babies), follow the parent, stroll; targets: its attacker (alerts others), players near its cubs, foxes |
//! | Panda | float, panic, breed, tempt (bamboo), avoid monsters, follow the parent, stroll; its attacker |
//! | Turtle | panic, breed (seagrass), tempt (seagrass), go home to lay eggs on sand, stroll |
//! | Bat | flies to random points, hangs from a ceiling and wakes up when a player comes near |
//! | Parrot | panic, float, sit, follow the owner, fly around; seeds tame it, a cookie kills it |
//! | Bee | flies around flowers, breed and tempt (flowers), follow the parent; it stings an attacker (2 and poison; the hive mates join) and dies some time after |
//! | Armadillo | panic, breed and tempt (spider eyes), follow the parent, stroll; it rolls up near a threat and drops a scute now and then |
//! | Camel | panic, breed and tempt (cactus), follow the parent, stroll |
//! | Frog | breed and tempt (slime balls), eat small slimes and magma cubes, stroll; it lays eggs in water |
//! | Tadpole | the fish goals; it becomes a frog after 24000 ticks |
//! | Axolotl | breed and tempt (tropical fish buckets), hunt fish, squid and drowned in water, play dead, follow the parent, stroll; it dries out on land |
//! | Sniffer | panic, breed and tempt (torchflower seeds), follow the parent, dig up seeds, stroll |
//! | Strider | panic, breed and tempt (warped fungus), follow the parent, go to lava, stroll |
//!
//! Turtle eggs, frogspawn and sniffer eggs are blocks that hatch later (see `eggs`).

use super::goals::{Breed, Float, FollowParent, LeapAtTarget, Panic, Tempt, scale_damage};
use super::{MobKind, MobState, difficulty, is_day, mob_state};
use crate::effects::{Effect, EffectType, add_effect};
use crate::survival::environment::is_water;
use scaffolding_core::entity::NavMode;
use scaffolding_core::entity::ai::goals::{ATTACK_REACH, standable};
use scaffolding_core::entity::ai::{
	Ai, AiBehavior, Flee, Goal, GoalFlags, HurtByTarget, LookAtPlayer, NearestAttackableTarget, RandomLookAround, RandomStroll, RangedAttack, TargetFilter, bounding_box, is_attackable, knockback,
	yaw_of,
};
use scaffolding_core::entity::damage::DamageSource;
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::entity::physics::Aabb;
use scaffolding_core::event::TargetReason;
use scaffolding_core::instance::block::{block_name, property, with_property};
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::game::entity::{ArmadilloState, SnifferState};
use scaffolding_core::sandstone::protocol::game::entity::Pose;

use scaffolding_core::sandstone::protocol::game::world::block_physics::collision_shape;
use scaffolding_core::sandstone::protocol::packets::packet_parts::entity::EntityStatusEnum;
use scaffolding_core::sandstone::protocol::serialization::serializer_types::PrefixedOptional;
use scaffolding_core::ui::{Sound, SoundCategory};
use scaffolding_core::{BlockPos, EntityId, EntityRef, EntityType, GameContext, Hand, ItemStack, PlayerId, Vec3};
use std::collections::HashMap;
use uuid::Uuid;

/// The metadata indexes of the passive mob classes (Java Edition 26.3).
pub mod meta {
	/// Byte (`TamableAnimal`): 0x01 sitting, 0x04 tamed.
	pub const TAME_FLAGS: u8 = 18;
	/// Optional living entity reference (`TamableAnimal`): the owner.
	pub const TAME_OWNER: u8 = 19;
	/// Boolean (`Ocelot`): trusts players.
	pub const OCELOT_TRUSTING: u8 = 18;
	/// Byte (`Fox`): 0x01 sitting, 0x20 sleeping.
	pub const FOX_FLAGS: u8 = 19;
	/// Boolean (`PolarBear`): standing.
	pub const POLAR_BEAR_STANDING: u8 = 18;
	/// Byte (`Bat`): 0x01 hanging.
	pub const BAT_FLAGS: u8 = 16;
	/// Armadillo state (`Armadillo`).
	pub const ARMADILLO_STATE: u8 = 18;
	/// Boolean (`Axolotl`): plays dead.
	pub const AXOLOTL_PLAYING_DEAD: u8 = 19;
	/// Sniffer state (`Sniffer`).
	pub const SNIFFER_STATE: u8 = 18;
	/// VarInt (`Sniffer`): the tick of the sniffer when the seed drops (dig particles).
	pub const SNIFFER_DROP_SEED_AT_TICK: u8 = 19;
}

pub const SITTING: u8 = 0x01;
pub const TAMED: u8 = 0x04;
/// The fox flag "sleeping".
pub const FOX_SLEEPING: u8 = 0x20;

fn block_pos(p: Vec3) -> BlockPos {
	BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32)
}

fn state(ai: &Ai) -> Option<MobState> {
	mob_state(ai.ctx, ai.entity).cloned()
}

fn state_mut<'a>(ai: &'a mut Ai) -> Option<&'a mut MobState> {
	ai.ctx.entities.get_mut(ai.entity)?.get_mut::<MobState>()
}

fn set_meta(ctx: &mut GameContext, entity: EntityId, index: u8, value: MetadataValue) {
	if let Some(e) = ctx.entities.get_mut(entity) {
		e.metadata_mut().set(index, value);
	}
}

fn types(names: &[&str]) -> Vec<EntityType> {
	names.iter().filter_map(|n| EntityType::from_name(n)).collect()
}

fn block_at(ai: &Ai, pos: BlockPos) -> Option<i32> {
	ai.ctx.instances.get(ai.instance())?.get_block(pos)
}

fn name_at(ai: &Ai, pos: BlockPos) -> Option<&'static str> {
	block_at(ai, pos).and_then(block_name)
}

fn is_air(ai: &Ai, pos: BlockPos) -> bool {
	name_at(ai, pos).is_some_and(|n| n.ends_with(":air"))
}

/// True if the block has a full top face (a mob can stand on it, a bat can hang from it).
pub(crate) fn is_solid(state: i32) -> bool {
	collision_shape(state).is_some_and(|s| s.iter().any(|b| b[0] <= 0.0 && b[2] <= 0.0 && b[3] >= 1.0 && b[5] >= 1.0 && b[4] >= 1.0))
}

/// The player with this UUID, if it is online.
pub fn player_by_uuid(ctx: &GameContext, uuid: Uuid) -> Option<PlayerId> {
	ctx.players.iter().find(|(_, p)| p.uuid == uuid).map(|(id, _)| id)
}

/// The owner of a tame mob, if it is online.
pub fn owner(ctx: &GameContext, entity: EntityId) -> Option<PlayerId> {
	mob_state(ctx, entity).and_then(|s| s.owner).and_then(|uuid| player_by_uuid(ctx, uuid))
}

fn tamed(ai: &Ai) -> bool {
	mob_state(ai.ctx, ai.entity).is_some_and(|s| s.owner.is_some())
}

fn hurt_recently(ctx: &GameContext, entity: EntityId, ticks: u64) -> bool {
	ctx.health(entity).and_then(|h| h.last_attacker()).is_some_and(|(_, tick)| ctx.tick.saturating_sub(tick) < ticks)
}

fn play(ai: &mut Ai, sound: &str, volume: f32) {
	let pitch = 0.8 + ai.random().float() as f32 * 0.4;
	ai.ctx.play_sound_from(ai.entity, &Sound::new(sound).category(SoundCategory::Neutral).volume(volume).pitch(pitch));
}

pub(crate) fn drop_item(ctx: &mut GameContext, entity: EntityId, item: &str, count: i32) {
	let Some(e) = ctx.entities.get(entity) else { return };
	let (instance, p) = (e.instance(), e.position());
	if let Some(stack) = ItemStack::of(item).map(|s| s.with_count(count)) {
		crate::death::spawn_item(ctx, instance, Vec3::new(p.x, p.y + 0.5, p.z), stack, Vec3::new(0.0, 0.2, 0.0));
	}
}

// ---------------------------------------------------------------------------------------------
// The data of each kind
// ---------------------------------------------------------------------------------------------

/// The food of the passive mobs of this module: the items that tempt them and that they eat
/// for the love mode (or, for the horses, to heal and grow).
pub fn food(kind: MobKind) -> &'static [&'static str] {
	match kind {
		MobKind::Mooshroom | MobKind::Goat => &["minecraft:wheat"],
		MobKind::Rabbit => &["minecraft:carrot", "minecraft:golden_carrot", "minecraft:dandelion"],
		MobKind::Horse | MobKind::Donkey | MobKind::Mule => &[
			"minecraft:golden_carrot",
			"minecraft:golden_apple",
			"minecraft:enchanted_golden_apple",
			"minecraft:wheat",
			"minecraft:sugar",
			"minecraft:apple",
			"minecraft:hay_block",
		],
		MobKind::Llama | MobKind::TraderLlama => &["minecraft:hay_block", "minecraft:wheat"],
		MobKind::Wolf => &[
			"minecraft:beef",
			"minecraft:cooked_beef",
			"minecraft:porkchop",
			"minecraft:cooked_porkchop",
			"minecraft:chicken",
			"minecraft:cooked_chicken",
			"minecraft:mutton",
			"minecraft:cooked_mutton",
			"minecraft:rabbit",
			"minecraft:cooked_rabbit",
			"minecraft:rotten_flesh",
		],
		MobKind::Cat | MobKind::Ocelot => &["minecraft:cod", "minecraft:salmon"],
		MobKind::Fox => &["minecraft:sweet_berries", "minecraft:glow_berries"],
		MobKind::Panda => &["minecraft:bamboo"],
		MobKind::Turtle => &["minecraft:seagrass"],
		MobKind::Parrot => &[
			"minecraft:wheat_seeds",
			"minecraft:melon_seeds",
			"minecraft:pumpkin_seeds",
			"minecraft:beetroot_seeds",
			"minecraft:torchflower_seeds",
			"minecraft:pitcher_pod",
		],
		MobKind::Bee => &[
			"minecraft:dandelion",
			"minecraft:poppy",
			"minecraft:blue_orchid",
			"minecraft:allium",
			"minecraft:azure_bluet",
			"minecraft:red_tulip",
			"minecraft:orange_tulip",
			"minecraft:white_tulip",
			"minecraft:pink_tulip",
			"minecraft:oxeye_daisy",
			"minecraft:cornflower",
			"minecraft:lily_of_the_valley",
			"minecraft:sunflower",
			"minecraft:lilac",
			"minecraft:rose_bush",
			"minecraft:peony",
			"minecraft:torchflower",
			"minecraft:pitcher_plant",
		],
		MobKind::Armadillo => &["minecraft:spider_eye"],
		MobKind::Camel => &["minecraft:cactus"],
		MobKind::Frog | MobKind::Tadpole => &["minecraft:slime_ball"],
		MobKind::Axolotl => &["minecraft:tropical_fish_bucket"],
		MobKind::Sniffer => &["minecraft:torchflower_seeds"],
		MobKind::Strider => &["minecraft:warped_fungus"],
		_ => &[],
	}
}

/// True if the mob goes into love mode from its food. Tame-only breeders (wolves, cats,
/// parrots) need an owner; horses, llamas and camels need taming (not yet), and the mule, the
/// tadpole and the parrot do not breed.
pub fn breeds(kind: MobKind, s: &MobState) -> bool {
	match kind {
		MobKind::Wolf | MobKind::Cat => s.owner.is_some(),
		MobKind::Ocelot => s.trusting,
		// Tame horses, donkeys and llamas breed (`horses`); mules do not.
		MobKind::Horse | MobKind::Donkey | MobKind::Llama | MobKind::TraderLlama => s.owner.is_some(),
		MobKind::Mule | MobKind::Tadpole | MobKind::Parrot => false,
		_ => !kind.food().is_empty(),
	}
}

/// The items that tame a mob, and the chance of each try.
fn taming(kind: MobKind) -> Option<(&'static [&'static str], u32)> {
	match kind {
		MobKind::Wolf => Some((&["minecraft:bone"], 3)),
		MobKind::Cat => Some((&["minecraft:cod", "minecraft:salmon"], 3)),
		MobKind::Ocelot => Some((&["minecraft:cod", "minecraft:salmon"], 3)),
		MobKind::Parrot => Some((food(MobKind::Parrot), 10)),
		_ => None,
	}
}

/// The vanilla movement speed of the mobs that have a different value in the core table.
pub fn movement_speed(kind: MobKind) -> Option<f64> {
	match kind {
		MobKind::Frog => Some(0.1),
		MobKind::Axolotl => Some(0.1),
		MobKind::Bee => Some(0.3),
		MobKind::Bat => Some(0.3),
		MobKind::Parrot => Some(0.2),
		MobKind::Sniffer => Some(0.1),
		MobKind::Camel => Some(0.09),
		MobKind::Strider => Some(0.175),
		MobKind::Goat => Some(0.2),
		MobKind::Tadpole => Some(1.0),
		_ => None,
	}
}

const MONSTERS: &[&str] = &[
	"zombie",
	"husk",
	"drowned",
	"zombie_villager",
	"skeleton",
	"stray",
	"bogged",
	"creeper",
	"spider",
	"cave_spider",
	"witch",
	"enderman",
	"pillager",
	"vindicator",
	"evoker",
	"ravager",
	"slime",
	"silverfish",
	"phantom",
];

const SKELETONS: &[&str] = &["skeleton", "stray", "wither_skeleton", "bogged"];

/// The goals of a passive kind of this module (see the module documentation).
pub(crate) fn goals(kind: MobKind, ai: AiBehavior) -> AiBehavior {
	let tempt = |speed: f64| Tempt::new(speed, food(kind));
	match kind {
		MobKind::Mooshroom => ai
			.goal(0, Float)
			.goal(1, Panic::new(2.0))
			.goal(2, Breed::new(1.0))
			.goal(3, tempt(1.25))
			.goal(4, FollowParent::new(1.25))
			.goal(5, RandomStroll::new(1.0))
			.goal(6, LookAtPlayer::new(6.0))
			.goal(7, RandomLookAround::new()),
		MobKind::Rabbit => ai
			.goal(1, Float)
			.goal(1, Panic::new(2.2))
			.goal(2, Breed::new(0.8))
			.goal(3, tempt(1.0))
			.goal(4, Flee::new(TargetFilter::players(), 8.0, 2.2, 2.2))
			.goal(4, Flee::new(TargetFilter::types(types(&["wolf"])), 10.0, 2.2, 2.2))
			.goal(4, Flee::new(TargetFilter::types(types(MONSTERS)), 4.0, 2.2, 2.2))
			.goal(5, SeekBlock::new(1.0, 16, 1, raid_garden_ok, ripe_carrots, eat_carrots).with_reach(1.0))
			.goal(6, RandomStroll::new(0.6))
			.goal(11, LookAtPlayer::new(10.0)),
		MobKind::Horse | MobKind::Donkey | MobKind::Mule => ai
			.goal(0, Float)
			.goal(1, Panic::new(1.2))
			.goal(2, Breed::new(1.0))
			.goal(3, Tempt::new(1.25, &["minecraft:golden_carrot", "minecraft:golden_apple", "minecraft:enchanted_golden_apple"]))
			.goal(4, FollowParent::new(1.0))
			.goal(6, RandomStroll::new(0.7))
			.goal(7, LookAtPlayer::new(6.0))
			.goal(8, RandomLookAround::new()),
		MobKind::Llama | MobKind::TraderLlama => ai
			.goal(0, Float)
			.goal(3, RangedAttack::new(1.25, 40, 20.0, spit))
			.goal(3, Panic::new(1.2))
			.goal(4, Breed::new(1.0))
			.goal(5, Tempt::new(1.25, &["minecraft:hay_block"]))
			.goal(6, FollowParent::new(1.0))
			.goal(7, RandomStroll::new(0.7))
			.goal(8, LookAtPlayer::new(6.0))
			.goal(9, RandomLookAround::new())
			.target_goal(1, HurtByTarget::new())
			.target_goal(2, NearestAttackableTarget::new(TargetFilter::types(types(&["wolf"])).with(|ctx, t| !is_tame(ctx, t)), 16.0)),
		MobKind::Goat => ai
			.goal(0, Float)
			.goal(1, Panic::new(2.0))
			.goal(2, Breed::new(1.0))
			.goal(3, tempt(1.25))
			.goal(4, FollowParent::new(1.25))
			.goal(5, Ram::new())
			.goal(6, RandomStroll::new(1.0))
			.goal(7, LookAtPlayer::new(6.0))
			.goal(8, RandomLookAround::new()),
		MobKind::Wolf => ai
			.goal(1, Float)
			.goal(1, Panic::new(1.5).only_on_fire())
			.goal(2, Sit)
			.goal(3, Flee::new(TargetFilter::types(types(&["llama", "trader_llama"])), 24.0, 1.5, 1.5))
			.goal(4, LeapAtTarget::new(0.4))
			.goal(5, Melee::new(1.0, |_, _| 4.0))
			.goal(6, FollowOwner::new(1.0, 10.0, 2.0))
			.goal(7, Breed::new(1.0))
			.goal(8, RandomStroll::new(1.0))
			.goal(9, Beg::new(8.0))
			.goal(10, LookAtPlayer::new(8.0))
			.goal(10, RandomLookAround::new())
			.target_goal(1, OwnerHurtByTarget::default())
			.target_goal(2, OwnerHurtTarget::default())
			.target_goal(3, HurtByTarget::new().alerting_others())
			.target_goal(
				5,
				Wild(NearestAttackableTarget::new(TargetFilter::types(types(&["sheep", "rabbit", "fox"])), 16.0).with_must_see(false)),
			)
			.target_goal(
				6,
				Wild(NearestAttackableTarget::new(TargetFilter::types(types(&["turtle"])).with(is_baby_target), 16.0).with_must_see(false)),
			)
			.target_goal(7, NearestAttackableTarget::new(TargetFilter::types(types(SKELETONS)), 16.0)),
		MobKind::Cat => ai
			.goal(1, Float)
			.goal(1, Panic::new(1.5))
			.goal(2, Sit)
			.goal(3, Wild(Flee::new(TargetFilter::players(), 16.0, 0.8, 1.33)))
			.goal(4, tempt(0.6))
			.goal(6, FollowOwner::new(1.0, 10.0, 5.0))
			.goal(8, LeapAtTarget::new(0.3))
			.goal(9, Melee::new(0.8, |_, _| 3.0))
			.goal(10, Breed::new(0.8))
			.goal(11, RandomStroll::new(0.8))
			.goal(12, LookAtPlayer::new(10.0))
			.target_goal(1, Wild(NearestAttackableTarget::new(TargetFilter::types(types(&["rabbit"])), 16.0).with_must_see(false)))
			.target_goal(
				1,
				Wild(NearestAttackableTarget::new(TargetFilter::types(types(&["turtle"])).with(is_baby_target), 16.0).with_must_see(false)),
			),
		MobKind::Ocelot => ai
			.goal(1, Float)
			.goal(2, tempt(0.6))
			.goal(2, Untrusting(Flee::new(TargetFilter::players(), 16.0, 0.8, 1.33)))
			.goal(3, LeapAtTarget::new(0.3))
			.goal(4, Melee::new(0.8, |_, _| 3.0))
			.goal(5, Breed::new(0.8))
			.goal(6, RandomStroll::new(0.8))
			.goal(7, LookAtPlayer::new(10.0))
			.target_goal(1, NearestAttackableTarget::new(TargetFilter::types(types(&["chicken"])), 16.0).with_must_see(false))
			.target_goal(1, NearestAttackableTarget::new(TargetFilter::types(types(&["turtle"])).with(is_baby_target), 16.0).with_must_see(false)),
		MobKind::Fox => ai
			.goal(0, Float)
			.goal(2, Panic::new(2.2))
			.goal(3, Breed::new(1.0))
			.goal(
				4,
				Flee::new(
					TargetFilter::players().with(|ctx, t| matches!(t, EntityRef::Player(p) if ctx.players.get(p).is_some_and(|p| !p.is_sneaking()))),
					16.0,
					1.6,
					1.4,
				),
			)
			.goal(4, Flee::new(TargetFilter::types(types(&["wolf", "polar_bear"])).with(|ctx, t| !is_tame(ctx, t)), 8.0, 1.6, 1.4))
			.goal(6, LeapAtTarget::new(0.4))
			.goal(7, Melee::new(1.2, |_, _| 2.0))
			.goal(7, FoxSleep::default())
			.goal(8, FollowParent::new(1.25))
			.goal(
				10,
				SeekBlock::new(1.2, 12, 1, |ai| !fox_sleeping(ai) && ai.random().below(40) == 0, ripe_berries, eat_berries).with_reach(1.5),
			)
			.goal(11, RandomStroll::new(1.0))
			.goal(12, LookAtPlayer::new(24.0))
			.target_goal(3, AtNight(NearestAttackableTarget::new(TargetFilter::types(types(&["chicken", "rabbit"])), 16.0).with_must_see(false)))
			.target_goal(
				4,
				AtNight(NearestAttackableTarget::new(TargetFilter::types(types(&["turtle"])).with(is_baby_target), 16.0).with_must_see(false)),
			)
			.target_goal(
				5,
				AtNight(NearestAttackableTarget::new(TargetFilter::types(types(&["cod", "salmon", "tropical_fish", "pufferfish"])), 16.0).with_interval(20)),
			),
		MobKind::PolarBear => ai
			.goal(0, Float)
			.goal(
				1,
				Melee::new(1.25, |_, _| 6.0).with_hit(|ai, _| set_meta(ai.ctx, ai.entity, meta::POLAR_BEAR_STANDING, MetadataValue::Boolean(true))),
			)
			.goal(1, BabyOnly(Panic::new(2.0)))
			.goal(4, FollowParent::new(1.25))
			.goal(5, RandomStroll::new(1.0))
			.goal(6, LookAtPlayer::new(6.0))
			.goal(7, RandomLookAround::new())
			.target_goal(1, HurtByTarget::new().alerting_others())
			.target_goal(2, AdultOnly(NearestAttackableTarget::new(TargetFilter::players().with(near_polar_cub), 20.0)))
			.target_goal(3, AdultOnly(NearestAttackableTarget::new(TargetFilter::types(types(&["fox"])), 16.0))),
		// The panic and the attack come from the genes (`variants::configure`).
		MobKind::Panda => ai
			.goal(0, Float)
			.goal(2, Breed::new(1.0))
			.goal(4, Tempt::new(1.0, &["minecraft:bamboo", "minecraft:cake"]))
			.goal(6, Flee::new(TargetFilter::types(types(MONSTERS)), 4.0, 2.0, 2.0))
			.goal(9, LookAtPlayer::new(6.0))
			.goal(10, RandomLookAround::new())
			.goal(13, FollowParent::new(1.25))
			.goal(14, RandomStroll::new(1.0)),
		MobKind::Turtle => ai
			.goal(0, Panic::new(1.2))
			.goal(1, Breed::new(1.0))
			.goal(1, SeekBlock::new(1.0, 8, 2, turtle_wants_to_lay, turtle_nest, lay_turtle_eggs).with_reach(1.5))
			.goal(2, tempt(1.1))
			.goal(4, GoHome::new(1.0))
			.goal(9, RandomStroll::new(1.0).with_interval(100))
			.goal(8, LookAtPlayer::new(8.0)),
		MobKind::Bat => ai.goal(1, BatFlight::default()),
		MobKind::Parrot => ai
			.goal(0, Panic::new(1.25))
			.goal(0, Float)
			.goal(1, LookAtPlayer::new(8.0))
			.goal(2, Sit)
			.goal(2, FollowOwner::new(1.0, 5.0, 1.0))
			.goal(2, RandomStroll::new(1.0).with_interval(60)),
		MobKind::Bee => ai
			.goal(0, Melee::new(1.4, |_, _| 2.0).with_hit(sting).with_must_not_have_stung())
			.goal(1, super::bees::GoToHive::default())
			.goal(2, Breed::new(1.0))
			.goal(3, tempt(1.25))
			.goal(4, super::bees::Pollinate::default())
			.goal(5, FollowParent::new(1.25))
			.goal(5, super::bees::LocateHive::default())
			.goal(7, super::bees::GrowCrop)
			.goal(8, RandomStroll::new(1.0).with_interval(40))
			.goal(9, Float)
			.target_goal(1, HurtByTarget::new().alerting_others()),
		MobKind::Armadillo => ai
			.goal(0, Float)
			.goal(1, Panic::new(2.0))
			.goal(2, Breed::new(1.0))
			.goal(3, tempt(1.25))
			.goal(4, FollowParent::new(1.25))
			.goal(5, RandomStroll::new(1.0))
			.goal(6, LookAtPlayer::new(6.0))
			.goal(7, RandomLookAround::new()),
		MobKind::Camel => ai
			.goal(0, Float)
			.goal(1, Panic::new(4.0))
			.goal(2, Breed::new(1.0))
			.goal(3, tempt(2.5))
			.goal(4, FollowParent::new(2.5))
			.goal(5, RandomStroll::new(2.0))
			.goal(6, LookAtPlayer::new(6.0))
			.goal(7, RandomLookAround::new()),
		MobKind::Frog => ai
			.goal(0, Float)
			.goal(1, Panic::new(2.0))
			.goal(2, Breed::new(1.0))
			.goal(2, SeekBlock::new(1.0, 8, 2, |ai| state(ai).is_some_and(|s| s.has_egg), frogspawn_spot, lay_frog_eggs).with_reach(1.5))
			.goal(3, tempt(1.25))
			.goal(4, Melee::new(1.25, |_, _| 0.0).with_hit(frog_eat))
			.goal(5, RandomStroll::new(1.0))
			.goal(6, LookAtPlayer::new(6.0))
			.target_goal(1, NearestAttackableTarget::new(TargetFilter::types(types(&["slime", "magma_cube"])).with(small_slime), 10.0)),
		MobKind::Tadpole => ai.goal(0, Panic::new(1.25)).goal(2, tempt(1.25)).goal(4, RandomStroll::new(1.0).with_interval(40)),
		MobKind::Axolotl => ai
			.goal(0, Float)
			.goal(1, Breed::new(1.0))
			.goal(2, tempt(1.1))
			.goal(3, InWater(Melee::new(1.0, |_, _| 2.0)))
			.goal(4, FollowParent::new(1.1))
			.goal(5, RandomStroll::new(1.0))
			.goal(6, LookAtPlayer::new(6.0))
			.target_goal(
				1,
				InWater(
					NearestAttackableTarget::new(
						TargetFilter::types(types(&["cod", "salmon", "tropical_fish", "pufferfish", "squid", "glow_squid", "drowned", "guardian", "tadpole"])),
						8.0,
					)
					.with_interval(20),
				),
			),
		MobKind::Sniffer => ai
			.goal(0, Float)
			.goal(1, Panic::new(2.0))
			.goal(2, Breed::new(1.0))
			.goal(3, tempt(1.25))
			.goal(4, FollowParent::new(1.25))
			.goal(5, Dig::default())
			.goal(6, RandomStroll::new(1.0))
			.goal(7, LookAtPlayer::new(6.0)),
		MobKind::Strider => ai
			.goal(1, Panic::new(1.65))
			.goal(2, Breed::new(1.0))
			.goal(3, Tempt::new(1.4, &["minecraft:warped_fungus", "minecraft:warped_fungus_on_a_stick"]))
			.goal(4, FollowParent::new(1.1))
			.goal(5, SeekBlock::new(1.0, 8, 2, |ai| !in_lava(ai) && ai.random().below(20) == 0, lava_spot, |_, _| {}).with_reach(1.5))
			.goal(7, RandomStroll::new(1.0).with_interval(60))
			.goal(8, LookAtPlayer::new(8.0))
			.goal(9, RandomLookAround::new()),
		_ => ai,
	}
}

/// Set up the AI of a passive mob: flying navigation, and speeds that differ from the core
/// table.
pub(crate) fn configure(kind: MobKind, ai: &mut AiBehavior) {
	if let Some(speed) = movement_speed(kind) {
		ai.mob.movement_speed = speed;
	}
	if matches!(kind, MobKind::Parrot | MobKind::Bee | MobKind::Bat) {
		ai.mob.navigator.options.mode = NavMode::Fly;
	}
}

/// The physics of the passive kinds that differ from the core: a parrot flies.
pub(crate) fn configure_physics(kind: MobKind, entity: &mut scaffolding_core::Entity) {
	if kind == MobKind::Parrot
		&& let Some(p) = entity.physics_mut()
	{
		*p = p.clone().with_flying();
	}
}

fn is_tame(ctx: &GameContext, target: EntityRef) -> bool {
	matches!(target, EntityRef::Entity(id) if mob_state(ctx, id).is_some_and(|s| s.owner.is_some()))
}

fn is_baby_target(ctx: &GameContext, target: EntityRef) -> bool {
	matches!(target, EntityRef::Entity(id) if mob_state(ctx, id).is_some_and(|s| s.is_baby()))
}

/// True if a polar bear cub is within 8 blocks of the target (`PolarBearAttackPlayersGoal`).
fn near_polar_cub(ctx: &GameContext, target: EntityRef) -> bool {
	let Some((instance, p)) = ctx.position_of(target) else { return false };
	ctx.entities.in_instance(instance).any(|(_, e)| {
		let q = e.position();
		e.get::<MobState>().is_some_and(|s| s.kind == MobKind::PolarBear && s.is_baby()) && (q.x - p.x).powi(2) + (q.y - p.y).powi(2) + (q.z - p.z).powi(2) <= 64.0
	})
}

/// True for a slime or a magma cube of size 1 (the frog food).
fn small_slime(ctx: &GameContext, target: EntityRef) -> bool {
	let EntityRef::Entity(id) = target else { return false };
	ctx.entities.get(id).and_then(|e| e.physics()).is_some_and(|p| p.width <= 0.6)
}

fn in_lava(ai: &Ai) -> bool {
	ai.ctx.entities.get(ai.entity).and_then(|e| e.physics()).is_some_and(|p| p.in_lava())
}

fn in_water(ai: &Ai) -> bool {
	super::water::mob_in_water(ai)
}

// ---------------------------------------------------------------------------------------------
// The state of each tick
// ---------------------------------------------------------------------------------------------

/// The state of the passive kinds in each tick (from `MobTick`).
pub(crate) fn tick(ai: &mut Ai, s: &MobState) {
	match s.kind {
		MobKind::Rabbit => tick_rabbit(ai),
		MobKind::Tadpole => {
			super::water::tick_water_animal(ai, s);
			let age = s.age + 1;
			if let Some(st) = state_mut(ai) {
				st.age = age;
			}
			if age >= 0 {
				super::convert(ai.ctx, ai.entity, "frog");
			}
		}
		MobKind::Axolotl => tick_axolotl(ai, s),
		MobKind::Armadillo => tick_armadillo(ai, s),
		MobKind::PolarBear => {
			if ai.target().is_none() {
				set_meta(ai.ctx, ai.entity, meta::POLAR_BEAR_STANDING, MetadataValue::Boolean(false));
			}
		}
		MobKind::Bee => tick_bee(ai, s),
		MobKind::Sniffer => {
			// The tick count of the sniffer, for the dig particles of the clients.
			if let Some(st) = state_mut(ai) {
				st.timer = st.timer.wrapping_add(1);
			}
		}
		MobKind::Turtle if s.home.is_none() => {
			let at = block_pos(ai.position());
			if let Some(st) = state_mut(ai) {
				st.home = Some([at.x, at.y, at.z]);
			}
		}
		MobKind::Strider => {
			// Vanilla: a strider out of lava is cold and slow.
			let base = movement_speed(MobKind::Strider).unwrap_or(0.175);
			ai.mob.movement_speed = if in_lava(ai) {
				base
			} else {
				base * 0.66
			};
		}
		_ => {}
	}
}

/// A rabbit hops: it jumps when it walks on the ground (vanilla `RabbitJumpControl`).
fn tick_rabbit(ai: &mut Ai) {
	let moving = !ai.mob.navigator.is_done();
	let Some(e) = ai.ctx.entities.get_mut(ai.entity) else { return };
	if moving && e.on_ground() {
		let v = e.velocity();
		e.set_velocity(Vec3::new(v.x, v.y.max(0.3), v.z));
	}
}

/// An axolotl dries out on land (6000 ticks of air, then 2 damage each 20 ticks), and stands
/// still while it plays dead.
fn tick_axolotl(ai: &mut Ai, s: &MobState) {
	let wet = in_water(ai);
	let air = if wet {
		AXOLOTL_AIR
	} else {
		s.air - 1
	};
	let dry = air <= -20;
	let dead_ticks = (s.timer - 1).max(0);
	if let Some(st) = state_mut(ai) {
		st.air = if dry {
			0
		} else {
			air
		};
		st.timer = dead_ticks;
	}
	if dry {
		ai.ctx.damage(ai.entity, 2.0, DamageSource::new(scaffolding_core::entity::damage::DamageType::DRY_OUT));
	}
	let base = movement_speed(MobKind::Axolotl).unwrap_or(0.1);
	ai.mob.movement_speed = if dead_ticks > 0 {
		ai.stop_walking();
		0.0
	} else {
		base
	};
	if s.timer == 1 {
		set_meta(ai.ctx, ai.entity, meta::AXOLOTL_PLAYING_DEAD, MetadataValue::Boolean(false));
	}
}

/// The air of an axolotl out of water: 6000 ticks.
pub const AXOLOTL_AIR: i32 = 6000;

/// An axolotl that takes damage in water plays dead for 200 ticks with regeneration (vanilla
/// `Axolotl.hurtServer`): with a chance of 1 in 3, when the damage is less than its health and
/// more than a random 0 to 2, or it has less than half of its health.
pub(crate) fn axolotl_hurt(ctx: &mut GameContext, entity: EntityId, amount: f32, random: &mut scaffolding_core::entity::ai::Random) {
	let Some(e) = ctx.entities.get(entity) else { return };
	let wet = e.physics().is_some_and(|p| p.in_water());
	let Some(h) = e.health() else { return };
	let (health, max) = (h.current(), h.max());
	if !wet || mob_state(ctx, entity).is_some_and(|s| s.timer > 0) || amount >= health {
		return;
	}
	if random.below(3) == 0 && ((random.below(3) as f32) < amount || health / max < 0.5) {
		if let Some(s) = ctx.entities.get_mut(entity).and_then(|e| e.get_mut::<MobState>()) {
			s.timer = 200;
		}
		set_meta(ctx, entity, meta::AXOLOTL_PLAYING_DEAD, MetadataValue::Boolean(true));
		add_effect(ctx, entity, Effect::new(EffectType::REGENERATION, 200, 0));
	}
}

/// The armadillo state, in `MobState::phase`.
const IDLE: i32 = 0;
const ROLLING: i32 = 1;
const SCARED: i32 = 2;
const UNROLLING: i32 = 3;

/// True if an armadillo is rolled up (it takes less damage).
pub fn armadillo_rolled(s: &MobState) -> bool {
	s.kind == MobKind::Armadillo && matches!(s.phase, ROLLING | SCARED)
}

/// An armadillo rolls up near a threat (vanilla `ArmadilloAi`): an attacker of the last 100
/// ticks, an undead mob, or a player that sprints, in 7 blocks. It unrolls 60 ticks after the
/// last threat. It drops a scute each 6000 to 11999 ticks.
fn tick_armadillo(ai: &mut Ai, s: &MobState) {
	let p = ai.position();
	let instance = ai.instance();
	let near = |q: Vec3| (q.x - p.x).powi(2) + (q.y - p.y).powi(2) + (q.z - p.z).powi(2) <= 49.0;
	let player_threat = ai
		.ctx
		.players
		.in_instance(instance)
		.any(|pl| pl.is_sprinting() && pl.game_mode != GameMode::Spectator && near(pl.position));
	let undead = ai
		.ctx
		.entities
		.in_instance(instance)
		.any(|(_, e)| e.get::<MobState>().is_some_and(|m| m.kind.burns_in_sun() || m.kind == MobKind::Husk) && near(e.position()));
	let threat = player_threat || undead || hurt_recently(ai.ctx, ai.entity, 100);
	let (mut phase, mut calm) = (s.phase, s.calm);
	if threat {
		calm = 0;
		if matches!(phase, IDLE | UNROLLING) {
			phase = ROLLING;
		} else if phase == ROLLING {
			phase = SCARED;
		}
	} else {
		calm += 1;
		if phase == SCARED && calm > 60 {
			phase = UNROLLING;
		} else if phase == UNROLLING && calm > 90 {
			phase = IDLE;
		}
	}
	let scute = s.timer - 1;
	let next_scute = 6000 + ai.random().below(6000) as i32;
	if let Some(st) = state_mut(ai) {
		st.phase = phase;
		st.calm = calm;
		st.timer = if scute <= 0 {
			next_scute
		} else {
			scute
		};
	}
	if scute <= 0 && !s.is_baby() {
		drop_item(ai.ctx, ai.entity, "armadillo_scute", 1);
		play(ai, "minecraft:entity.armadillo.scute_drop", 1.0);
	}
	if phase != s.phase {
		let value = match phase {
			ROLLING => ArmadilloState::Rolling,
			SCARED => ArmadilloState::Scared,
			UNROLLING => ArmadilloState::Unrolling,
			_ => ArmadilloState::Idle,
		};
		set_meta(ai.ctx, ai.entity, meta::ARMADILLO_STATE, MetadataValue::ArmadilloState(value));
	}
	let base = s.kind.entity_type().movement_speed();
	ai.mob.movement_speed = if matches!(phase, ROLLING | SCARED) {
		ai.stop_walking();
		0.0
	} else {
		base
	};
}

/// A bee that stung dies some time later (vanilla `Bee.tick`): each 5 ticks with a chance of 1
/// in `1200 - ticks since the sting`.
fn tick_bee(ai: &mut Ai, s: &MobState) {
	if !s.has_stung {
		return;
	}
	let since = s.timer + 1;
	if let Some(st) = state_mut(ai) {
		st.timer = since;
	}
	if since % 5 == 0 && ai.random().below((1200 - since).clamp(1, 1200) as u32) == 0 {
		let health = ai.ctx.health(ai.entity).map_or(10.0, |h| h.current());
		ai.ctx.damage(ai.entity, health, DamageSource::new(scaffolding_core::entity::damage::DamageType::GENERIC));
	}
}

/// The bee sting: poison (10 seconds in normal, 18 in hard difficulty) and the bee loses its
/// stinger.
fn sting(ai: &mut Ai, target: EntityRef) {
	let seconds = match difficulty(ai.ctx) {
		crate::survival::Difficulty::Normal => 10,
		crate::survival::Difficulty::Hard => 18,
		_ => 0,
	};
	if seconds > 0 {
		add_effect(ai.ctx, target, Effect::new(EffectType::POISON, seconds * 20, 0));
	}
	if let Some(st) = state_mut(ai) {
		st.has_stung = true;
		st.timer = 0;
	}
	if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
		super::bees::set_flags_of(e);
	}
	play(ai, "minecraft:entity.bee.sting", 1.0);
	ai.set_target(None);
}

// ---------------------------------------------------------------------------------------------
// Interactions
// ---------------------------------------------------------------------------------------------

/// The interactions of the passive kinds that are not food: taming, sitting, shearing a
/// mooshroom, milking a goat, the parrot cookie. Returns true if the click did something.
pub(crate) fn interact(ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand) -> bool {
	let Some(item) = ctx.players.get(player).and_then(|p| p.item_in_hand(hand)).map(|i| i.name()) else {
		return toggle_sit(ctx, entity, player);
	};
	let Some(s) = mob_state(ctx, entity).cloned() else { return false };
	let uuid = ctx.players.get(player).map(|p| p.uuid);
	match (s.kind, item) {
		(MobKind::Mooshroom, "minecraft:bowl") if !s.is_baby() => {
			super::use_hand_item(ctx, player, hand, ItemStack::of("mushroom_stew"));
			true
		}
		(MobKind::Mooshroom, "minecraft:shears") if !s.is_baby() => {
			drop_item(ctx, entity, "red_mushroom", 5);
			super::convert(ctx, entity, "cow");
			if let Some(p) = ctx.players.get_mut(player) {
				p.swing(hand);
			}
			true
		}
		(MobKind::Goat, "minecraft:bucket") if !s.is_baby() => {
			super::use_hand_item(ctx, player, hand, ItemStack::of("milk_bucket"));
			true
		}
		(MobKind::Parrot, "minecraft:cookie") => {
			super::use_hand_item(ctx, player, hand, None);
			add_effect(ctx, entity, Effect::new(EffectType::POISON, 900, 0));
			let health = ctx.health(entity).map_or(6.0, |h| h.current());
			ctx.damage(entity, health.max(1.0) * 100.0, DamageSource::player_attack(player));
			true
		}
		(kind, item) if s.owner.is_none() && !(kind == MobKind::Ocelot && s.trusting) && taming(kind).is_some_and(|(items, _)| items.contains(&item)) => {
			let Some((_, chance)) = taming(kind) else { return false };
			super::use_hand_item(ctx, player, hand, None);
			let seed = ctx.tick ^ super::at_bits(ctx, entity);
			let success = scaffolding_core::entity::ai::Random::new(seed).below(chance) == 0;
			if success && let Some(uuid) = uuid {
				tame(ctx, entity, uuid);
			} else if let Some(e) = ctx.entities.get_mut(entity) {
				e.send_status(EntityStatusEnum::AbstractHorseTameableAnimal6);
			}
			true
		}
		(MobKind::Wolf | MobKind::Cat, item) if s.owner.is_some() && s.owner == uuid && dye_color(item).is_some_and(|c| Some(c) != s.collar.or(Some(14))) => {
			// Vanilla: a dye colors the collar of a tame wolf or cat of the player.
			let color = dye_color(item);
			if let Some(e) = ctx.entities.get_mut(entity) {
				if let Some(st) = e.get_mut::<MobState>() {
					st.collar = color;
				}
				super::variants::apply_metadata(e);
			}
			super::use_hand_item(ctx, player, hand, None);
			true
		}
		(MobKind::Wolf, item) if s.owner.is_some() && food(MobKind::Wolf).contains(&item) && ctx.health(entity).is_some_and(|h| h.current() < h.max()) => {
			super::use_hand_item(ctx, player, hand, None);
			ctx.heal(entity, 4.0);
			true
		}
		(_, item) if food(s.kind).contains(&item) => false,
		_ => toggle_sit(ctx, entity, player),
	}
}

/// The dye color (0 to 15) of a dye item (`minecraft:red_dye`).
pub fn dye_color(item: &str) -> Option<u8> {
	const DYES: [&str; 16] = [
		"white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black",
	];
	let color = item.trim_start_matches("minecraft:").strip_suffix("_dye")?;
	DYES.iter().position(|d| *d == color).map(|i| i as u8)
}

/// The owner right-clicks a tame wolf, cat or parrot: it sits down or stands up.
fn toggle_sit(ctx: &mut GameContext, entity: EntityId, player: PlayerId) -> bool {
	let Some(uuid) = ctx.players.get(player).map(|p| p.uuid) else { return false };
	let Some(e) = ctx.entities.get_mut(entity) else { return false };
	let Some(s) = e.get_mut::<MobState>().filter(|s| s.owner == Some(uuid)) else { return false };
	s.sitting = !s.sitting;
	let sitting = s.sitting;
	e.metadata_mut().set(
		meta::TAME_FLAGS,
		MetadataValue::Byte(
			TAMED
				| if sitting {
					SITTING
				} else {
					0
				},
		),
	);
	if let Some(ai) = e.ai_mut() {
		ai.mob.navigator.stop();
		ai.mob.set_target(None);
	}
	true
}

/// Tame a wolf, a cat or a parrot (or make an ocelot trust players): the owner is the player
/// with this UUID, it sits down, and the clients see hearts. A tame wolf has 40 health.
pub fn tame(ctx: &mut GameContext, entity: EntityId, owner: Uuid) -> bool {
	let Some(e) = ctx.entities.get_mut(entity) else { return false };
	let Some(s) = e.get_mut::<MobState>() else { return false };
	if s.kind == MobKind::Ocelot {
		s.trusting = true;
		e.metadata_mut().set(meta::OCELOT_TRUSTING, MetadataValue::Boolean(true));
		e.send_status(EntityStatusEnum::AbstractHorseTameableAnimal7);
		return true;
	}
	if !matches!(s.kind, MobKind::Wolf | MobKind::Cat | MobKind::Parrot) {
		return false;
	}
	s.owner = Some(owner);
	s.sitting = true;
	s.persistent = true;
	let kind = s.kind;
	e.metadata_mut().set(meta::TAME_FLAGS, MetadataValue::Byte(TAMED | SITTING));
	e.metadata_mut().set(meta::TAME_OWNER, MetadataValue::OptionalLivingEntityRef(PrefixedOptional::new(Some(owner))));
	e.send_status(EntityStatusEnum::AbstractHorseTameableAnimal7);
	if let Some(ai) = e.ai_mut() {
		ai.mob.navigator.stop();
		ai.mob.set_target(None);
	}
	if kind == MobKind::Wolf
		&& let Some(h) = e.health_mut()
	{
		h.set_max(40.0);
		h.set(40.0);
	}
	true
}

// ---------------------------------------------------------------------------------------------
// Goals: pets
// ---------------------------------------------------------------------------------------------

/// A tame mob that sits stays where it is (vanilla `SitWhenOrderedToGoal`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Sit;

impl Goal for Sit {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::JUMP
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		state(ai).is_some_and(|s| s.sitting && s.owner.is_some()) && !in_water(ai)
	}

	fn start(&mut self, ai: &mut Ai) {
		ai.stop_walking();
	}

	fn tick(&mut self, ai: &mut Ai) {
		ai.stop_walking();
	}
}

/// A tame mob follows its owner (vanilla `FollowOwnerGoal`): it starts when the owner is more
/// than `start` blocks away and stops at `stop` blocks. More than 12 blocks away, it teleports
/// next to the owner.
#[derive(Debug, Clone)]
pub struct FollowOwner {
	pub speed: f64,
	pub start: f64,
	pub stop: f64,
	recalc: u32,
}

impl FollowOwner {
	pub fn new(speed: f64, start: f64, stop: f64) -> Self {
		Self {
			speed,
			start,
			stop,
			recalc: 0,
		}
	}

	fn owner_distance(ai: &Ai) -> Option<(PlayerId, f64)> {
		let s = state(ai).filter(|s| !s.sitting)?;
		let owner = player_by_uuid(ai.ctx, s.owner?)?;
		let p = ai.ctx.players.get(owner).filter(|p| p.game_mode != GameMode::Spectator && !p.is_dead())?;
		let d = ai.distance_sq(EntityRef::Player(owner))?;
		let _ = p;
		Some((owner, d))
	}

	fn teleport(ai: &mut Ai, owner: PlayerId) {
		let Some(o) = ai.ctx.players.get(owner).map(|p| p.position) else { return };
		let (ox, oy, oz) = (o.x.floor() as i32, o.y.floor() as i32, o.z.floor() as i32);
		for _ in 0..10 {
			let (dx, dz) = (ai.random().spread(3), ai.random().spread(3));
			if dx.abs() < 2 && dz.abs() < 2 {
				continue;
			}
			if let Some(point) = standable(ai, ox + dx, oy, oz + dz, 1) {
				if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
					let (yaw, pitch) = (e.yaw(), e.pitch());
					e.teleport(point, yaw, pitch);
				}
				ai.stop_walking();
				return;
			}
		}
	}
}

impl Goal for FollowOwner {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		Self::owner_distance(ai).is_some_and(|(_, d)| d > self.start * self.start)
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		!ai.mob.navigator.is_done() && Self::owner_distance(ai).is_some_and(|(_, d)| d > self.stop * self.stop)
	}

	fn start(&mut self, _ai: &mut Ai) {
		self.recalc = 0;
	}

	fn tick(&mut self, ai: &mut Ai) {
		let Some((owner, d)) = Self::owner_distance(ai) else { return };
		ai.look_at_entity(owner.into(), 10.0, 40.0);
		if self.recalc > 0 {
			self.recalc -= 1;
			return;
		}
		self.recalc = 10;
		if d >= 144.0 {
			Self::teleport(ai, owner);
		} else if let Some(p) = ai.ctx.players.get(owner).map(|p| p.position) {
			ai.walk_to(p, self.speed);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		ai.stop_walking();
	}
}

/// The last entity that each player hit (for `OwnerHurtTarget`), and when.
#[derive(Debug, Default)]
pub struct LastHits(pub HashMap<PlayerId, (EntityRef, u64)>);

/// Record the hit of a player (from `MobsPlugin`).
pub(crate) fn record_hit(ctx: &mut GameContext, e: &mut scaffolding_core::event::EntityDamage) {
	if let Some(EntityRef::Player(player)) = e.source.attacker {
		let tick = ctx.tick;
		ctx.resources.get_or_insert_with(LastHits::default).0.insert(player, (e.target, tick));
	}
}

/// A tame mob attacks the last attacker of its owner (vanilla `OwnerHurtByTargetGoal`).
#[derive(Debug, Clone, Default)]
pub struct OwnerHurtByTarget {
	last: u64,
}

impl Goal for OwnerHurtByTarget {
	fn flags(&self) -> GoalFlags {
		GoalFlags::TARGET
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		let Some(owner) = state(ai).filter(|s| !s.sitting).and_then(|s| s.owner).and_then(|u| player_by_uuid(ai.ctx, u)) else {
			return false;
		};
		let Some((attacker, tick)) = ai.ctx.health(owner).and_then(|h| h.last_attacker()) else {
			return false;
		};
		tick != self.last && attacker != EntityRef::Entity(ai.entity) && is_attackable(ai.ctx, attacker) && !is_tame_of(ai.ctx, attacker, owner) && {
			self.last = tick;
			ai.change_target(Some(attacker), TargetReason::Custom)
		}
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		ai.target().is_some_and(|t| is_attackable(ai.ctx, t) && ai.distance_sq(t).is_some_and(|d| d < 32.0 * 32.0))
	}

	fn stop(&mut self, ai: &mut Ai) {
		ai.change_target(None, TargetReason::Forgotten);
	}
}

/// A tame mob attacks the mob that its owner hit last (vanilla `OwnerHurtTargetGoal`).
#[derive(Debug, Clone, Default)]
pub struct OwnerHurtTarget {
	last: u64,
}

impl Goal for OwnerHurtTarget {
	fn flags(&self) -> GoalFlags {
		GoalFlags::TARGET
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		let Some(owner) = state(ai).filter(|s| !s.sitting).and_then(|s| s.owner).and_then(|u| player_by_uuid(ai.ctx, u)) else {
			return false;
		};
		let Some((target, tick)) = ai.ctx.resources.get::<LastHits>().and_then(|h| h.0.get(&owner).copied()) else {
			return false;
		};
		tick != self.last && target != EntityRef::Entity(ai.entity) && is_attackable(ai.ctx, target) && !is_tame_of(ai.ctx, target, owner) && {
			self.last = tick;
			ai.change_target(Some(target), TargetReason::Custom)
		}
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		ai.target().is_some_and(|t| is_attackable(ai.ctx, t) && ai.distance_sq(t).is_some_and(|d| d < 32.0 * 32.0))
	}

	fn stop(&mut self, ai: &mut Ai) {
		ai.change_target(None, TargetReason::Forgotten);
	}
}

/// True if the target is a mob that this player tamed.
fn is_tame_of(ctx: &GameContext, target: EntityRef, owner: PlayerId) -> bool {
	let Some(uuid) = ctx.players.get(owner).map(|p| p.uuid) else { return false };
	matches!(target, EntityRef::Entity(id) if mob_state(ctx, id).is_some_and(|s| s.owner == Some(uuid)))
}

/// A wolf looks at a player in `range` that holds a bone or meat (vanilla `BegGoal`).
#[derive(Debug, Clone)]
pub struct Beg {
	pub range: f64,
	player: Option<PlayerId>,
	ticks: u32,
}

impl Beg {
	pub fn new(range: f64) -> Self {
		Self {
			range,
			player: None,
			ticks: 0,
		}
	}

	fn interesting(ai: &Ai, player: PlayerId) -> bool {
		let tame = tamed(ai);
		ai.ctx.players.get(player).is_some_and(|p| {
			[Hand::Main, Hand::Off]
				.into_iter()
				.any(|h| p.item_in_hand(h).is_some_and(|i| i.name() == "minecraft:bone" || (tame && food(MobKind::Wolf).contains(&i.name()))))
		})
	}
}

impl Goal for Beg {
	fn flags(&self) -> GoalFlags {
		GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		self.player = ai.nearest_player(self.range).filter(|p| Self::interesting(ai, *p));
		self.player.is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		self.ticks > 0
			&& self
				.player
				.is_some_and(|p| Self::interesting(ai, p) && ai.distance_sq(p.into()).is_some_and(|d| d <= self.range * self.range))
	}

	fn start(&mut self, ai: &mut Ai) {
		self.ticks = 40 + ai.random().below(40);
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks = self.ticks.saturating_sub(1);
		if let Some(p) = self.player {
			ai.look_at_entity(p.into(), 10.0, 40.0);
		}
	}

	fn sensor_range(&self) -> f64 {
		self.range
	}
}

// ---------------------------------------------------------------------------------------------
// Goals: conditions
// ---------------------------------------------------------------------------------------------

macro_rules! condition_goal {
	($(#[$doc:meta])* $name:ident, |$ai:ident| $test:expr) => {
		$(#[$doc])*
		#[derive(Debug, Clone)]
		pub struct $name<G>(pub G);

		impl<G: Goal> Goal for $name<G> {
			fn flags(&self) -> GoalFlags {
				self.0.flags()
			}

			fn can_start(&mut self, $ai: &mut Ai) -> bool {
				$test && self.0.can_start($ai)
			}

			fn can_continue(&mut self, $ai: &mut Ai) -> bool {
				$test && self.0.can_continue($ai)
			}

			fn start(&mut self, ai: &mut Ai) {
				self.0.start(ai);
			}

			fn tick(&mut self, ai: &mut Ai) {
				self.0.tick(ai);
			}

			fn stop(&mut self, ai: &mut Ai) {
				self.0.stop(ai);
			}

			fn sensor_range(&self) -> f64 {
				self.0.sensor_range()
			}

			fn on_add(&mut self, mob: &mut scaffolding_core::entity::ai::Mob) {
				self.0.on_add(mob);
			}
		}
	};
}

condition_goal!(
	/// Runs the goal only for a mob with no owner (vanilla `NonTameRandomTargetGoal`).
	Wild,
	|ai| !tamed(ai)
);
condition_goal!(
	/// Runs the goal only for an ocelot that does not trust players.
	Untrusting,
	|ai| !state(ai).is_some_and(|s| s.trusting)
);
condition_goal!(
	/// Runs the goal only at night.
	AtNight,
	|ai| !is_day(ai.ctx, ai.instance())
);
condition_goal!(
	/// Runs the goal only for a baby.
	BabyOnly,
	|ai| state(ai).is_some_and(|s| s.is_baby()) || crate::survival::environment::env_state(ai.ctx, ai.entity).fire_ticks > 0
);
condition_goal!(
	/// Runs the goal only for an adult.
	AdultOnly,
	|ai| !state(ai).is_some_and(|s| s.is_baby())
);
condition_goal!(
	/// Runs the goal only in water.
	InWater,
	|ai| in_water(ai)
);

impl Panic {
	/// A panic only while the mob burns (the wolf).
	pub fn only_on_fire(self) -> BurningOnly<Panic> {
		BurningOnly(self)
	}
}

condition_goal!(
	/// Runs the goal only while the mob burns.
	BurningOnly,
	|ai| crate::survival::environment::env_state(ai.ctx, ai.entity).fire_ticks > 0
);

// ---------------------------------------------------------------------------------------------
// Goals: attacks
// ---------------------------------------------------------------------------------------------

type DamageFn = fn(&mut Ai, EntityRef) -> f32;
type HitFn = fn(&mut Ai, EntityRef);

/// Walks to the target and hits it, like `MeleeAttack`, with a damage function (scaled by the
/// difficulty for players) and a function after each hit.
#[derive(Debug, Clone)]
pub struct Melee {
	pub speed: f64,
	pub interval: u32,
	damage: DamageFn,
	on_hit: Option<HitFn>,
	knockback: f64,
	no_sting: bool,
	cooldown: u32,
}

impl Melee {
	pub fn new(speed: f64, damage: DamageFn) -> Self {
		Self {
			speed,
			interval: 20,
			damage,
			on_hit: None,
			knockback: 0.4,
			no_sting: false,
			cooldown: 0,
		}
	}

	pub fn with_hit(mut self, on_hit: HitFn) -> Self {
		self.on_hit = Some(on_hit);
		self
	}

	pub fn with_knockback(mut self, knockback: f64) -> Self {
		self.knockback = knockback;
		self
	}

	/// The goal does not run for a bee that stung.
	fn with_must_not_have_stung(mut self) -> Self {
		self.no_sting = true;
		self
	}

	fn in_reach(ai: &Ai, target: EntityRef) -> bool {
		let (Some(e), Some(other)) = (ai.ctx.entities.get(ai.entity), bounding_box(ai.ctx, target)) else {
			return false;
		};
		let b = e.bounding_box();
		let reach = Aabb::new(
			Vec3::new(b.min.x - ATTACK_REACH, b.min.y, b.min.z - ATTACK_REACH),
			Vec3::new(b.max.x + ATTACK_REACH, b.max.y, b.max.z + ATTACK_REACH),
		);
		reach.intersects(&other)
	}

	fn ok(&self, ai: &Ai) -> bool {
		!self.no_sting || !state(ai).is_some_and(|s| s.has_stung)
	}
}

impl Goal for Melee {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		self.ok(ai) && ai.target().is_some_and(|t| is_attackable(ai.ctx, t))
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		self.ok(ai) && ai.target().is_some_and(|t| is_attackable(ai.ctx, t))
	}

	fn start(&mut self, ai: &mut Ai) {
		self.cooldown = 0;
		if let Some((_, p)) = ai.target().and_then(|t| ai.ctx.position_of(t)) {
			ai.walk_to_new(p, self.speed);
		}
	}

	fn tick(&mut self, ai: &mut Ai) {
		let Some(target) = ai.target() else { return };
		let Some((_, p)) = ai.ctx.position_of(target) else { return };
		ai.look_at_entity(target, 30.0, 30.0);
		ai.walk_to(p, self.speed);
		self.cooldown = self.cooldown.saturating_sub(1);
		if self.cooldown > 0 || !Self::in_reach(ai, target) || !ai.can_see(target) {
			return;
		}
		self.cooldown = self.interval;
		let damage = (self.damage)(ai, target);
		let damage = match target {
			EntityRef::Player(_) => scale_damage(damage, difficulty(ai.ctx)),
			_ => damage,
		};
		let position = ai.position();
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			e.swing(Hand::Main);
		}
		let hit = damage <= 0.0 || ai.ctx.damage(target, damage, DamageSource::mob_attack(ai.entity)).is_some();
		if hit {
			if damage > 0.0 {
				knockback(ai.ctx, target, self.knockback, position.x, position.z);
			}
			if let Some(on_hit) = self.on_hit {
				on_hit(ai, target);
			}
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		ai.stop_walking();
	}
}

/// A frog eats its target with its tongue: a small slime or magma cube goes away (a magma cube
/// drops a froglight).
fn frog_eat(ai: &mut Ai, target: EntityRef) {
	let EntityRef::Entity(id) = target else { return };
	let magma = ai.ctx.entities.get(id).is_some_and(|e| e.entity_type().name() == "minecraft:magma_cube");
	if magma {
		drop_item(ai.ctx, id, "ochre_froglight", 1);
	}
	play(ai, "minecraft:entity.frog.eat", 2.0);
	ai.ctx.remove_entity(id);
	ai.set_target(None);
}

/// A llama spits at its target: 1 damage (vanilla `LlamaSpit`).
fn spit(ai: &mut Ai, target: EntityRef, _power: f32) {
	let Some(eye) = scaffolding_core::entity::ai::eye_position(ai.ctx, ai.entity.into()) else {
		return;
	};
	let Some(target_eye) = scaffolding_core::entity::ai::eye_position(ai.ctx, target) else { return };
	let (dx, dz) = (target_eye.x - eye.x, target_eye.z - eye.z);
	let dy = target_eye.y - 0.3 - eye.y;
	let horizontal = (dx * dx + dz * dz).sqrt();
	let direction = Vec3::new(dx, dy + horizontal * 0.2, dz);
	let length = (direction.x * direction.x + direction.y * direction.y + direction.z * direction.z).sqrt().max(1.0e-6);
	let velocity = Vec3::new(direction.x / length * 1.5, direction.y / length * 1.5, direction.z / length * 1.5);
	crate::pvp::projectile::spit(ai.ctx, ai.entity, eye, velocity);
	play(ai, "minecraft:entity.llama.spit", 1.0);
}

/// A goat rams a mob or a player now and then (vanilla `RamTarget`): each 600 to 6000 ticks, a
/// target 4 to 7 blocks away that it sees. It lowers its head for 20 ticks, then runs at it at 3
/// times its speed. On a hit: 2 damage (1 for a baby) and a strong knockback.
#[derive(Debug, Clone, Default)]
pub struct Ram {
	cooldown: u32,
	target: Option<EntityRef>,
	ticks: u32,
	direction: Vec3,
}

impl Ram {
	pub fn new() -> Self {
		Self {
			cooldown: 600,
			..Self::default()
		}
	}

	fn find(ai: &mut Ai) -> Option<EntityRef> {
		let goat = EntityType::from_name("goat");
		let filter = TargetFilter::living().or_players().with(move |ctx, t| match t {
			EntityRef::Entity(id) => ctx.entities.get(id).is_some_and(|e| Some(e.entity_type()) != goat),
			EntityRef::Player(_) => true,
		});
		let target = ai.nearest(&filter, 7.0, true)?;
		ai.distance_sq(target).is_some_and(|d| d >= 16.0).then_some(target)
	}
}

impl Goal for Ram {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if self.cooldown > 0 {
			self.cooldown -= 1;
			return false;
		}
		self.target = Self::find(ai);
		if self.target.is_none() {
			self.cooldown = 20;
		}
		self.target.is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		self.ticks < 60 && self.target.is_some_and(|t| is_attackable(ai.ctx, t))
	}

	fn start(&mut self, ai: &mut Ai) {
		self.ticks = 0;
		ai.stop_walking();
		play(ai, "minecraft:entity.goat.prepare_ram", 1.0);
	}

	fn tick(&mut self, ai: &mut Ai) {
		let Some(target) = self.target else { return };
		let Some((_, t)) = ai.ctx.position_of(target) else { return };
		self.ticks += 1;
		ai.look_at_entity(target, 30.0, 30.0);
		if self.ticks < 20 {
			let p = ai.position();
			let (dx, dz) = (t.x - p.x, t.z - p.z);
			let length = dx.hypot(dz).max(1.0e-6);
			self.direction = Vec3::new(dx / length, 0.0, dz / length);
			return;
		}
		if self.ticks == 20 {
			let p = ai.position();
			ai.walk_to_new(Vec3::new(p.x + self.direction.x * 8.0, p.y, p.z + self.direction.z * 8.0), 3.0);
		}
		if Melee::in_reach(ai, target) {
			let baby = state(ai).is_some_and(|s| s.is_baby());
			let damage = if baby {
				1.0
			} else {
				2.0
			};
			let damage = match target {
				EntityRef::Player(_) => scale_damage(damage, difficulty(ai.ctx)),
				_ => damage,
			};
			let p = ai.position();
			if ai.ctx.damage(target, damage, DamageSource::mob_attack(ai.entity)).is_some() {
				knockback(ai.ctx, target, 2.5, p.x - self.direction.x, p.z - self.direction.z);
			}
			play(ai, "minecraft:entity.goat.ram_impact", 1.0);
			self.ticks = 60;
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.target = None;
		self.cooldown = 600 + ai.random().below(5400);
		ai.stop_walking();
	}
}

// ---------------------------------------------------------------------------------------------
// Goals: blocks
// ---------------------------------------------------------------------------------------------

type CanUseFn = fn(&mut Ai) -> bool;
type ValidFn = fn(&Ai, BlockPos) -> bool;
type ArriveFn = fn(&mut Ai, BlockPos);

/// Walks to the nearest block for which `valid` is true, at most `range` blocks away on X and Z
/// and `vertical` on Y, and calls `arrive` there (vanilla `MoveToBlockGoal`).
#[derive(Debug, Clone)]
pub struct SeekBlock {
	pub speed: f64,
	range: i32,
	vertical: i32,
	reach: f64,
	can_use: CanUseFn,
	valid: ValidFn,
	arrive: ArriveFn,
	target: Option<BlockPos>,
	cooldown: u32,
	ticks: u32,
	done: bool,
}

impl SeekBlock {
	pub fn new(speed: f64, range: i32, vertical: i32, can_use: CanUseFn, valid: ValidFn, arrive: ArriveFn) -> Self {
		Self {
			speed,
			range,
			vertical,
			reach: 1.0,
			can_use,
			valid,
			arrive,
			target: None,
			cooldown: 0,
			ticks: 0,
			done: false,
		}
	}

	pub fn with_reach(mut self, reach: f64) -> Self {
		self.reach = reach;
		self
	}

	/// The nearest valid block.
	pub fn find(ai: &Ai, range: i32, vertical: i32, valid: impl Fn(&Ai, BlockPos) -> bool) -> Option<BlockPos> {
		let at = block_pos(ai.position());
		let mut best: Option<(BlockPos, i32)> = None;
		for dy in -vertical..=vertical {
			for dx in -range..=range {
				for dz in -range..=range {
					let d = dx * dx + dy * dy + dz * dz;
					if best.is_some_and(|(_, b)| b <= d) {
						continue;
					}
					let pos = BlockPos::new(at.x + dx, at.y + dy, at.z + dz);
					if valid(ai, pos) {
						best = Some((pos, d));
					}
				}
			}
		}
		best.map(|(pos, _)| pos)
	}

	fn point(pos: BlockPos) -> Vec3 {
		Vec3::new(pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5)
	}
}

impl Goal for SeekBlock {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if self.cooldown > 0 {
			self.cooldown -= 1;
			return false;
		}
		self.cooldown = 20 + ai.random().below(20);
		if !(self.can_use)(ai) {
			return false;
		}
		self.target = Self::find(ai, self.range, self.vertical, self.valid);
		self.target.is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		!self.done && self.ticks < 1200 && self.target.is_some_and(|t| (self.valid)(ai, t))
	}

	fn start(&mut self, ai: &mut Ai) {
		self.ticks = 0;
		self.done = false;
		if let Some(t) = self.target {
			ai.walk_to_new(Self::point(t), self.speed);
		}
	}

	fn tick(&mut self, ai: &mut Ai) {
		let Some(t) = self.target else { return };
		self.ticks += 1;
		let point = Self::point(t);
		ai.look_at(Vec3::new(point.x, point.y + 0.5, point.z));
		let p = ai.position();
		let d = (point.x - p.x).powi(2) + (point.z - p.z).powi(2);
		if d <= self.reach * self.reach && (point.y - p.y).abs() <= 2.0 {
			ai.stop_walking();
			(self.arrive)(ai, t);
			self.done = true;
		} else if self.ticks.is_multiple_of(40) {
			ai.walk_to(point, self.speed);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.target = None;
		ai.stop_walking();
	}
}

/// A rabbit wants carrots now and then (vanilla `RaidGardenGoal`).
fn raid_garden_ok(ai: &mut Ai) -> bool {
	super::MobRules::get(ai.ctx).mob_griefing && ai.random().below(10) == 0
}

/// A carrot crop of age 7 (`RaidGardenGoal.isValidTarget` looks at the block on farmland).
fn ripe_carrots(ai: &Ai, pos: BlockPos) -> bool {
	block_at(ai, pos).is_some_and(|s| block_name(s) == Some("minecraft:carrots") && property(s, "age") == Some("7"))
}

/// The rabbit eats one step of the carrots (at age 0 they go away).
fn eat_carrots(ai: &mut Ai, pos: BlockPos) {
	let Some(state) = block_at(ai, pos) else { return };
	let age: i32 = property(state, "age").and_then(|a| a.parse().ok()).unwrap_or(0);
	let next = if age <= 0 {
		Some(scaffolding_core::sandstone::protocol::game::world::block_states::AIR)
	} else {
		with_property(state, "age", &(age - 1).to_string())
	};
	let instance = ai.instance();
	if let (Some(next), Some(world)) = (next, ai.ctx.instances.get_mut(instance)) {
		world.set_block(pos, next);
	}
}

/// A sweet berry bush with berries (age 2 or 3).
fn ripe_berries(ai: &Ai, pos: BlockPos) -> bool {
	block_at(ai, pos).is_some_and(|s| block_name(s) == Some("minecraft:sweet_berry_bush") && matches!(property(s, "age"), Some("2" | "3")))
}

/// A fox picks the berries of a bush (vanilla `FoxEatBerriesGoal.pickSweetBerries`): 1 or 2
/// berries (one more at age 3), and the bush goes back to age 1.
fn eat_berries(ai: &mut Ai, pos: BlockPos) {
	let Some(state) = block_at(ai, pos) else { return };
	let count = 1 + ai.random().below(2) as i32 + i32::from(property(state, "age") == Some("3"));
	let instance = ai.instance();
	if let (Some(next), Some(world)) = (with_property(state, "age", "1"), ai.ctx.instances.get_mut(instance)) {
		world.set_block(pos, next);
	}
	if let Some(stack) = ItemStack::of("sweet_berries").map(|s| s.with_count(count)) {
		crate::death::spawn_item(ai.ctx, instance, Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5), stack, Vec3::new(0.0, 0.1, 0.0));
	}
	play(ai, "minecraft:block.sweet_berry_bush.pick_berries", 1.0);
}

fn turtle_wants_to_lay(ai: &mut Ai) -> bool {
	let Some(s) = state(ai).filter(|s| s.has_egg) else { return false };
	let Some([x, y, z]) = s.home else { return true };
	let p = ai.position();
	(p.x - x as f64).powi(2) + (p.y - y as f64).powi(2) + (p.z - z as f64).powi(2) < 9.0 * 9.0
}

/// Sand with air above it (a turtle nest).
fn turtle_nest(ai: &Ai, pos: BlockPos) -> bool {
	name_at(ai, pos).is_some_and(|n| n == "minecraft:sand" || n == "minecraft:red_sand") && is_air(ai, BlockPos::new(pos.x, pos.y + 1, pos.z))
}

/// A turtle with an egg lays 1 to 4 eggs on the sand (vanilla `TurtleLayEggGoal`). They hatch
/// later with random ticks (see `eggs`).
fn lay_turtle_eggs(ai: &mut Ai, pos: BlockPos) {
	let instance = ai.instance();
	let mut random = scaffolding_core::entity::ai::Random::new(ai.random().next_u64());
	if super::eggs::lay_turtle_eggs(ai.ctx, instance, pos.offset(0, 1, 0), &mut random)
		&& let Some(st) = state_mut(ai)
	{
		st.has_egg = false;
	}
}

/// Water with air above it (a frog spawn spot).
fn frogspawn_spot(ai: &Ai, pos: BlockPos) -> bool {
	block_at(ai, pos).is_some_and(is_water) && is_air(ai, BlockPos::new(pos.x, pos.y + 1, pos.z))
}

/// A frog with eggs lays frogspawn on the water (vanilla `TryLaySpawnOnWaterNearLand`). It
/// hatches later (see `eggs`).
fn lay_frog_eggs(ai: &mut Ai, pos: BlockPos) {
	let instance = ai.instance();
	let mut random = scaffolding_core::entity::ai::Random::new(ai.random().next_u64());
	if super::eggs::lay_frogspawn(ai.ctx, instance, pos.offset(0, 1, 0), &mut random)
		&& let Some(st) = state_mut(ai)
	{
		st.has_egg = false;
	}
}

fn lava_spot(ai: &Ai, pos: BlockPos) -> bool {
	name_at(ai, pos) == Some("minecraft:lava")
}

/// A turtle goes back to its home (where it hatched or first walked) to lay eggs, or now and
/// then when it is far away (vanilla `TurtleGoHomeGoal`).
#[derive(Debug, Clone)]
pub struct GoHome {
	pub speed: f64,
	ticks: u32,
}

impl GoHome {
	pub fn new(speed: f64) -> Self {
		Self {
			speed,
			ticks: 0,
		}
	}

	fn home(ai: &Ai) -> Option<Vec3> {
		let [x, y, z] = state(ai)?.home?;
		Some(Vec3::new(x as f64 + 0.5, y as f64, z as f64 + 0.5))
	}

	fn far(ai: &Ai, home: Vec3, distance: f64) -> bool {
		let p = ai.position();
		(p.x - home.x).powi(2) + (p.y - home.y).powi(2) + (p.z - home.z).powi(2) > distance * distance
	}
}

impl Goal for GoHome {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		let Some(home) = Self::home(ai) else { return false };
		let s = state(ai);
		if s.as_ref().is_some_and(|s| s.is_baby()) {
			return false;
		}
		let egg = s.is_some_and(|s| s.has_egg);
		(egg && Self::far(ai, home, 8.0)) || (Self::far(ai, home, 64.0) && ai.random().below(700) == 0)
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		self.ticks < 600 && Self::home(ai).is_some_and(|h| Self::far(ai, h, 7.0))
	}

	fn start(&mut self, ai: &mut Ai) {
		self.ticks = 0;
		if let Some(home) = Self::home(ai) {
			ai.walk_to_new(home, self.speed);
		}
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks += 1;
		if ai.mob.navigator.is_done()
			&& let Some(home) = Self::home(ai)
		{
			// Walk in the direction of the home, at most 16 blocks at a time.
			let p = ai.position();
			let (dx, dz) = (home.x - p.x, home.z - p.z);
			let length = dx.hypot(dz).max(1.0);
			let step = length.min(16.0);
			ai.walk_to_new(Vec3::new(p.x + dx / length * step, home.y, p.z + dz / length * step), self.speed);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		ai.stop_walking();
	}
}

/// The sniffer dig (vanilla `SnifferAi`): now and then an adult sniffer on a block that it can dig
/// (vanilla tag `sniffer_diggable_block`) and did not dig before sniffs for 40 ticks, digs for 160
/// ticks (a torchflower seed or a pitcher pod drops after 120), rises for 35 ticks and is happy
/// for 40 ticks. It remembers the last 20 blocks that it dug (`MobState::explored`), and digs
/// again after 9600 ticks. The clients see the states (`meta::SNIFFER_STATE`).
#[derive(Debug, Clone, Default)]
pub struct Dig {
	cooldown: u32,
	ticks: u32,
	dropped: bool,
}

/// The ticks of the sniffer phases.
const SNIFF_TICKS: u32 = 40;
const DIG_TICKS: u32 = 160;
const DROP_TICK: u32 = 120;
const RISE_TICKS: u32 = 35;
const HAPPY_TICKS: u32 = 40;

impl Dig {
	fn dig_pos(ai: &Ai) -> BlockPos {
		let p = ai.position();
		BlockPos::new(p.x.floor() as i32, (p.y - 0.5).floor() as i32, p.z.floor() as i32)
	}

	/// True for the blocks of the vanilla tag `sniffer_diggable_block`.
	pub fn diggable_block(name: &str) -> bool {
		matches!(
			name.trim_start_matches("minecraft:"),
			"dirt" | "grass_block" | "podzol" | "coarse_dirt" | "rooted_dirt" | "moss_block" | "pale_moss_block" | "mud" | "muddy_mangrove_roots"
		)
	}

	fn diggable(ai: &Ai) -> bool {
		let at = Self::dig_pos(ai);
		let explored = state(ai).is_some_and(|s| s.explored.contains(&[at.x, at.y, at.z]));
		!explored && name_at(ai, at).is_some_and(Self::diggable_block) && is_air(ai, BlockPos::new(at.x, at.y + 1, at.z))
	}

	fn set_state(ai: &mut Ai, value: SnifferState, pose: Pose) {
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			e.metadata_mut().set(meta::SNIFFER_STATE, MetadataValue::SnifferState(value));
			e.metadata_mut().set(scaffolding_core::entity::meta::index::POSE, MetadataValue::Pose(pose));
		}
	}
}

impl Goal for Dig {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if self.cooldown > 0 {
			self.cooldown -= 1;
			return false;
		}
		!state(ai).is_some_and(|s| s.is_baby()) && !in_water(ai) && ai.random().below(200) == 0 && Self::diggable(ai)
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		self.ticks < SNIFF_TICKS + DIG_TICKS + RISE_TICKS + HAPPY_TICKS && !hurt_recently(ai.ctx, ai.entity, 2)
	}

	fn start(&mut self, ai: &mut Ai) {
		self.ticks = 0;
		self.dropped = false;
		ai.stop_walking();
		Self::set_state(ai, SnifferState::Sniffing, Pose::Sniffing);
		play(ai, "minecraft:entity.sniffer.sniffing", 1.0);
	}

	fn tick(&mut self, ai: &mut Ai) {
		self.ticks += 1;
		ai.stop_walking();
		let t = self.ticks;
		if t == SNIFF_TICKS {
			Self::set_state(ai, SnifferState::Digging, Pose::Digging);
			let now = state(ai).map_or(0, |s| s.timer);
			set_meta(ai.ctx, ai.entity, meta::SNIFFER_DROP_SEED_AT_TICK, MetadataValue::VarInt(scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt(now + DROP_TICK as i32)));
			if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
				e.send_status(EntityStatusEnum::Sniffer63);
			}
		} else if t == SNIFF_TICKS + DROP_TICK {
			let item = if ai.random().below(2) == 0 {
				"torchflower_seeds"
			} else {
				"pitcher_pod"
			};
			drop_item(ai.ctx, ai.entity, item, 1);
			play(ai, "minecraft:entity.sniffer.drop_seed", 1.0);
			self.dropped = true;
			let at = Self::dig_pos(ai);
			if let Some(s) = state_mut(ai) {
				s.explored.push([at.x, at.y, at.z]);
				let extra = s.explored.len().saturating_sub(20);
				s.explored.drain(..extra);
			}
		} else if t == SNIFF_TICKS + DIG_TICKS {
			Self::set_state(ai, SnifferState::Rising, Pose::Standing);
			play(ai, "minecraft:entity.sniffer.digging_stop", 1.0);
		} else if t == SNIFF_TICKS + DIG_TICKS + RISE_TICKS {
			Self::set_state(ai, SnifferState::FeelingHappy, Pose::Standing);
			play(ai, "minecraft:entity.sniffer.happy", 1.0);
		}
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.cooldown = if self.dropped {
			9600
		} else {
			200
		};
		Self::set_state(ai, SnifferState::Idling, Pose::Standing);
	}
}

// ---------------------------------------------------------------------------------------------
// Goals: the fox
// ---------------------------------------------------------------------------------------------

fn fox_sleeping(ai: &Ai) -> bool {
	ai.ctx
		.entities
		.get(ai.entity)
		.is_some_and(|e| e.metadata().get(meta::FOX_FLAGS) == Some(&MetadataValue::Byte(FOX_SLEEPING)))
}

/// A fox sleeps in the day in the shade (vanilla `Fox.SleepGoal`): no sky over its head, and no
/// player that does not sneak, no wolf and no polar bear within 12 blocks (6 on Y). It waits
/// 140 ticks after it wakes up before it sleeps again.
#[derive(Debug, Clone, Default)]
pub struct FoxSleep {
	cooldown: u32,
}

impl FoxSleep {
	fn can_sleep(ai: &Ai) -> bool {
		if !is_day(ai.ctx, ai.instance()) || in_water(ai) || hurt_recently(ai.ctx, ai.entity, 100) || ai.target().is_some() {
			return false;
		}
		let p = ai.position();
		let head = ai.ctx.entities.get(ai.entity).map_or(p.y + 0.7, |e| e.bounding_box().max.y);
		let sheltered = ai
			.ctx
			.instances
			.get(ai.instance())
			.and_then(|w| w.sky_light(block_pos(Vec3::new(p.x, head, p.z))))
			.is_some_and(|l| l < 15);
		if !sheltered {
			return false;
		}
		let near = |q: Vec3| (q.x - p.x).powi(2) + (q.z - p.z).powi(2) <= 144.0 && (q.y - p.y).abs() <= 6.0;
		let player = ai
			.ctx
			.players
			.in_instance(ai.instance())
			.any(|pl| near(pl.position) && !pl.is_sneaking() && matches!(pl.game_mode, GameMode::Survival | GameMode::Adventure));
		let threats = types(&["wolf", "polar_bear"]);
		let animal = ai.ctx.entities.in_instance(ai.instance()).any(|(_, e)| threats.contains(&e.entity_type()) && near(e.position()));
		!player && !animal
	}
}

impl Goal for FoxSleep {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK | GoalFlags::JUMP
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		if self.cooldown > 0 {
			self.cooldown -= 1;
			return false;
		}
		Self::can_sleep(ai)
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		Self::can_sleep(ai)
	}

	fn start(&mut self, ai: &mut Ai) {
		ai.stop_walking();
		set_meta(ai.ctx, ai.entity, meta::FOX_FLAGS, MetadataValue::Byte(FOX_SLEEPING));
	}

	fn tick(&mut self, ai: &mut Ai) {
		ai.stop_walking();
	}

	fn stop(&mut self, ai: &mut Ai) {
		self.cooldown = 140 + ai.random().below(140);
		set_meta(ai.ctx, ai.entity, meta::FOX_FLAGS, MetadataValue::Byte(0));
	}
}

// ---------------------------------------------------------------------------------------------
// Goals: the bat
// ---------------------------------------------------------------------------------------------

/// The flight of a bat (vanilla `Bat.customServerAiStep`): it flies to random points at most 7
/// blocks away (a new point with a chance of 1 in 30 in each tick, or when it is near the
/// point), and with a chance of 1 in 100 it hangs from a solid block above it. A hanging bat
/// flies away when the block goes or a player is within 4 blocks.
#[derive(Debug, Clone, Default)]
pub struct BatFlight {
	target: Option<BlockPos>,
	resting: bool,
}

impl BatFlight {
	fn set_resting(&mut self, ai: &mut Ai, resting: bool) {
		self.resting = resting;
		set_meta(ai.ctx, ai.entity, meta::BAT_FLAGS, MetadataValue::Byte(u8::from(resting)));
	}
}

impl Goal for BatFlight {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK | GoalFlags::JUMP
	}

	fn can_start(&mut self, _ai: &mut Ai) -> bool {
		true
	}

	fn tick(&mut self, ai: &mut Ai) {
		let p = ai.position();
		let height = ai.ctx.entities.get(ai.entity).and_then(|e| e.physics()).map_or(0.9, |ph| ph.height);
		let above = BlockPos::new(p.x.floor() as i32, (p.y + height + 0.1).floor() as i32, p.z.floor() as i32);
		let ceiling = block_at(ai, above).is_some_and(is_solid);
		if self.resting {
			let player_near = ai
				.ctx
				.players
				.in_instance(ai.instance())
				.any(|pl| pl.game_mode != GameMode::Spectator && (pl.position.x - p.x).powi(2) + (pl.position.y - p.y).powi(2) + (pl.position.z - p.z).powi(2) < 16.0);
			if !ceiling || player_near {
				self.set_resting(ai, false);
			} else if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
				e.set_velocity(Vec3::default());
				return;
			}
		}
		let min_y = ai.ctx.instances.get(ai.instance()).map_or(-64, |w| w.dimension_type.min_y);
		let invalid = match self.target {
			None => true,
			Some(t) => {
				let d = (t.x as f64 + 0.5 - p.x).powi(2) + (t.y as f64 + 0.1 - p.y).powi(2) + (t.z as f64 + 0.5 - p.z).powi(2);
				!is_air(ai, t) || t.y < min_y + 1 || d < 4.0
			}
		};
		if invalid || ai.random().below(30) == 0 {
			let r = ai.random();
			let (dx, dy, dz) = (r.below(7) as i32 - r.below(7) as i32, r.below(6) as i32 - 2, r.below(7) as i32 - r.below(7) as i32);
			self.target = Some(BlockPos::new(p.x.floor() as i32 + dx, p.y.floor() as i32 + dy, p.z.floor() as i32 + dz));
		}
		let Some(t) = self.target else { return };
		let (dx, dy, dz) = (t.x as f64 + 0.5 - p.x, t.y as f64 + 0.1 - p.y, t.z as f64 + 0.5 - p.z);
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			let v = e.velocity();
			let v = Vec3::new(v.x + (dx.signum() * 0.5 - v.x) * 0.1, v.y + (dy.signum() * 0.7 - v.y) * 0.1, v.z + (dz.signum() * 0.5 - v.z) * 0.1);
			e.set_velocity(v);
			let yaw = yaw_of(v.x, v.z);
			let body = e.yaw() + scaffolding_core::entity::ai::wrap_degrees(yaw - e.yaw());
			e.set_rotation(body, 0.0);
			e.set_head_yaw(body);
		}
		if ai.random().below(100) == 0 && ceiling {
			self.set_resting(ai, true);
		}
	}
}
