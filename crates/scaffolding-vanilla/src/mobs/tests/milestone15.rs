//! Tests of milestone 15: the ocean mobs, the variants, riding, bees, eggs and villagers.

use super::super::ocean::{self, COMMON_TROPICAL_FISH, TropicalFishVariant};
use super::super::spawning::{self, spawn_entries};
use super::*;
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;

/// Move the test player to a position and confirm the teleport.
fn move_player(w: &mut World, at: Vec3) {
	w.ctx.players.get_mut(w.player).unwrap().teleport(at, 0.0, 0.0);
	testing::confirm_teleport(&mut w.ctx, w.player);
}

fn meta(w: &World, entity: EntityId, index: u8) -> Option<MetadataValue> {
	w.ctx.entities.get(entity).unwrap().metadata().get(index).cloned()
}

fn var_int(value: Option<MetadataValue>) -> i32 {
	match value {
		Some(MetadataValue::VarInt(v)) => v.0,
		other => panic!("not a VarInt: {other:?}"),
	}
}

// ---------------------------------------------------------------------------------------------
// Ocean mobs
// ---------------------------------------------------------------------------------------------

#[test]
fn tropical_fish_variants_pack_like_vanilla() {
	// Vanilla `TropicalFish.Pattern.getPackedId`: kob 0, sunstreak 256, flopper 1, clayfish 1281.
	assert_eq!(TropicalFishVariant { pattern: 0, base_color: 0, pattern_color: 0 }.packed(), 0);
	assert_eq!(TropicalFishVariant { pattern: 1, base_color: 0, pattern_color: 0 }.packed(), 256);
	assert_eq!(TropicalFishVariant { pattern: 6, base_color: 0, pattern_color: 0 }.packed(), 1);
	assert_eq!(TropicalFishVariant { pattern: 11, base_color: 0, pattern_color: 0 }.packed(), 1281);
	// Stripey (257), orange (1) on gray (7): the first common variant.
	assert_eq!(COMMON_TROPICAL_FISH[0].packed(), 257 | (1 << 16) | (7 << 24));
	for v in COMMON_TROPICAL_FISH {
		assert_eq!(TropicalFishVariant::from_packed(v.packed()), v);
	}
	let mut random = Random::new(7);
	let common = (0..1000).filter(|_| COMMON_TROPICAL_FISH.contains(&TropicalFishVariant::random(&mut random))).count();
	assert!((850..=960).contains(&common), "about 90 % are common: {common}");

	let fish = create(MobKind::TropicalFish, Vec3::default());
	let Some(MetadataValue::VarInt(packed)) = fish.metadata().get(ocean::meta::TROPICAL_FISH_VARIANT) else { panic!("no variant") };
	assert_eq!(fish.get::<MobState>().unwrap().variant, packed.0);
}

#[test]
fn a_pufferfish_puffs_up_and_stings_a_player() {
	let mut w = World::new();
	pool(&mut w);
	move_player(&mut w, Vec3::new(11.5, FLOOR, 0.5));
	let fish = w.ctx.spawn_entity(w.instance, create(MobKind::Pufferfish, Vec3::new(11.5, FLOOR + 0.5, 0.8))).unwrap();
	w.ticks(3);
	assert!(ocean::puff_state(&w.ctx, fish) >= 1, "the fish puffs up near a survival player");
	let mut stung = false;
	let mut most = 0;
	for _ in 0..60 {
		// The player stays at the fish (it swims around).
		let at = w.ctx.entities.get(fish).unwrap().position();
		move_player(&mut w, Vec3::new(at.x, at.y - 0.5, at.z));
		w.ticks(1);
		most = most.max(ocean::puff_state(&w.ctx, fish));
		if !stung && w.health() < 20.0 {
			stung = crate::effects::has_effect(&w.ctx, w.player, crate::effects::EffectType::POISON);
		}
	}
	assert!(stung, "the spikes hurt and poison the player: {}", w.health());
	assert_eq!(most, 2, "fully puffed after 40 ticks");
	let width = w.ctx.entities.get(fish).unwrap().physics().unwrap().width;
	assert!((width - 0.7).abs() < 1e-6, "a full puff is the full box: {width}");

	// A creative player does not scare it: it goes down after 60 and 100 ticks.
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	w.ticks(70);
	assert_eq!(ocean::puff_state(&w.ctx, fish), 1);
	w.ticks(110);
	assert_eq!(ocean::puff_state(&w.ctx, fish), 0);
}

#[test]
fn a_glow_squid_goes_dark_when_it_is_hurt() {
	let mut w = World::new();
	pool(&mut w);
	let squid = w.ctx.spawn_entity(w.instance, create(MobKind::GlowSquid, Vec3::new(11.5, FLOOR + 1.0, 0.5))).unwrap();
	w.ticks(2);
	assert_eq!(var_int(meta(&w, squid, ocean::meta::GLOW_SQUID_DARK_TICKS)), 0);
	w.ctx.damage(squid, 1.0, DamageSource::new(DamageType::GENERIC));
	w.ticks(1);
	let dark = var_int(meta(&w, squid, ocean::meta::GLOW_SQUID_DARK_TICKS));
	assert!((95..=100).contains(&dark), "{dark}");
	w.ticks(110);
	assert_eq!(var_int(meta(&w, squid, ocean::meta::GLOW_SQUID_DARK_TICKS)), 0);
	let drops = loot(&MobState::new(MobKind::GlowSquid), false, true);
	assert_eq!(drops, vec![("glow_ink_sac", 1, 3)]);
}

#[test]
fn a_dolphin_dries_out_on_land_and_breathes_air() {
	let mut w = World::new();
	let dolphin = w.spawn(MobKind::Dolphin, 4.5, 4.5);
	mob_state_mut(&mut w.ctx, dolphin).unwrap().calm = 3;
	w.ticks(10);
	assert!(w.ctx.health(dolphin).unwrap().current() < 10.0, "a dry dolphin takes damage");

	let mut w = World::new();
	pool(&mut w);
	let dolphin = w.ctx.spawn_entity(w.instance, create(MobKind::Dolphin, Vec3::new(11.5, FLOOR + 1.0, 0.5))).unwrap();
	w.ticks(20);
	let s = mob_state(&w.ctx, dolphin).unwrap();
	assert_eq!(s.calm, ocean::DOLPHIN_MOISTNESS, "wet in water");
	assert!(s.air <= ocean::DOLPHIN_AIR, "the air goes down under water");
	mob_state_mut(&mut w.ctx, dolphin).unwrap().air = 100;
	let y0 = w.ctx.entities.get(dolphin).unwrap().position().y;
	w.ticks(40);
	let y1 = w.ctx.entities.get(dolphin).unwrap().position().y;
	assert!(y1 > y0 + 0.5, "a dolphin with little air swims up: {y0} -> {y1}");
}

#[test]
fn a_dolphin_swims_with_a_player_and_eats_fish() {
	let mut w = World::new();
	pool(&mut w);
	move_player(&mut w, Vec3::new(12.5, FLOOR + 1.0, 0.5));
	let dolphin = w.ctx.spawn_entity(w.instance, create(MobKind::Dolphin, Vec3::new(9.5, FLOOR + 1.0, 0.5))).unwrap();
	let mut grace = false;
	for _ in 0..100 {
		w.ticks(1);
		if crate::effects::has_effect(&w.ctx, w.player, crate::effects::EffectType::DOLPHINS_GRACE) {
			grace = true;
			break;
		}
	}
	assert!(grace, "the dolphin gives dolphin's grace to a player in water");

	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("cod"));
	assert!(ocean::feed_dolphin(&mut w.ctx, dolphin, w.player, Hand::Main));
	assert_eq!(meta(&w, dolphin, ocean::meta::DOLPHIN_GOT_FISH), Some(MetadataValue::Boolean(true)));
	assert!(w.ctx.players.get(w.player).unwrap().inventory().get(36).is_none(), "the fish is eaten");
	// The test has no generator that finds structures: the dolphin forgets the fish.
	w.ticks(5);
	assert_eq!(meta(&w, dolphin, ocean::meta::DOLPHIN_GOT_FISH), Some(MetadataValue::Boolean(false)));
}

#[test]
fn ocean_mobs_spawn_in_their_biomes() {
	use scaffolding_core::sandstone::protocol::game::world::block_states::WATER;

	let warm = spawn_entries("minecraft:warm_ocean", MobCategory::WaterAmbient);
	assert!(warm.contains(&(MobKind::TropicalFish, 25)) && warm.contains(&(MobKind::Pufferfish, 15)));
	assert!(spawn_entries("minecraft:lush_caves", MobCategory::WaterAmbient).contains(&(MobKind::TropicalFish, 25)));
	assert!(spawn_entries("minecraft:lukewarm_ocean", MobCategory::WaterCreature).contains(&(MobKind::Dolphin, 2)));
	assert!(!spawn_entries("minecraft:cold_ocean", MobCategory::WaterCreature).iter().any(|e| e.0 == MobKind::Dolphin));
	assert_eq!(spawn_entries("minecraft:plains", MobCategory::UndergroundWaterCreature), &[(MobKind::GlowSquid, 10)]);
	assert_eq!(MobKind::GlowSquid.category(), MobCategory::UndergroundWaterCreature);
	assert_eq!(MobRules::default().cap(MobCategory::UndergroundWaterCreature), 5);

	// A glow squid needs dark water deep under the sea level: a stone block with water inside.
	let mut w = World::with_lighting(MobsPlugin::new().natural_spawning(false), Lighting::Calculated);
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	for x in 17..=23 {
		for z in 17..=23 {
			for y in -59..=-50 {
				let inside = (19..=21).contains(&x) && (19..=21).contains(&z) && (-58..=-55).contains(&y);
				world.set_block(BlockPos::new(x, y, z), if inside { WATER } else { STONE });
			}
		}
	}
	w.ticks(5);
	let rules = MobRules::default();
	let deep = BlockPos::new(20, -57, 20);
	assert_eq!(w.ctx.instances.get(w.instance).unwrap().sky_light(deep), Some(0));
	assert!(spawning::can_spawn_at(&mut w.ctx, w.instance, deep, MobKind::GlowSquid, &rules));
	assert!(!spawning::can_spawn_at(&mut w.ctx, w.instance, deep, MobKind::Cod, &rules), "too deep for a cod");
	assert!(!spawning::can_spawn_at(&mut w.ctx, w.instance, BlockPos::new(20, -40, 20), MobKind::GlowSquid, &rules), "no water");
}

// ---------------------------------------------------------------------------------------------
// Variants and genes
// ---------------------------------------------------------------------------------------------

use super::super::variants::{self, PandaGene, biome_has_tag, rabbit_type, registry_id};

#[test]
fn biome_tags_and_registry_ids_are_vanilla() {
	assert!(biome_has_tag("minecraft:snowy_taiga", "spawns_snow_foxes"));
	assert!(!biome_has_tag("minecraft:plains", "spawns_snow_foxes"));
	assert!(biome_has_tag("desert", "spawns_gold_rabbits"));
	assert!(biome_has_tag("minecraft:jungle", "is_jungle"));
	assert_eq!(registry_id("minecraft:cat_variant", "all_black"), 0);
	assert_eq!(registry_id("minecraft:cat_variant", "tabby"), 9);
	assert_eq!(registry_id("minecraft:wolf_variant", "woods"), 8);
	let mut random = Random::new(3);
	assert_eq!(rabbit_type("minecraft:desert", &mut random), 4);
	assert!((0..100).all(|_| matches!(rabbit_type("minecraft:snowy_plains", &mut random), 1 | 3)));
	assert!((0..100).all(|_| matches!(rabbit_type("minecraft:plains", &mut random), 0 | 2 | 5)));
}

fn assigned(kind: MobKind, biome: &str, seed: u64) -> scaffolding_core::Entity {
	let mut e = create(kind, Vec3::default());
	variants::assign(&mut e, biome, 0.5, &mut Random::new(seed));
	e
}

#[test]
fn mobs_get_the_variant_of_their_biome() {
	let fox = assigned(MobKind::Fox, "minecraft:snowy_taiga", 1);
	assert_eq!(fox.metadata().get(variants::meta::FOX_TYPE), Some(&MetadataValue::VarInt(VarInt(1))));
	let wolf = assigned(MobKind::Wolf, "minecraft:forest", 1);
	assert_eq!(wolf.metadata().get(variants::meta::WOLF_VARIANT), Some(&MetadataValue::WolfVariant(VarInt(registry_id("minecraft:wolf_variant", "woods")))));
	let wolf = assigned(MobKind::Wolf, "minecraft:savanna", 1);
	assert_eq!(wolf.get::<MobState>().unwrap().variant, registry_id("minecraft:wolf_variant", "spotted"));
	let frog = assigned(MobKind::Frog, "minecraft:desert", 1);
	assert_eq!(frog.metadata().get(variants::meta::FROG_VARIANT), Some(&MetadataValue::FrogVariant(VarInt(2))), "warm");
	let cow = assigned(MobKind::Cow, "minecraft:snowy_plains", 1);
	assert_eq!(cow.metadata().get(variants::meta::COW_VARIANT), Some(&MetadataValue::CowVariant(VarInt(0))), "cold");
	let pig = assigned(MobKind::Pig, "minecraft:plains", 1);
	assert_eq!(pig.metadata().get(variants::meta::PIG_VARIANT), Some(&MetadataValue::PigVariant(VarInt(1))), "temperate");
	// Cats never get `all_black` (ID 0) when the moon is not full.
	for seed in 0..200 {
		let cat = assigned(MobKind::Cat, "minecraft:plains", seed);
		assert_ne!(cat.get::<MobState>().unwrap().variant, 0);
		assert_eq!(cat.metadata().get(variants::meta::CAT_COLLAR), Some(&MetadataValue::VarInt(VarInt(14))), "a red collar");
	}
	let horse = assigned(MobKind::Horse, "minecraft:plains", 9);
	let v = horse.get::<MobState>().unwrap().variant;
	assert!((v & 0xFF) < 7 && (v >> 8) < 5, "{v}");
}

#[test]
fn panda_genes_follow_the_vanilla_rules() {
	assert_eq!(PandaGene::shown(PandaGene::Brown, PandaGene::Normal), PandaGene::Normal, "a recessive gene needs two copies");
	assert_eq!(PandaGene::shown(PandaGene::Brown, PandaGene::Brown), PandaGene::Brown);
	assert_eq!(PandaGene::shown(PandaGene::Lazy, PandaGene::Weak), PandaGene::Lazy);
	let mut random = Random::new(11);
	let mut counts = [0u32; 7];
	for _ in 0..16000 {
		counts[PandaGene::random(&mut random) as usize] += 1;
	}
	// normal 5/16, weak 5/16, brown 2/16, the others 1/16.
	assert!((4600..5400).contains(&counts[0]) && (4600..5400).contains(&counts[5]) && (1700..2300).contains(&counts[4]), "{counts:?}");

	// A baby gets one gene from each parent.
	let mut a = MobState::new(MobKind::Panda);
	a.genes = [PandaGene::Brown as u8, PandaGene::Brown as u8];
	let mut b = MobState::new(MobKind::Panda);
	b.genes = [PandaGene::Brown as u8, PandaGene::Brown as u8];
	let mut brown = 0;
	for seed in 0..100 {
		let mut baby = create_baby(MobKind::Panda, Vec3::default());
		variants::inherit(&mut baby, &a, &b, &mut Random::new(seed));
		if variants::panda_gene(baby.get::<MobState>().unwrap()) == PandaGene::Brown {
			brown += 1;
		}
	}
	assert!(brown >= 85, "two brown parents make brown babies (but for mutations): {brown}");

	// A weak panda has 10 health, and only an aggressive panda attacks.
	let mut e = create(MobKind::Panda, Vec3::default());
	e.get_mut::<MobState>().unwrap().genes = [PandaGene::Weak as u8, PandaGene::Weak as u8];
	variants::apply_metadata(&mut e);
	assert_eq!(e.health().unwrap().max(), 10.0);
	assert_eq!(e.metadata().get(variants::meta::PANDA_MAIN_GENE), Some(&MetadataValue::Byte(5)));

	let mut w = World::new();
	let mut panda = create(MobKind::Panda, Vec3::new(3.5, FLOOR, 0.5));
	panda.get_mut::<MobState>().unwrap().genes = [PandaGene::Aggressive as u8, PandaGene::Normal as u8];
	refresh_ai(&mut panda);
	let panda = w.ctx.spawn_entity(w.instance, panda).unwrap();
	w.ctx.damage(panda, 1.0, DamageSource::player_attack(w.player));
	w.ticks(80);
	assert!(w.health() < 20.0, "an aggressive panda hits back: {}", w.health());
}

#[test]
fn a_dye_colors_the_collar_of_a_tame_wolf() {
	let mut w = World::new();
	let wolf = w.spawn(MobKind::Wolf, 2.5, 0.5);
	let uuid = w.ctx.players.get(w.player).unwrap().uuid;
	assert!(passive::tame(&mut w.ctx, wolf, uuid));
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("blue_dye"));
	assert!(passive::interact(&mut w.ctx, wolf, w.player, Hand::Main));
	assert_eq!(meta(&w, wolf, variants::meta::WOLF_COLLAR), Some(MetadataValue::VarInt(VarInt(11))));
	assert_eq!(mob_state(&w.ctx, wolf).unwrap().collar, Some(11));
}

// ---------------------------------------------------------------------------------------------
// Eggs and the sniffer
// ---------------------------------------------------------------------------------------------

use super::super::eggs;
use scaffolding_core::instance::block::{block_name, default_state, property, with_property};
use scaffolding_core::sandstone::protocol::game::world::block_states::WATER;

#[test]
fn turtle_eggs_crack_and_hatch_with_random_ticks() {
	let mut w = World::new();
	let sand = default_state("sand").unwrap();
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	world.set_block(BlockPos::new(5, FLOOR as i32 - 1, 5), sand);
	let mut random = Random::new(5);
	let pos = BlockPos::new(5, FLOOR as i32, 5);
	assert!(eggs::lay_turtle_eggs(&mut w.ctx, w.instance, pos, &mut random));
	let state = w.ctx.instances.get(w.instance).unwrap().get_block(pos).unwrap();
	let n: usize = property(state, "eggs").unwrap().parse().unwrap();
	assert!((1..=4).contains(&n));
	// Late at night the eggs always crack.
	assert!(eggs::turtle_egg_should_hatch(21500, &mut random), "{}", eggs::celestial_angle(21500));
	assert!(!(0..50).all(|_| eggs::turtle_egg_should_hatch(6000, &mut random)), "at noon only 1 in 500");
	w.ctx.instances.get_mut(w.instance).unwrap().time_mut().set_time_of_day(21500);
	for _ in 0..3 {
		let state = w.ctx.instances.get(w.instance).unwrap().get_block(pos).unwrap();
		eggs::turtle_egg_tick(&mut w.ctx, w.instance, pos, state, &mut random);
	}
	assert_eq!(block_name(w.ctx.instances.get(w.instance).unwrap().get_block(pos).unwrap()), Some("minecraft:air"));
	let babies = w.mobs(MobKind::Turtle);
	assert_eq!(babies.len(), n);
	assert!(babies.iter().all(|b| mob_state(&w.ctx, *b).unwrap().is_baby() && mob_state(&w.ctx, *b).unwrap().home == Some([5, FLOOR as i32, 5])));
}

#[test]
fn frogspawn_hatches_tadpoles_after_its_delay() {
	let mut w = World::new();
	pool(&mut w);
	let top = BlockPos::new(11, FLOOR as i32 + 5, 0);
	let mut random = Random::new(1);
	assert!(eggs::lay_frogspawn(&mut w.ctx, w.instance, top, &mut random));
	assert!(!eggs::lay_frogspawn(&mut w.ctx, w.instance, BlockPos::new(2, FLOOR as i32, 2), &mut random), "needs water below");
	assert!(w.ctx.has_block_tick(w.instance, top));
	w.ticks(3599);
	assert_eq!(block_name(w.ctx.instances.get(w.instance).unwrap().get_block(top).unwrap()), Some("minecraft:frogspawn"));
	w.ticks(8402);
	assert_eq!(block_name(w.ctx.instances.get(w.instance).unwrap().get_block(top).unwrap()), Some("minecraft:air"));
	let tadpoles = w.mobs(MobKind::Tadpole).len();
	assert!((2..=5).contains(&tadpoles), "{tadpoles}");
}

#[test]
fn a_sniffer_egg_hatches_faster_on_moss() {
	let mut w = World::new();
	let moss = default_state("moss_block").unwrap();
	let egg = default_state("sniffer_egg").unwrap();
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	world.set_block(BlockPos::new(4, FLOOR as i32 - 1, 4), moss);
	world.set_block(BlockPos::new(4, FLOOR as i32, 4), egg);
	world.set_block(BlockPos::new(8, FLOOR as i32, 4), egg);
	// The random tick schedules the hatch.
	let handler = w.ctx.resources.get::<crate::random_ticks::RandomTicks>().unwrap().handler(egg).unwrap();
	let mut random = Random::new(2);
	handler(&mut w.ctx, w.instance, BlockPos::new(4, FLOOR as i32, 4), egg, &mut random);
	handler(&mut w.ctx, w.instance, BlockPos::new(8, FLOOR as i32, 4), egg, &mut random);
	w.ticks(12_400);
	let world = w.ctx.instances.get(w.instance).unwrap();
	assert_eq!(block_name(world.get_block(BlockPos::new(4, FLOOR as i32, 4)).unwrap()), Some("minecraft:air"), "hatched on moss");
	let regular = world.get_block(BlockPos::new(8, FLOOR as i32, 4)).unwrap();
	assert_eq!(block_name(regular), Some("minecraft:sniffer_egg"));
	assert_eq!(property(regular, "hatch"), Some("1"));
	let babies = w.mobs(MobKind::Sniffer);
	assert_eq!(babies.len(), 1);
	assert!(mob_state(&w.ctx, babies[0]).unwrap().is_baby());
	let _ = with_property;
	let _ = WATER;
}

#[test]
fn a_sniffer_digs_a_seed_and_remembers_the_block() {
	use scaffolding_core::sandstone::protocol::game::entity::SnifferState;

	let mut w = World::new();
	let sniffer = w.spawn(MobKind::Sniffer, 3.5, 3.5);
	let mut seen_digging = false;
	for _ in 0..20_000 {
		w.ticks(1);
		if meta(&w, sniffer, passive::meta::SNIFFER_STATE) == Some(MetadataValue::SnifferState(SnifferState::Digging)) {
			seen_digging = true;
		}
		if !w.items().is_empty() {
			break;
		}
	}
	assert!(seen_digging, "the clients see the dig");
	let items = w.items();
	assert!(items.iter().any(|i| i == "minecraft:torchflower_seeds" || i == "minecraft:pitcher_pod"), "{items:?}");
	assert_eq!(mob_state(&w.ctx, sniffer).unwrap().explored.len(), 1);
}

#[test]
fn sniffers_that_breed_drop_an_egg() {
	let mut w = World::new();
	let a = w.spawn(MobKind::Sniffer, 2.5, 2.5);
	let b = w.spawn(MobKind::Sniffer, 3.5, 2.5);
	for id in [a, b] {
		mob_state_mut(&mut w.ctx, id).unwrap().love = LOVE_TICKS;
	}
	w.ticks(200);
	assert!(w.items().iter().any(|i| i == "minecraft:sniffer_egg"), "{:?}", w.items());
	assert_eq!(w.mobs(MobKind::Sniffer).len(), 2, "no baby");
}

// ---------------------------------------------------------------------------------------------
// Bees
// ---------------------------------------------------------------------------------------------

use super::super::bees;

/// A beehive at (6, floor, 6) that faces south, and a poppy at (6, floor, 10).
fn bee_yard(w: &mut World) -> (BlockPos, BlockPos) {
	let hive = BlockPos::new(6, FLOOR as i32, 6);
	let flower = BlockPos::new(6, FLOOR as i32, 10);
	let state = with_property(default_state("beehive").unwrap(), "facing", "south").unwrap();
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	world.set_block(hive, state);
	world.set_block(flower, default_state("poppy").unwrap());
	world.time_mut().set_time_of_day(1000);
	(hive, flower)
}

fn honey(w: &World, hive: BlockPos) -> Option<String> {
	property(w.ctx.instances.get(w.instance).unwrap().get_block(hive).unwrap(), "honey_level").map(str::to_string)
}

#[test]
fn a_bee_pollinates_a_flower_and_makes_honey_in_its_hive() {
	let mut w = World::new();
	let (hive, _) = bee_yard(&mut w);
	let bee = w.spawn(MobKind::Bee, 6.5, 8.5);
	let mut nectar_at = None;
	for t in 0..3000 {
		w.ticks(1);
		if nectar_at.is_none() && mob_state(&w.ctx, bee).is_some_and(|s| s.nectar) {
			nectar_at = Some(t);
			assert_eq!(meta(&w, bee, bees::BEE_FLAGS), Some(MetadataValue::Byte(bees::BEE_HAS_NECTAR)));
		}
		if w.ctx.entities.get(bee).is_none() {
			break;
		}
	}
	assert!(nectar_at.is_some_and(|t| t >= bees::POLLINATION_TICKS), "{nectar_at:?}");
	assert!(w.ctx.entities.get(bee).is_none(), "the bee went into its hive");
	assert_eq!(bees::occupants(&mut w.ctx, w.instance, hive), 1);
	assert!(w.mobs(MobKind::Bee).is_empty());
	// The bee data is in the block entity, so that it stays with the world.
	let entity = w.ctx.instances.get(w.instance).unwrap().block_entity(hive).unwrap();
	assert!(entity.data.get("bees").is_some());

	w.ticks(bees::HIVE_TICKS_NECTAR as u32 + 5);
	assert_eq!(w.mobs(MobKind::Bee).len(), 1, "the bee came out");
	assert_eq!(honey(&w, hive).as_deref(), Some("1"));
	let bee = w.mobs(MobKind::Bee)[0];
	let s = mob_state(&w.ctx, bee).unwrap();
	assert!(!s.nectar);
	assert_eq!(s.home, Some([hive.x, hive.y, hive.z]));
}

#[test]
fn bees_stay_in_the_hive_at_night() {
	let mut w = World::new();
	let (hive, _) = bee_yard(&mut w);
	let bee = w.spawn(MobKind::Bee, 6.5, 7.5);
	w.ctx.instances.get_mut(w.instance).unwrap().time_mut().set_time_of_day(14000);
	w.ticks(400);
	assert!(w.ctx.entities.get(bee).is_none(), "the bee went home for the night");
	assert_eq!(bees::occupants(&mut w.ctx, w.instance, hive), 1);
	w.ticks(800);
	assert!(w.mobs(MobKind::Bee).is_empty(), "it stays in at night");
	w.ctx.instances.get_mut(w.instance).unwrap().time_mut().set_time_of_day(1000);
	w.ticks(2);
	assert_eq!(w.mobs(MobKind::Bee).len(), 1, "and comes out in the morning");
}

#[test]
fn a_bee_with_nectar_grows_crops() {
	let mut w = World::new();
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	let farmland = default_state("farmland").unwrap();
	let wheat = default_state("wheat").unwrap();
	for x in 2..=8 {
		for z in 2..=8 {
			world.set_block(BlockPos::new(x, FLOOR as i32 - 1, z), farmland);
			world.set_block(BlockPos::new(x, FLOOR as i32, z), wheat);
		}
	}
	// A glass box keeps the bee over the crops.
	let glass = default_state("glass").unwrap();
	for x in 1..=9 {
		for z in 1..=9 {
			world.set_block(BlockPos::new(x, FLOOR as i32 + 2, z), glass);
			if x == 1 || x == 9 || z == 1 || z == 9 {
				world.set_block(BlockPos::new(x, FLOOR as i32, z), glass);
				world.set_block(BlockPos::new(x, FLOOR as i32 + 1, z), glass);
			}
		}
	}
	world.time_mut().set_time_of_day(14000);
	let mut bee = create(MobKind::Bee, Vec3::new(5.5, FLOOR + 1.2, 5.5));
	bee.get_mut::<MobState>().unwrap().nectar = true;
	let bee = w.ctx.spawn_entity(w.instance, bee).unwrap();
	assert_eq!(bees::grown(wheat).and_then(property_age), Some(1));
	w.ticks(1200);
	assert!(mob_state(&w.ctx, bee).unwrap().crops_grown > 0);
	let world = w.ctx.instances.get(w.instance).unwrap();
	let grown: u32 = (2..=8).flat_map(|x| (2..=8).map(move |z| (x, z))).map(|(x, z)| property(world.get_block(BlockPos::new(x, FLOOR as i32, z)).unwrap(), "age").unwrap().parse::<u32>().unwrap()).sum();
	assert!((1..=bees::MAX_CROPS_GROWN as u32).contains(&grown), "{grown}");
}

fn property_age(state: i32) -> Option<i32> {
	property(state, "age")?.parse().ok()
}

#[test]
fn shears_on_a_full_hive_drop_honeycombs_and_anger_the_bees() {
	use scaffolding_core::sandstone::protocol::packets::packet_parts::block::BlockFace;
	use scaffolding_core::sandstone::protocol::packets::packet_parts::player::UseItemHand;
	use scaffolding_core::sandstone::protocol::packets::{Packet, UseItemOnPacket};
	use scaffolding_core::sandstone::protocol_types::datatypes::game_types::Position;

	let mut w = World::new();
	let (hive, _) = bee_yard(&mut w);
	let bee = w.spawn(MobKind::Bee, 6.5, 7.5);
	assert!(bees::enter_hive(&mut w.ctx, bee, w.instance, hive));
	let full = with_property(w.ctx.instances.get(w.instance).unwrap().get_block(hive).unwrap(), "honey_level", "5").unwrap();
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	let entity = world.block_entity(hive).cloned().unwrap();
	world.set_block(hive, full);
	world.set_block_entity(hive, entity);
	move_player(&mut w, Vec3::new(6.5, FLOOR, 8.5));
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("shears"));
	let packet = UseItemOnPacket::new(UseItemHand::MainHand, Position::new(hive.x as i64, hive.y as i64, hive.z as i64), BlockFace::South, 0.5, 0.5, 1.0, false, false, VarInt(1));
	testing::receive(&mut w.ctx, w.player, Packet::UseItemOn(packet));
	w.ticks(2);
	let item = EntityType::from_name("item").unwrap();
	let combs: u32 = w
		.ctx
		.entities
		.iter()
		.filter(|(_, e)| e.entity_type() == item)
		.filter_map(|(_, e)| match e.metadata().get(8) {
			Some(MetadataValue::Slot(slot)) => ItemStack::from_slot(slot),
			_ => None,
		})
		.filter(|i| i.name() == "minecraft:honeycomb")
		.map(|i| i.count() as u32)
		.sum();
	assert_eq!(combs, 3);
	assert_eq!(honey(&w, hive).as_deref(), Some("0"));
	let bees_out = w.mobs(MobKind::Bee);
	assert_eq!(bees_out.len(), 1, "the bee came out");
	w.ticks(100);
	assert!(w.health() < 20.0, "and stung the player: {}", w.health());
}

#[test]
fn bees_in_a_hive_load_from_the_block_entity() {
	let mut w = World::new();
	let (hive, _) = bee_yard(&mut w);
	let bee = w.spawn(MobKind::Bee, 6.5, 7.5);
	assert!(bees::enter_hive(&mut w.ctx, bee, w.instance, hive));
	// The hive is not in memory (for example after a restart); the block entity still has the bee.
	w.ctx.resources.get_mut::<bees::Hives>().unwrap().bees.clear();
	assert_eq!(bees::occupants(&mut w.ctx, w.instance, hive), 1);
}

// ---------------------------------------------------------------------------------------------
// Horses, donkeys, mules, llamas and camels
// ---------------------------------------------------------------------------------------------

use super::super::horses;

fn hold(w: &mut World, item: &str) {
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of(item));
}

#[test]
fn horses_get_random_stats_for_the_client() {
	for seed in 0..50 {
		let mut e = create(MobKind::Horse, Vec3::default());
		horses::init(MobKind::Horse, &mut e, &mut Random::new(seed));
		let s = e.get::<MobState>().unwrap();
		assert!((0.1125..=0.3375).contains(&s.speed) && (0.4..=1.0).contains(&s.jump), "{} {}", s.speed, s.jump);
		let max = e.health().unwrap().max();
		assert!((15.0..=30.0).contains(&max), "{max}");
		assert_eq!(e.attribute(scaffolding_core::entity::attribute::MOVEMENT_SPEED), Some(s.speed as f64));
	}
	let llama = create(MobKind::Llama, Vec3::default());
	assert!((1..=5).contains(&llama.get::<MobState>().unwrap().strength));
	let camel = create(MobKind::Camel, Vec3::default());
	assert_eq!(camel.health().unwrap().max(), 32.0);
}

#[test]
fn a_horse_becomes_tame_by_riding_and_takes_a_saddle() {
	let mut w = World::new();
	let horse = w.spawn(MobKind::Horse, 2.5, 0.5);
	// Food raises the temper of an untame horse.
	hold(&mut w, "golden_apple");
	assert!(horses::interact(&mut w.ctx, horse, w.player, Hand::Main));
	assert_eq!(mob_state(&w.ctx, horse).unwrap().temper, 10);
	// A saddle on an untame horse: it rears.
	hold(&mut w, "saddle");
	assert!(horses::interact(&mut w.ctx, horse, w.player, Hand::Main));
	assert!(w.ctx.entities.get(horse).unwrap().equipment().get(scaffolding_core::entity::EquipmentSlot::Saddle).is_none());
	// Ride it until it is tame.
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, None);
	let mut tries = 0;
	while mob_state(&w.ctx, horse).unwrap().owner.is_none() && tries < 200 {
		if w.ctx.players.get(w.player).unwrap().vehicle().is_none() {
			assert!(horses::interact(&mut w.ctx, horse, w.player, Hand::Main), "empty hand: ride");
			tries += 1;
		}
		w.ticks(1);
	}
	assert!(mob_state(&w.ctx, horse).unwrap().owner.is_some(), "tame after {tries} tries");
	assert_eq!(meta(&w, horse, horses::HORSE_FLAGS).map(|m| matches!(m, MetadataValue::Byte(f) if f & horses::FLAG_TAME != 0)), Some(true));

	// A tame horse takes a saddle, and then its rider controls it.
	w.ctx.dismount_beside(w.player);
	hold(&mut w, "saddle");
	assert!(horses::interact(&mut w.ctx, horse, w.player, Hand::Main));
	assert!(w.ctx.entities.get(horse).unwrap().equipment().get(scaffolding_core::entity::EquipmentSlot::Saddle).is_some());
	assert!(horses::interact(&mut w.ctx, horse, w.player, Hand::Main), "ride");
	assert!(horses::is_controlled(&w.ctx, horse));
	let before = w.ctx.entities.get(horse).unwrap().position();
	w.client.packets();
	w.ticks(40);
	let after = w.ctx.entities.get(horse).unwrap().position();
	assert!((after.x - before.x).abs() < 0.01 && (after.z - before.z).abs() < 0.01, "the AI does not move a controlled horse: {before:?} {after:?}");
	// The client of the rider moves the horse: a velocity packet would stop it there.
	let id = w.ctx.entities.get(horse).unwrap().network_id();
	let sent = w.client.packets();
	assert!(
		!sent.iter().any(|p| matches!(p, scaffolding_core::sandstone::protocol::packets::Packet::SetEntityVelocity(v) if v.entity_id.0 == id)),
		"no velocity to the rider of a controlled horse"
	);
}

#[test]
fn a_tame_donkey_takes_a_chest_and_drops_it() {
	let mut w = World::new();
	let donkey = w.spawn(MobKind::Donkey, 8.5, 0.5);
	horses::tame(&mut w.ctx, donkey, w.player);
	hold(&mut w, "chest");
	assert!(horses::interact(&mut w.ctx, donkey, w.player, Hand::Main));
	assert!(mob_state(&w.ctx, donkey).unwrap().chest);
	assert_eq!(meta(&w, donkey, horses::CHEST), Some(MetadataValue::Boolean(true)));
	let chest = w.ctx.entities.get(donkey).unwrap().get::<horses::HorseChest>().unwrap();
	assert_eq!(chest.0.len(), 15);
	// The inventory opens with the sneak key and a click.
	horses::open_inventory(&mut w.ctx, w.player, donkey);
	assert!(w.ctx.menu_window_id(w.player).is_some());
	w.ctx.close_menu(w.player);
	w.ctx.entities.get_mut(donkey).unwrap().attach(horses::HorseChest({
		let mut v = vec![None; 15];
		v[3] = ItemStack::of("diamond");
		v
	}));
	let drops = horses::death_drops(w.ctx.entities.get(donkey).unwrap());
	assert!(drops.iter().any(|i| i.name() == "minecraft:chest"), "{drops:?}");
	let health = w.ctx.health(donkey).unwrap().current();
	w.ctx.damage(donkey, health * 10.0, DamageSource::player_attack(w.player));
	w.ticks(25);
	let items = w.items();
	assert!(items.iter().any(|i| i == "minecraft:chest") && items.iter().any(|i| i == "minecraft:diamond"), "{items:?}");
}

#[test]
fn a_horse_and_a_donkey_make_a_mule() {
	let mut w = World::new();
	let horse = w.spawn(MobKind::Horse, 2.5, 2.5);
	let donkey = w.spawn(MobKind::Donkey, 3.5, 2.5);
	for id in [horse, donkey] {
		horses::tame(&mut w.ctx, id, w.player);
		hold(&mut w, "golden_carrot");
		assert!(horses::interact(&mut w.ctx, id, w.player, Hand::Main));
		assert!(mob_state(&w.ctx, id).unwrap().love > 0);
	}
	w.ticks(200);
	let mules = w.mobs(MobKind::Mule);
	assert_eq!(mules.len(), 1);
	let s = mob_state(&w.ctx, mules[0]).unwrap();
	assert!(s.is_baby() && (0.1125..=0.3375).contains(&s.speed));
}

#[test]
fn offspring_stats_stay_in_the_vanilla_range() {
	let mut random = Random::new(4);
	for _ in 0..1000 {
		let v = horses::offspring_attribute(0.3375, 0.3375, 0.1125, 0.3375, &mut random);
		assert!((0.1125..=0.3375).contains(&v));
	}
	assert_eq!(horses::offspring_kind(MobKind::Donkey, MobKind::Horse), MobKind::Mule);
	assert_eq!(horses::offspring_kind(MobKind::Horse, MobKind::Horse), MobKind::Horse);
}

// ---------------------------------------------------------------------------------------------
// Villager trades, levels and gossip
// ---------------------------------------------------------------------------------------------

use super::super::trading::{self, Gossip, Offer, Offers};

#[test]
fn trade_sets_come_from_the_vanilla_data() {
	if !crate::data::is_available() {
		return;
	}
	let (amount, trades) = trading::trade_set("farmer/level_1").unwrap();
	assert_eq!(amount, 2);
	assert_eq!(trades.len(), 5);
	assert!(trades.iter().any(|t| t.wants.0 == "minecraft:wheat" && t.gives.0 == "minecraft:emerald"));
	let mut random = Random::new(1);
	let mut books = 0;
	for _ in 0..40 {
		let (_, defs) = trading::trade_set("librarian/level_1").unwrap();
		for d in &defs {
			if let Some(o) = trading::make_offer(d, &mut random)
				&& o.result.name() == "minecraft:enchanted_book"
			{
				assert!(o.cost_a.count() >= 5, "a book costs its enchantment: {}", o.cost_a.count());
				assert_eq!(o.cost_b.as_ref().map(|b| b.name()), Some("minecraft:book"));
				books += 1;
			}
		}
	}
	assert!(books > 0);
	for set in ["armorer/level_4", "cartographer/level_2", "fletcher/level_5", "shepherd/level_3", "wandering_trader/common", "wandering_trader/buying", "wandering_trader/uncommon"] {
		let (_, defs) = trading::trade_set(set).unwrap_or_else(|| panic!("{set}"));
		assert!(!defs.is_empty(), "{set}");
	}
	assert!(!trading::trader_offers(&mut random).is_empty());
}

#[test]
fn prices_follow_the_demand_and_the_reputation() {
	let mut offer = Offer {
		cost_a: ItemStack::of("emerald").unwrap().with_count(10),
		cost_b: None,
		result: ItemStack::of("bread").unwrap(),
		uses: 0,
		max_uses: 12,
		xp: 1,
		price_multiplier: 0.05,
		demand: 0,
		special_price: 0,
		map: None,
	};
	assert_eq!(offer.price_a(), 10);
	offer.demand = 10;
	assert_eq!(offer.price_a(), 15, "10 + floor(10 * 10 * 0.05)");
	offer.special_price = -20;
	assert_eq!(offer.price_a(), 1, "never under 1");

	let mut s = MobState::new(MobKind::Villager);
	let player = uuid::Uuid::from_u128(7);
	trading::add_gossip(&mut s, player, Gossip::MINOR_NEGATIVE, 25);
	assert_eq!(trading::reputation(&s, player), -25);
	trading::add_gossip(&mut s, player, Gossip::MAJOR_POSITIVE, 50);
	assert_eq!(trading::reputation(&s, player), -25 + 20 * 5, "major positive stops at 20");
	trading::decay_gossip(&mut s);
	assert_eq!(trading::reputation(&s, player), -5 + 100);
	let mut other = MobState::new(MobKind::Villager);
	trading::share_gossip(&s, &mut other);
	assert_eq!(trading::reputation(&other, player), 0, "major positive is not shared; minor negative 5 - 20 is nothing");
}

fn farmer(w: &mut World) -> EntityId {
	let mut e = create(MobKind::Villager, Vec3::new(3.5, FLOOR, 0.5));
	{
		let s = e.get_mut::<MobState>().unwrap();
		s.profession = super::super::villager::FARMER;
		s.initialized = true;
	}
	e.attach(Offers {
		offers: vec![Offer {
			cost_a: ItemStack::of("wheat").unwrap().with_count(20),
			cost_b: None,
			result: ItemStack::of("emerald").unwrap(),
			uses: 0,
			max_uses: 16,
			xp: 10,
			price_multiplier: 0.05,
			demand: 0,
			special_price: 0,
			map: None,
		}],
		level: 1,
		pending: Vec::new(),
	});
	w.ctx.spawn_entity(w.instance, e).unwrap()
}

fn click(w: &mut World, slot: i16, mode: scaffolding_core::sandstone::protocol::game::player::inventory::slots::InventoryOperationMode) {
	use scaffolding_core::sandstone::protocol::game::player::inventory::slots::HashedSlot;
	use scaffolding_core::sandstone::protocol::packets::{ClickContainerPacket, Packet};
	use scaffolding_core::sandstone::protocol::serialization::serializer_types::PrefixedArray;
	let empty = HashedSlot {
		has_item: false,
		item_id: None,
		item_count: None,
		components: None,
		components_to_remove: None,
	};
	let window = w.ctx.menu_window_id(w.player).unwrap();
	let packet = ClickContainerPacket::new(VarInt(window), VarInt(0), slot, 0, mode, PrefixedArray::new(vec![]), empty);
	testing::receive(&mut w.ctx, w.player, Packet::ClickContainer(packet));
}

#[test]
fn a_player_trades_with_a_villager_that_levels_up() {
	use scaffolding_core::sandstone::protocol::game::player::inventory::slots::InventoryOperationMode;
	use scaffolding_core::sandstone::protocol::packets::Packet;
	let mut w = World::new();
	let villager = farmer(&mut w);
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("wheat").map(|i| i.with_count(64)));
	w.client.packets();
	assert!(trading::interact(&mut w.ctx, villager, w.player));
	assert!(w.ctx.menu_window_id(w.player).is_some());
	assert_eq!(trading::trading_player(&w.ctx, villager), Some(w.player));
	let sent = w.client.packets();
	assert!(sent.iter().any(|p| matches!(p, Packet::MerchantOffers(m) if m.trades.slice().len() == 1 && m.villager_level.0 == 1)));

	// Put the wheat in the first payment slot and take the emerald.
	click(&mut w, 30, InventoryOperationMode::Pickup);
	click(&mut w, 0, InventoryOperationMode::Pickup);
	click(&mut w, 2, InventoryOperationMode::ShiftClick);
	let inv = w.ctx.players.get(w.player).unwrap().inventory();
	assert_eq!(inv.count_items(|i| i.name() == "minecraft:emerald"), 3, "3 trades with 64 wheat");
	let offers = w.ctx.entities.get(villager).unwrap().get::<Offers>().unwrap();
	assert_eq!(offers.offers[0].uses, 3);
	let s = mob_state(&w.ctx, villager).unwrap();
	assert_eq!(s.villager_xp, 30);
	assert!(s.level_up_pending, "10 xp makes an apprentice");
	assert!(trading::reputation(s, w.ctx.players.get(w.player).unwrap().uuid) > 0, "trading gossip");

	// The level comes when the window closes, with the trades of the new level.
	w.ctx.close_menu(w.player);
	let s = mob_state(&w.ctx, villager).unwrap();
	assert_eq!(trading::level(s), 2);
	assert!(trading::trading_player(&w.ctx, villager).is_none());
	if crate::data::is_available() {
		assert!(w.ctx.entities.get(villager).unwrap().get::<Offers>().unwrap().offers.len() > 1);
	}

	// Restock at the job site.
	assert!(trading::restock(&mut w.ctx, villager));
	let offer = &w.ctx.entities.get(villager).unwrap().get::<Offers>().unwrap().offers[0];
	assert_eq!(offer.uses, 0);
	assert_eq!(offer.demand, 0, "3 - 13 is under 0");
	assert!(!trading::restock(&mut w.ctx, villager), "nothing to restock");
}

#[test]
fn a_villager_with_no_profession_shakes_its_head() {
	let mut w = World::new();
	let villager = w.spawn(MobKind::Villager, 3.5, 0.5);
	assert!(trading::interact(&mut w.ctx, villager, w.player));
	assert!(w.ctx.menu_window_id(w.player).is_none());
	assert_eq!(meta(&w, villager, super::super::villager::UNHAPPY), Some(MetadataValue::VarInt(VarInt(40))));
}

#[test]
fn hitting_villagers_makes_golems_angry() {
	let mut w = World::new();
	let villager = w.spawn(MobKind::Villager, 3.5, 0.5);
	let uuid = w.ctx.players.get(w.player).unwrap().uuid;
	for _ in 0..5 {
		w.ctx.damage(villager, 0.1, DamageSource::player_attack(w.player));
		w.ticks(11);
	}
	let rep = trading::reputation(mob_state(&w.ctx, villager).unwrap(), uuid);
	assert!(rep <= -100, "{rep}");
	let golem = w.spawn(MobKind::IronGolem, 6.5, 0.5);
	// The golem looks for the player with a 1 in 10 chance each tick, and only while a villager with
	// the bad reputation is within 16 blocks of the player. The hit villager panics and can run
	// away, so keep it near the player.
	let mut target = None;
	for _ in 0..200 {
		w.ctx.entities.get_mut(villager).unwrap().teleport(Vec3::new(3.5, FLOOR, 0.5), 0.0, 0.0);
		w.ticks(1);
		target = w.ctx.entities.get_mut(golem).unwrap().ai_mut().and_then(|a| a.mob.target());
		if target.is_some() {
			break;
		}
	}
	assert_eq!(target, Some(scaffolding_core::EntityRef::Player(w.player)));
}

// ---------------------------------------------------------------------------------------------
// Illagers, patrols and raids
// ---------------------------------------------------------------------------------------------

use super::super::{illagers, raids};

fn main_hand(w: &World, entity: EntityId) -> Option<String> {
	w.ctx.entities.get(entity).unwrap().equipment().get(scaffolding_core::entity::EquipmentSlot::MainHand).map(|s| s.name().to_string())
}

#[test]
fn illagers_get_their_weapons_and_a_vindicator_hits_the_player() {
	let mut w = World::new();
	let pillager = w.spawn(MobKind::Pillager, 30.5, 30.5);
	let evoker = w.spawn(MobKind::Evoker, -30.5, 30.5);
	assert_eq!(main_hand(&w, pillager).as_deref(), Some("minecraft:crossbow"));
	assert_eq!(main_hand(&w, evoker), None);
	assert_eq!(MobKind::Ravager.category(), MobCategory::Monster);
	assert!(illagers::is_raider(MobKind::Witch) && !illagers::is_raider(MobKind::Vex));

	let vindicator = w.spawn(MobKind::Vindicator, 3.5, 0.5);
	assert_eq!(main_hand(&w, vindicator).as_deref(), Some("minecraft:iron_axe"));
	w.ticks(80);
	assert!(w.health() <= 20.0 - 13.0 * 0.5, "the axe hits hard: {}", w.health());
}

#[test]
fn an_evoker_casts_fangs_and_summons_vexes() {
	let mut w = World::new();
	let evoker = w.spawn(MobKind::Evoker, 6.5, 0.5);
	let mut most_vexes = 0;
	let mut hurt = false;
	for _ in 0..200 {
		w.ticks(1);
		most_vexes = most_vexes.max(w.mobs(MobKind::Vex).len());
		hurt |= w.health() < 20.0;
		// The player stays near the evoker until the vexes come, so that the evoker keeps its target.
		// Then the player stands still: the evoker runs faster than the vexes fly, so a player that
		// follows it moves away from the vexes and from the fangs.
		if most_vexes == 0 {
			let at = w.ctx.entities.get(evoker).unwrap().position();
			move_player(&mut w, Vec3::new(at.x - 5.0, FLOOR, at.z));
		}
	}
	assert_eq!(most_vexes, 3, "one spell summons 3 vexes");
	assert!(hurt, "the fangs or the vexes hurt the player");
	let vex = w.mobs(MobKind::Vex)[0];
	let s = mob_state(&w.ctx, vex).unwrap();
	assert!((600..=2400).contains(&(s.timer + 200)), "a vex lives 30 to 120 seconds: {}", s.timer);
	assert!(s.vex_owner.is_some());
	assert_eq!(main_hand(&w, vex).as_deref(), Some("minecraft:iron_sword"));

	// A vex with no life left takes damage each second.
	mob_state_mut(&mut w.ctx, vex).unwrap().timer = 1;
	let before = w.ctx.health(vex).unwrap().current();
	w.ticks(2);
	assert!(w.ctx.health(vex).map_or(0.0, |h| h.current()) < before);
}

#[test]
fn raid_waves_follow_the_vanilla_table() {
	let mut random = Random::new(3);
	let count = |list: &[MobKind], kind| list.iter().filter(|k| **k == kind).count();
	let first = raids::wave_raiders(1, Difficulty::Hard, &mut random);
	assert_eq!(count(&first, MobKind::Pillager), 6, "4 pillagers and 2 bonus in hard");
	assert_eq!(count(&first, MobKind::Vindicator), 2, "0 vindicators and 2 bonus in hard");
	let seventh = raids::wave_raiders(7, Difficulty::Normal, &mut random);
	assert_eq!(count(&seventh, MobKind::Evoker), 2);
	assert_eq!(count(&seventh, MobKind::Ravager), 2);
	assert_eq!(count(&seventh, MobKind::Vindicator), 6);
	assert_eq!(raids::waves_for(Difficulty::Easy), 3);
	assert_eq!(raids::waves_for(Difficulty::Normal), 5);
	assert_eq!(raids::waves_for(Difficulty::Hard), 7);
	assert_eq!(raids::waves_for(Difficulty::Peaceful), 0);
}

#[test]
fn a_patrol_captain_drops_an_ominous_bottle() {
	let mut w = World::new();
	let made = raids::spawn_patrol(&mut w.ctx, w.instance, &mut Random::new(11));
	assert_eq!(made, 3, "1 + the difficulty level (normal)");
	let members: Vec<EntityId> = w.mobs(MobKind::Pillager).into_iter().chain(w.mobs(MobKind::Vindicator)).collect();
	assert_eq!(members.len(), 3);
	let captains: Vec<EntityId> = members.iter().copied().filter(|id| mob_state(&w.ctx, *id).unwrap().captain).collect();
	assert_eq!(captains.len(), 1);
	let captain = captains[0];
	let head = w.ctx.entities.get(captain).unwrap().equipment().get(scaffolding_core::entity::EquipmentSlot::Head).cloned();
	assert_eq!(head.map(|s| s.name()), Some("minecraft:white_banner"));
	let at = w.ctx.entities.get(captain).unwrap().position();
	let d = (at.x * at.x + at.z * at.z).sqrt();
	assert!((20.0..=70.0).contains(&d), "24 to 48 blocks on each axis: {d}");
	assert!(mob_state(&w.ctx, captain).unwrap().patrol_target.is_some());

	w.ctx.damage(captain, 100.0, DamageSource::entity(DamageType::PLAYER_ATTACK, w.player));
	w.ticks(2);
	let items = w.items();
	assert!(items.iter().any(|i| i == "minecraft:ominous_bottle"), "{items:?}");
	assert!(items.iter().any(|i| i == "minecraft:white_banner"), "{items:?}");

	// The members follow the captain: a new captain walks; the others go after it.
	let walker = members.iter().copied().find(|id| *id != captain).unwrap();
	illagers::make_captain(w.ctx.entities.get_mut(walker).unwrap());
	mob_state_mut(&mut w.ctx, walker).unwrap().patrol_target = Some([0, FLOOR as i32, 0]);
	let start = w.ctx.entities.get(walker).unwrap().position();
	w.ticks(200);
	let end = w.ctx.entities.get(walker).unwrap().position();
	assert!(end.x * end.x + end.z * end.z < start.x * start.x + start.z * start.z, "the captain walks to its point");
}

/// A village: a bed and a villager that claims it.
fn village(w: &mut World) -> EntityId {
	use scaffolding_core::instance::block::with_property;
	use scaffolding_core::sandstone::protocol::game::world::block_states::RED_BED;
	let head = BlockPos::new(8, FLOOR as i32, 3);
	{
		let world = w.ctx.instances.get_mut(w.instance).unwrap();
		world.time_mut().set_time_of_day(3000);
		world.set_block(head, with_property(RED_BED, "part", "head").unwrap());
		world.set_block(BlockPos::new(8, FLOOR as i32, 4), RED_BED);
	}
	let villager = w.spawn(MobKind::Villager, 6.5, 0.5);
	mob_state_mut(&mut w.ctx, villager).unwrap().home = Some([head.x, head.y, head.z]);
	villager
}

fn raid(w: &World) -> raids::Raid {
	w.ctx.resources.get::<raids::Raids>().unwrap().raids[0].clone()
}

#[test]
fn bad_omen_in_a_village_starts_a_raid_that_the_player_wins() {
	use crate::effects::{EffectType, has_effect};
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let villager = village(&mut w);
	// A drink of a bottle of level 2 (amplifier 1).
	raids::drink_ominous_bottle(&mut w.ctx, w.player, 1);
	w.ticks(21);
	assert!(!has_effect(&w.ctx, w.player, EffectType::BAD_OMEN), "Bad Omen becomes Raid Omen in a village");
	assert!(has_effect(&w.ctx, w.player, EffectType::RAID_OMEN));
	w.ticks(raids::RAID_OMEN_TICKS as u32);
	assert!(!has_effect(&w.ctx, w.player, EffectType::RAID_OMEN));
	let r = raid(&w);
	assert_eq!(r.omen_level, 2);
	assert_eq!(r.waves, 6, "5 waves in normal and one for the level");
	assert!(r.bar.is_some_and(|b| w.ctx.boss_bars.get(b).unwrap().has_viewer(w.player)), "the player sees the raid bar");

	// Each wave comes after 300 ticks; the test kills it.
	for wave in 1..=r.waves {
		w.ticks(raids::WAVE_COOLDOWN + 2);
		let r = raid(&w);
		assert_eq!(r.wave, wave);
		assert!(!r.raiders.is_empty(), "wave {wave} has raiders");
		let captain = r.raiders.iter().filter(|id| mob_state(&w.ctx, **id).is_some_and(|s| s.captain)).count();
		assert_eq!(captain, 1, "one captain in wave {wave}");
		for id in r.raiders {
			assert_eq!(mob_state(&w.ctx, id).unwrap().raid, Some(r.id));
			w.ctx.damage(id, 1000.0, DamageSource::entity(DamageType::PLAYER_ATTACK, w.player));
		}
		// Keep the villager alive and in place.
		w.ctx.entities.get_mut(villager).unwrap().teleport(Vec3::new(6.5, FLOOR, 0.5), 0.0, 0.0);
		w.ctx.heal(villager, 20.0);
	}
	w.ticks(3);
	assert_eq!(raid(&w).status, raids::RaidStatus::Victory);
	assert_eq!(crate::effects::amplifier(&w.ctx, w.player, EffectType::HERO_OF_THE_VILLAGE), Some(1));
	assert!(!w.items().iter().any(|i| i == "minecraft:ominous_bottle"), "raid captains drop no bottle");
	w.ticks(600);
	assert!(w.ctx.resources.get::<raids::Raids>().unwrap().raids.is_empty(), "the raid ends");
}

#[test]
fn a_raid_is_lost_when_the_villagers_die() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let villager = village(&mut w);
	let id = raids::start_raid(&mut w.ctx, w.instance, BlockPos::new(6, FLOOR as i32, 0), 1, Some(w.player)).unwrap();
	assert_eq!(raids::center(&w.ctx, id), Some(BlockPos::new(6, FLOOR as i32, 0)));
	assert_eq!(raid(&w).waves, 5);
	w.ticks(raids::WAVE_COOLDOWN + 2);
	let raiders = raid(&w).raiders;
	assert!(!raiders.is_empty());
	w.ctx.remove_entity(villager);
	w.ticks(2);
	assert_eq!(raid(&w).status, raids::RaidStatus::Loss);
	let r = raid(&w);
	let celebrating = r.raiders.iter().all(|id| meta(&w, *id, illagers::IS_CELEBRATING) == Some(MetadataValue::Boolean(true)));
	assert!(celebrating, "the raiders celebrate");

	// Peaceful has no raids.
	set_difficulty(&mut w, Difficulty::Peaceful);
	assert_eq!(raids::start_raid(&mut w.ctx, w.instance, BlockPos::new(100, 0, 100), 1, None), None);
}

#[test]
fn a_player_drinks_an_ominous_bottle() {
	use scaffolding_core::sandstone::protocol::game::player::inventory::components::StructuredComponent;
	use scaffolding_core::sandstone::protocol::packets::packet_parts::player::UseItemHand;
	use scaffolding_core::sandstone::protocol::packets::{Packet, UseItemPacket};
	let mut w = World::new();
	let bottle = ItemStack::of("ominous_bottle").unwrap().with_component(StructuredComponent::OminousBottleAmplifier(VarInt(3)));
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, Some(bottle));
	testing::receive(&mut w.ctx, w.player, Packet::UseItem(UseItemPacket::new(UseItemHand::MainHand, VarInt(1), 0.0, 0.0)));
	w.ticks(40);
	assert_eq!(crate::effects::amplifier(&w.ctx, w.player, crate::effects::EffectType::BAD_OMEN), Some(3));
	assert!(w.ctx.players.get(w.player).unwrap().inventory().get(36).is_none(), "the bottle is used up");
}

// ---------------------------------------------------------------------------------------------
// Milestone 15 follow-ups: ravager riders, raid witches, trades and villager pickup
// ---------------------------------------------------------------------------------------------

#[test]
fn ravagers_of_late_waves_carry_riders_that_attack_from_the_seat() {
	assert_eq!(raids::ravager_rider(3, 0), None);
	assert_eq!(raids::ravager_rider(5, 0), Some(MobKind::Pillager));
	assert_eq!(raids::ravager_rider(5, 1), Some(MobKind::Pillager));
	assert_eq!(raids::ravager_rider(6, 0), None);
	assert_eq!(raids::ravager_rider(7, 0), Some(MobKind::Evoker));
	assert_eq!(raids::ravager_rider(7, 1), Some(MobKind::Vindicator));

	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	village(&mut w);
	let id = raids::start_raid(&mut w.ctx, w.instance, BlockPos::new(6, FLOOR as i32, 0), 1, Some(w.player)).unwrap();
	// Go to the fifth wave (normal): its ravager carries a pillager.
	w.ctx.resources.get_mut::<raids::Raids>().unwrap().raids[0].wave = 4;
	w.ticks(raids::WAVE_COOLDOWN + 2);
	let r = raid(&w);
	assert_eq!(r.wave, 5);
	let ravager = r.raiders.iter().copied().find(|e| mob_state(&w.ctx, *e).is_some_and(|s| s.kind == MobKind::Ravager)).expect("a ravager in wave 5");
	let passengers = w.ctx.entities.get(ravager).unwrap().passengers().to_vec();
	assert_eq!(passengers.len(), 1, "one rider");
	let EntityRef::Entity(rider) = passengers[0] else { panic!("a mob rider") };
	assert_eq!(mob_state(&w.ctx, rider).unwrap().kind, MobKind::Pillager);
	assert_eq!(mob_state(&w.ctx, rider).unwrap().raid, Some(id));
	assert!(r.raiders.contains(&rider), "the rider is a raider of the wave");
	let (seat, feet) = (w.ctx.entities.get(rider).unwrap().position(), w.ctx.entities.get(ravager).unwrap().position());
	assert!(seat.y >= feet.y + 2.0, "the rider sits on the top of the ravager: {seat:?} {feet:?}");

	// Only the ravager and its rider stay. The rider shoots at a survival player near it, and its
	// arrows do not hit its ravager.
	for other in r.raiders.iter().copied().filter(|e| *e != ravager && *e != rider) {
		w.ctx.remove_entity(other);
	}
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Survival);
	let arrow = EntityType::from_name("arrow").unwrap();
	let mut shot = false;
	for _ in 0..300 {
		// The player stays 6 blocks from the ravager, and does not die.
		let at = w.ctx.entities.get(ravager).unwrap().position();
		move_player(&mut w, Vec3::new(at.x + 6.0, FLOOR, at.z));
		w.ctx.heal(EntityRef::Player(w.player), 20.0);
		w.ticks(1);
		shot |= w.ctx.entities.iter().any(|(_, e)| e.entity_type() == arrow);
		if shot {
			break;
		}
	}
	assert!(shot, "the pillager shoots from its seat");
	w.ticks(20);
	let health = w.ctx.health(ravager).unwrap();
	assert_eq!(health.current(), health.max(), "the arrows of the rider do not hit its ravager");
	assert_eq!(w.ctx.entities.get(rider).unwrap().vehicle(), Some(EntityRef::Entity(ravager)), "the rider stays on");
}

#[test]
fn a_raid_witch_heals_a_hurt_raider() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	village(&mut w);
	let id = raids::start_raid(&mut w.ctx, w.instance, BlockPos::new(6, FLOOR as i32, 0), 1, Some(w.player)).unwrap();
	// Far from the villager, so that the vindicator has no target.
	let witch = w.spawn(MobKind::Witch, 40.5, 0.5);
	let vindicator = w.spawn(MobKind::Vindicator, 44.5, 0.5);
	for e in [witch, vindicator] {
		mob_state_mut(&mut w.ctx, e).unwrap().raid = Some(id);
	}
	w.ctx.damage(vindicator, 20.0, DamageSource::new(DamageType::STARVE));
	assert_eq!(w.ctx.health(vindicator).unwrap().current(), 4.0);
	assert_eq!(goals::witch_potion(&w.ctx, EntityRef::Entity(vindicator), 4.0, 0.5), "healing");
	assert_eq!(goals::witch_potion(&w.ctx, EntityRef::Entity(witch), 4.0, 0.5), "regeneration", "a raider with more than 4 health");
	assert_eq!(goals::witch_potion(&w.ctx, EntityRef::Player(w.player), 4.0, 0.5), "poison", "a player gets poison");
	// A potion that lands far from the raider heals almost nothing, and the witch tries again
	// 200 ticks later: give it a few tries.
	let mut healed = false;
	for _ in 0..1000 {
		w.ctx.entities.get_mut(vindicator).unwrap().teleport(Vec3::new(44.5, FLOOR, 0.5), 0.0, 0.0);
		w.ticks(1);
		if w.ctx.health(vindicator).unwrap().current() > 4.0 {
			healed = true;
			break;
		}
	}
	assert!(healed, "the witch throws a healing potion at the raider");
	assert_ne!(w.ctx.entities.get_mut(witch).unwrap().ai_mut().unwrap().mob.target(), Some(EntityRef::Entity(vindicator)), "the witch forgets the raider after the throw");
}

#[test]
fn select_trade_moves_the_payment_from_the_inventory() {
	use scaffolding_core::sandstone::protocol::packets::{Packet, SelectTradePacket};
	let mut w = World::new();
	let villager = farmer(&mut w);
	{
		let inv = w.ctx.players.get_mut(w.player).unwrap().inventory_mut();
		inv.set(9, ItemStack::of("wheat").map(|i| i.with_count(10)));
		inv.set(36, ItemStack::of("wheat").map(|i| i.with_count(64)));
	}
	assert!(trading::interact(&mut w.ctx, villager, w.player));
	testing::receive(&mut w.ctx, w.player, Packet::SelectTrade(SelectTradePacket::new(VarInt(0))));
	let p = w.ctx.players.get(w.player).unwrap();
	let menu = p.menu().unwrap();
	assert_eq!(menu.get(0).map(|i| (i.name(), i.count())), Some(("minecraft:wheat", 64)), "a full stack: the main slots first, then the hotbar");
	assert_eq!(menu.get(2).map(|i| i.name()), Some("minecraft:emerald"), "the result is ready");
	assert!(p.inventory().get(9).is_none());
	assert_eq!(p.inventory().get(36).map(|i| i.count()), Some(10));

	// A second click puts the payment back first, then takes it again: no wheat is lost.
	testing::receive(&mut w.ctx, w.player, Packet::SelectTrade(SelectTradePacket::new(VarInt(0))));
	let p = w.ctx.players.get(w.player).unwrap();
	let in_menu = p.menu().unwrap().get(0).map_or(0, |i| i.count());
	assert_eq!(in_menu + p.inventory().count_items(|i| i.name() == "minecraft:wheat"), 74);
	assert_eq!(in_menu, 64);

	// An offer that does not exist does nothing.
	testing::receive(&mut w.ctx, w.player, Packet::SelectTrade(SelectTradePacket::new(VarInt(9))));
	assert_eq!(w.ctx.players.get(w.player).unwrap().menu().unwrap().get(0).map(|i| i.count()), Some(64));
}

#[test]
fn villagers_pick_up_food_and_farmers_wheat() {
	use super::super::villager::{self, FARMER, MAX_FOOD};
	let mut s = MobState::new(MobKind::Villager);
	assert_eq!(villager::wanted_count(&s, "minecraft:bread", 5), 5);
	assert_eq!(villager::wanted_count(&s, "minecraft:carrot", 3), 3);
	assert_eq!(villager::wanted_count(&s, "minecraft:wheat", 3), 0, "only a farmer takes wheat");
	assert_eq!(villager::wanted_count(&s, "minecraft:stone", 3), 0);
	s.food = MAX_FOOD - 6;
	assert_eq!(villager::wanted_count(&s, "minecraft:bread", 5), 1, "room for one bread");
	s.food = 0;
	s.profession = FARMER;
	assert_eq!(villager::wanted_count(&s, "minecraft:wheat", 100), 48, "wheat for 16 bread");
	assert_eq!(villager::wanted_count(&MobState::new(MobKind::WanderingTrader), "minecraft:bread", 5), 0);

	let mut w = World::new();
	let v = w.spawn(MobKind::Villager, 3.5, 0.5);
	w.ctx.spawn_item(w.instance, Vec3::new(5.5, FLOOR, 0.5), ItemStack::of("bread").unwrap().with_count(2), Vec3::default()).unwrap();
	w.ctx.spawn_item(w.instance, Vec3::new(20.5, FLOOR, 0.5), ItemStack::of("bread").unwrap(), Vec3::default()).unwrap();
	let mut food = 0;
	for _ in 0..200 {
		w.ticks(1);
		food = mob_state(&w.ctx, v).unwrap().food;
		if food > 0 {
			break;
		}
	}
	assert_eq!(food, 8, "two bread are 8 food");
	assert_eq!(w.items().len(), 1, "the far bread stays");

	// With mob griefing off, villagers take nothing.
	let mut w = World::with(MobsPlugin::new().natural_spawning(false).mob_griefing(false));
	let v = w.spawn(MobKind::Villager, 3.5, 0.5);
	w.ctx.spawn_item(w.instance, Vec3::new(3.5, FLOOR, 0.5), ItemStack::of("bread").unwrap(), Vec3::default()).unwrap();
	w.ticks(40);
	assert_eq!(mob_state(&w.ctx, v).unwrap().food, 0);
	assert_eq!(w.items().len(), 1);
}

#[test]
fn explorer_map_trades_wait_for_their_structure() {
	if !crate::data::is_available() {
		return;
	}
	let (_, defs) = trading::trade_set("cartographer/level_2").unwrap();
	let mut random = Random::new(5);
	let maps: Vec<Offer> = defs.iter().filter_map(|d| trading::make_offer(d, &mut random)).filter(|o| o.map.is_some()).collect();
	assert!(!maps.is_empty(), "the explorer maps are not dropped");
	let jungle = maps.iter().find(|o| o.result.name() == "minecraft:jungle_pyramid_map").expect("a jungle explorer map");
	let map = jungle.map.as_ref().unwrap();
	assert_eq!(map.destination, "#minecraft:on_jungle_pyramid_maps");
	assert_eq!(map.decoration, "minecraft:jungle_temple");
	assert_eq!((map.zoom, map.search_radius), (2, 100));
	assert_eq!(jungle.cost_b.as_ref().map(|b| b.name()), Some("minecraft:compass"));

	// A cartographer of level 2 in a world with no structures: the map trades are dropped, the
	// others stay.
	let mut w = World::new();
	let mut e = create(MobKind::Villager, Vec3::new(3.5, FLOOR, 0.5));
	{
		let s = e.get_mut::<MobState>().unwrap();
		s.profession = super::super::villager::PROFESSIONS.iter().position(|(n, _)| *n == "cartographer").unwrap() as i32;
		s.villager_level = 2;
		s.variant = 3; // savanna: it gets the jungle and desert village maps.
		s.initialized = true;
	}
	let v = w.ctx.spawn_entity(w.instance, e).unwrap();
	assert!(trading::interact(&mut w.ctx, v, w.player));
	let offers = w.ctx.entities.get(v).unwrap().get::<Offers>().unwrap();
	assert!(offers.pending.is_empty(), "the searches ended");
	assert!(offers.offers.iter().all(|o| o.map.is_none() && scaffolding_core::ui::MapId::of(&o.result).is_none()));
	assert!(!offers.offers.is_empty());
}
