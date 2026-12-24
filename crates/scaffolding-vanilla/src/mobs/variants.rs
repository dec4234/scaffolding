//! The vanilla variants of the mobs, and the panda genes.
//!
//! A mob from `spawn`, natural spawning or a structure gets the variant of its biome
//! (`assign`); a baby from breeding gets the variant of a parent (`inherit`). The variant is in
//! `MobState::variant` (the panda genes in `MobState::genes`), and `apply_metadata` puts it in
//! the entity metadata for the clients.
//!
//! | Mob | Variant |
//! |---|---|
//! | Cat | a random variant of the 10 default variants; all 11 (with `all_black`) at full moon |
//! | Wolf | by biome: ashen (snowy taiga), black (old growth pine taiga), chestnut (old growth spruce taiga), rusty (jungles), snowy (grove), spotted (savannas), striped (badlands), woods (forest), else pale |
//! | Rabbit | gold in deserts; white (80 %) or white splotched in snowy biomes; else brown (50 %), salt (40 %) or black |
//! | Fox | snow in snowy biomes, else red |
//! | Frog, cow, pig, chicken | warm or cold in the biomes of the vanilla tags, else temperate |
//! | Axolotl | lucy, wild, gold or cyan; a bred baby is blue with a chance of 1 in 1200 |
//! | Parrot | one of 5 colors |
//! | Llama, trader llama | one of 4 colors |
//! | Horse | one of 7 colors with one of 5 markings |
//! | Mooshroom | red (lightning makes it brown) |
//! | Goat | 2 % are screaming goats |
//! | Panda | a main gene and a hidden gene (`PandaGene`); the shown gene is the main gene, but a recessive main gene (brown, weak) shows only when both genes are the same |
//!
//! The panda genes change the behavior: an aggressive panda attacks its attacker (the others
//! panic), a lazy panda is slow and lies on its back, a playful panda rolls, a worried panda
//! avoids players in a thunderstorm, and a weak panda has 10 health. Babies sneeze now and then
//! (weak babies more often) and drop a slime ball.

use super::{MobKind, MobState};
use scaffolding_core::entity::ai::{AiBehavior, Random};
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::registry::vanilla_entries;
use scaffolding_core::sandstone::protocol::game::info::registry::vanilla_registries::VANILLA_TAGS;
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::Entity;

/// The metadata indexes of the variants (Java Edition 26.3).
pub mod meta {
	/// Cat variant (`Cat`).
	pub const CAT_VARIANT: u8 = 20;
	/// VarInt (`Cat`): the collar dye color.
	pub const CAT_COLLAR: u8 = 23;
	/// VarInt (`Wolf`): the collar dye color.
	pub const WOLF_COLLAR: u8 = 21;
	/// Wolf variant (`Wolf`).
	pub const WOLF_VARIANT: u8 = 23;
	/// VarInt (`Rabbit`).
	pub const RABBIT_TYPE: u8 = 18;
	/// VarInt (`Fox`): 0 red, 1 snow.
	pub const FOX_TYPE: u8 = 18;
	/// Frog variant (`Frog`).
	pub const FROG_VARIANT: u8 = 18;
	/// VarInt (`Axolotl`).
	pub const AXOLOTL_VARIANT: u8 = 18;
	/// VarInt (`Parrot`).
	pub const PARROT_VARIANT: u8 = 20;
	/// VarInt (`Llama`): the strength (1 to 5).
	pub const LLAMA_STRENGTH: u8 = 20;
	/// VarInt (`Llama`).
	pub const LLAMA_VARIANT: u8 = 21;
	/// VarInt (`Horse`): the color, and the markings times 256.
	pub const HORSE_VARIANT: u8 = 19;
	/// VarInt (`MushroomCow`): 0 red, 1 brown.
	pub const MOOSHROOM_TYPE: u8 = 18;
	/// Boolean (`Goat`).
	pub const GOAT_SCREAMING: u8 = 18;
	pub const GOAT_LEFT_HORN: u8 = 19;
	pub const GOAT_RIGHT_HORN: u8 = 20;
	/// Cow variant (`Cow`).
	pub const COW_VARIANT: u8 = 18;
	/// Pig variant (`Pig`).
	pub const PIG_VARIANT: u8 = 19;
	/// Chicken variant (`Chicken`).
	pub const CHICKEN_VARIANT: u8 = 18;
	/// VarInt (`Panda`): the sneeze counter and the eat counter.
	pub const PANDA_SNEEZE_COUNTER: u8 = 19;
	pub const PANDA_EAT_COUNTER: u8 = 20;
	/// Byte (`Panda`): the main gene and the hidden gene.
	pub const PANDA_MAIN_GENE: u8 = 21;
	pub const PANDA_HIDDEN_GENE: u8 = 22;
	/// Byte (`Panda`): 0x02 sneezing, 0x04 rolling, 0x08 sitting, 0x10 on its back.
	pub const PANDA_FLAGS: u8 = 23;
}

/// The panda flags.
pub const PANDA_SNEEZING: u8 = 0x02;
pub const PANDA_ROLLING: u8 = 0x04;
pub const PANDA_SITTING: u8 = 0x08;
pub const PANDA_ON_BACK: u8 = 0x10;

/// The vanilla panda genes (`Panda.Gene`), with their IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PandaGene {
	Normal = 0,
	Lazy = 1,
	Worried = 2,
	Playful = 3,
	Brown = 4,
	Weak = 5,
	Aggressive = 6,
}

impl PandaGene {
	pub const ALL: [PandaGene; 7] = [PandaGene::Normal, PandaGene::Lazy, PandaGene::Worried, PandaGene::Playful, PandaGene::Brown, PandaGene::Weak, PandaGene::Aggressive];

	pub fn from_id(id: u8) -> PandaGene {
		PandaGene::ALL.get(id as usize).copied().unwrap_or(PandaGene::Normal)
	}

	/// True for the recessive genes (brown and weak).
	pub fn is_recessive(self) -> bool {
		matches!(self, PandaGene::Brown | PandaGene::Weak)
	}

	/// A random gene (vanilla `Panda.Gene.getRandom`): lazy, worried, playful and aggressive 1 in
	/// 16 each, weak 5 in 16, brown 2 in 16, normal 5 in 16.
	pub fn random(random: &mut Random) -> PandaGene {
		match random.below(16) {
			0 => PandaGene::Lazy,
			1 => PandaGene::Worried,
			2 => PandaGene::Playful,
			4 => PandaGene::Aggressive,
			i if i < 9 => PandaGene::Weak,
			i if i < 11 => PandaGene::Brown,
			_ => PandaGene::Normal,
		}
	}

	/// The gene that shows (vanilla `Panda.Gene.getVariantFromGenes`).
	pub fn shown(main: PandaGene, hidden: PandaGene) -> PandaGene {
		if main.is_recessive() && main != hidden {
			PandaGene::Normal
		} else {
			main
		}
	}
}

/// The shown gene of a panda state.
pub fn panda_gene(s: &MobState) -> PandaGene {
	PandaGene::shown(PandaGene::from_id(s.genes[0]), PandaGene::from_id(s.genes[1]))
}

// ---------------------------------------------------------------------------------------------
// Biome tags
// ---------------------------------------------------------------------------------------------

/// True if a biome (`minecraft:taiga`) is in a vanilla biome tag (`spawns_snow_foxes`).
pub fn biome_has_tag(biome: &str, tag: &str) -> bool {
	let biome = if biome.contains(':') {
		biome.to_string()
	} else {
		format!("minecraft:{biome}")
	};
	let tag = if tag.contains(':') {
		tag.to_string()
	} else {
		format!("minecraft:{tag}")
	};
	let Some(id) = vanilla_entries("minecraft:worldgen/biome").and_then(|b| b.iter().position(|n| *n == biome)) else {
		return false;
	};
	VANILLA_TAGS
		.iter()
		.filter(|(registry, _)| *registry == "minecraft:worldgen/biome")
		.flat_map(|(_, tags)| tags.iter())
		.find(|(name, _)| *name == tag)
		.is_some_and(|(_, ids)| ids.contains(&(id as i32)))
}

/// The protocol ID of a vanilla registry entry (`minecraft:cat_variant`, `tabby`), or 0.
pub fn registry_id(registry: &str, name: &str) -> i32 {
	let name = format!("minecraft:{}", name.trim_start_matches("minecraft:"));
	vanilla_entries(registry).and_then(|e| e.iter().position(|n| *n == name)).map_or(0, |i| i as i32)
}

/// The temperature variant of the farm animals and frogs: 0 cold, 1 temperate, 2 warm (the
/// order of the vanilla registries).
fn temperature_variant(biome: &str, cold_tag: &str, warm_tag: &str) -> i32 {
	if biome_has_tag(biome, warm_tag) {
		2
	} else if biome_has_tag(biome, cold_tag) {
		0
	} else {
		1
	}
}

/// The cat variants that spawn: all but `all_black`, and all at full moon.
const CAT_DEFAULT: [&str; 10] = ["tabby", "black", "red", "siamese", "british_shorthair", "calico", "persian", "ragdoll", "white", "jellie"];

fn wolf_variant(biome: &str) -> &'static str {
	let b = biome.trim_start_matches("minecraft:");
	match b {
		"snowy_taiga" => "ashen",
		"old_growth_pine_taiga" => "black",
		"old_growth_spruce_taiga" => "chestnut",
		"grove" => "snowy",
		"forest" => "woods",
		_ if biome_has_tag(biome, "is_jungle") => "rusty",
		_ if biome_has_tag(biome, "is_savanna") => "spotted",
		_ if biome_has_tag(biome, "is_badlands") => "striped",
		_ => "pale",
	}
}

/// The vanilla rabbit type of a biome (`Rabbit.getRandomRabbitVariant`): 0 brown, 1 white, 2
/// black, 3 white splotched, 4 gold, 5 salt.
pub fn rabbit_type(biome: &str, random: &mut Random) -> i32 {
	if biome_has_tag(biome, "spawns_gold_rabbits") {
		4
	} else if biome_has_tag(biome, "spawns_white_rabbits") {
		if random.below(100) < 80 {
			1
		} else {
			3
		}
	} else {
		match random.below(100) {
			0..50 => 0,
			50..90 => 5,
			_ => 2,
		}
	}
}

// ---------------------------------------------------------------------------------------------
// Assignment
// ---------------------------------------------------------------------------------------------

/// Give a new mob the variant of its biome (see the module documentation). `moon` is the moon
/// brightness (1 at full moon). The entity gets the metadata.
pub fn assign(entity: &mut Entity, biome: &str, moon: f32, random: &mut Random) {
	let Some(kind) = entity.get::<MobState>().map(|s| s.kind) else { return };
	let mut genes = None;
	let variant = match kind {
		MobKind::Cat => {
			let name = if moon > 0.9 && random.below(11) == 10 {
				"all_black"
			} else {
				CAT_DEFAULT[random.below(10) as usize]
			};
			Some(registry_id("minecraft:cat_variant", name))
		}
		MobKind::Wolf => Some(registry_id("minecraft:wolf_variant", wolf_variant(biome))),
		MobKind::Rabbit => Some(rabbit_type(biome, random)),
		MobKind::Fox => Some(biome_has_tag(biome, "spawns_snow_foxes") as i32),
		MobKind::Frog => Some(temperature_variant(biome, "spawns_cold_variant_frogs", "spawns_warm_variant_frogs")),
		MobKind::Cow | MobKind::Pig | MobKind::Chicken => Some(temperature_variant(biome, "spawns_cold_variant_farm_animals", "spawns_warm_variant_farm_animals")),
		MobKind::Axolotl => Some(random.below(4) as i32),
		MobKind::Parrot => Some(random.below(5) as i32),
		MobKind::Llama | MobKind::TraderLlama => Some(random.below(4) as i32),
		MobKind::Horse => Some(random.below(7) as i32 | ((random.below(5) as i32) << 8)),
		MobKind::Mooshroom => Some(0),
		MobKind::Goat => Some((random.below(100) < 2) as i32),
		MobKind::Panda => {
			genes = Some([PandaGene::random(random) as u8, PandaGene::random(random) as u8]);
			None
		}
		_ => None,
	};
	if let Some(s) = entity.get_mut::<MobState>() {
		if let Some(v) = variant {
			s.variant = v;
		}
		if let Some(g) = genes {
			s.genes = g;
		}
	}
	apply_metadata(entity);
}

/// Give a baby the variant of a parent (vanilla `getBreedOffspring` of each kind). For a panda,
/// the main gene comes from one parent and the hidden gene from the other, each with a chance of
/// 1 in 32 of a random gene. An axolotl baby is blue (variant 4) with a chance of 1 in 1200.
pub fn inherit(baby: &mut Entity, a: &MobState, b: &MobState, random: &mut Random) {
	let Some(kind) = baby.get::<MobState>().map(|s| s.kind) else { return };
	let pick = |random: &mut Random| if random.below(2) == 0 { a } else { b };
	let mut variant = None;
	let mut genes = None;
	match kind {
		MobKind::Panda => {
			let gene_of = |s: &MobState, random: &mut Random| s.genes[random.below(2) as usize];
			let (father, mother) = if random.below(2) == 0 { (a, b) } else { (b, a) };
			let mut main = gene_of(father, random);
			let mut hidden = gene_of(mother, random);
			if random.below(32) == 0 {
				main = PandaGene::random(random) as u8;
			}
			if random.below(32) == 0 {
				hidden = PandaGene::random(random) as u8;
			}
			genes = Some([main, hidden]);
		}
		MobKind::Axolotl => {
			variant = Some(if random.below(1200) == 0 {
				4
			} else {
				pick(random).variant
			});
		}
		MobKind::Cat | MobKind::Wolf | MobKind::Rabbit | MobKind::Fox | MobKind::Cow | MobKind::Pig | MobKind::Chicken | MobKind::Llama | MobKind::TraderLlama | MobKind::Mooshroom | MobKind::Goat => {
			variant = Some(pick(random).variant);
		}
		_ => {}
	}
	if let Some(s) = baby.get_mut::<MobState>() {
		if let Some(v) = variant {
			s.variant = v;
		}
		if let Some(g) = genes {
			s.genes = g;
		}
	}
	apply_metadata(baby);
}

/// Put the variant of the state in the entity metadata (and the panda health of a weak panda).
pub fn apply_metadata(entity: &mut Entity) {
	let Some(s) = entity.get::<MobState>().cloned() else { return };
	let v = s.variant;
	let m = entity.metadata_mut();
	match s.kind {
		MobKind::Cat => {
			m.set(meta::CAT_VARIANT, MetadataValue::CatVariant(VarInt(v)));
			m.set(meta::CAT_COLLAR, MetadataValue::VarInt(VarInt(s.collar.unwrap_or(14) as i32)));
		}
		MobKind::Wolf => {
			m.set(meta::WOLF_VARIANT, MetadataValue::WolfVariant(VarInt(v)));
			m.set(meta::WOLF_COLLAR, MetadataValue::VarInt(VarInt(s.collar.unwrap_or(14) as i32)));
		}
		MobKind::Rabbit => m.set(meta::RABBIT_TYPE, MetadataValue::VarInt(VarInt(v))),
		MobKind::Fox => m.set(meta::FOX_TYPE, MetadataValue::VarInt(VarInt(v))),
		MobKind::Frog => m.set(meta::FROG_VARIANT, MetadataValue::FrogVariant(VarInt(v))),
		MobKind::Cow => m.set(meta::COW_VARIANT, MetadataValue::CowVariant(VarInt(v))),
		MobKind::Pig => m.set(meta::PIG_VARIANT, MetadataValue::PigVariant(VarInt(v))),
		MobKind::Chicken => m.set(meta::CHICKEN_VARIANT, MetadataValue::ChickenVariant(VarInt(v))),
		MobKind::Axolotl => m.set(meta::AXOLOTL_VARIANT, MetadataValue::VarInt(VarInt(v))),
		MobKind::Parrot => m.set(meta::PARROT_VARIANT, MetadataValue::VarInt(VarInt(v))),
		MobKind::Llama | MobKind::TraderLlama => m.set(meta::LLAMA_VARIANT, MetadataValue::VarInt(VarInt(v))),
		MobKind::Horse => m.set(meta::HORSE_VARIANT, MetadataValue::VarInt(VarInt(v))),
		MobKind::Mooshroom => m.set(meta::MOOSHROOM_TYPE, MetadataValue::VarInt(VarInt(v))),
		MobKind::Goat => {
			m.set(meta::GOAT_SCREAMING, MetadataValue::Boolean(v == 1));
			m.set(meta::GOAT_LEFT_HORN, MetadataValue::Boolean(s.phase & 1 == 0));
			m.set(meta::GOAT_RIGHT_HORN, MetadataValue::Boolean(s.phase & 2 == 0));
		}
		MobKind::Panda => {
			m.set(meta::PANDA_MAIN_GENE, MetadataValue::Byte(s.genes[0]));
			m.set(meta::PANDA_HIDDEN_GENE, MetadataValue::Byte(s.genes[1]));
			if panda_gene(&s) == PandaGene::Weak
				&& let Some(h) = entity.health_mut()
			{
				h.set_max(10.0);
			}
		}
		_ => {}
	}
}

/// The AI changes of the variant: the panda genes (see the module documentation).
pub(crate) fn configure(s: &MobState, ai: &mut AiBehavior) {
	use super::goals::Panic;
	use scaffolding_core::entity::ai::{Flee, HurtByTarget, TargetFilter};
	if s.kind != MobKind::Panda {
		return;
	}
	match panda_gene(s) {
		PandaGene::Aggressive => {
			ai.add_goal(3, super::passive::Melee::new(1.2, |_, _| 6.0));
			ai.add_target_goal(1, HurtByTarget::new());
		}
		gene => {
			ai.add_goal(2, Panic::new(2.0));
			if gene == PandaGene::Lazy {
				ai.mob.movement_speed = 0.07;
			}
			if gene == PandaGene::Worried {
				ai.add_goal(
					5,
					Flee::new(
						TargetFilter::players().with(|ctx, t| ctx.position_of(t).and_then(|(i, _)| ctx.instances.get(i)).is_some_and(|w| w.weather().is_thundering())),
						8.0,
						2.0,
						2.0,
					),
				);
			}
		}
	}
	ai.add_goal(7, PandaMood::default());
}

/// The panda moods of each gene (vanilla `PandaSneezeGoal`, `PandaRollGoal`,
/// `PandaLieOnBackGoal`): a baby sneezes (1 in 6000 in each tick, 1 in 500 for a weak baby) and
/// drops a slime ball, a playful panda rolls (1 in 500), and a lazy panda lies on its back (1
/// in 400) for 200 ticks.
#[derive(Debug, Default)]
pub struct PandaMood {
	ticks: u32,
	flag: u8,
}

impl PandaMood {
	fn set_flags(ai: &mut scaffolding_core::entity::ai::Ai, flags: u8) {
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			e.metadata_mut().set(meta::PANDA_FLAGS, MetadataValue::Byte(flags));
		}
	}
}

impl scaffolding_core::entity::ai::Goal for PandaMood {
	fn flags(&self) -> scaffolding_core::entity::ai::GoalFlags {
		scaffolding_core::entity::ai::GoalFlags::MOVE
	}

	fn can_start(&mut self, ai: &mut scaffolding_core::entity::ai::Ai) -> bool {
		let Some(s) = super::mob_state(ai.ctx, ai.entity).cloned() else { return false };
		let gene = panda_gene(&s);
		let on_ground = ai.ctx.entities.get(ai.entity).is_some_and(|e| e.on_ground());
		self.flag = if s.is_baby() {
			let chance = if gene == PandaGene::Weak {
				500
			} else {
				6000
			};
			if ai.random().below(chance) == 0 { PANDA_SNEEZING } else { 0 }
		} else if gene == PandaGene::Playful && on_ground && ai.random().below(500) == 0 {
			PANDA_ROLLING
		} else if gene == PandaGene::Lazy && on_ground && ai.random().below(400) == 0 {
			PANDA_ON_BACK
		} else {
			0
		};
		self.flag != 0
	}

	fn can_continue(&mut self, ai: &mut scaffolding_core::entity::ai::Ai) -> bool {
		let limit = match self.flag {
			PANDA_SNEEZING => 20,
			PANDA_ROLLING => 32,
			_ => 200,
		};
		self.ticks < limit && ai.ctx.health(ai.entity).and_then(|h| h.last_attacker()).is_none_or(|(_, t)| ai.ctx.tick.saturating_sub(t) > 20)
	}

	fn start(&mut self, ai: &mut scaffolding_core::entity::ai::Ai) {
		self.ticks = 0;
		Self::set_flags(ai, self.flag);
		if self.flag == PANDA_ROLLING {
			let yaw = ai.ctx.entities.get(ai.entity).map_or(0.0, |e| e.yaw() as f64).to_radians();
			if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
				let v = e.velocity();
				e.set_velocity(scaffolding_core::Vec3::new(-yaw.sin() * 0.3, v.y.max(0.27), yaw.cos() * 0.3));
			}
		} else {
			ai.stop_walking();
		}
		if self.flag == PANDA_SNEEZING {
			ai.ctx.play_sound_from(ai.entity, &scaffolding_core::ui::Sound::new("minecraft:entity.panda.pre_sneeze"));
		}
	}

	fn tick(&mut self, ai: &mut scaffolding_core::entity::ai::Ai) {
		self.ticks += 1;
		if self.flag != PANDA_ROLLING {
			ai.stop_walking();
		}
	}

	fn stop(&mut self, ai: &mut scaffolding_core::entity::ai::Ai) {
		if self.flag == PANDA_SNEEZING && self.ticks >= 20 {
			super::passive::drop_item(ai.ctx, ai.entity, "slime_ball", 1);
			ai.ctx.play_sound_from(ai.entity, &scaffolding_core::ui::Sound::new("minecraft:entity.panda.sneeze"));
		}
		Self::set_flags(ai, 0);
		self.flag = 0;
	}
}
