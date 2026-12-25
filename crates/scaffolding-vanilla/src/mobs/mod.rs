//! Vanilla mobs (milestone 15.4): the vanilla goal sets of the common mobs, their drops, and
//! natural spawning.
//!
//! - `create(kind, position)` makes a mob entity with the vanilla goals, physics, health and
//!   metadata of the kind. `spawn` also adds it to an instance. The mobs work without the
//!   plugin, but some parts need other plugins: the burn in the sun needs the fire of
//!   `SurvivalPlugin`, and the skeleton arrows move only while `MobsPlugin` or `PvpPlugin` is
//!   enabled.
//! - `MobsPlugin` adds the drops on death, natural spawning (`spawning`) and the despawn of
//!   monsters far from players. Its rules are in `ctx.resources` as `MobRules`.
//!
//! | Mob | Goals |
//! |---|---|
//! | Zombie | flee the sun, melee attack (raised arms), stroll, look; targets: last attacker (alerts others), players, villagers, iron golems; burns in the sun; 5 % are babies |
//! | Skeleton | flee the sun, avoid wolves, bow attack, stroll, look; targets: last attacker, players, iron golems; burns in the sun |
//! | Creeper | float, swell and explode, avoid cats and ocelots, chase, stroll, look; targets: players, last attacker; flint and steel ignites it |
//! | Spider | float, leap at the target, melee attack (it forgets the target in the light), stroll, look; targets: last attacker, players (only in the dark); climbs walls |
//! | Cow, pig, sheep, chicken | float, panic, breed, tempt, follow the parent, stroll, look; the sheep eats grass and can be sheared; the cow gives milk; the chicken lays eggs and falls slowly |
//! | Husk | the zombie goals; does not burn in the sun; its hit gives hunger; spawns in deserts |
//! | Stray | the skeleton goals; its arrows give slowness; spawns in snowy biomes |
//! | Zombie villager | the zombie goals; a zombie that kills a villager makes one (normal: 50 %, hard: always) |
//! | Villager | float, flee zombies and illagers, panic, sleep in a bed at night, pick up food, work at a job site, meet at the bell, open and close doors, stroll, look; lightning makes it a witch (see `villager`) |
//! | Wandering trader | float, flee zombies and illagers, panic, stroll, look; it goes away after 48000 ticks |
//! | Iron golem, snow golem | see `golem` |
//! | The other passive mobs | see `passive` |
//! | Witch | float, throw potions (harming, slowness, poison, weakness; healing or regeneration at a hurt raider in a raid), stroll, look; drinks potions (water breathing, fire resistance, healing, swiftness); takes 15 % of magic damage; targets: last attacker, players |
//! | Drowned | the zombie goals, but it attacks only a target in water or at night; throws its trident; goes to water in the day; swims up and walks out to a beach at night; swims up to its target; spawns in water |
//! | Squid | the vanilla pulse swim, swims away from an attacker; spawns in oceans and rivers |
//! | Cod, salmon | panic, flee players, swim around; spawn in oceans and rivers |
//! | Tropical fish, pufferfish, dolphin, glow squid | see `ocean` |
//! | Pillager, vindicator, evoker, vex, ravager | see `illagers`; patrols and raids are in `raids` |
//!
//! Milestone 15 adds: the variants and the panda genes (`variants`), bees and hives (`bees`),
//! turtle eggs, frogspawn and sniffer eggs (`eggs`), riding, taming and breeding of horses,
//! donkeys, mules, llamas and camels (`horses`), villager trades, gossip, reputation and breeding
//! (`trading`, `villager`), and raids (`raids`). Milestone 27 adds saddled pigs and striders that
//! a rider steers with a carrot or a warped fungus on a stick (`riding`).
//!
//! Fish, squid and tadpoles out of water lose air and then take drown damage, and a fish on
//! land flops (see `water`).
//!
//! Some zombies (and husks and zombie villagers) break wooden doors in hard difficulty
//! (`BreakDoor`): `spawn` and natural spawning give the skill to a zombie with the vanilla chance
//! of `door_breaker_chance` (`MobState::can_break_doors`). A zombie with its head in water for
//! 600 ticks becomes a drowned 300 ticks later, and a husk becomes a zombie.
//!
//! A golden apple cures a zombie villager that has weakness: the conversion takes 3600 to 6000
//! ticks (less near iron bars and beds), then it becomes a villager, and the player gets nausea.
//!
//! Natural zombies and skeletons get random armor and zombies a random iron sword or shovel, more
//! often in hard difficulty; a drowned can get a trident or a fishing rod (`equip_randomly`); a
//! mob killed by a player drops each piece with a chance of 8.5 %. A creeper that lightning hits (`lightning::strike`, or `charge_creeper`) is charged:
//! its explosion has a power of 6, and the first zombie, skeleton or creeper that it kills drops
//! its head. A mob that a player killed (or hit in the last 100 ticks) drops experience orbs
//! (`experience::mob_experience`).
//!
//! The spawn light, the burn in the sun and the spider rules use the vanilla "sky darken" value
//! (0 at noon, 11 at midnight) of the instance: `Instance::sky_darken`, from the instance time and
//! the weather. The core clock does not move: use `scaffolding-daylight` (or `/time`) to change
//! it. `MobRules::sky_darkness` replaces the value of all instances with a fixed value.

pub mod goals;
pub mod eggs;
pub mod golem;
pub mod ocean;
pub mod passive;
pub mod spawning;
pub mod variants;
pub mod bees;
pub mod horses;
pub mod illagers;
pub mod raids;
pub mod riding;
pub mod trading;
#[cfg(test)]
mod tests;
pub mod villager;
pub mod water;

use crate::effects::{Effect, EffectType, add_effect};
use crate::survival::{Difficulty, SurvivalRules};
use goals::{
	BreakDoor, Breed, ChaseTarget, DrownedAttack, EatGrass, FleeSun, Float, FollowParent, GoToWater, LeapAtTarget, MobTick, Panic, SpiderAttack, Swell, Tempt, WhenDark, bow_attack, potion_attack,
	trident_attack, zombie_attack,
};
use scaffolding_core::entity::EquipmentSlot;
use scaffolding_core::entity::ai::{AiBehavior, Flee, HurtByTarget, LookAtPlayer, NearestAttackableTarget, Random, RandomLookAround, RandomStroll, TargetFilter};
use scaffolding_core::entity::damage::DamageType;
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::event::{Cancellable, EntityDamage, EntityDeath, GeneratedEntitySpawn, ServerTick};
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::packets::packet_parts::entity::EntityStatusEnum;
use scaffolding_core::sandstone::protocol::packets::{Packet, WorldEventPacket};
use scaffolding_core::sandstone::protocol_types::datatypes::game_types::{Position, WorldEventType};
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtTag};
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::{BlockPos, Entity, EntityId, EntityRef, EntityType, GameContext, Hand, InstanceId, ItemStack, PlayerId, Plugin, Priority, Vec3};

/// The metadata indexes of the mob classes (Java Edition 26.3).
pub mod index {
	/// Byte (`Mob`): 0x01 no AI, 0x02 left-handed, 0x04 aggressive (raised arms, a drawn bow).
	pub const MOB_FLAGS: u8 = 15;
	/// Boolean (`AgeableMob` and `Zombie`): a baby.
	pub const BABY: u8 = 16;
	/// Boolean (`Zombie`): the zombie becomes a drowned (it shakes).
	pub const ZOMBIE_DROWNED_CONVERSION: u8 = 18;
	/// Boolean (`ZombieVillager`): the zombie villager becomes a villager (it shakes).
	pub const ZOMBIE_VILLAGER_CONVERTING: u8 = 19;
	/// Boolean (`Witch`): the witch drinks a potion.
	pub const WITCH_USING_ITEM: u8 = 17;
	/// VarInt (`Creeper`): -1 idle, 1 the fuse burns.
	pub const CREEPER_STATE: u8 = 16;
	/// Boolean (`Creeper`): charged by lightning.
	pub const CREEPER_CHARGED: u8 = 17;
	/// Boolean (`Creeper`): ignited with flint and steel.
	pub const CREEPER_IGNITED: u8 = 18;
	/// Byte (`Spider`): 0x01 climbing.
	pub const SPIDER_FLAGS: u8 = 16;
	/// Byte (`Sheep`): 0x0F the color, 0x10 sheared.
	pub const SHEEP_WOOL: u8 = 18;
}

/// The mob flag "aggressive".
pub const AGGRESSIVE: u8 = 0x04;

/// The vanilla time of a baby: 24000 ticks (20 minutes).
pub const BABY_AGE: i32 = -24000;
/// The time after breeding before an animal can breed again: 6000 ticks.
pub const BREED_COOLDOWN: i32 = 6000;
/// The time of the love mode after the food: 600 ticks.
pub const LOVE_TICKS: i32 = 600;
/// The creeper fuse: 30 ticks.
pub const CREEPER_FUSE: i32 = 30;
/// The ticks with the head in water before a zombie starts to become a drowned.
pub const DROWNING_TICKS: i32 = 600;
/// The ticks of the conversion of a zombie to a drowned (and of a husk to a zombie).
pub const DROWNED_CONVERSION_TICKS: i32 = 300;

/// The mobs of this module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum MobKind {
	Zombie,
	Skeleton,
	Creeper,
	Spider,
	Cow,
	Pig,
	Sheep,
	Chicken,
	Husk,
	Stray,
	ZombieVillager,
	Villager,
	Witch,
	Drowned,
	Squid,
	Cod,
	Salmon,
	IronGolem,
	SnowGolem,
	WanderingTrader,
	Mooshroom,
	Rabbit,
	Horse,
	Donkey,
	Mule,
	Llama,
	TraderLlama,
	Goat,
	Wolf,
	Cat,
	Ocelot,
	Fox,
	PolarBear,
	Panda,
	Turtle,
	Bat,
	Parrot,
	Bee,
	Armadillo,
	Camel,
	Frog,
	Tadpole,
	Axolotl,
	Sniffer,
	Strider,
	TropicalFish,
	Pufferfish,
	Dolphin,
	GlowSquid,
	Pillager,
	Vindicator,
	Evoker,
	Vex,
	Ravager,
}

/// The vanilla spawn category of a mob (each has its own mob cap).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MobCategory {
	Monster,
	Creature,
	/// Squid (vanilla mob cap 5).
	WaterCreature,
	/// Fish (vanilla mob cap 20).
	WaterAmbient,
	/// Bats (vanilla mob cap 15).
	Ambient,
	/// Axolotls (vanilla mob cap 5).
	Axolotls,
	/// Glow squid (vanilla mob cap 5).
	UndergroundWaterCreature,
	/// No natural spawning and no mob cap (a villager, the golems).
	Misc,
}

impl MobCategory {
	/// The vanilla despawn distances of the mobs that are not persistent: a mob despawns at once
	/// farther than the first value from all players, and with a chance of 1 in 800 in each tick
	/// farther than the second value. `None` for a category with no despawn.
	pub fn despawn_distances(self) -> Option<(f64, f64)> {
		match self {
			MobCategory::Monster | MobCategory::WaterCreature | MobCategory::Ambient | MobCategory::Axolotls | MobCategory::UndergroundWaterCreature => Some((128.0, 32.0)),
			MobCategory::WaterAmbient => Some((64.0, 32.0)),
			MobCategory::Creature | MobCategory::Misc => None,
		}
	}
}

impl MobKind {
	pub const ALL: [MobKind; 54] = [
		MobKind::Zombie,
		MobKind::Skeleton,
		MobKind::Creeper,
		MobKind::Spider,
		MobKind::Cow,
		MobKind::Pig,
		MobKind::Sheep,
		MobKind::Chicken,
		MobKind::Husk,
		MobKind::Stray,
		MobKind::ZombieVillager,
		MobKind::Villager,
		MobKind::Witch,
		MobKind::Drowned,
		MobKind::Squid,
		MobKind::Cod,
		MobKind::Salmon,
		MobKind::IronGolem,
		MobKind::SnowGolem,
		MobKind::WanderingTrader,
		MobKind::Mooshroom,
		MobKind::Rabbit,
		MobKind::Horse,
		MobKind::Donkey,
		MobKind::Mule,
		MobKind::Llama,
		MobKind::TraderLlama,
		MobKind::Goat,
		MobKind::Wolf,
		MobKind::Cat,
		MobKind::Ocelot,
		MobKind::Fox,
		MobKind::PolarBear,
		MobKind::Panda,
		MobKind::Turtle,
		MobKind::Bat,
		MobKind::Parrot,
		MobKind::Bee,
		MobKind::Armadillo,
		MobKind::Camel,
		MobKind::Frog,
		MobKind::Tadpole,
		MobKind::Axolotl,
		MobKind::Sniffer,
		MobKind::Strider,
		MobKind::TropicalFish,
		MobKind::Pufferfish,
		MobKind::Dolphin,
		MobKind::GlowSquid,
		MobKind::Pillager,
		MobKind::Vindicator,
		MobKind::Evoker,
		MobKind::Vex,
		MobKind::Ravager,
	];

	/// The vanilla entity type name, for example `"zombie"`.
	pub fn name(self) -> &'static str {
		match self {
			MobKind::Zombie => "zombie",
			MobKind::Skeleton => "skeleton",
			MobKind::Creeper => "creeper",
			MobKind::Spider => "spider",
			MobKind::Cow => "cow",
			MobKind::Pig => "pig",
			MobKind::Sheep => "sheep",
			MobKind::Chicken => "chicken",
			MobKind::Husk => "husk",
			MobKind::Stray => "stray",
			MobKind::ZombieVillager => "zombie_villager",
			MobKind::Villager => "villager",
			MobKind::Witch => "witch",
			MobKind::Drowned => "drowned",
			MobKind::Squid => "squid",
			MobKind::Cod => "cod",
			MobKind::Salmon => "salmon",
			MobKind::IronGolem => "iron_golem",
			MobKind::SnowGolem => "snow_golem",
			MobKind::WanderingTrader => "wandering_trader",
			MobKind::Mooshroom => "mooshroom",
			MobKind::Rabbit => "rabbit",
			MobKind::Horse => "horse",
			MobKind::Donkey => "donkey",
			MobKind::Mule => "mule",
			MobKind::Llama => "llama",
			MobKind::TraderLlama => "trader_llama",
			MobKind::Goat => "goat",
			MobKind::Wolf => "wolf",
			MobKind::Cat => "cat",
			MobKind::Ocelot => "ocelot",
			MobKind::Fox => "fox",
			MobKind::PolarBear => "polar_bear",
			MobKind::Panda => "panda",
			MobKind::Turtle => "turtle",
			MobKind::Bat => "bat",
			MobKind::Parrot => "parrot",
			MobKind::Bee => "bee",
			MobKind::Armadillo => "armadillo",
			MobKind::Camel => "camel",
			MobKind::Frog => "frog",
			MobKind::Tadpole => "tadpole",
			MobKind::Axolotl => "axolotl",
			MobKind::Sniffer => "sniffer",
			MobKind::Strider => "strider",
			MobKind::TropicalFish => "tropical_fish",
			MobKind::Pufferfish => "pufferfish",
			MobKind::Dolphin => "dolphin",
			MobKind::GlowSquid => "glow_squid",
			MobKind::Pillager => "pillager",
			MobKind::Vindicator => "vindicator",
			MobKind::Evoker => "evoker",
			MobKind::Vex => "vex",
			MobKind::Ravager => "ravager",
		}
	}

	pub fn from_name(name: &str) -> Option<Self> {
		let name = name.trim_start_matches("minecraft:");
		Self::ALL.into_iter().find(|k| k.name() == name)
	}

	pub fn entity_type(self) -> EntityType {
		EntityType::from_name(self.name()).expect("a vanilla entity type")
	}

	pub fn category(self) -> MobCategory {
		match self {
			MobKind::Zombie | MobKind::Skeleton | MobKind::Creeper | MobKind::Spider | MobKind::Husk | MobKind::Stray | MobKind::ZombieVillager | MobKind::Witch | MobKind::Drowned | MobKind::Pillager | MobKind::Vindicator | MobKind::Evoker | MobKind::Vex | MobKind::Ravager => {
				MobCategory::Monster
			}
			MobKind::Squid | MobKind::Dolphin => MobCategory::WaterCreature,
			MobKind::Cod | MobKind::Salmon | MobKind::Tadpole | MobKind::TropicalFish | MobKind::Pufferfish => MobCategory::WaterAmbient,
			MobKind::GlowSquid => MobCategory::UndergroundWaterCreature,
			MobKind::Villager | MobKind::IronGolem | MobKind::SnowGolem | MobKind::WanderingTrader => MobCategory::Misc,
			MobKind::Bat => MobCategory::Ambient,
			MobKind::Axolotl => MobCategory::Axolotls,
			_ => MobCategory::Creature,
		}
	}

	/// True for the zombies: the zombie, the husk, the zombie villager and the drowned.
	pub fn is_zombie(self) -> bool {
		matches!(self, MobKind::Zombie | MobKind::Husk | MobKind::ZombieVillager | MobKind::Drowned)
	}

	/// True for the zombies that can get the door breaking skill (not the drowned).
	pub fn can_break_doors(self) -> bool {
		matches!(self, MobKind::Zombie | MobKind::Husk | MobKind::ZombieVillager)
	}

	/// True for the mobs that spawn in water: the drowned, the squid, the fish, the dolphin and
	/// the axolotl.
	pub fn spawns_in_water(self) -> bool {
		matches!(
			self,
			MobKind::Drowned | MobKind::Squid | MobKind::GlowSquid | MobKind::Cod | MobKind::Salmon | MobKind::TropicalFish | MobKind::Pufferfish | MobKind::Dolphin | MobKind::Axolotl
		)
	}

	/// True for the mobs that live in water and lose air on land: the squid, the fish and the
	/// tadpole.
	pub fn needs_water(self) -> bool {
		matches!(self, MobKind::Squid | MobKind::GlowSquid | MobKind::Cod | MobKind::Salmon | MobKind::TropicalFish | MobKind::Pufferfish | MobKind::Tadpole)
	}

	/// True for the fish: the cod, the salmon, the tropical fish and the pufferfish.
	pub fn is_fish(self) -> bool {
		matches!(self, MobKind::Cod | MobKind::Salmon | MobKind::TropicalFish | MobKind::Pufferfish)
	}

	/// True for the skeletons: the skeleton and the stray.
	pub fn is_skeleton(self) -> bool {
		matches!(self, MobKind::Skeleton | MobKind::Stray)
	}

	/// True for the animals: the mobs that can have babies, eat food and (most of them) breed.
	pub fn is_animal(self) -> bool {
		matches!(self.category(), MobCategory::Creature | MobCategory::Axolotls)
	}

	/// True for the undead mobs that burn in the sun.
	pub fn burns_in_sun(self) -> bool {
		matches!(self, MobKind::Zombie | MobKind::Skeleton | MobKind::Stray | MobKind::ZombieVillager | MobKind::Drowned)
	}

	/// The head that the mob drops when a charged creeper kills it.
	pub fn head(self) -> Option<&'static str> {
		match self {
			MobKind::Zombie => Some("zombie_head"),
			MobKind::Skeleton => Some("skeleton_skull"),
			MobKind::Creeper => Some("creeper_head"),
			_ => None,
		}
	}

	/// The items that make the animal follow a player, and that it eats for the love mode.
	pub fn food(self) -> &'static [&'static str] {
		match self {
			MobKind::Cow | MobKind::Sheep => &["minecraft:wheat"],
			MobKind::Pig => &["minecraft:carrot", "minecraft:potato", "minecraft:beetroot"],
			MobKind::Chicken => &[
				"minecraft:wheat_seeds",
				"minecraft:melon_seeds",
				"minecraft:pumpkin_seeds",
				"minecraft:beetroot_seeds",
				"minecraft:torchflower_seeds",
				"minecraft:pitcher_pod",
			],
			kind => passive::food(kind),
		}
	}
}

/// The vanilla state of a mob of this module (an attachment on the entity).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MobState {
	pub kind: MobKind,
	/// The age of an animal: less than 0 is a baby (it grows up at 0), more than 0 is the time
	/// before it can breed again. A baby zombie has -1 for all time.
	pub age: i32,
	/// The ticks of love mode that are left.
	pub love: i32,
	/// The player that fed the animal.
	#[serde(skip)]
	pub love_cause: Option<PlayerId>,
	/// The sheep wool color (0 to 15, the dye order).
	pub color: u8,
	pub sheared: bool,
	/// The ticks before the chicken lays an egg.
	pub egg_time: i32,
	/// The creeper fuse: 0 to `CREEPER_FUSE`.
	pub swell: i32,
	/// 1 while the creeper fuse burns, -1 otherwise.
	pub swell_dir: i32,
	pub ignited: bool,
	pub charged: bool,
	/// Sunlight contributed to the current fire.
	pub sun_fire: bool,
	/// A mob that never despawns (a mob from breeding or from `spawn`). Natural monsters are not
	/// persistent.
	pub persistent: bool,
	/// A zombie that breaks wooden doors in hard difficulty (`BreakDoor`). False after `create`;
	/// `spawn` and natural spawning set it with the chance of `door_breaker_chance`.
	pub can_break_doors: bool,
	/// A charged creeper that made a mob drop its head (one head for each explosion).
	pub head_dropped: bool,
	/// The ticks of a conversion that are left: a zombie villager that becomes a villager (a
	/// cure), or a zombie that becomes a drowned. 0 is no conversion.
	#[serde(default)]
	pub conversion: i32,
	/// The player that cured the zombie villager: it gets nausea at the end of the cure.
	#[serde(skip)]
	pub cured_by: Option<PlayerId>,
	/// The ticks that a zombie has its head in water (for the conversion to a drowned).
	#[serde(default)]
	pub water_ticks: i32,
	/// The ticks of the potion that a witch drinks that are left. 0 is no potion.
	#[serde(default)]
	pub drink_ticks: i32,
	/// The air of a water mob (300 ticks) or an axolotl (6000 ticks) out of water.
	#[serde(default = "default_air")]
	pub air: i32,
	/// The point that a drowned swims to at night: the surface, or a beach (`water`).
	#[serde(skip)]
	pub land_goal: Option<Vec3>,
	/// The UUID of the owner of a tame wolf, cat or parrot.
	#[serde(default)]
	pub owner: Option<uuid::Uuid>,
	/// A tame mob that sits.
	#[serde(default)]
	pub sitting: bool,
	/// An ocelot that trusts players.
	#[serde(default)]
	pub trusting: bool,
	/// An iron golem that a player made.
	#[serde(default)]
	pub player_created: bool,
	/// The bed of a villager, or the home beach of a turtle.
	#[serde(default)]
	pub home: Option<[i32; 3]>,
	/// The job site of a villager.
	#[serde(default)]
	pub job_site: Option<[i32; 3]>,
	/// The bell of a villager.
	#[serde(default)]
	pub meeting_point: Option<[i32; 3]>,
	/// The profession of a villager (`villager::PROFESSIONS`).
	#[serde(default)]
	pub profession: i32,
	/// The type of a villager (`villager::villager_type`).
	#[serde(default)]
	pub variant: i32,
	/// A villager that got its type.
	#[serde(default)]
	pub initialized: bool,
	/// A villager that sleeps in its bed.
	#[serde(default)]
	pub sleeping: bool,
	/// A turtle or a frog that carries eggs.
	#[serde(default)]
	pub has_egg: bool,
	/// A bee that stung (it dies some time later).
	#[serde(default)]
	pub has_stung: bool,
	/// A bee with nectar (from a flower; it goes to its hive and makes honey).
	#[serde(default)]
	pub nectar: bool,
	/// The crops that a bee grew with its nectar.
	#[serde(default)]
	pub crops_grown: u8,
	/// The temper of an untame horse, donkey, mule or llama (`horses`).
	#[serde(default)]
	pub temper: i32,
	/// The movement speed and the jump strength of a horse, donkey, mule, llama or camel (0 for
	/// the default of the kind).
	#[serde(default)]
	pub speed: f32,
	#[serde(default)]
	pub jump: f32,
	/// A donkey, mule or llama with a chest.
	#[serde(default)]
	pub chest: bool,
	/// The strength of a llama (1 to 5).
	#[serde(default)]
	pub strength: u8,
	/// The level of a villager (1 novice to 5 master; 0 is 1) and its trade experience.
	#[serde(default)]
	pub villager_level: i32,
	#[serde(default)]
	pub villager_xp: i32,
	/// The villager reached the experience of the next level; it gets the level when the trade
	/// window closes.
	#[serde(default)]
	pub level_up_pending: bool,
	/// The restocks of a villager: the day, the restocks on that day and the tick of the last one.
	#[serde(default)]
	pub restock_day: i64,
	#[serde(default)]
	pub restocks: u8,
	#[serde(default)]
	pub last_restock: u64,
	/// The gossip of a villager about players (`trading`).
	#[serde(default)]
	pub gossips: Vec<trading::Gossip>,
	/// The day of the last gossip decay of a villager.
	#[serde(default)]
	pub gossip_day: i64,
	/// The food of a villager (bread 4, carrots, potatoes and beetroots 1), for breeding.
	#[serde(default)]
	pub food: i32,
	/// The wheat of a farmer villager that did not make bread yet (3 wheat make 1 bread).
	#[serde(default)]
	pub wheat: i32,
	/// A timer of the kind: the scute of an armadillo, the despawn of a wandering trader, the
	/// golem summon of a villager, the time since the sting of a bee, the play dead of an
	/// axolotl.
	#[serde(default)]
	pub timer: i32,
	/// A state of the kind: the roll of an armadillo.
	#[serde(default)]
	pub phase: i32,
	/// The ticks with no threat (an armadillo).
	#[serde(default)]
	pub calm: i32,
	/// The blocks that a sniffer dug (the last 20).
	#[serde(default)]
	pub explored: Vec<[i32; 3]>,
	/// The main gene and the hidden gene of a panda (`variants::PandaGene`).
	#[serde(default)]
	pub genes: [u8; 2],
	/// The collar color of a tame wolf or cat (a dye color; red when `None`).
	#[serde(default)]
	pub collar: Option<u8>,
	/// A patrol captain or the captain of a raid wave (it has the ominous banner).
	#[serde(default)]
	pub captain: bool,
	/// A member of a patrol.
	#[serde(default)]
	pub patrolling: bool,
	/// The far point of the walk of a patrol captain.
	#[serde(default)]
	pub patrol_target: Option<[i32; 3]>,
	/// The raid of a raider (`raids::Raid::id`).
	#[serde(skip)]
	pub raid: Option<u32>,
	/// The network ID of the evoker of a vex.
	#[serde(skip)]
	pub vex_owner: Option<i32>,
}

fn default_air() -> i32 {
	water::WATER_MOB_AIR
}

impl MobState {
	pub fn new(kind: MobKind) -> Self {
		Self {
			kind,
			age: 0,
			love: 0,
			love_cause: None,
			color: 0,
			sheared: false,
			egg_time: 6000,
			swell: 0,
			swell_dir: -1,
			ignited: false,
			charged: false,
			sun_fire: false,
			persistent: true,
			can_break_doors: false,
			head_dropped: false,
			conversion: 0,
			cured_by: None,
			water_ticks: 0,
			drink_ticks: 0,
			air: if kind == MobKind::Axolotl {
				passive::AXOLOTL_AIR
			} else {
				water::WATER_MOB_AIR
			},
			land_goal: None,
			owner: None,
			sitting: false,
			trusting: false,
			player_created: false,
			home: None,
			job_site: None,
			meeting_point: None,
			profession: 0,
			variant: 2,
			initialized: false,
			sleeping: false,
			has_egg: false,
			has_stung: false,
			nectar: false,
			crops_grown: 0,
			temper: 0,
			speed: 0.0,
			jump: 0.0,
			chest: false,
			strength: 0,
			villager_level: 1,
			villager_xp: 0,
			level_up_pending: false,
			restock_day: 0,
			restocks: 0,
			last_restock: 0,
			gossips: Vec::new(),
			gossip_day: 0,
			food: 0,
			wheat: 0,
			timer: match kind {
				MobKind::WanderingTrader => villager::TRADER_DESPAWN_DELAY,
				_ => 0,
			},
			phase: 0,
			calm: 0,
			explored: Vec::new(),
			genes: [0, 0],
			collar: None,
			captain: false,
			patrolling: false,
			patrol_target: None,
			raid: None,
			vex_owner: None,
		}
	}

	pub fn is_baby(&self) -> bool {
		self.age < 0
	}

	/// True if an adult animal can go into love mode now.
	pub fn can_fall_in_love(&self) -> bool {
		self.age == 0 && self.love <= 0
	}
}

/// The vanilla state of a mob, or `None` if the entity is not a mob of this module.
pub fn mob_state(ctx: &GameContext, entity: EntityId) -> Option<&MobState> {
	ctx.entities.get(entity)?.get::<MobState>()
}

pub fn mob_state_mut(ctx: &mut GameContext, entity: EntityId) -> Option<&mut MobState> {
	ctx.entities.get_mut(entity)?.get_mut::<MobState>()
}

/// The rules of `MobsPlugin` (a resource). The mobs use the defaults when the plugin is not
/// enabled.
#[derive(Debug, Clone)]
pub struct MobRules {
	/// The vanilla game rule `mob_griefing`: creepers break blocks, sheep eat grass. The default
	/// is true.
	pub mob_griefing: bool,
	/// A fixed vanilla sky darken value (0 at noon to 11 at midnight) for all instances. `None`
	/// uses the time and the weather of each instance (`Instance::sky_darken`). The default is
	/// `None`.
	pub sky_darkness: Option<u8>,
	/// Drop items on death (the vanilla loot). The default is true.
	pub drops: bool,
	/// Natural spawning (the vanilla game rule `spawn_mobs`). The default is true.
	pub natural_spawning: bool,
	/// The mob cap of monsters (vanilla 70) and creatures (vanilla 10), for 289 chunks.
	pub monster_cap: u32,
	pub creature_cap: u32,
	/// The mob cap of squid (vanilla 5) and fish (vanilla 20), for 289 chunks.
	pub water_creature_cap: u32,
	pub water_ambient_cap: u32,
	/// The mob cap of bats (vanilla 15) and axolotls (vanilla 5), for 289 chunks.
	pub ambient_cap: u32,
	pub axolotl_cap: u32,
	/// The mob cap of glow squid (vanilla 5), for 289 chunks.
	pub underground_water_creature_cap: u32,
	/// Pillager patrols (the vanilla game rule `spawn_patrols`). The default is true.
	pub patrols: bool,
}

impl Default for MobRules {
	fn default() -> Self {
		Self {
			mob_griefing: true,
			sky_darkness: None,
			drops: true,
			natural_spawning: true,
			monster_cap: 70,
			creature_cap: 10,
			water_creature_cap: 5,
			water_ambient_cap: 20,
			ambient_cap: 15,
			axolotl_cap: 5,
			underground_water_creature_cap: 5,
			patrols: true,
		}
	}
}

impl MobRules {
	pub fn get(ctx: &GameContext) -> MobRules {
		ctx.resources.get::<MobRules>().cloned().unwrap_or_default()
	}

	pub fn get_mut(ctx: &mut GameContext) -> Option<&mut MobRules> {
		ctx.resources.get_mut::<MobRules>()
	}

	/// The sky darken value of an instance: the fixed `sky_darkness`, or the value from the time
	/// and the weather of the instance. 0 for an instance that does not exist.
	pub fn sky_darkness_in(&self, ctx: &GameContext, instance: InstanceId) -> u8 {
		match self.sky_darkness {
			Some(darkness) => darkness,
			None => ctx.instances.get(instance).map_or(0, |i| i.sky_darken()),
		}
	}

	/// True in the day of an instance (a sky darken value less than 4), when undead mobs burn.
	pub fn is_day_in(&self, ctx: &GameContext, instance: InstanceId) -> bool {
		self.sky_darkness_in(ctx, instance) < 4
	}

	/// The mob cap of a category, for 289 chunks.
	pub fn cap(&self, category: MobCategory) -> u32 {
		match category {
			MobCategory::Monster => self.monster_cap,
			MobCategory::Creature => self.creature_cap,
			MobCategory::WaterCreature => self.water_creature_cap,
			MobCategory::WaterAmbient => self.water_ambient_cap,
			MobCategory::Ambient => self.ambient_cap,
			MobCategory::Axolotls => self.axolotl_cap,
			MobCategory::UndergroundWaterCreature => self.underground_water_creature_cap,
			MobCategory::Misc => 0,
		}
	}
}

/// The sky darken value of an instance for the mob rules (see `MobRules::sky_darkness_in`).
pub fn sky_darkness(ctx: &GameContext, instance: InstanceId) -> u8 {
	MobRules::get(ctx).sky_darkness_in(ctx, instance)
}

/// True in the day of an instance for the mob rules (see `MobRules::is_day_in`).
pub fn is_day(ctx: &GameContext, instance: InstanceId) -> bool {
	sky_darkness(ctx, instance) < 4
}

/// The difficulty of `SurvivalPlugin`, or normal.
pub fn difficulty(ctx: &GameContext) -> Difficulty {
	SurvivalRules::get(ctx).map(|r| r.difficulty).unwrap_or_default()
}

/// The vanilla regional difficulty (`DifficultyInstance`): from 0 (peaceful) to 6.75 (hard, an
/// old world at full moon in a chunk where players stayed long). `game_time` is the age of the
/// world in ticks, `inhabited` the ticks that players were in the chunk, and `moon` the moon
/// brightness (1 at full moon, 0 at new moon).
pub fn regional_difficulty(difficulty: Difficulty, game_time: i64, inhabited: i64, moon: f32) -> f32 {
	let id = match difficulty {
		Difficulty::Peaceful => return 0.0,
		Difficulty::Easy => 1.0,
		Difficulty::Normal => 2.0,
		Difficulty::Hard => 3.0,
	};
	let g = ((game_time as f32 - 72000.0) / 1_440_000.0).clamp(0.0, 1.0) * 0.25;
	let inhabited_part = if difficulty == Difficulty::Hard {
		1.0
	} else {
		0.75
	};
	let mut h = (inhabited as f32 / 3_600_000.0).clamp(0.0, 1.0) * inhabited_part + (moon * 0.25).clamp(0.0, g);
	if difficulty == Difficulty::Easy {
		h *= 0.5;
	}
	id * (0.75 + g + h)
}

/// The vanilla "special multiplier" of a regional difficulty: 0 at 2 or less, 1 at 4 or more.
pub fn special_multiplier(regional: f32) -> f32 {
	((regional - 2.0) / 2.0).clamp(0.0, 1.0)
}

/// The vanilla moon brightness of a day: 1 at full moon (day 0), 0 at new moon (day 4).
pub fn moon_brightness(day: i64) -> f32 {
	const PHASES: [f32; 8] = [1.0, 0.75, 0.5, 0.25, 0.0, 0.25, 0.5, 0.75];
	PHASES[day.rem_euclid(8) as usize]
}

/// The vanilla chance that a new zombie can break doors: 10 % of the special multiplier of the
/// regional difficulty of the instance (with the world age and the moon of the instance; the
/// time that players stayed in the chunk does not count). It is 0 in easy and normal
/// difficulty, 1.25 % in a new world in hard difficulty, and at most 10 %.
pub fn door_breaker_chance(ctx: &GameContext, instance: InstanceId) -> f64 {
	let Some(world) = ctx.instances.get(instance) else { return 0.0 };
	let time = world.time();
	let regional = regional_difficulty(difficulty(ctx), time.age(), 0, moon_brightness(time.day()));
	special_multiplier(regional) as f64 * 0.1
}

/// The vanilla light level for the mob rules at a block: the larger of the sky light minus the
/// sky darkness and the block light. `None` if the chunk is not loaded or not lit.
pub fn light_level(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> Option<u8> {
	let world = ctx.instances.get(instance)?;
	let sky = world.sky_light(pos)?;
	let block = world.block_light(pos)?;
	Some(sky.saturating_sub(sky_darkness(ctx, instance)).max(block))
}

/// The vanilla brightness from a light level (for a dimension with no ambient light).
pub fn brightness(level: u8) -> f32 {
	let f = level.min(15) as f32 / 15.0;
	f / (4.0 - 3.0 * f)
}

// ---------------------------------------------------------------------------------------------
// Making mobs
// ---------------------------------------------------------------------------------------------

/// A mob entity with the vanilla goals of the kind, physics, health and metadata. A sheep gets
/// a random natural color, and a chicken a random egg time.
pub fn create(kind: MobKind, position: Vec3) -> Entity {
	create_with(kind, position, false)
}

/// A baby mob (an animal, or a baby zombie). The other kinds give an adult.
pub fn create_baby(kind: MobKind, position: Vec3) -> Entity {
	create_with(kind, position, true)
}

fn create_with(kind: MobKind, position: Vec3, baby: bool) -> Entity {
	let ty = kind.entity_type();
	let baby = baby && (kind.is_animal() || kind.is_zombie() || kind == MobKind::Villager);
	let mut random = scaffolding_core::entity::ai::Random::from_counter();
	let mut state = MobState::new(kind);
	if baby {
		state.age = if kind.is_zombie() {
			-1
		} else {
			BABY_AGE
		};
	}
	if kind == MobKind::Sheep {
		state.color = random_sheep_color(random.below(100_000));
	}
	if kind == MobKind::Chicken {
		state.egg_time = 6000 + random.below(6000) as i32;
	}
	if kind == MobKind::Armadillo {
		state.timer = 6000 + random.below(6000) as i32;
	}
	if kind == MobKind::Tadpole {
		// A tadpole becomes a frog after 24000 ticks (it is not a baby mob).
		state.age = BABY_AGE;
	}
	let mut e = Entity::new(ty, position).with_rotation(random.range(-180.0, 180.0) as f32, 0.0).with_ai(mob_ai(&state));
	if baby {
		if let Some(p) = e.physics_mut() {
			p.width *= 0.5;
			p.height *= 0.5;
		}
		e.metadata_mut().set(index::BABY, MetadataValue::Boolean(true));
	}
	match kind {
		MobKind::Skeleton | MobKind::Stray => e.set_equipment(EquipmentSlot::MainHand, ItemStack::of("bow")),
		MobKind::Sheep => e.metadata_mut().set(index::SHEEP_WOOL, MetadataValue::Byte(state.color)),
		MobKind::Creeper => e.metadata_mut().set(index::CREEPER_STATE, MetadataValue::VarInt(VarInt(-1))),
		_ => {}
	}
	passive::configure_physics(kind, &mut e);
	illagers::configure_physics(kind, &mut e);
	illagers::equip(kind, &mut e);
	e.attach(state);
	ocean::init(kind, &mut e, &mut random);
	horses::init(kind, &mut e, &mut random);
	e
}

fn mob_ai(state: &MobState) -> AiBehavior {
	let kind = state.kind;
	let mut ai = goal_set(kind, kind.entity_type());
	if state.is_baby() && kind.is_zombie() {
		// Vanilla: a baby zombie is 50 % faster.
		ai.mob.movement_speed *= 1.5;
	}
	if kind == MobKind::Drowned {
		// A drowned walks on the floor under water as on land.
		ai.mob.navigator.options.water_cost = 0.0;
	}
	passive::configure(kind, &mut ai);
	variants::configure(state, &mut ai);
	horses::configure(state, &mut ai);
	riding::configure(kind, &mut ai);
	illagers::configure(kind, &mut ai);
	if matches!(kind, MobKind::IronGolem | MobKind::SnowGolem) {
		ai.on_interact(|ctx, entity, player, hand| {
			golem::interact(ctx, entity, player, hand);
		})
	} else if kind.is_animal() || kind == MobKind::Tadpole {
		let food = kind.food();
		ai.on_interact(move |ctx, entity, player, hand| {
			if !riding::interact(ctx, entity, player, hand) && !horses::interact(ctx, entity, player, hand) && !passive::interact(ctx, entity, player, hand) {
				interact(ctx, entity, player, hand, food);
			}
		})
	} else if kind == MobKind::Dolphin {
		ai.on_interact(|ctx, entity, player, hand| {
			ocean::feed_dolphin(ctx, entity, player, hand);
		})
	} else if matches!(kind, MobKind::Villager | MobKind::WanderingTrader) {
		ai.on_interact(|ctx, entity, player, _| {
			trading::interact(ctx, entity, player);
		})
	} else if kind == MobKind::Creeper {
		ai.on_interact(ignite_creeper)
	} else if kind == MobKind::ZombieVillager {
		ai.on_interact(start_cure)
	} else {
		ai
	}
}

fn save_mob(entity: &Entity) -> Option<NbtCompound> {
	let state = entity.get::<MobState>()?;
	let mut nbt = NbtCompound::new_no_name();
	nbt.add("state", serde_json::to_string(state).ok()?);
	horses::save_chest(entity, &mut nbt);
	trading::save_offers(entity, &mut nbt);
	Some(nbt)
}

/// Older versions put the bee flags (a Byte at index 18) on each loaded mob, and the core saves
/// the metadata with the entity. Other mobs have no Byte at index 18, or no index 18 at all, so
/// the client disconnects with "Network Protocol Error". Remove the Byte, and make the values of
/// the mobs that have a Byte at index 18 again from the state (`horses::apply_metadata` and
/// `bees::set_flags_of` make theirs after this).
fn repair_index_18(entity: &mut Entity, state: &MobState) {
	if state.kind == MobKind::Bee || !matches!(entity.metadata().get(18), Some(MetadataValue::Byte(_))) {
		return;
	}
	let metadata = entity.metadata_mut();
	metadata.remove(18);
	match state.kind {
		MobKind::Sheep => {
			let sheared = if state.sheared { 0x10 } else { 0 };
			metadata.set(index::SHEEP_WOOL, MetadataValue::Byte(state.color | sheared));
		}
		MobKind::Wolf | MobKind::Cat | MobKind::Parrot if state.owner.is_some() => {
			let sitting = if state.sitting { passive::SITTING } else { 0 };
			metadata.set(passive::meta::TAME_FLAGS, MetadataValue::Byte(passive::TAMED | sitting));
		}
		_ => {}
	}
}

fn load_mob(entity: &mut Entity, nbt: &NbtCompound) -> anyhow::Result<()> {
	let state: MobState = serde_json::from_str(&nbt.get_string("state").ok_or_else(|| anyhow::anyhow!("missing mob state"))?)?;
	anyhow::ensure!(state.kind.entity_type() == entity.entity_type(), "saved mob kind does not match the entity");
	entity.set_behavior(mob_ai(&state));
	if entity.physics().is_none() {
		// A mob saved with no physics (an older generated mob) gets the physics of its kind.
		let made = create_with(state.kind, entity.position(), state.is_baby());
		entity.set_physics(made.physics().cloned());
	}
	repair_index_18(entity, &state);
	entity.attach(state);
	variants::apply_metadata(entity);
	bees::set_flags_of(entity);
	horses::apply_metadata(entity);
	horses::load_chest(entity, nbt);
	trading::load_offers(entity, nbt);
	Ok(())
}

/// The vanilla goals of a kind.
fn goal_set(kind: MobKind, ty: EntityType) -> AiBehavior {
	let ai = AiBehavior::new(ty).goal(-1, MobTick::new());
	let ai = if kind.burns_in_sun() {
		ai.goal(1, FleeSun::new(1.0))
	} else {
		ai
	};
	let iron_golem = EntityType::from_name("iron_golem").expect("vanilla");
	match kind {
		MobKind::Drowned => ai
			.goal(1, GoToWater::new(1.0))
			.goal(2, trident_attack())
			.goal(2, DrownedAttack(zombie_attack()))
			.goal(5, water::DrownedGoToBeach::new(1.0))
			.goal(6, water::DrownedSwimUp::new(1.0))
			.goal(7, RandomStroll::new(1.0))
			.goal(8, LookAtPlayer::new(8.0))
			.goal(8, RandomLookAround::new())
			.target_goal(1, HurtByTarget::new().alerting_others())
			.target_goal(2, NearestAttackableTarget::new(TargetFilter::players().with(goals::drowned_target_ok), 35.0))
			.target_goal(
				3,
				NearestAttackableTarget::new(TargetFilter::types(["villager", "wandering_trader"].iter().filter_map(|n| EntityType::from_name(n))), 35.0).with_must_see(false),
			)
			.target_goal(3, NearestAttackableTarget::new(TargetFilter::types([iron_golem]), 35.0)),
		MobKind::Pillager | MobKind::Vindicator | MobKind::Evoker | MobKind::Vex | MobKind::Ravager => illagers::goals(kind, ai),
		MobKind::Witch => ai
			.goal(1, Float)
			.goal(2, potion_attack())
			.goal(3, RandomStroll::new(1.0))
			.goal(3, LookAtPlayer::new(8.0))
			.goal(3, RandomLookAround::new())
			.target_goal(1, HurtByTarget::new())
			.target_goal(2, illagers::HealRaiders::default())
			.target_goal(3, NearestAttackableTarget::players(16.0)),
		MobKind::Squid => ai.goal(0, water::SquidSwim::new()),
		MobKind::Cod | MobKind::Salmon => ai
			.goal(0, Panic::new(1.25))
			.goal(2, Flee::new(TargetFilter::players(), 8.0, 1.6, 1.4))
			.goal(4, RandomStroll::new(1.0).with_interval(40)),
		MobKind::Zombie | MobKind::Husk | MobKind::ZombieVillager => ai
			.goal(1, BreakDoor::new())
			.goal(2, zombie_attack())
			.goal(7, RandomStroll::new(1.0))
			.goal(8, LookAtPlayer::new(8.0))
			.goal(8, RandomLookAround::new())
			.target_goal(1, HurtByTarget::new().alerting_others())
			.target_goal(2, NearestAttackableTarget::players(35.0))
			.target_goal(
				3,
				NearestAttackableTarget::new(TargetFilter::types(["villager", "wandering_trader"].iter().filter_map(|n| EntityType::from_name(n))), 35.0).with_must_see(false),
			)
			.target_goal(3, NearestAttackableTarget::new(TargetFilter::types([iron_golem]), 35.0)),
		MobKind::Skeleton | MobKind::Stray => ai
			.goal(3, Flee::new(TargetFilter::types([EntityType::from_name("wolf").expect("vanilla")]), 6.0, 1.0, 1.2))
			.goal(4, bow_attack())
			.goal(5, RandomStroll::new(1.0))
			.goal(6, LookAtPlayer::new(8.0))
			.goal(6, RandomLookAround::new())
			.target_goal(1, HurtByTarget::new())
			.target_goal(2, NearestAttackableTarget::players(16.0))
			.target_goal(3, NearestAttackableTarget::new(TargetFilter::types([iron_golem]), 16.0)),
		MobKind::Creeper => ai
			.goal(1, Float)
			.goal(2, Swell::new())
			.goal(
				3,
				scaffolding_core::entity::ai::Flee::new(TargetFilter::types(["ocelot", "cat"].iter().filter_map(|n| EntityType::from_name(n))), 6.0, 1.0, 1.2),
			)
			.goal(4, ChaseTarget::new(1.0))
			.goal(5, RandomStroll::new(0.8))
			.goal(6, LookAtPlayer::new(8.0))
			.goal(6, RandomLookAround::new())
			.target_goal(1, NearestAttackableTarget::players(16.0))
			.target_goal(2, HurtByTarget::new()),
		MobKind::Spider => ai
			.goal(1, Float)
			.goal(3, LeapAtTarget::new(0.4))
			.goal(4, SpiderAttack::new())
			.goal(5, RandomStroll::new(0.8))
			.goal(6, LookAtPlayer::new(8.0))
			.goal(6, RandomLookAround::new())
			.target_goal(1, HurtByTarget::new())
			.target_goal(2, WhenDark(NearestAttackableTarget::players(16.0)))
			.target_goal(3, WhenDark(NearestAttackableTarget::new(TargetFilter::types([iron_golem]), 16.0))),
		MobKind::Cow => animal(ai, kind, 2.0, 1.25, 1.25),
		MobKind::Pig => animal(ai, kind, 1.25, 1.2, 1.1),
		MobKind::Chicken => animal(ai, kind, 1.4, 1.0, 1.1),
		MobKind::Sheep => ai
			.goal(0, Float)
			.goal(1, Panic::new(1.25))
			.goal(2, Breed::new(1.0))
			.goal(3, Tempt::new(1.1, kind.food()))
			.goal(4, FollowParent::new(1.1))
			.goal(5, EatGrass::new())
			.goal(6, RandomStroll::new(1.0))
			.goal(7, LookAtPlayer::new(6.0))
			.goal(8, RandomLookAround::new()),
		MobKind::Villager | MobKind::WanderingTrader => villager::goals(kind, ai),
		MobKind::IronGolem | MobKind::SnowGolem => golem::goals(kind, ai),
		MobKind::TropicalFish | MobKind::Pufferfish | MobKind::Dolphin | MobKind::GlowSquid => ocean::goals(kind, ai),
		_ => passive::goals(kind, ai),
	}
}

/// The goals of the cow, the pig and the chicken.
fn animal(ai: AiBehavior, kind: MobKind, panic: f64, tempt: f64, follow: f64) -> AiBehavior {
	let ai = ai.goal(0, Float).goal(1, Panic::new(panic)).goal(2, Breed::new(1.0)).goal(3, Tempt::new(tempt, kind.food()));
	let ai = if kind == MobKind::Pig {
		ai.goal(3, Tempt::new(tempt, &["minecraft:carrot_on_a_stick"]))
	} else {
		ai
	};
	ai.goal(4, FollowParent::new(follow))
		.goal(5, RandomStroll::new(1.0))
		.goal(6, LookAtPlayer::new(6.0))
		.goal(7, RandomLookAround::new())
}

/// The vanilla natural sheep color from a number from 0 to 99999: white 81.836 %, black, gray
/// and light gray 5 % each, brown 3 %, pink 0.164 %.
pub fn random_sheep_color(n: u32) -> u8 {
	match n {
		0..5000 => 15,      // black
		5000..10000 => 7,   // gray
		10000..15000 => 8,  // light gray
		15000..18000 => 12, // brown
		18000..18164 => 6,  // pink
		_ => 0,             // white
	}
}

/// The wool item of a color.
pub fn wool(color: u8) -> &'static str {
	const WOOL: [&str; 16] = [
		"white_wool",
		"orange_wool",
		"magenta_wool",
		"light_blue_wool",
		"yellow_wool",
		"lime_wool",
		"pink_wool",
		"gray_wool",
		"light_gray_wool",
		"cyan_wool",
		"purple_wool",
		"blue_wool",
		"brown_wool",
		"green_wool",
		"red_wool",
		"black_wool",
	];
	WOOL[(color & 15) as usize]
}

/// Make a mob with `create` and add it to an instance. A zombie gets the door breaking skill
/// with the chance of `door_breaker_chance`.
pub fn spawn(ctx: &mut GameContext, instance: InstanceId, kind: MobKind, position: Vec3) -> Option<EntityId> {
	let mut entity = create(kind, position);
	let mut random = Random::from_counter();
	roll_door_breaking(ctx, instance, &mut entity, &mut random);
	assign_variant(ctx, instance, &mut entity, &mut random);
	ctx.spawn_entity(instance, entity)
}

/// Give a new mob the variant of the biome at its position (`variants::assign`), and the AI of
/// the variant (the panda genes).
pub fn assign_variant(ctx: &GameContext, instance: InstanceId, entity: &mut Entity, random: &mut Random) {
	let (biome, moon) = biome_and_moon(ctx, instance, entity.position());
	variants::assign(entity, biome, moon, random);
	refresh_ai(entity);
}

/// The biome at a position (plains if it is not known) and the moon brightness of the instance.
fn biome_and_moon(ctx: &GameContext, instance: InstanceId, p: Vec3) -> (&'static str, f32) {
	let Some(world) = ctx.instances.get(instance) else { return ("minecraft:plains", 1.0) };
	let at = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
	let biome = world.biome(at).and_then(scaffolding_core::instance::generator::biome_name).unwrap_or("minecraft:plains");
	(biome, moon_brightness(world.time().day()))
}

/// Make the AI of a mob again from its state (after a change of its variant or genes).
pub fn refresh_ai(entity: &mut Entity) {
	if let Some(state) = entity.get::<MobState>().cloned() {
		entity.set_behavior(mob_ai(&state));
	}
}

/// Give a new zombie the door breaking skill with the chance of `door_breaker_chance` (vanilla
/// `Zombie.finalizeSpawn`).
pub fn roll_door_breaking(ctx: &GameContext, instance: InstanceId, entity: &mut Entity, random: &mut Random) {
	let chance = door_breaker_chance(ctx, instance);
	if let Some(state) = entity.get_mut::<MobState>().filter(|s| s.kind.can_break_doors()) {
		state.can_break_doors = random.chance(chance);
	}
}

// ---------------------------------------------------------------------------------------------
// Interactions
// ---------------------------------------------------------------------------------------------

/// Take one item from the hand of a player (not in creative mode), and put `result` in the hand
/// (or in the inventory, or on the ground) if there is one.
fn use_hand_item(ctx: &mut GameContext, player: PlayerId, hand: Hand, result: Option<ItemStack>) {
	let Some(p) = ctx.players.get_mut(player) else { return };
	if p.game_mode == GameMode::Creative {
		return;
	}
	let slot = p.hand_slot(hand);
	let left = p.inventory().get(slot).filter(|i| i.count() > 1).map(|i| i.copy_with_count(i.count() - 1));
	match (left, result) {
		(None, result) => {
			p.inventory_mut().set(slot, result);
		}
		(Some(left), result) => {
			p.inventory_mut().set(slot, Some(left));
			if let Some(result) = result
				&& let Some(free) = (9..45).rev().find(|s| p.inventory().get(*s).is_none())
			{
				p.inventory_mut().set(free, Some(result));
			}
		}
	}
}

/// Feed, shear or milk an animal.
fn interact(ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand, food: &'static [&'static str]) {
	let Some(item) = ctx.players.get(player).and_then(|p| p.item_in_hand(hand)).map(|i| i.name()) else {
		return;
	};
	let Some(state) = mob_state(ctx, entity).cloned() else { return };
	if ctx.entities.get(entity).is_none_or(|e| e.is_dead()) {
		return;
	}
	if food.contains(&item) {
		if state.kind == MobKind::Tadpole || state.is_baby() {
			// Vanilla: the food takes 10 % of the time that is left.
			if let Some(s) = mob_state_mut(ctx, entity) {
				s.age = (s.age - s.age / 10).min(0);
			}
			use_hand_item(ctx, player, hand, None);
		} else if !passive::breeds(state.kind, &state) {
			// Food heals an animal that does not breed (a horse).
			if ctx.health(entity).is_some_and(|h| h.current() < h.max()) {
				ctx.heal(entity, 2.0);
				use_hand_item(ctx, player, hand, None);
			}
		} else if state.can_fall_in_love() {
			if let Some(s) = mob_state_mut(ctx, entity) {
				s.love = LOVE_TICKS;
				s.love_cause = Some(player);
			}
			if let Some(e) = ctx.entities.get_mut(entity) {
				e.send_status(EntityStatusEnum::AllayAnimal18);
			}
			use_hand_item(ctx, player, hand, None);
		}
		return;
	}
	match (state.kind, item) {
		(MobKind::Cow, "minecraft:bucket") if !state.is_baby() => use_hand_item(ctx, player, hand, ItemStack::of("milk_bucket")),
		(MobKind::Sheep, "minecraft:shears") if !state.is_baby() && !state.sheared => {
			shear(ctx, entity);
			if let Some(p) = ctx.players.get_mut(player) {
				p.swing(hand);
			}
		}
		_ => {}
	}
}

/// Shear a sheep: 1 to 3 wool of its color fall on the ground.
pub fn shear(ctx: &mut GameContext, entity: EntityId) {
	let Some(e) = ctx.entities.get_mut(entity) else { return };
	let (instance, position) = (e.instance(), e.position());
	let Some(state) = e.get_mut::<MobState>() else { return };
	if state.kind != MobKind::Sheep || state.sheared {
		return;
	}
	state.sheared = true;
	let color = state.color;
	e.metadata_mut().set(index::SHEEP_WOOL, MetadataValue::Byte(color | 0x10));
	let mut random = scaffolding_core::entity::ai::Random::new(ctx.tick ^ position.x.to_bits());
	for _ in 0..1 + random.below(3) {
		if let Some(item) = ItemStack::of(wool(color)) {
			let v = Vec3::new((random.float() - random.float()) * 0.1, random.float() * 0.05, (random.float() - random.float()) * 0.1);
			crate::death::spawn_item(ctx, instance, Vec3::new(position.x, position.y + 1.0, position.z), item, v);
		}
	}
}

/// Flint and steel ignites a creeper.
fn ignite_creeper(ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand) {
	if ctx.players.get(player).and_then(|p| p.item_in_hand(hand)).is_none_or(|i| i.name() != "minecraft:flint_and_steel") {
		return;
	}
	if let Some(e) = ctx.entities.get_mut(entity) {
		e.metadata_mut().set(index::CREEPER_IGNITED, MetadataValue::Boolean(true));
		if let Some(s) = e.get_mut::<MobState>() {
			s.ignited = true;
		}
	}
	if let Some(p) = ctx.players.get_mut(player) {
		p.swing(hand);
	}
}

// ---------------------------------------------------------------------------------------------
// Drops
// ---------------------------------------------------------------------------------------------

/// The vanilla loot of a mob: `(item, min, max)`. A burning animal drops cooked meat.
pub fn loot(state: &MobState, on_fire: bool, killed_by_player: bool) -> Vec<(&'static str, u32, u32)> {
	if state.is_baby() && state.kind.is_animal() {
		return Vec::new();
	}
	let meat = |raw: &'static str, cooked: &'static str| {
		if on_fire {
			cooked
		} else {
			raw
		}
	};
	match state.kind {
		MobKind::Zombie | MobKind::Husk | MobKind::ZombieVillager => vec![("rotten_flesh", 0, 2)],
		MobKind::Skeleton | MobKind::Stray => vec![("bone", 0, 2), ("arrow", 0, 2)],
		MobKind::Villager => Vec::new(),
		MobKind::Creeper => vec![("gunpowder", 0, 2)],
		MobKind::Spider => {
			let mut v = vec![("string", 0, 2)];
			if killed_by_player {
				v.push(("spider_eye", 0, 1));
			}
			v
		}
		MobKind::Cow => vec![("leather", 0, 2), (meat("beef", "cooked_beef"), 1, 3)],
		MobKind::Pig => vec![(meat("porkchop", "cooked_porkchop"), 1, 3)],
		MobKind::Sheep => {
			let mut v = vec![(meat("mutton", "cooked_mutton"), 1, 2)];
			if !state.sheared {
				v.push((wool(state.color), 1, 1));
			}
			v
		}
		MobKind::Chicken => vec![("feather", 0, 2), (meat("chicken", "cooked_chicken"), 1, 1)],
		MobKind::Drowned => vec![("rotten_flesh", 0, 2)],
		// The witch has its own loot (`witch_loot`).
		MobKind::Witch => Vec::new(),
		MobKind::Squid => vec![("ink_sac", 1, 3)],
		MobKind::Cod => vec![(meat("cod", "cooked_cod"), 1, 1)],
		MobKind::Salmon => vec![(meat("salmon", "cooked_salmon"), 1, 1)],
		MobKind::IronGolem => vec![("iron_ingot", 3, 5), ("poppy", 0, 2)],
		MobKind::SnowGolem => vec![("snowball", 0, 15)],
		MobKind::Mooshroom => vec![("leather", 0, 2), (meat("beef", "cooked_beef"), 1, 3)],
		MobKind::Rabbit => vec![("rabbit_hide", 0, 1), (meat("rabbit", "cooked_rabbit"), 0, 1)],
		MobKind::Horse | MobKind::Donkey | MobKind::Mule | MobKind::Llama | MobKind::TraderLlama | MobKind::Camel => vec![("leather", 0, 2)],
		MobKind::Cat => vec![("string", 0, 2)],
		MobKind::PolarBear => vec![(meat("cod", "cooked_cod"), 0, 2)],
		MobKind::Panda => vec![("bamboo", 0, 2)],
		MobKind::Turtle => vec![("seagrass", 0, 2)],
		MobKind::Parrot => vec![("feather", 1, 2)],
		MobKind::Strider => vec![("string", 2, 5)],
		MobKind::TropicalFish => vec![("tropical_fish", 1, 1)],
		MobKind::Pufferfish => vec![("pufferfish", 1, 1)],
		MobKind::Dolphin => vec![(meat("cod", "cooked_cod"), 0, 1)],
		MobKind::GlowSquid => vec![("glow_ink_sac", 1, 3)],
		MobKind::Pillager => vec![("arrow", 0, 2)],
		MobKind::Vindicator => vec![("emerald", 0, 1)],
		MobKind::Evoker => vec![("totem_of_undying", 1, 1), ("emerald", 0, 1)],
		MobKind::Ravager => vec![("saddle", 1, 1)],
		MobKind::Vex => Vec::new(),
		MobKind::WanderingTrader
		| MobKind::Goat
		| MobKind::Wolf
		| MobKind::Ocelot
		| MobKind::Fox
		| MobKind::Bat
		| MobKind::Bee
		| MobKind::Armadillo
		| MobKind::Frog
		| MobKind::Tadpole
		| MobKind::Axolotl
		| MobKind::Sniffer => Vec::new(),
	}
}

/// The vanilla loot that drops with a chance: `(item, chance)`. A drowned killed by a player
/// drops a copper ingot (11 %), and a fish drops bone meal (5 %).
pub fn rare_loot(state: &MobState, killed_by_player: bool) -> Vec<(&'static str, f64)> {
	match state.kind {
		MobKind::Drowned if killed_by_player => vec![("copper_ingot", 0.11)],
		MobKind::Cod | MobKind::Salmon | MobKind::TropicalFish | MobKind::Pufferfish => vec![("bone_meal", 0.05)],
		MobKind::Rabbit if killed_by_player => vec![("rabbit_foot", 0.1)],
		_ => Vec::new(),
	}
}

/// The vanilla witch loot: 1 to 3 rolls; each roll gives 0 to 2 of glowstone dust, sugar, a
/// spider eye, a glass bottle, gunpowder, a stick (two times the weight) or redstone.
pub fn witch_loot(random: &mut Random) -> Vec<(&'static str, u32)> {
	const ITEMS: [&str; 8] = ["glowstone_dust", "sugar", "spider_eye", "glass_bottle", "gunpowder", "stick", "stick", "redstone"];
	(0..1 + random.below(3))
		.map(|_| (ITEMS[random.below(ITEMS.len() as u32) as usize], random.below(3)))
		.filter(|(_, n)| *n > 0)
		.collect()
}

fn drop_loot(ctx: &mut GameContext, e: &mut EntityDeath) {
	let EntityRef::Entity(id) = e.target else { return };
	if !MobRules::get(ctx).drops {
		return;
	}
	let Some(entity) = ctx.entities.get(id) else { return };
	let Some(state) = entity.get::<MobState>().cloned() else { return };
	let position = entity.position();
	let on_fire = entity.metadata().has_flag(scaffolding_core::entity::meta::EntityFlag::ON_FIRE);
	let by_player = matches!(e.source.attacker, Some(EntityRef::Player(_)));
	let mut random = scaffolding_core::entity::ai::Random::new(ctx.tick ^ position.x.to_bits() ^ position.z.to_bits().rotate_left(13));
	let mut items = Vec::new();
	let mut counts: Vec<(&str, u32)> = loot(&state, on_fire, by_player).into_iter().map(|(item, min, max)| (item, min + random.below(max - min + 1))).collect();
	counts.extend(rare_loot(&state, by_player).into_iter().filter(|(_, chance)| random.chance(*chance)).map(|(item, _)| (item, 1)));
	if state.kind == MobKind::Witch {
		counts.extend(witch_loot(&mut random));
	}
	for (item, count) in counts {
		if count == 0 {
			continue;
		}
		if let Some(stack) = ItemStack::of(item).map(|s| s.with_count(count as i32)) {
			items.push(stack);
		}
	}
	let horse_like = horses::is_horse_like(state.kind);
	if horse_like {
		items.extend(horses::death_drops(entity));
	}
	let steerable = riding::is_steerable(state.kind);
	if steerable {
		items.extend(riding::death_drops(entity));
	}
	items.extend(raids::death_drops(&state, &mut random));
	let equipment: Vec<ItemStack> = EquipmentSlot::ALL
		.iter()
		.filter(|slot| !(horse_like && matches!(slot, EquipmentSlot::Saddle | EquipmentSlot::Body)) && !(steerable && **slot == EquipmentSlot::Saddle))
		// The banner of a captain always drops (below); the vex sword never.
		.filter(|slot| !(state.captain && **slot == EquipmentSlot::Head) && state.kind != MobKind::Vex)
		.filter_map(|slot| entity.equipment().get(*slot).cloned())
		.collect();
	if by_player {
		items.extend(equipment.iter().filter(|_| random.chance(EQUIPMENT_DROP_CHANCE)).cloned());
	}
	if state.captain {
		items.extend(illagers::ominous_banner());
	}
	// A charged creeper: the first mob with a head that it kills drops the head.
	if let Some(EntityRef::Entity(creeper)) = e.source.attacker
		&& e.source.damage_type == DamageType::EXPLOSION
		&& let Some(head) = state.kind.head()
		&& mob_state(ctx, creeper).is_some_and(|s| s.charged && !s.head_dropped)
	{
		if let Some(s) = mob_state_mut(ctx, creeper) {
			s.head_dropped = true;
		}
		items.extend(ItemStack::of(head));
	}
	for stack in items {
		let v = Vec3::new(random.range(-0.1, 0.1), 0.2, random.range(-0.1, 0.1));
		crate::death::spawn_item(ctx, e.instance, Vec3::new(position.x, position.y + 0.5, position.z), stack, v);
	}
	// Experience for a kill by a player, or after a hit from a player in the last 100 ticks.
	let hit_by_player = ctx
		.health(id)
		.and_then(|h| h.last_attacker())
		.is_some_and(|(a, tick)| matches!(a, EntityRef::Player(_)) && ctx.tick.saturating_sub(tick) <= 100);
	if by_player || hit_by_player {
		let xp = mob_experience(&state, equipment.len(), &mut random);
		if xp > 0 {
			crate::experience::spawn_orbs(ctx, e.instance, position, xp);
		}
	}
}

// ---------------------------------------------------------------------------------------------
// The plugin
// ---------------------------------------------------------------------------------------------

/// The vanilla mobs: drops, natural spawning and the despawn of far monsters. See the module
/// documentation.
#[derive(Debug, Clone, Default)]
pub struct MobsPlugin {
	pub rules: MobRules,
}

impl MobsPlugin {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn mob_griefing(mut self, on: bool) -> Self {
		self.rules.mob_griefing = on;
		self
	}

	pub fn drops(mut self, on: bool) -> Self {
		self.rules.drops = on;
		self
	}

	pub fn natural_spawning(mut self, on: bool) -> Self {
		self.rules.natural_spawning = on;
		self
	}

	/// A fixed vanilla sky darken value (0 at noon, 11 at midnight) for all instances, in place of
	/// the value from the time of each instance.
	pub fn sky_darkness(mut self, darkness: u8) -> Self {
		self.rules.sky_darkness = Some(darkness.min(15));
		self
	}

	pub fn mob_caps(mut self, monsters: u32, creatures: u32) -> Self {
		self.rules.monster_cap = monsters;
		self.rules.creature_cap = creatures;
		self
	}

	/// The mob caps of bats (vanilla 15) and axolotls (vanilla 5).
	pub fn ambient_mob_caps(mut self, bats: u32, axolotls: u32) -> Self {
		self.rules.ambient_cap = bats;
		self.rules.axolotl_cap = axolotls;
		self
	}

	/// The mob caps of squid (vanilla 5) and fish (vanilla 20).
	pub fn water_mob_caps(mut self, water_creatures: u32, water_ambient: u32) -> Self {
		self.rules.water_creature_cap = water_creatures;
		self.rules.water_ambient_cap = water_ambient;
		self
	}
}

impl Plugin for MobsPlugin {
	fn name(&self) -> &str {
		"vanilla-mobs"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		ctx.resources.insert(self.rules.clone());
		crate::experience::enable(ctx);
		eggs::enable(ctx);
		bees::enable(ctx);
		horses::enable(ctx);
		riding::enable(ctx);
		illagers::enable(ctx);
		raids::enable(ctx);
		ctx.entity_persistence.register("scaffolding:mob", save_mob, load_mob);
		crate::pvp::projectile::start_flights(ctx);
		// LOW: before the drops, so that an infected villager drops nothing.
		ctx.events.listen::<EntityDeath>().priority(Priority::LOW).ignore_cancelled().handle(infect_villager);
		ctx.events.listen::<EntityDeath>().ignore_cancelled().handle(drop_loot);
		ctx.events.listen::<EntityDamage>().priority(Priority::MONITOR).ignore_cancelled().handle(hit_effects);
		ctx.events.listen::<EntityDamage>().ignore_cancelled().handle(witch_magic_resistance);
		ctx.events.listen::<EntityDamage>().ignore_cancelled().handle(armadillo_shell);
		ctx.events.listen::<EntityDamage>().priority(Priority::MONITOR).ignore_cancelled().handle(passive::record_hit);
		ctx.events.listen::<EntityDamage>().priority(Priority::MONITOR).ignore_cancelled().handle(golem::defend_villagers);
		ctx.events.listen::<EntityDamage>().priority(Priority::MONITOR).ignore_cancelled().handle(villager_gossip);
		ctx.events.listen::<EntityDamage>().priority(Priority::MONITOR).ignore_cancelled().handle(axolotl_play_dead);
		ctx.events.listen::<EntityDamage>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| {
			if let EntityRef::Entity(target) = e.target {
				ocean::glow_squid_hurt(ctx, target);
			}
		});
		ctx.events.on(|ctx, e: &mut ServerTick| spawning::tick(ctx, e.tick));
		ctx.events.on(generated_mob);
	}
}

/// A mob from a template or a schematic (`GeneratedEntitySpawn`) gets the state and the AI of
/// this module, as `create` gives them. A negative vanilla `Age` makes a baby.
fn generated_mob(ctx: &mut GameContext, e: &mut GeneratedEntitySpawn) {
	let Some(entity) = ctx.entities.get_mut(e.entity) else { return };
	if entity.get::<MobState>().is_some() {
		return;
	}
	let ty = entity.entity_type();
	let Some(kind) = MobKind::ALL.into_iter().find(|k| k.entity_type() == ty) else { return };
	let baby = matches!(e.data.get("Age"), Some(NbtTag::Int(age)) if *age < 0) || matches!(e.data.get("IsBaby"), Some(NbtTag::Byte(1)));
	let made = create_with(kind, entity.position(), baby);
	let Some(state) = made.get::<MobState>().cloned() else { return };
	entity.set_behavior(mob_ai(&state));
	// `Entity::new` gives a generated entity no physics, and `set_behavior` does not add it. Use
	// the physics of `create`: gravity, collision, the baby size and the flight of a parrot.
	entity.set_physics(made.physics().cloned());
	for index in [index::BABY, index::SHEEP_WOOL, index::CREEPER_STATE] {
		if let Some(value) = made.metadata().get(index) {
			entity.metadata_mut().set(index, value.clone());
		}
	}
	if let Some(item) = made.equipment().get(EquipmentSlot::MainHand) {
		entity.set_equipment(EquipmentSlot::MainHand, Some(item.clone()));
	}
	let position = entity.position();
	entity.attach(state);
	let (biome, moon) = biome_and_moon(ctx, e.instance, position);
	let mut random = Random::new(ctx.tick ^ position.x.to_bits() ^ position.z.to_bits().rotate_left(7));
	if let Some(entity) = ctx.entities.get_mut(e.entity) {
		variants::assign(entity, biome, moon, &mut random);
		refresh_ai(entity);
	}
}

// ---------------------------------------------------------------------------------------------
// Special behaviors
// ---------------------------------------------------------------------------------------------

/// Charge a creeper (lightning): its explosion has a power of 6, and the clients show the charge.
/// Returns false if the entity is not a creeper of this module.
pub fn charge_creeper(ctx: &mut GameContext, entity: EntityId) -> bool {
	let Some(e) = ctx.entities.get_mut(entity) else { return false };
	let Some(state) = e.get_mut::<MobState>().filter(|s| s.kind == MobKind::Creeper) else {
		return false;
	};
	state.charged = true;
	e.metadata_mut().set(index::CREEPER_CHARGED, MetadataValue::Boolean(true));
	true
}

/// Replace a mob with a mob of another type at the same place (a conversion): `to` is a kind of
/// this module, or another vanilla type (it gets simple goals: float, stroll and look). The new
/// mob keeps the rotation, the baby state, the custom name and the equipment, and is persistent.
/// Returns the new mob.
pub fn convert(ctx: &mut GameContext, entity: EntityId, to: &str) -> Option<EntityId> {
	let e = ctx.entities.get(entity)?;
	let (instance, position, yaw, pitch) = (e.instance(), e.position(), e.yaw(), e.pitch());
	let baby = e.get::<MobState>().is_some_and(|s| s.is_baby());
	let name = e.metadata().get(scaffolding_core::entity::meta::index::CUSTOM_NAME).cloned();
	let equipment: Vec<_> = EquipmentSlot::ALL.iter().filter_map(|slot| e.equipment().get(*slot).cloned().map(|i| (*slot, i))).collect();
	let mut new = match MobKind::from_name(to) {
		Some(kind) if baby => create_baby(kind, position),
		Some(kind) => create(kind, position),
		None => {
			let ty = EntityType::from_name(to)?;
			Entity::new(ty, position).with_ai(
				AiBehavior::new(ty)
					.goal(0, Float)
					.goal(5, RandomStroll::new(1.0))
					.goal(6, LookAtPlayer::new(8.0))
					.goal(7, RandomLookAround::new()),
			)
		}
	}
	.with_rotation(yaw, pitch);
	if let Some(name) = name {
		new.metadata_mut().set(scaffolding_core::entity::meta::index::CUSTOM_NAME, name);
	}
	for (slot, item) in equipment {
		new.set_equipment(slot, Some(item));
	}
	ctx.remove_entity(entity);
	ctx.spawn_entity(instance, new)
}

/// A zombie kills a villager: the villager becomes a zombie villager (normal difficulty: 50 %,
/// hard: always, like vanilla).
fn infect_villager(ctx: &mut GameContext, e: &mut EntityDeath) {
	let EntityRef::Entity(victim) = e.target else { return };
	if mob_state(ctx, victim).is_none_or(|s| s.kind != MobKind::Villager) {
		return;
	}
	let Some(EntityRef::Entity(attacker)) = e.source.attacker else { return };
	if mob_state(ctx, attacker).is_none_or(|s| !s.kind.is_zombie()) {
		return;
	}
	let chance = match difficulty(ctx) {
		Difficulty::Hard => 1.0,
		Difficulty::Normal => 0.5,
		_ => 0.0,
	};
	let position = e.instance;
	let mut random = Random::new(ctx.tick ^ at_bits(ctx, victim));
	if !random.chance(chance) {
		return;
	}
	let at = ctx.entities.get(victim).map(|v| v.position()).unwrap_or_default();
	e.cancel();
	if convert(ctx, victim, "zombie_villager").is_some() {
		world_event(ctx, position, at, WorldEventType::ZombieInfects);
	}
}

/// Bits of the position of an entity, for a random seed.
fn at_bits(ctx: &GameContext, entity: EntityId) -> u64 {
	ctx.entities.get(entity).map(|e| e.position().x.to_bits() ^ e.position().z.to_bits().rotate_left(11)).unwrap_or(0)
}

fn world_event(ctx: &GameContext, instance: InstanceId, at: Vec3, event: WorldEventType) {
	let packet = Packet::WorldEvent(WorldEventPacket::new(event, Position::new(at.x.floor() as i64, at.y.floor() as i64, at.z.floor() as i64), 0, false));
	for p in ctx
		.players
		.in_instance(instance)
		.filter(|p| (p.position.x - at.x).powi(2) + (p.position.z - at.z).powi(2) <= 64.0 * 64.0)
	{
		p.connection.send(packet.clone());
	}
}

/// A witch takes 15 % of magic damage (vanilla `Witch.getDamageAfterMagicAbsorb`), but not of
/// its own potions.
fn witch_magic_resistance(ctx: &mut GameContext, e: &mut EntityDamage) {
	let EntityRef::Entity(target) = e.target else { return };
	if mob_state(ctx, target).is_none_or(|s| s.kind != MobKind::Witch) {
		return;
	}
	let magic = e.source.damage_type == DamageType::MAGIC || e.source.damage_type == DamageType::INDIRECT_MAGIC;
	if magic && e.source.attacker != Some(e.target) {
		e.amount *= 0.15;
	}
}

/// A rolled up armadillo takes less damage (vanilla `Armadillo.actuallyHurt`): `(amount - 1) / 2`.
fn armadillo_shell(ctx: &mut GameContext, e: &mut EntityDamage) {
	let EntityRef::Entity(target) = e.target else { return };
	if mob_state(ctx, target).is_some_and(passive::armadillo_rolled) {
		e.amount = ((e.amount - 1.0) / 2.0).max(0.0);
	}
}

/// An axolotl that takes damage in water can play dead (see `passive::axolotl_hurt`).
fn axolotl_play_dead(ctx: &mut GameContext, e: &mut EntityDamage) {
	let EntityRef::Entity(target) = e.target else { return };
	if mob_state(ctx, target).is_none_or(|s| s.kind != MobKind::Axolotl) {
		return;
	}
	let mut random = Random::new(ctx.tick ^ at_bits(ctx, target));
	passive::axolotl_hurt(ctx, target, e.amount, &mut random);
}

/// A golden apple starts the cure of a zombie villager with weakness (vanilla
/// `ZombieVillager.mobInteract`): see `start_conversion`.
fn start_cure(ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand) {
	if ctx.players.get(player).and_then(|p| p.item_in_hand(hand)).is_none_or(|i| i.name() != "minecraft:golden_apple") {
		return;
	}
	if !crate::effects::has_effect(ctx, entity, EffectType::WEAKNESS) || mob_state(ctx, entity).is_none_or(|s| s.conversion > 0) {
		return;
	}
	use_hand_item(ctx, player, hand, None);
	if let Some(p) = ctx.players.get_mut(player) {
		p.swing(hand);
	}
	let ticks = 3600 + Random::new(ctx.tick ^ at_bits(ctx, entity)).below(2401) as i32;
	start_conversion(ctx, entity, Some(player), ticks);
}

/// Start the cure of a zombie villager: it becomes a villager in `ticks` ticks (fewer near iron
/// bars and beds). It loses weakness and gets strength, shakes, and does not despawn. `player`
/// gets nausea at the end. Returns false if the entity is not a zombie villager of this module.
pub fn start_conversion(ctx: &mut GameContext, entity: EntityId, player: Option<PlayerId>, ticks: i32) -> bool {
	let Some(e) = ctx.entities.get_mut(entity) else { return false };
	let Some(state) = e.get_mut::<MobState>().filter(|s| s.kind == MobKind::ZombieVillager) else {
		return false;
	};
	state.conversion = ticks.max(1);
	state.cured_by = player;
	state.persistent = true;
	e.metadata_mut().set(index::ZOMBIE_VILLAGER_CONVERTING, MetadataValue::Boolean(true));
	e.send_status(EntityStatusEnum::ZombieVillager16);
	crate::effects::remove_effect(ctx, entity, EffectType::WEAKNESS);
	add_effect(ctx, entity, Effect::new(EffectType::STRENGTH, ticks.max(1), 0));
	true
}

/// The end of a cure: the zombie villager becomes a villager, and the player that cured it gets
/// nausea for 200 ticks.
pub(crate) fn finish_cure(ctx: &mut GameContext, entity: EntityId) {
	let Some(e) = ctx.entities.get(entity) else { return };
	let (instance, at) = (e.instance(), e.position());
	let player = e.get::<MobState>().and_then(|s| s.cured_by);
	let Some(villager) = convert(ctx, entity, "villager") else { return };
	// Vanilla: the cured villager likes the player that cured it.
	if let Some(uuid) = player.and_then(|p| ctx.players.get(p)).map(|p| p.uuid)
		&& let Some(s) = mob_state_mut(ctx, villager)
	{
		trading::add_gossip(s, uuid, trading::Gossip::MAJOR_POSITIVE, 20);
		trading::add_gossip(s, uuid, trading::Gossip::MINOR_POSITIVE, 25);
	}
	if let Some(player) = player.filter(|p| ctx.players.get(*p).is_some_and(|p| p.instance() == instance)) {
		add_effect(ctx, player, Effect::new(EffectType::NAUSEA, 200, 0));
	}
	world_event(ctx, instance, at, WorldEventType::ZombieVillagerConverted);
}

/// Gossip of a hit on a villager by a player: the villager gets 25 minor negative, and a kill
/// gives the villagers that see it 25 major negative (vanilla `onReputationEventFrom`).
fn villager_gossip(ctx: &mut GameContext, e: &mut EntityDamage) {
	let (EntityRef::Entity(victim), Some(EntityRef::Player(player))) = (e.target, e.source.attacker) else { return };
	let Some(uuid) = ctx.players.get(player).map(|p| p.uuid) else { return };
	if mob_state(ctx, victim).is_none_or(|s| s.kind != MobKind::Villager) {
		return;
	}
	let killed = ctx.health(victim).is_none_or(|h| h.current() <= 0.0);
	if killed {
		if let Some(at) = ctx.entities.get(victim).map(|v| v.position()) {
			trading::witness(ctx, e.instance, at, uuid, trading::Gossip::MAJOR_NEGATIVE, 25);
		}
	} else if let Some(s) = mob_state_mut(ctx, victim) {
		trading::add_gossip(s, uuid, trading::Gossip::MINOR_NEGATIVE, 25);
	}
}

/// The effects of a hit: a husk gives hunger (7 seconds, more in hard difficulty), and a stray
/// arrow gives slowness (30 seconds).
fn hit_effects(ctx: &mut GameContext, e: &mut EntityDamage) {
	let Some(EntityRef::Entity(attacker)) = e.source.attacker else { return };
	let Some(kind) = mob_state(ctx, attacker).map(|s| s.kind) else { return };
	match kind {
		MobKind::Husk if e.source.direct == Some(EntityRef::Entity(attacker)) => {
			let seconds = match difficulty(ctx) {
				Difficulty::Hard => 14,
				_ => 7,
			};
			add_effect(ctx, e.target, Effect::new(EffectType::HUNGER, seconds * 20, 0));
		}
		MobKind::Stray if e.source.damage_type == DamageType::ARROW => {
			add_effect(ctx, e.target, Effect::new(EffectType::SLOWNESS, 600, 0));
		}
		_ => {}
	}
}

/// Random armor and weapons of a natural zombie or skeleton (vanilla `populateDefaultEquipmentSlots`): armor
/// with a chance of `0.15 * multiplier` (the multiplier is 0 in easy, 0.5 in normal and 1 in
/// hard difficulty), from the feet up, in leather, gold, chain, iron or diamond; and an iron
/// sword or shovel for a zombie (1 % of zombies, 5 % in hard difficulty).
pub fn equip_randomly(entity: &mut Entity, kind: MobKind, difficulty: Difficulty, random: &mut Random) {
	if kind == MobKind::Drowned {
		// Vanilla `Drowned.populateDefaultEquipmentSlots`: no armor; 10 % get a trident (10 in
		// 16) or a fishing rod, and 3 % a nautilus shell in the off hand.
		if random.float() > 0.9 {
			let item = if random.below(16) < 10 {
				"trident"
			} else {
				"fishing_rod"
			};
			entity.set_equipment(EquipmentSlot::MainHand, ItemStack::of(item));
		}
		if random.float() < 0.03 {
			entity.set_equipment(EquipmentSlot::OffHand, ItemStack::of("nautilus_shell"));
		}
		return;
	}
	if !kind.is_zombie() && !kind.is_skeleton() {
		return;
	}
	let multiplier = match difficulty {
		Difficulty::Hard => 1.0,
		Difficulty::Normal => 0.5,
		_ => 0.0,
	};
	if random.float() < 0.15 * multiplier {
		let mut tier = random.below(2);
		for _ in 0..3 {
			if random.float() < 0.095 {
				tier += 1;
			}
		}
		let material = ["leather", "golden", "chainmail", "iron", "diamond"][tier.min(4) as usize];
		let stop = if difficulty == Difficulty::Hard {
			0.1
		} else {
			0.25
		};
		for (i, (slot, piece)) in [
			(EquipmentSlot::Feet, "boots"),
			(EquipmentSlot::Legs, "leggings"),
			(EquipmentSlot::Chest, "chestplate"),
			(EquipmentSlot::Head, "helmet"),
		]
		.into_iter()
		.enumerate()
		{
			if i > 0 && random.float() < stop {
				break;
			}
			if entity.equipment().get(slot).is_none() {
				entity.set_equipment(slot, ItemStack::of(&format!("{material}_{piece}")));
			}
		}
	}
	let weapon_chance = if difficulty == Difficulty::Hard {
		0.05
	} else {
		0.01
	};
	if kind.is_zombie() && random.float() < weapon_chance {
		let weapon = if random.below(3) == 0 {
			"iron_sword"
		} else {
			"iron_shovel"
		};
		entity.set_equipment(EquipmentSlot::MainHand, ItemStack::of(weapon));
	}
}

/// The vanilla chance that a mob killed by a player drops each piece of its equipment.
pub const EQUIPMENT_DROP_CHANCE: f64 = 0.085;

/// The vanilla experience of a mob kill: 5 for a monster (2.5 times for a baby zombie) and 1 to 3
/// more for each piece of equipment, 1 to 3 for an adult animal, a squid or a fish, and 0 for a
/// baby animal or a villager.
pub fn mob_experience(state: &MobState, equipment: usize, random: &mut Random) -> i32 {
	match state.kind.category() {
		MobCategory::Monster => {
			let mut xp = 5;
			for _ in 0..equipment {
				xp += 1 + random.below(3) as i32;
			}
			if state.kind.is_zombie() && state.is_baby() {
				xp = (xp as f64 * 2.5) as i32;
			}
			xp
		}
		MobCategory::Creature if !state.is_baby() => 1 + random.below(3) as i32,
		MobCategory::WaterCreature | MobCategory::WaterAmbient | MobCategory::Axolotls | MobCategory::UndergroundWaterCreature => 1 + random.below(3) as i32,
		_ => 0,
	}
}
