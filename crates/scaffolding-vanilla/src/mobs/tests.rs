//! Tests of the vanilla mobs with a game context and a test player (`scaffolding::testing`).

use super::spawning::{self, spawn_entries};
use super::*;
use crate::survival::SurvivalPlugin;
use scaffolding_core::entity::ai::Random;
use scaffolding_core::entity::damage::{DamageSource, DamageType};
use scaffolding_core::entity::meta::{EntityFlag, Pose};
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding_core::sandstone::protocol::game::world::block_states::{BEDROCK, DIRT, GRASS_BLOCK, STONE};
use scaffolding_core::testing::{self, TestClient};
use scaffolding_core::{ChunkPos, Instance, Lighting, Plugin};

/// The top of the floor (4 layers from y -64).
const FLOOR: f64 = -60.0;

struct World {
	ctx: GameContext,
	instance: InstanceId,
	player: PlayerId,
	client: TestClient,
}

impl World {
	/// A grass world (stone, dirt, grass) with full light, 9 x 9 loaded chunks, a player at the
	/// center in survival mode, `MobsPlugin` (with no natural spawning) and `SurvivalPlugin`.
	fn new() -> Self {
		Self::with(MobsPlugin::new().natural_spawning(false))
	}

	fn with(mobs: MobsPlugin) -> Self {
		Self::with_lighting(mobs, Lighting::FullBright)
	}

	fn with_lighting(mobs: MobsPlugin, lighting: Lighting) -> Self {
		let mut ctx = testing::context();
		let ty = DimensionType::OVERWORLD;
		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(STONE, 1), FlatLayer::new(DIRT, 1), FlatLayer::new(GRASS_BLOCK, 1)];
		let mut instance = Instance::new(ty, FlatGenerator::new(&ty, &layers, "minecraft:plains")).with_lighting(lighting);
		for x in -4..=4 {
			for z in -4..=4 {
				instance.load_chunk(ChunkPos::new(x, z));
			}
		}
		let instance = ctx.instances.add(instance);
		let (player, client) = testing::add_player(&mut ctx, "Steve", instance, Vec3::new(0.5, FLOOR, 0.5), GameMode::Survival);
		testing::confirm_teleport(&mut ctx, player);
		SurvivalPlugin::new().on_enable(&mut ctx);
		let mut mobs = mobs;
		mobs.on_enable(&mut ctx);
		let mut world = Self {
			ctx,
			instance,
			player,
			client,
		};
		world.ticks(1);
		world
	}

	fn ticks(&mut self, n: u32) {
		for _ in 0..n {
			testing::tick(&mut self.ctx);
		}
	}

	fn spawn(&mut self, kind: MobKind, x: f64, z: f64) -> EntityId {
		spawn(&mut self.ctx, self.instance, kind, Vec3::new(x, FLOOR, z)).unwrap()
	}

	fn health(&self) -> f32 {
		self.ctx.players.get(self.player).unwrap().health().current()
	}

	fn mobs(&self, kind: MobKind) -> Vec<EntityId> {
		self.ctx
			.entities
			.iter()
			.filter(|(_, e)| e.get::<MobState>().is_some_and(|s| s.kind == kind))
			.map(|(id, _)| id)
			.collect()
	}

	fn items(&self) -> Vec<String> {
		let item = EntityType::from_name("item").unwrap();
		self.ctx
			.entities
			.iter()
			.filter(|(_, e)| e.entity_type() == item)
			.filter_map(|(_, e)| match e.metadata().get(8) {
				Some(MetadataValue::Slot(slot)) => scaffolding_core::ItemStack::from_slot(slot).map(|i| i.name().to_string()),
				_ => None,
			})
			.collect()
	}
}

#[test]
fn each_kind_has_its_goals_and_state() {
	for kind in MobKind::ALL {
		let e = create(kind, Vec3::default());
		assert_eq!(e.entity_type(), kind.entity_type());
		assert!(e.physics().is_some(), "{kind:?} has physics");
		assert!(e.health().is_some(), "{kind:?} is living");
		assert_eq!(e.get::<MobState>().unwrap().kind, kind);
		assert_eq!(MobKind::from_name(kind.name()), Some(kind));
	}
	let mut skeleton = create(MobKind::Skeleton, Vec3::default());
	assert_eq!(skeleton.equipment().get(scaffolding_core::entity::EquipmentSlot::MainHand).map(|i| i.name()), Some("minecraft:bow"));
	assert!(skeleton.ai_mut().unwrap().goals.len() >= 6);
	let baby = create_baby(MobKind::Cow, Vec3::default());
	assert!(baby.get::<MobState>().unwrap().is_baby());
	assert_eq!(baby.metadata().get(index::BABY), Some(&MetadataValue::Boolean(true)));
	assert!(baby.physics().unwrap().height < 1.0);
	// Only animals and zombies have babies.
	assert!(!create_baby(MobKind::Creeper, Vec3::default()).get::<MobState>().unwrap().is_baby());
}

#[test]
fn sheep_colors_are_the_vanilla_natural_colors() {
	let mut counts = [0u32; 16];
	for n in (0..100_000).step_by(7) {
		counts[random_sheep_color(n) as usize] += 1;
	}
	assert!(counts[0] > counts[15] * 10, "most sheep are white");
	assert!(counts[6] > 0, "some sheep are pink");
	assert_eq!(counts.iter().enumerate().filter(|(i, n)| **n > 0 && ![0, 6, 7, 8, 12, 15].contains(i)).count(), 0);
}

#[test]
fn a_zombie_finds_and_hits_the_player() {
	let mut w = World::new();
	let zombie = w.spawn(MobKind::Zombie, 8.5, 0.5);
	w.ticks(200);
	assert!(w.health() <= 17.0, "the zombie hit the player at least once: health {}", w.health());
	let flags = w.ctx.entities.get(zombie).unwrap().metadata().get(index::MOB_FLAGS).cloned();
	assert_eq!(flags, Some(MetadataValue::Byte(AGGRESSIVE)), "the arms go up");
}

#[test]
fn a_creeper_explodes_near_the_player() {
	let mut w = World::new();
	let creeper = w.spawn(MobKind::Creeper, 6.5, 0.5);
	let mut exploded = false;
	for _ in 0..300 {
		w.ticks(1);
		if w.ctx.entities.get(creeper).is_none() {
			exploded = true;
			break;
		}
	}
	assert!(exploded, "the creeper exploded");
	assert!(w.health() < 20.0, "the explosion hurt the player: health {}", w.health());
	let world = w.ctx.instances.get(w.instance).unwrap();
	let holes = (-3..=3)
		.flat_map(|x| (-3..=3).map(move |z| (x, z)))
		.filter(|(x, z)| world.get_block(BlockPos::new(*x, FLOOR as i32 - 1, *z)) == Some(0))
		.count();
	assert!(holes > 0, "the explosion broke blocks");
}

#[test]
fn flint_and_steel_ignites_a_creeper() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let creeper = w.spawn(MobKind::Creeper, 10.5, 10.5);
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("flint_and_steel"));
	w.ctx.entities.get_mut(creeper).unwrap().ai_mut().unwrap();
	ignite_creeper(&mut w.ctx, creeper, w.player, Hand::Main);
	w.ticks(CREEPER_FUSE as u32 + 2);
	assert!(w.ctx.entities.get(creeper).is_none(), "the ignited creeper exploded");
}

#[test]
fn a_skeleton_shoots_arrows() {
	let mut w = World::new();
	w.spawn(MobKind::Skeleton, 10.5, 0.5);
	let arrow = EntityType::from_name("arrow").unwrap();
	let mut arrows = 0;
	for _ in 0..200 {
		w.ticks(1);
		arrows = arrows.max(w.ctx.entities.iter().filter(|(_, e)| e.entity_type() == arrow).count());
	}
	assert!(arrows > 0, "the skeleton shot");
	assert!(w.health() < 20.0, "an arrow hit the player: health {}", w.health());
	let last = w.ctx.players.get(w.player).unwrap().health().last_damage().unwrap().source.damage_type;
	assert_eq!(last, DamageType::ARROW);
}

#[test]
fn undead_mobs_burn_in_the_sun_only_in_the_day() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let zombie = w.spawn(MobKind::Zombie, 10.5, 10.5);
	let cow = w.spawn(MobKind::Cow, 12.5, 10.5);
	w.ticks(200);
	let burning = |w: &World, id| w.ctx.entities.get(id).unwrap().metadata().has_flag(EntityFlag::ON_FIRE);
	assert!(burning(&w, zombie), "the zombie burns in the sun");
	assert!(!burning(&w, cow), "a cow does not burn");

	let mut w = World::with(MobsPlugin::new().natural_spawning(false).sky_darkness(11));
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let zombie = w.spawn(MobKind::Zombie, 10.5, 10.5);
	w.ticks(200);
	assert!(!burning(&w, zombie), "no burn at night");

	// With no fixed value, the time of the instance decides.
	let mut w = World::with(MobsPlugin::new().natural_spawning(false));
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	w.ctx.instances.get_mut(w.instance).unwrap().time_mut().set_time_of_day(scaffolding_core::instance::time::MIDNIGHT);
	assert_eq!(sky_darkness(&w.ctx, w.instance), 11);
	let zombie = w.spawn(MobKind::Zombie, 10.5, 10.5);
	w.ticks(200);
	assert!(!burning(&w, zombie), "no burn at the midnight of the instance");
}

#[test]
fn a_zombie_stays_under_cover_until_it_has_a_helmet() {
	use scaffolding_core::entity::EquipmentSlot;

	let mut w = World::with_lighting(MobsPlugin::new().natural_spawning(false), Lighting::Calculated);
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	for x in 4..=10 {
		for z in -3..=3 {
			world.set_block(BlockPos::new(x, FLOOR as i32 + 3, z), STONE);
		}
	}
	w.ticks(2);
	let world = w.ctx.instances.get(w.instance).unwrap();
	assert!(world.sky_light(BlockPos::new(8, FLOOR as i32 + 1, 0)).is_some_and(|light| light < 15));
	assert_eq!(world.sky_light(BlockPos::new(0, FLOOR as i32 + 1, 0)), Some(15));

	let zombie = w.spawn(MobKind::Zombie, 8.5, 0.5);
	for _ in 0..100 {
		w.ticks(1);
		let pos = w.ctx.entities.get(zombie).unwrap().position();
		let eye = BlockPos::new(pos.x.floor() as i32, FLOOR as i32 + 1, pos.z.floor() as i32);
		assert!(w.ctx.instances.get(w.instance).unwrap().sky_light(eye).is_some_and(|light| light < 15), "{pos:?}");
	}
	assert_eq!(w.health(), 20.0);

	w.ctx.entities.get_mut(zombie).unwrap().set_equipment(EquipmentSlot::Head, ItemStack::of("iron_helmet"));
	w.ticks(100);
	assert!(w.health() < 20.0, "a helmet lets the zombie leave cover and reach the player");
}

#[test]
fn sunlight_burning_interrupts_combat_to_seek_shade() {
	use scaffolding_core::entity::ai::Random;

	for kind in [MobKind::Zombie, MobKind::Skeleton] {
		let mut w = World::with_lighting(MobsPlugin::new().natural_spawning(false), Lighting::Calculated);
		let world = w.ctx.instances.get_mut(w.instance).unwrap();
		for x in 11..=15 {
			for z in -4..=4 {
				world.set_block(BlockPos::new(x, FLOOR as i32 + 3, z), STONE);
			}
		}
		w.ticks(2);

		let id = w.spawn(kind, 9.5, 0.5);
		let ai = w.ctx.entities.get_mut(id).unwrap().ai_mut().unwrap();
		ai.mob.random = Random::new(1);
		ai.mob.set_target(Some(w.player.into()));

		let mut reached_cover = false;
		for _ in 0..160 {
			w.ticks(1);
			let mob = w.ctx.entities.get_mut(id).unwrap();
			let p = mob.position();
			if p.x >= 11.0 && p.x < 16.0 && p.z >= -4.0 && p.z < 5.0 {
				assert!(mob.get::<MobState>().unwrap().sun_fire, "{kind:?} caught fire from sunlight");
				assert!(mob.metadata().has_flag(EntityFlag::ON_FIRE), "{kind:?} reached shade while still burning");
				assert_eq!(mob.ai_mut().unwrap().mob.target(), Some(w.player.into()));
				reached_cover = true;
				break;
			}
		}
		assert!(reached_cover, "{kind:?} fled away from the player and under the roof");
	}
}

#[test]
fn animals_breed_and_the_baby_grows_up() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let a = w.spawn(MobKind::Cow, 5.5, 5.5);
	let b = w.spawn(MobKind::Cow, 7.5, 5.5);
	// Feed both with wheat.
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("wheat"));
	interact(&mut w.ctx, a, w.player, Hand::Main, MobKind::Cow.food());
	interact(&mut w.ctx, b, w.player, Hand::Main, MobKind::Cow.food());
	assert!(mob_state(&w.ctx, a).unwrap().love > 0);
	w.ticks(300);
	let cows = w.mobs(MobKind::Cow);
	assert_eq!(cows.len(), 3, "a baby came");
	let baby = cows.into_iter().find(|id| mob_state(&w.ctx, *id).unwrap().is_baby()).unwrap();
	assert!(mob_state(&w.ctx, a).unwrap().age > 0, "the parents wait before they breed again");
	assert_eq!(mob_state(&w.ctx, a).unwrap().love, 0);
	// Food for a cow that waits does nothing.
	interact(&mut w.ctx, a, w.player, Hand::Main, MobKind::Cow.food());
	assert_eq!(mob_state(&w.ctx, a).unwrap().love, 0);

	mob_state_mut(&mut w.ctx, baby).unwrap().age = -2;
	w.ticks(3);
	let e = w.ctx.entities.get(baby).unwrap();
	assert_eq!(e.metadata().get(index::BABY), Some(&MetadataValue::Boolean(false)));
	assert_eq!(e.physics().unwrap().height, MobKind::Cow.entity_type().size().1);
}

#[test]
fn feeding_takes_the_item_in_survival() {
	let mut w = World::new();
	let pig = w.spawn(MobKind::Pig, 10.5, 10.5);
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("carrot").map(|i| i.with_count(2)));
	interact(&mut w.ctx, pig, w.player, Hand::Main, MobKind::Pig.food());
	let left = w.ctx.players.get(w.player).unwrap().inventory().get(36).map(|i| i.count());
	assert_eq!(left, Some(1));
	// Wheat is not pig food.
	let other = w.spawn(MobKind::Pig, 12.5, 10.5);
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("wheat"));
	interact(&mut w.ctx, other, w.player, Hand::Main, MobKind::Pig.food());
	assert_eq!(mob_state(&w.ctx, other).unwrap().love, 0);
}

#[test]
fn a_cow_follows_a_player_with_wheat() {
	let mut w = World::new();
	let cow = w.spawn(MobKind::Cow, 7.5, 0.5);
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("wheat"));
	w.ticks(100);
	let x = w.ctx.entities.get(cow).unwrap().position().x;
	assert!(x < 4.0, "the cow came to the player: x {x}");
}

#[test]
fn shears_and_grass() {
	let mut w = World::new();
	let sheep = w.spawn(MobKind::Sheep, 10.5, 10.5);
	let color = mob_state(&w.ctx, sheep).unwrap().color;
	shear(&mut w.ctx, sheep);
	assert!(mob_state(&w.ctx, sheep).unwrap().sheared);
	assert_eq!(w.ctx.entities.get(sheep).unwrap().metadata().get(index::SHEEP_WOOL), Some(&MetadataValue::Byte(color | 0x10)));
	assert!(w.items().iter().all(|n| n == &format!("minecraft:{}", wool(color))) && !w.items().is_empty());
	// The sheep eats grass in time (a chance of 1 in 1000 in each tick).
	let mut regrown = None;
	for _ in 0..10_000 {
		w.ticks(1);
		if !mob_state(&w.ctx, sheep).unwrap().sheared {
			regrown = Some(w.ctx.entities.get(sheep).unwrap().position());
			break;
		}
	}
	let p = regrown.expect("the wool grew again");
	let world = w.ctx.instances.get(w.instance).unwrap();
	let below = BlockPos::new(p.x.floor() as i32, FLOOR as i32 - 1, p.z.floor() as i32);
	assert_eq!(world.get_block(below), Some(DIRT), "the grass block under the sheep became dirt");
}

#[test]
fn a_chicken_lays_eggs() {
	let mut w = World::new();
	let chicken = w.spawn(MobKind::Chicken, 10.5, 10.5);
	mob_state_mut(&mut w.ctx, chicken).unwrap().egg_time = 5;
	w.ticks(10);
	assert_eq!(w.items(), vec!["minecraft:egg".to_string()]);
	assert!(mob_state(&w.ctx, chicken).unwrap().egg_time >= 5990);
}

#[test]
fn mobs_drop_their_loot() {
	let mut w = World::new();
	let cow = w.spawn(MobKind::Cow, 10.5, 10.5);
	w.ctx.kill(cow, DamageSource::player_attack(w.player));
	w.ticks(1);
	let items = w.items();
	assert!(items.iter().any(|i| i == "minecraft:beef"), "a cow drops beef: {items:?}");
	assert!(items.iter().all(|i| i == "minecraft:beef" || i == "minecraft:leather"));

	let baby = spawn(&mut w.ctx, w.instance, MobKind::Pig, Vec3::new(-10.5, FLOOR, -10.5)).unwrap();
	mob_state_mut(&mut w.ctx, baby).unwrap().age = -100;
	let before = w.items().len();
	w.ctx.kill(baby, DamageSource::generic());
	w.ticks(1);
	assert_eq!(w.items().len(), before, "a baby drops nothing");

	let state = MobState::new(MobKind::Sheep);
	assert!(loot(&state, true, false).iter().any(|(i, _, _)| *i == "cooked_mutton"));
}

#[test]
fn a_spider_climbs_a_wall() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	for z in -3..=3 {
		for y in FLOOR as i32..FLOOR as i32 + 4 {
			w.ctx.instances.get_mut(w.instance).unwrap().set_block(BlockPos::new(14, y, z), STONE);
		}
	}
	let spider = w.spawn(MobKind::Spider, 11.0, 0.5);
	let mut highest = FLOOR;
	for _ in 0..60 {
		if let Some(e) = w.ctx.entities.get_mut(spider) {
			// Walk into the wall.
			let v = e.velocity();
			e.set_velocity(Vec3::new(0.2, v.y, v.z));
		}
		w.ticks(1);
		highest = highest.max(w.ctx.entities.get(spider).unwrap().position().y);
	}
	assert!(highest > FLOOR + 1.5, "the spider climbed: y {highest}");
}

#[test]
fn explosion_damage_is_vanilla() {
	let mut w = World::new();
	let p = w.ctx.players.get(w.player).unwrap().position;
	// At the feet with nothing between: impact 1, (1 + 1) / 2 * 7 * 6 + 1 = 43.
	let result = crate::explosion::explode(&mut w.ctx, w.instance, p, 3.0, None, false);
	assert_eq!(result.damaged.len(), 1);
	assert!(w.ctx.players.get(w.player).unwrap().is_dead());
	assert!(result.blocks.is_empty());
	assert!(crate::explosion::blast_resistance(STONE) >= 6.0);
	assert!(crate::explosion::blast_resistance(BEDROCK) > 1000.0);
}

#[test]
fn biome_spawn_lists() {
	assert!(!spawn_entries("minecraft:plains", MobCategory::Monster).is_empty());
	assert!(!spawn_entries("minecraft:plains", MobCategory::Creature).is_empty());
	assert!(spawn_entries("minecraft:mushroom_fields", MobCategory::Monster).is_empty());
	assert!(spawn_entries("minecraft:deep_ocean", MobCategory::Creature).is_empty());
	assert!(spawn_entries("minecraft:nether_wastes", MobCategory::Monster).is_empty());
	// The desert has only rabbits and camels.
	assert!(
		spawn_entries("minecraft:desert", MobCategory::Creature)
			.iter()
			.all(|(k, _)| matches!(k, MobKind::Rabbit | MobKind::Camel))
	);
	assert_eq!(spawn_entries("minecraft:lush_caves", MobCategory::Axolotls), &[(MobKind::Axolotl, 10)]);
	assert_eq!(spawn_entries("minecraft:mushroom_fields", MobCategory::Creature), &[(MobKind::Mooshroom, 8)]);
}

#[test]
fn natural_spawning_respects_light_distance_and_caps() {
	// Day: full light, no monsters; creatures spawn on the grass at tick 400.
	let mut w = World::with(MobsPlugin::new());
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	w.ticks(400);
	let monsters = spawning::count(&w.ctx, w.instance, MobCategory::Monster);
	let creatures = spawning::count(&w.ctx, w.instance, MobCategory::Creature);
	assert_eq!(monsters, 0, "no monsters in the day");
	assert!(creatures > 0, "creatures spawned");
	// The player loads 17 x 17 chunks or fewer: a creature cap of 10 at most (the last group can
	// go over it by 3).
	assert!(creatures <= 10 + 3, "creatures {creatures}");

	// Night: monsters spawn, up to the cap (70 for 289 chunks), never near the player.
	let mut w = World::with(MobsPlugin::new().sky_darkness(11));
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let mut seen = std::collections::HashSet::new();
	for _ in 0..300 {
		w.ticks(1);
		for (id, e) in w.ctx.entities.iter().filter(|(_, e)| e.get::<MobState>().is_some()) {
			if seen.insert(id) {
				let p = e.position();
				let d = ((p.x - 0.5).powi(2) + (p.y - FLOOR).powi(2) + (p.z - 0.5).powi(2)).sqrt();
				assert!((23.9..=128.1).contains(&d), "a mob spawned {d} blocks from the player");
				let s = e.get::<MobState>().unwrap();
				assert_eq!(s.persistent, s.kind.is_animal(), "natural monsters can despawn");
			}
		}
	}
	let monsters = spawning::count(&w.ctx, w.instance, MobCategory::Monster);
	assert!(monsters > 0, "monsters spawned at night");
	assert!(monsters <= 70 + 3, "monsters {monsters}");

	// Peaceful: the monsters go away.
	crate::survival::SurvivalRules::get_mut(&mut w.ctx).unwrap().difficulty = Difficulty::Peaceful;
	w.ticks(2);
	assert_eq!(spawning::count(&w.ctx, w.instance, MobCategory::Monster), 0);
}

#[test]
fn far_monsters_despawn() {
	let mut w = World::new();
	let zombie = w.spawn(MobKind::Zombie, 10.5, 10.5);
	mob_state_mut(&mut w.ctx, zombie).unwrap().persistent = false;
	w.ctx.entities.get_mut(zombie).unwrap().teleport(Vec3::new(200.5, FLOOR, 0.5), 0.0, 0.0);
	w.ticks(2);
	assert!(w.ctx.entities.get(zombie).is_none(), "a monster 200 blocks away despawns");
	let persistent = w.spawn(MobKind::Zombie, 10.5, 10.5);
	w.ctx.entities.get_mut(persistent).unwrap().teleport(Vec3::new(200.5, FLOOR, 0.5), 0.0, 0.0);
	w.ticks(2);
	assert!(w.ctx.entities.get(persistent).is_some(), "a persistent monster stays");
}

#[test]
fn creature_spawn_needs_grass() {
	let mut w = World::new();
	let rules = MobRules::default();
	let pos = BlockPos::new(30, FLOOR as i32, 30);
	assert!(spawning::can_spawn_at(&mut w.ctx, w.instance, pos, MobKind::Cow, &rules));
	w.ctx.instances.get_mut(w.instance).unwrap().set_block(BlockPos::new(30, FLOOR as i32 - 1, 30), STONE);
	assert!(!spawning::can_spawn_at(&mut w.ctx, w.instance, pos, MobKind::Cow, &rules));
	// No space for the head.
	w.ctx.instances.get_mut(w.instance).unwrap().set_block(BlockPos::new(31, FLOOR as i32 + 1, 30), STONE);
	assert!(!spawning::can_spawn_at(&mut w.ctx, w.instance, BlockPos::new(31, FLOOR as i32, 30), MobKind::Cow, &rules));
}

#[test]
fn damage_scales_with_difficulty() {
	use super::goals::scale_damage;
	assert_eq!(scale_damage(3.0, Difficulty::Easy), 2.5);
	assert_eq!(scale_damage(3.0, Difficulty::Normal), 3.0);
	assert_eq!(scale_damage(3.0, Difficulty::Hard), 4.5);
	assert_eq!(scale_damage(1.0, Difficulty::Easy), 1.0);
	assert_eq!(scale_damage(3.0, Difficulty::Peaceful), 0.0);
}

// ---------------------------------------------------------------------------------------------
// Milestone 15 follow-ups
// ---------------------------------------------------------------------------------------------

fn set_difficulty(w: &mut World, difficulty: Difficulty) {
	crate::survival::SurvivalRules::get_mut(&mut w.ctx).unwrap().difficulty = difficulty;
}

/// A wall at x 5 from z -40 to 40 (3 high) with an oak door at z 0.
fn door_wall(w: &mut World) -> BlockPos {
	use scaffolding_core::instance::block::with_property;
	use scaffolding_core::sandstone::protocol::game::world::block_states::OAK_DOOR;
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	for z in -40..=40 {
		for y in FLOOR as i32..FLOOR as i32 + 3 {
			world.set_block(BlockPos::new(5, y, z), STONE);
		}
	}
	let door = BlockPos::new(5, FLOOR as i32, 0);
	let state = with_property(OAK_DOOR, "facing", "west").unwrap();
	world.set_block(door, state);
	world.set_block(BlockPos::new(5, FLOOR as i32 + 1, 0), with_property(state, "half", "upper").unwrap());
	door
}

#[test]
fn a_zombie_breaks_a_door_only_in_hard_difficulty() {
	for (difficulty, breaks) in [(Difficulty::Normal, false), (Difficulty::Hard, true)] {
		let mut w = World::new();
		set_difficulty(&mut w, difficulty);
		let door = door_wall(&mut w);
		w.ctx.players.get_mut(w.player).unwrap().teleport(Vec3::new(9.5, FLOOR, 0.5), 0.0, 0.0);
		testing::confirm_teleport(&mut w.ctx, w.player);
		let zombie = w.spawn(MobKind::Zombie, 1.5, 0.5);
		mob_state_mut(&mut w.ctx, zombie).unwrap().can_break_doors = true;
		let player = w.player;
		w.ctx.entities.get_mut(zombie).unwrap().ai_mut().unwrap().mob.set_target(Some(player.into()));
		w.ticks(400);
		let block = w.ctx.instances.get(w.instance).unwrap().get_block(door).unwrap();
		assert_eq!(
			block == 0,
			breaks,
			"{difficulty:?}: the door is {}",
			scaffolding_core::instance::block::block_name(block).unwrap_or("?")
		);
	}
}

#[test]
fn lightning_charges_a_creeper_and_its_explosion_drops_a_head() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let creeper = w.spawn(MobKind::Creeper, 10.5, 10.5);
	let (_, hit) = crate::lightning::strike(&mut w.ctx, w.instance, Vec3::new(10.5, FLOOR, 10.5), crate::lightning::LightningOptions::default());
	assert!(hit.contains(&EntityRef::Entity(creeper)));
	assert!(mob_state(&w.ctx, creeper).unwrap().charged);
	assert_eq!(w.ctx.entities.get(creeper).unwrap().metadata().get(index::CREEPER_CHARGED), Some(&MetadataValue::Boolean(true)));
	let zombie = w.spawn(MobKind::Zombie, 11.5, 10.5);
	w.ctx.entities.get_mut(zombie).unwrap().health_mut().unwrap().set(1.0);
	w.ticks(1);
	goals::explode_creeper(&mut w.ctx, creeper);
	w.ticks(1);
	let items = w.items();
	assert!(items.iter().any(|i| i == "minecraft:zombie_head"), "{items:?}");
	assert_eq!(items.iter().filter(|i| i.ends_with("_head") || i.ends_with("_skull")).count(), 1);
}

#[test]
fn a_zombie_turns_a_villager_into_a_zombie_villager() {
	let mut w = World::new();
	set_difficulty(&mut w, Difficulty::Hard);
	let villager = w.spawn(MobKind::Villager, 10.5, 10.5);
	let zombie = w.spawn(MobKind::Zombie, 12.5, 10.5);
	w.ctx.kill(villager, DamageSource::mob_attack(zombie));
	w.ticks(1);
	assert!(w.ctx.entities.get(villager).is_none());
	let converted = w.mobs(MobKind::ZombieVillager);
	assert_eq!(converted.len(), 1);
	let p = w.ctx.entities.get(converted[0]).unwrap().position();
	assert!((p.x - 10.5).abs() < 0.5 && (p.z - 10.5).abs() < 0.5, "{p:?}");
	assert!(w.items().is_empty(), "the villager did not die");
	// Easy difficulty: no conversion.
	set_difficulty(&mut w, Difficulty::Easy);
	let villager = w.spawn(MobKind::Villager, -10.5, -10.5);
	w.ctx.kill(villager, DamageSource::mob_attack(zombie));
	w.ticks(1);
	assert_eq!(w.mobs(MobKind::ZombieVillager).len(), 1);
}

#[test]
fn a_mob_killed_by_a_player_drops_experience_that_the_player_picks_up() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let zombie = w.spawn(MobKind::Zombie, 3.5, 0.5);
	w.ctx.kill(zombie, DamageSource::player_attack(w.player));
	w.ticks(1);
	let orb = EntityType::from_name("experience_orb").unwrap();
	let orbs: Vec<_> = w.ctx.entities.iter().filter(|(_, e)| e.entity_type() == orb).map(|(id, _)| id).collect();
	let total: i32 = orbs.iter().filter_map(|id| crate::experience::orb_value(&w.ctx, *id)).sum();
	assert_eq!(total, 5, "a zombie with no equipment gives 5");
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Survival);
	w.ticks(60);
	assert!(w.ctx.entities.iter().all(|(_, e)| e.entity_type() != orb), "the player took the orbs");
	let xp = crate::experience::experience(&w.ctx, w.player);
	assert_eq!(xp.total, 5);
	// A mob that dies with no player gives nothing.
	let cow = w.spawn(MobKind::Cow, -6.5, 0.5);
	w.ctx.kill(cow, DamageSource::generic());
	w.ticks(1);
	assert!(w.ctx.entities.iter().all(|(_, e)| e.entity_type() != orb));
}

#[test]
fn explosions_drop_some_blocks() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let result = crate::explosion::explode(&mut w.ctx, w.instance, Vec3::new(20.5, FLOOR, 20.5), 3.0, None, true);
	assert!(!result.blocks.is_empty());
	let items = w.items();
	assert!(!items.is_empty() && items.len() < result.blocks.len(), "about a third drop: {} of {}", items.len(), result.blocks.len());
	assert!(items.iter().all(|i| i == "minecraft:dirt" || i == "minecraft:cobblestone"), "{items:?}");
	let options = crate::explosion::ExplosionOptions {
		break_blocks: true,
		drop_blocks: false,
	};
	let before = w.items().len();
	crate::explosion::explode_with(&mut w.ctx, w.instance, Vec3::new(-20.5, FLOOR, -20.5), 3.0, None, options);
	assert_eq!(w.items().len(), before);
}

#[test]
fn natural_monsters_get_more_armor_in_hard_difficulty() {
	let mut random = scaffolding_core::entity::ai::Random::new(7);
	let armored = |difficulty: Difficulty, random: &mut scaffolding_core::entity::ai::Random| {
		(0..1000)
			.filter(|_| {
				let mut e = create(MobKind::Zombie, Vec3::default());
				equip_randomly(&mut e, MobKind::Zombie, difficulty, random);
				e.equipment().get(EquipmentSlot::Feet).is_some()
			})
			.count()
	};
	assert_eq!(armored(Difficulty::Easy, &mut random), 0);
	let normal = armored(Difficulty::Normal, &mut random);
	let hard = armored(Difficulty::Hard, &mut random);
	assert!((40..120).contains(&normal), "{normal}");
	assert!((100..200).contains(&hard), "{hard}");
	let mut cow = create(MobKind::Cow, Vec3::default());
	equip_randomly(&mut cow, MobKind::Cow, Difficulty::Hard, &mut random);
	assert!(EquipmentSlot::ALL.iter().all(|s| cow.equipment().get(*s).is_none()));
}

#[test]
fn a_husk_gives_hunger_and_does_not_burn() {
	let mut w = World::new();
	assert!(!MobKind::Husk.burns_in_sun() && MobKind::Stray.burns_in_sun());
	w.spawn(MobKind::Husk, 3.5, 0.5);
	for _ in 0..200 {
		w.ticks(1);
		if crate::effects::has_effect(&w.ctx, w.player, EffectType::HUNGER) {
			break;
		}
	}
	assert!(w.health() < 20.0);
	assert!(crate::effects::has_effect(&w.ctx, w.player, EffectType::HUNGER));
}

#[test]
fn new_kinds_spawn_in_their_biomes() {
	assert!(spawn_entries("minecraft:desert", MobCategory::Monster).iter().any(|e| e.0 == MobKind::Husk));
	assert!(spawn_entries("minecraft:snowy_plains", MobCategory::Monster).iter().any(|e| e.0 == MobKind::Stray));
	assert!(spawn_entries("minecraft:plains", MobCategory::Monster).iter().any(|e| e.0 == MobKind::ZombieVillager));
	assert!(spawn_entries("minecraft:plains", MobCategory::Misc).is_empty());
	assert_eq!(MobKind::from_name("minecraft:zombie_villager"), Some(MobKind::ZombieVillager));
}

#[test]
fn only_some_zombies_can_break_doors() {
	// The vanilla regional difficulty: a new world in hard difficulty is 2.25; the most is 6.75.
	assert_eq!(regional_difficulty(Difficulty::Hard, 0, 0, 1.0), 2.25);
	assert_eq!(regional_difficulty(Difficulty::Hard, 2_000_000, 4_000_000, 1.0), 6.75);
	assert_eq!(regional_difficulty(Difficulty::Peaceful, 2_000_000, 0, 1.0), 0.0);
	assert_eq!(special_multiplier(2.25), 0.125);
	assert_eq!(moon_brightness(0), 1.0);
	assert_eq!(moon_brightness(12), 0.0);

	let mut w = World::new();
	assert_eq!(door_breaker_chance(&w.ctx, w.instance), 0.0, "none in normal difficulty");
	set_difficulty(&mut w, Difficulty::Hard);
	let chance = door_breaker_chance(&w.ctx, w.instance);
	assert!((chance - 0.0125).abs() < 1e-6, "{chance}");
	let mut random = Random::new(3);
	let breakers = (0..4000)
		.filter(|_| {
			let mut e = create(MobKind::Zombie, Vec3::default());
			roll_door_breaking(&w.ctx, w.instance, &mut e, &mut random);
			e.get::<MobState>().unwrap().can_break_doors
		})
		.count();
	assert!((20..100).contains(&breakers), "about 1.25 % of 4000: {breakers}");
	// A drowned never gets the skill.
	let mut drowned = create(MobKind::Drowned, Vec3::default());
	for _ in 0..1000 {
		roll_door_breaking(&w.ctx, w.instance, &mut drowned, &mut random);
		assert!(!drowned.get::<MobState>().unwrap().can_break_doors);
	}

	// A zombie with no skill does not break the door in hard difficulty.
	let door = door_wall(&mut w);
	w.ctx.players.get_mut(w.player).unwrap().teleport(Vec3::new(9.5, FLOOR, 0.5), 0.0, 0.0);
	testing::confirm_teleport(&mut w.ctx, w.player);
	let zombie = w.spawn(MobKind::Zombie, 1.5, 0.5);
	mob_state_mut(&mut w.ctx, zombie).unwrap().can_break_doors = false;
	let player = w.player;
	w.ctx.entities.get_mut(zombie).unwrap().ai_mut().unwrap().mob.set_target(Some(player.into()));
	w.ticks(400);
	assert_ne!(w.ctx.instances.get(w.instance).unwrap().get_block(door), Some(0));
}

#[test]
fn a_spider_finds_a_path_up_a_wall() {
	// At night, so that the spider attacks.
	let mut w = World::with(MobsPlugin::new().natural_spawning(false).sky_darkness(11));
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	for z in -40..=40 {
		for y in FLOOR as i32..FLOOR as i32 + 4 {
			world.set_block(BlockPos::new(14, y, z), STONE);
		}
	}
	w.ctx.players.get_mut(w.player).unwrap().teleport(Vec3::new(14.5, FLOOR + 4.0, 0.5), 0.0, 0.0);
	testing::confirm_teleport(&mut w.ctx, w.player);
	let spider = w.spawn(MobKind::Spider, 6.5, 0.5);
	let player = w.player;
	w.ctx.entities.get_mut(spider).unwrap().ai_mut().unwrap().mob.set_target(Some(player.into()));
	let mut top = false;
	for _ in 0..300 {
		w.ticks(1);
		let p = w.ctx.entities.get(spider).unwrap().position();
		if p.y >= FLOOR + 4.0 - 0.01 && p.x > 13.0 {
			top = true;
			break;
		}
	}
	assert!(top, "the spider (1.4 wide) climbed the wall: {:?}", w.ctx.entities.get(spider).unwrap().position());
}

#[test]
fn a_golden_apple_cures_a_zombie_villager_with_weakness() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let zombie = w.spawn(MobKind::ZombieVillager, 3.5, 0.5);
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Survival);
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("golden_apple").map(|i| i.with_count(2)));
	// No weakness: nothing happens.
	start_cure(&mut w.ctx, zombie, w.player, Hand::Main);
	assert_eq!(mob_state(&w.ctx, zombie).unwrap().conversion, 0);
	assert_eq!(w.ctx.players.get(w.player).unwrap().inventory().get(36).map(|i| i.count()), Some(2));

	add_effect(&mut w.ctx, zombie, Effect::new(EffectType::WEAKNESS, 1800, 0));
	start_cure(&mut w.ctx, zombie, w.player, Hand::Main);
	let state = mob_state(&w.ctx, zombie).unwrap();
	assert!((3600..=6000).contains(&state.conversion), "{}", state.conversion);
	assert!(state.persistent);
	assert_eq!(w.ctx.players.get(w.player).unwrap().inventory().get(36).map(|i| i.count()), Some(1), "the apple is eaten");
	assert!(!crate::effects::has_effect(&w.ctx, zombie, EffectType::WEAKNESS));
	assert!(crate::effects::has_effect(&w.ctx, zombie, EffectType::STRENGTH));
	assert_eq!(
		w.ctx.entities.get(zombie).unwrap().metadata().get(index::ZOMBIE_VILLAGER_CONVERTING),
		Some(&MetadataValue::Boolean(true))
	);

	// Make the cure short, then wait for the end.
	mob_state_mut(&mut w.ctx, zombie).unwrap().conversion = 5;
	w.ticks(10);
	assert!(w.ctx.entities.get(zombie).is_none());
	assert_eq!(w.mobs(MobKind::Villager).len(), 1, "a villager now");
	assert!(crate::effects::has_effect(&w.ctx, w.player, EffectType::NAUSEA), "the player gets nausea");
}

#[test]
fn a_witch_throws_poison_and_resists_magic() {
	let mut w = World::new();
	let witch = w.spawn(MobKind::Witch, 6.5, 0.5);
	let mut poisoned = false;
	for _ in 0..300 {
		w.ticks(1);
		if crate::effects::has_effect(&w.ctx, w.player, EffectType::POISON) {
			poisoned = true;
			break;
		}
	}
	assert!(poisoned, "a healthy player 6 blocks away gets poison");
	// The choice of the potion.
	let player = EntityRef::Player(w.player);
	assert_eq!(goals::witch_potion(&w.ctx, player, 9.0, 0.9), "slowness");
	assert_eq!(goals::witch_potion(&w.ctx, player, 5.0, 0.9), "harming", "the player has poison now");

	// 15 % of magic damage.
	let before = w.ctx.health(witch).unwrap().current();
	w.ctx.damage(witch, 10.0, DamageSource::new(DamageType::MAGIC));
	let after = w.ctx.health(witch).unwrap().current();
	assert!((before - after - 1.5).abs() < 1e-4, "{before} -> {after}");
}

#[test]
fn a_hurt_witch_drinks_a_healing_potion() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let witch = w.spawn(MobKind::Witch, 10.5, 10.5);
	w.ctx.entities.get_mut(witch).unwrap().health_mut().unwrap().set(10.0);
	let mut drank = false;
	for _ in 0..400 {
		w.ticks(1);
		let e = w.ctx.entities.get(witch).unwrap();
		drank |= e.metadata().get(index::WITCH_USING_ITEM) == Some(&MetadataValue::Boolean(true));
		if e.health().unwrap().current() > 10.0 {
			break;
		}
	}
	assert!(drank, "the witch drank");
	assert!(w.ctx.health(witch).unwrap().current() > 10.0, "the potion healed the witch");
	let e = w.ctx.entities.get(witch).unwrap();
	assert!(e.equipment().get(EquipmentSlot::MainHand).is_none(), "the bottle is gone");

	w.ctx.kill(witch, DamageSource::player_attack(w.player));
	w.ticks(1);
	let allowed = ["glowstone_dust", "sugar", "spider_eye", "glass_bottle", "gunpowder", "stick", "redstone"];
	assert!(w.items().iter().all(|i| allowed.iter().any(|a| i == &format!("minecraft:{a}"))), "{:?}", w.items());
}

/// Stone walls around a pool of water: x 7 to 15, z -4 to 4, 5 blocks of water from the floor.
fn pool(w: &mut World) {
	use scaffolding_core::sandstone::protocol::game::world::block_states::WATER;
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	for x in 6..=16 {
		for z in -5..=5 {
			for y in FLOOR as i32..FLOOR as i32 + 6 {
				let wall = x == 6 || x == 16 || z == -5 || z == 5;
				let state = if wall {
					STONE
				} else if y < FLOOR as i32 + 5 {
					WATER
				} else {
					0
				};
				world.set_block(BlockPos::new(x, y, z), state);
			}
		}
	}
}

#[test]
fn a_zombie_in_water_becomes_a_drowned() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	pool(&mut w);
	let zombie = w.spawn(MobKind::Zombie, 11.5, 0.5);
	w.ticks(5);
	assert!(mob_state(&w.ctx, zombie).unwrap().water_ticks > 0, "the eyes are in the water");
	mob_state_mut(&mut w.ctx, zombie).unwrap().water_ticks = DROWNING_TICKS - 3;
	w.ticks(5);
	let state = mob_state(&w.ctx, zombie).unwrap();
	assert!(state.conversion > DROWNED_CONVERSION_TICKS - 5, "{}", state.conversion);
	assert_eq!(
		w.ctx.entities.get(zombie).unwrap().metadata().get(index::ZOMBIE_DROWNED_CONVERSION),
		Some(&MetadataValue::Boolean(true))
	);
	w.ticks(DROWNED_CONVERSION_TICKS as u32);
	assert!(w.ctx.entities.get(zombie).is_none());
	assert_eq!(w.mobs(MobKind::Drowned).len(), 1);
}

#[test]
fn a_drowned_attacks_in_the_day_only_in_water() {
	use scaffolding_core::entity::EquipmentSlot;

	let mut w = World::new();
	let player = EntityRef::Player(w.player);
	assert!(!goals::drowned_target_ok(&w.ctx, player), "a player on land in the day");
	pool(&mut w);
	w.ctx.players.get_mut(w.player).unwrap().teleport(Vec3::new(11.5, FLOOR, 0.5), 0.0, 0.0);
	testing::confirm_teleport(&mut w.ctx, w.player);
	assert!(goals::drowned_target_ok(&w.ctx, player), "a player in water");
	let drowned = w.spawn(MobKind::Drowned, 8.5, 0.5);
	w.ctx.entities.get_mut(drowned).unwrap().set_equipment(EquipmentSlot::Head, ItemStack::of("iron_helmet"));
	w.ticks(200);
	assert!(w.health() < 20.0, "the drowned hit the player in the water: health {}", w.health());

	let night = World::with(MobsPlugin::new().natural_spawning(false).sky_darkness(11));
	assert!(goals::drowned_target_ok(&night.ctx, EntityRef::Player(night.player)), "a player on land at night");
}

#[test]
fn a_drowned_throws_its_trident() {
	use scaffolding_core::entity::EquipmentSlot;

	let mut w = World::with(MobsPlugin::new().natural_spawning(false).sky_darkness(11));
	let drowned = w.spawn(MobKind::Drowned, 8.5, 0.5);
	w.ctx.entities.get_mut(drowned).unwrap().set_equipment(EquipmentSlot::MainHand, ItemStack::of("trident"));
	let mut hit = false;
	for _ in 0..200 {
		w.ticks(1);
		if w.ctx.players.get(w.player).unwrap().health().last_damage().is_some_and(|d| d.source.damage_type == DamageType::TRIDENT) {
			hit = true;
			break;
		}
	}
	assert!(hit, "a trident hit the player");
	assert!(w.items().is_empty(), "the trident of a mob does not drop");
	let held = w.ctx.entities.get(drowned).unwrap().equipment().get(EquipmentSlot::MainHand).map(|i| i.name().to_string());
	assert_eq!(held.as_deref(), Some("minecraft:trident"), "the drowned keeps its trident");
}

#[test]
fn water_mob_spawn_rules() {
	use scaffolding_core::sandstone::protocol::game::world::block_states::WATER;

	assert!(spawn_entries("minecraft:ocean", MobCategory::WaterAmbient).iter().any(|e| e.0 == MobKind::Cod));
	assert!(spawn_entries("minecraft:river", MobCategory::WaterAmbient).iter().any(|e| e.0 == MobKind::Salmon));
	assert!(spawn_entries("minecraft:deep_ocean", MobCategory::WaterCreature).iter().any(|e| e.0 == MobKind::Squid));
	assert!(spawn_entries("minecraft:river", MobCategory::Monster).iter().any(|e| e.0 == MobKind::Drowned));
	assert!(spawn_entries("minecraft:plains", MobCategory::WaterAmbient).is_empty());
	assert!(spawn_entries("minecraft:plains", MobCategory::Monster).iter().any(|e| e.0 == MobKind::Witch));

	let mut w = World::new();
	let rules = MobRules::default();
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	for y in 40..=63 {
		world.set_block(BlockPos::new(30, y, 30), WATER);
	}
	assert!(spawning::can_spawn_at(&mut w.ctx, w.instance, BlockPos::new(30, 57, 30), MobKind::Squid, &rules));
	assert!(spawning::can_spawn_at(&mut w.ctx, w.instance, BlockPos::new(30, 57, 30), MobKind::Cod, &rules));
	assert!(!spawning::can_spawn_at(&mut w.ctx, w.instance, BlockPos::new(30, 45, 30), MobKind::Cod, &rules), "too deep");
	assert!(!spawning::can_spawn_at(&mut w.ctx, w.instance, BlockPos::new(30, 63, 30), MobKind::Cod, &rules), "no water above");
	assert!(
		!spawning::can_spawn_at(&mut w.ctx, w.instance, BlockPos::new(31, FLOOR as i32, 30), MobKind::Cod, &rules),
		"not on land"
	);
	assert!(
		!spawning::can_spawn_at(&mut w.ctx, w.instance, BlockPos::new(31, FLOOR as i32, 30), MobKind::Drowned, &rules),
		"not on land"
	);
	assert!(!spawning::can_spawn_at(&mut w.ctx, w.instance, BlockPos::new(30, 57, 30), MobKind::Zombie, &rules), "not in water");
}

#[test]
fn fish_and_squid_spawn_in_an_ocean() {
	use scaffolding_core::sandstone::protocol::game::world::block_states::WATER;

	let mut ctx = testing::context();
	let ty = DimensionType::OVERWORLD;
	// The sea floor at y 40, water up to the sea level (63).
	let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(STONE, 103), FlatLayer::new(WATER, 24)];
	let mut instance = Instance::new(ty, FlatGenerator::new(&ty, &layers, "minecraft:ocean")).with_lighting(Lighting::FullBright);
	for x in -4..=4 {
		for z in -4..=4 {
			instance.load_chunk(ChunkPos::new(x, z));
		}
	}
	let instance = ctx.instances.add(instance);
	let (_player, _client) = testing::add_player(&mut ctx, "Steve", instance, Vec3::new(0.5, 64.0, 0.5), GameMode::Creative);
	SurvivalPlugin::new().on_enable(&mut ctx);
	MobsPlugin::new().on_enable(&mut ctx);
	for _ in 0..200 {
		testing::tick(&mut ctx);
	}
	let water = spawning::count(&ctx, instance, MobCategory::WaterAmbient) + spawning::count(&ctx, instance, MobCategory::WaterCreature);
	assert!(water > 0, "fish or squid spawned");
	assert_eq!(spawning::count(&ctx, instance, MobCategory::Monster), 0, "no drowned in the day");
	for (_, e) in ctx.entities.iter() {
		let Some(s) = e.get::<MobState>() else { continue };
		assert!(s.kind.spawns_in_water(), "{:?}", s.kind);
		assert!(!s.persistent, "natural water mobs despawn");
		let world = ctx.instances.get(instance).unwrap();
		let p = e.position();
		let at = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
		assert!(world.get_block(at).is_some_and(crate::survival::environment::is_water), "{:?} at {p:?}", s.kind);
	}
}

#[test]
fn experience_is_saved_and_sent_again_after_a_respawn() {
	use scaffolding_core::SavedPlayer;
	use scaffolding_core::sandstone::protocol::packets::Packet;

	let mut w = World::new();
	crate::experience::give_experience(&mut w.ctx, w.player, 50);
	let p = w.ctx.players.get(w.player).unwrap();
	let saved = SavedPlayer::of(p, &w.ctx.instances, &w.ctx.saved_attachments);
	assert!(saved.attachments.get(crate::experience::EXPERIENCE_KEY).is_some(), "the experience is saved");

	w.ctx.kill(w.player, DamageSource::generic());
	w.ticks(1);
	w.client.packets();
	w.ctx.respawn(w.player);
	w.ticks(3);
	let packets = w.client.packets();
	let respawn = packets.iter().position(|p| matches!(p, Packet::Respawn(_))).expect("a respawn");
	let level = crate::experience::experience(&w.ctx, w.player).level;
	assert!(level > 0);
	let bar = packets[respawn..].iter().any(|p| matches!(p, Packet::SetExperience(x) if x.level.0 == level));
	assert!(bar, "the client gets the bar after the respawn");
}

// ---------------------------------------------------------------------------------------------
// Passive mobs, golems, villagers and water mobs (milestone 15)
// ---------------------------------------------------------------------------------------------

#[test]
fn all_mobs_spawn_and_tick() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	for (i, kind) in MobKind::ALL.into_iter().enumerate() {
		let angle = i as f64 / MobKind::ALL.len() as f64 * std::f64::consts::TAU;
		w.spawn(kind, 12.0 * angle.cos(), 12.0 * angle.sin());
	}
	// The mobs hunt each other (wolves, foxes, golems), so only check that all of them tick.
	w.ticks(200);
	let alive = MobKind::ALL.into_iter().filter(|k| !w.mobs(*k).is_empty()).count();
	assert!(alive > 30, "{alive} kinds are still there");
}

#[test]
fn a_fish_on_land_flops_and_suffocates() {
	let mut w = World::new();
	let cod = w.spawn(MobKind::Cod, 5.5, 5.5);
	let mut jumped = false;
	for _ in 0..40 {
		w.ticks(1);
		jumped |= w.ctx.entities.get(cod).unwrap().position().y > FLOOR + 0.1;
	}
	assert!(jumped, "the fish flops on the ground");
	assert_eq!(w.ctx.health(cod).unwrap().current(), w.ctx.health(cod).unwrap().max(), "it has air for 300 ticks");
	w.ticks(300);
	let h = w.ctx.health(cod);
	assert!(h.is_none_or(|h| h.current() < h.max()), "it suffocates after 300 ticks of air");
}

#[test]
fn a_fish_and_a_squid_in_water_keep_their_air() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	pool(&mut w);
	let cod = w.spawn(MobKind::Cod, 11.5, 0.5);
	let squid = w.spawn(MobKind::Squid, 10.5, -1.5);
	let start = w.ctx.entities.get(squid).unwrap().position();
	w.ticks(400);
	assert_eq!(w.ctx.health(cod).unwrap().current(), w.ctx.health(cod).unwrap().max());
	assert_eq!(w.ctx.health(squid).unwrap().current(), w.ctx.health(squid).unwrap().max());
	assert_eq!(mob_state(&w.ctx, squid).unwrap().air, water::WATER_MOB_AIR);
	let end = w.ctx.entities.get(squid).unwrap().position();
	let moved = (end.x - start.x).hypot(end.z - start.z);
	assert!(moved > 0.3, "the squid swims: {moved}");
}

#[test]
fn a_squid_out_of_water_falls_and_suffocates() {
	let mut w = World::new();
	let squid = spawn(&mut w.ctx, w.instance, MobKind::Squid, Vec3::new(5.5, FLOOR + 3.0, 5.5)).unwrap();
	w.ticks(30);
	let e = w.ctx.entities.get(squid).unwrap();
	assert!((e.position().x - 5.5).abs() < 1.0e-6 && (e.position().z - 5.5).abs() < 1.0e-6, "no move on X and Z out of water");
	assert!(e.position().y < FLOOR + 0.1, "it falls");
	w.ticks(320);
	let h = w.ctx.health(squid);
	assert!(h.is_none_or(|h| h.current() < h.max()));
}

/// A pond 3 blocks deep with land on the east side at the height of the water (stone), at the
/// sea level of the instance.
fn pond(w: &mut World) {
	use scaffolding_core::sandstone::protocol::game::world::block_states::WATER;
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	world.dimension_type.sea_level = FLOOR as i32 + 3;
	for x in 7..=20 {
		for z in -4..=4 {
			for y in FLOOR as i32..FLOOR as i32 + 3 {
				// Walls on three sides, and land on the east side.
				let solid = x == 7 || z == -4 || z == 4 || x >= 15;
				let state = if solid {
					STONE
				} else {
					WATER
				};
				world.set_block(BlockPos::new(x, y, z), state);
			}
		}
	}
}

#[test]
fn a_drowned_walks_out_to_land_at_night() {
	let mut w = World::with(MobsPlugin::new().natural_spawning(false).sky_darkness(11));
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	pond(&mut w);
	let drowned = w.spawn(MobKind::Drowned, 11.5, 0.5);
	let mut on_land = false;
	for _ in 0..1500 {
		w.ticks(1);
		let e = w.ctx.entities.get(drowned).unwrap();
		if !e.physics().unwrap().in_water() && e.position().y >= FLOOR + 2.9 && e.on_ground() {
			on_land = true;
			break;
		}
	}
	assert!(on_land, "the drowned left the water: {:?}", w.ctx.entities.get(drowned).unwrap().position());
}

#[test]
fn an_iron_golem_kills_monsters_and_defends_villagers() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let golem = w.spawn(MobKind::IronGolem, 6.5, 0.5);
	let zombie = w.spawn(MobKind::Zombie, 10.5, 0.5);
	let mut hurt = false;
	for _ in 0..300 {
		w.ticks(1);
		if w.ctx.health(zombie).is_none_or(|h| h.current() < h.max() || h.is_dead()) {
			hurt = true;
			break;
		}
	}
	assert!(hurt, "the golem attacks the zombie");

	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Survival);
	let villager = w.spawn(MobKind::Villager, 4.5, 4.5);
	w.ctx.damage(villager, 1.0, DamageSource::player_attack(w.player));
	let target = w.ctx.entities.get_mut(golem).unwrap().ai_mut().unwrap().mob.target();
	assert_eq!(target, Some(EntityRef::Player(w.player)), "the golem attacks the player that hurt a villager");

	// An iron ingot heals the golem.
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	w.ctx.health_mut(golem).unwrap().set(50.0);
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("iron_ingot"));
	golem::interact(&mut w.ctx, golem, w.player, Hand::Main);
	assert_eq!(w.ctx.health(golem).unwrap().current(), 75.0);
}

#[test]
fn a_snow_golem_throws_snowballs_at_monsters() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	w.spawn(MobKind::SnowGolem, 6.5, 0.5);
	w.spawn(MobKind::Zombie, 12.5, 0.5);
	let snowball = EntityType::from_name("snowball").unwrap();
	let mut thrown = false;
	for _ in 0..200 {
		w.ticks(1);
		if w.ctx.entities.iter().any(|(_, e)| e.entity_type() == snowball) {
			thrown = true;
			break;
		}
	}
	assert!(thrown);
	assert!(golem::melts_in("minecraft:desert") && !golem::melts_in("minecraft:plains"));
	assert!(golem::leaves_snow_in("minecraft:taiga") && !golem::leaves_snow_in("minecraft:plains"));
}

#[test]
fn a_wolf_is_tamed_with_bones_sits_and_follows() {
	let mut w = World::new();
	let wolf = w.spawn(MobKind::Wolf, 3.5, 0.5);
	let uuid = w.ctx.players.get(w.player).unwrap().uuid;
	for _ in 0..60 {
		w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("bone"));
		passive::interact(&mut w.ctx, wolf, w.player, Hand::Main);
		w.ticks(1);
		if mob_state(&w.ctx, wolf).unwrap().owner.is_some() {
			break;
		}
	}
	let s = mob_state(&w.ctx, wolf).unwrap();
	assert_eq!(s.owner, Some(uuid), "a bone tames the wolf (1 in 3)");
	assert!(s.sitting);
	assert_eq!(w.ctx.health(wolf).unwrap().max(), 40.0);
	let e = w.ctx.entities.get(wolf).unwrap();
	assert_eq!(e.metadata().get(passive::meta::TAME_FLAGS), Some(&MetadataValue::Byte(passive::TAMED | passive::SITTING)));

	// An empty hand: the wolf stands up and follows.
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, None);
	assert!(passive::interact(&mut w.ctx, wolf, w.player, Hand::Main));
	assert!(!mob_state(&w.ctx, wolf).unwrap().sitting);
	w.ctx.players.get_mut(w.player).unwrap().teleport(Vec3::new(25.5, FLOOR, 0.5), 0.0, 0.0);
	testing::confirm_teleport(&mut w.ctx, w.player);
	w.ticks(100);
	let p = w.ctx.entities.get(wolf).unwrap().position();
	assert!((p.x - 25.5).hypot(p.z - 0.5) < 10.0, "the wolf follows (or teleports to) its owner: {p:?}");
}

#[test]
fn villager_schedule() {
	use villager::{Activity, activity};
	assert_eq!(activity(1000, false), Activity::Idle);
	assert_eq!(activity(3000, false), Activity::Work);
	assert_eq!(activity(10000, false), Activity::Meet);
	assert_eq!(activity(13000, false), Activity::Rest);
	assert_eq!(activity(4000, true), Activity::Play);
	assert_eq!(villager::profession_of("minecraft:composter"), Some(villager::FARMER));
	assert_eq!(villager::profession_of("minecraft:stone"), None);
	assert_eq!(villager::villager_type("minecraft:snowy_taiga"), 4);
	assert_eq!(villager::villager_type("minecraft:plains"), 2);
}

#[test]
fn a_villager_takes_a_job_and_sleeps_in_its_bed() {
	use scaffolding_core::instance::block::{property, with_property};
	use scaffolding_core::sandstone::protocol::game::world::block_states::{COMPOSTER, RED_BED};

	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let head = BlockPos::new(8, FLOOR as i32, 3);
	let foot = BlockPos::new(8, FLOOR as i32, 4);
	{
		let world = w.ctx.instances.get_mut(w.instance).unwrap();
		world.time_mut().set_time_of_day(3000);
		world.set_block(head, with_property(RED_BED, "part", "head").unwrap());
		world.set_block(foot, RED_BED);
		world.set_block(BlockPos::new(4, FLOOR as i32, -3), COMPOSTER);
	}
	let villager = w.spawn(MobKind::Villager, 6.5, 0.5);
	w.ticks(250);
	let s = mob_state(&w.ctx, villager).unwrap();
	assert_eq!(s.home, Some([head.x, head.y, head.z]), "it claims the bed");
	assert_eq!(s.profession, villager::FARMER, "the composter makes a farmer");
	let data = w.ctx.entities.get(villager).unwrap().metadata().get(villager::VILLAGER_DATA).cloned();
	assert!(matches!(data, Some(MetadataValue::VillagerData(d)) if d.profession.0 == villager::FARMER));

	w.ctx.instances.get_mut(w.instance).unwrap().time_mut().set_time_of_day(13000);
	let mut slept = false;
	for _ in 0..600 {
		w.ticks(1);
		if mob_state(&w.ctx, villager).unwrap().sleeping {
			slept = true;
			break;
		}
	}
	assert!(slept, "the villager sleeps at night");
	let bed = w.ctx.instances.get(w.instance).unwrap().get_block(head).unwrap();
	assert_eq!(property(bed, "occupied"), Some("true"));

	// Other entities do not push it out of the bed.
	w.ticks(2);
	let before = w.ctx.entities.get(villager).unwrap().position();
	let other = w.spawn(MobKind::Villager, before.x + 0.2, before.z);
	w.ticks(40);
	let after = w.ctx.entities.get(villager).unwrap().position();
	assert!((after.x - before.x).abs() < 1e-6 && (after.z - before.z).abs() < 1e-6, "a sleeping villager does not move: {before:?} -> {after:?}");
	w.ctx.remove_entity(other);

	w.ctx.instances.get_mut(w.instance).unwrap().time_mut().set_time_of_day(100);
	w.ticks(5);
	assert!(!mob_state(&w.ctx, villager).unwrap().sleeping, "it wakes up in the morning");
	let bed = w.ctx.instances.get(w.instance).unwrap().get_block(head).unwrap();
	assert_eq!(property(bed, "occupied"), Some("false"));
	let e = w.ctx.entities.get(villager).unwrap();
	assert_eq!(e.metadata().pose(), Pose::Standing);
	assert!(e.physics().unwrap().pushable, "it can be pushed again");
}

#[test]
fn a_villager_saved_while_it_sleeps_wakes_up_in_the_day() {
	use scaffolding_core::instance::block::{property, with_property};
	use scaffolding_core::sandstone::protocol::game::world::block_states::RED_BED;

	let mut w = World::new();
	let head = BlockPos::new(8, FLOOR as i32, 3);
	{
		let world = w.ctx.instances.get_mut(w.instance).unwrap();
		world.time_mut().set_time_of_day(13000);
		world.set_block(head, with_property(RED_BED, "part", "head").unwrap());
		world.set_block(BlockPos::new(8, FLOOR as i32, 4), RED_BED);
	}
	let villager = w.spawn(MobKind::Villager, 6.5, 0.5);
	let mut slept = false;
	for _ in 0..800 {
		w.ticks(1);
		if mob_state(&w.ctx, villager).unwrap().sleeping {
			slept = true;
			break;
		}
	}
	assert!(slept, "the villager sleeps at night");

	// A reload gives the villager new goals, but the state and the metadata stay.
	let state = mob_state(&w.ctx, villager).unwrap().clone();
	w.ctx.entities.get_mut(villager).unwrap().set_behavior(mob_ai(&state));
	w.ctx.instances.get_mut(w.instance).unwrap().time_mut().set_time_of_day(3000);
	w.ticks(5);
	assert!(!mob_state(&w.ctx, villager).unwrap().sleeping, "it wakes up");
	let e = w.ctx.entities.get(villager).unwrap();
	assert_eq!(e.metadata().pose(), Pose::Standing, "it does not walk around in the sleeping pose");
	assert!(e.physics().unwrap().pushable);
	let bed = w.ctx.instances.get(w.instance).unwrap().get_block(head).unwrap();
	assert_eq!(property(bed, "occupied"), Some("false"));
}

#[test]
fn a_fox_sleeps_in_the_shade_in_the_day() {
	let mut w = World::with_lighting(MobsPlugin::new().natural_spawning(false), Lighting::Calculated);
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	for x in 20..=26 {
		for z in -3..=3 {
			world.set_block(BlockPos::new(x, FLOOR as i32 + 2, z), STONE);
		}
	}
	let fox = w.spawn(MobKind::Fox, 23.5, 0.5);
	w.ctx.entities.get_mut(fox).unwrap().physics_mut().unwrap();
	let mut slept = false;
	for _ in 0..100 {
		w.ticks(1);
		let flags = w.ctx.entities.get(fox).unwrap().metadata().get(passive::meta::FOX_FLAGS).cloned();
		if flags == Some(MetadataValue::Byte(passive::FOX_SLEEPING)) {
			slept = true;
			break;
		}
	}
	assert!(slept, "the fox sleeps under the roof");
}

#[test]
fn turtles_and_frogs_lay_eggs_that_hatch() {
	let mut w = World::new();
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let world = w.ctx.instances.get_mut(w.instance).unwrap();
	for x in 3..=9 {
		for z in 3..=9 {
			world.set_block(BlockPos::new(x, FLOOR as i32 - 1, z), scaffolding_core::sandstone::protocol::game::world::block_states::SAND);
		}
	}
	let turtle = w.spawn(MobKind::Turtle, 6.5, 6.5);
	w.ticks(2);
	mob_state_mut(&mut w.ctx, turtle).unwrap().has_egg = true;
	w.ticks(300);
	assert!(!mob_state(&w.ctx, turtle).unwrap().has_egg, "the turtle laid its eggs");
	let world = w.ctx.instances.get(w.instance).unwrap();
	let eggs = (3..=9)
		.flat_map(|x| (3..=9).map(move |z| BlockPos::new(x, FLOOR as i32, z)))
		.filter(|p| world.get_block(*p).and_then(scaffolding_core::instance::block::block_name) == Some("minecraft:turtle_egg"))
		.count();
	assert_eq!(eggs, 1, "a turtle egg block on the sand (it hatches with random ticks, see `eggs`)");

	let tadpole = w.spawn(MobKind::Tadpole, -5.5, -5.5);
	mob_state_mut(&mut w.ctx, tadpole).unwrap().age = -2;
	w.ticks(3);
	assert!(w.mobs(MobKind::Tadpole).is_empty());
	assert_eq!(w.mobs(MobKind::Frog).len(), 1, "the tadpole became a frog");
}

#[test]
fn an_armadillo_rolls_up_and_takes_less_damage() {
	let mut w = World::new();
	let armadillo = w.spawn(MobKind::Armadillo, 5.5, 5.5);
	w.ctx.damage(armadillo, 1.0, DamageSource::player_attack(w.player));
	w.ticks(3);
	let s = mob_state(&w.ctx, armadillo).unwrap();
	assert!(passive::armadillo_rolled(s));
	let before = w.ctx.health(armadillo).unwrap().current();
	w.ctx.health_mut(armadillo).unwrap().set(before);
	w.ticks(20);
	let before = w.ctx.health(armadillo).unwrap().current();
	let taken = w.ctx.damage(armadillo, 5.0, DamageSource::generic());
	assert_eq!(taken, Some(2.0), "(5 - 1) / 2");
	assert_eq!(w.ctx.health(armadillo).unwrap().current(), before - 2.0);
}

#[test]
fn a_mooshroom_gives_stew_and_becomes_a_cow() {
	let mut w = World::new();
	let mooshroom = w.spawn(MobKind::Mooshroom, 5.5, 5.5);
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("bowl"));
	assert!(passive::interact(&mut w.ctx, mooshroom, w.player, Hand::Main));
	let held = w.ctx.players.get(w.player).unwrap().inventory().get(36).map(|i| i.name().to_string());
	assert_eq!(held.as_deref(), Some("minecraft:mushroom_stew"));
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("shears"));
	assert!(passive::interact(&mut w.ctx, mooshroom, w.player, Hand::Main));
	w.ticks(1);
	assert!(w.mobs(MobKind::Mooshroom).is_empty());
	assert_eq!(w.mobs(MobKind::Cow).len(), 1);
	assert!(w.items().iter().any(|i| i == "minecraft:red_mushroom"));
}

#[test]
fn a_horse_does_not_breed_untamed_but_food_heals_it() {
	let mut w = World::new();
	let horse = w.spawn(MobKind::Horse, 5.5, 5.5);
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(36, ItemStack::of("golden_carrot"));
	interact(&mut w.ctx, horse, w.player, Hand::Main, MobKind::Horse.food());
	assert_eq!(mob_state(&w.ctx, horse).unwrap().love, 0);
	let max = w.ctx.health(horse).unwrap().max();
	w.ctx.health_mut(horse).unwrap().set(max - 5.0);
	interact(&mut w.ctx, horse, w.player, Hand::Main, MobKind::Horse.food());
	assert_eq!(w.ctx.health(horse).unwrap().current(), max - 3.0);
}

#[test]
fn a_generated_villager_in_the_air_falls_and_has_physics() {
	use scaffolding_core::instance::chunk::GeneratedEntity;
	let mut w = World::new();
	let ty = MobKind::Villager.entity_type();
	let mut baby = GeneratedEntity::new(ty, Vec3::new(4.5, FLOOR + 10.0, 4.5));
	baby.data.add("Age", NbtTag::Int(-24000));
	let instance = w.ctx.instances.get_mut(w.instance).unwrap();
	instance.add_generated_entity(GeneratedEntity::new(ty, Vec3::new(2.5, FLOOR + 10.0, 2.5)));
	instance.add_generated_entity(baby);
	w.ticks(60);
	let villagers = w.mobs(MobKind::Villager);
	assert_eq!(villagers.len(), 2);
	for id in villagers {
		let e = w.ctx.entities.get(id).unwrap();
		assert!(e.physics().is_some(), "a generated villager has physics");
		assert!((e.position().y - FLOOR).abs() < 0.1, "a generated villager falls to the floor: {:?}", e.position());
		if e.get::<MobState>().unwrap().is_baby() {
			assert!(e.physics().unwrap().height < 1.0, "a baby villager is small");
		}
	}
}

#[test]
fn a_saved_mob_with_no_physics_gets_physics_when_it_loads() {
	let saved = create(MobKind::Villager, Vec3::default());
	let nbt = save_mob(&saved).unwrap();
	let mut entity = Entity::new(MobKind::Villager.entity_type(), Vec3::default());
	assert!(entity.physics().is_none());
	load_mob(&mut entity, &nbt).unwrap();
	assert!(entity.physics().is_some());
}

/// A loaded mob gets only the metadata of its own kind. The bee flags (a Byte at index 18) on a
/// creeper, whose index 18 is a Boolean, make the client disconnect with "Network Protocol Error".
#[test]
fn a_loaded_mob_gets_no_metadata_of_other_kinds() {
	for kind in MobKind::ALL {
		let saved = create(kind, Vec3::default());
		let nbt = save_mob(&saved).unwrap();
		let mut entity = Entity::new(kind.entity_type(), Vec3::default());
		load_mob(&mut entity, &nbt).unwrap();
		let byte_18 = matches!(entity.metadata().get(18), Some(MetadataValue::Byte(_)));
		let wants_byte_18 = matches!(saved.metadata().get(18), Some(MetadataValue::Byte(_)))
			|| matches!(kind, MobKind::Bee | MobKind::Sheep)
			|| super::horses::is_horse_like(kind) && kind != MobKind::Camel;
		assert!(!byte_18 || wants_byte_18, "{kind:?} got a Byte at index 18");
	}
	let saved = create(MobKind::Creeper, Vec3::default());
	let mut creeper = Entity::new(MobKind::Creeper.entity_type(), Vec3::default());
	load_mob(&mut creeper, &save_mob(&saved).unwrap()).unwrap();
	assert_eq!(creeper.metadata().get(index::CREEPER_IGNITED), None);
}

/// A mob that an older version saved with the bee flags in its metadata loads with no Byte at
/// index 18, and a sheep gets its wool from its state again.
#[test]
fn a_mob_saved_with_the_bee_flags_loads_with_the_right_index_18() {
	for kind in [MobKind::Creeper, MobKind::Skeleton, MobKind::Spider, MobKind::Zombie] {
		let saved = create(kind, Vec3::default());
		let mut entity = Entity::new(kind.entity_type(), Vec3::default());
		entity.metadata_mut().set(18, MetadataValue::Byte(0));
		load_mob(&mut entity, &save_mob(&saved).unwrap()).unwrap();
		assert_eq!(entity.metadata().get(18), None, "{kind:?}");
	}
	let saved = create(MobKind::Sheep, Vec3::default());
	let color = saved.get::<MobState>().unwrap().color;
	let mut sheep = Entity::new(MobKind::Sheep.entity_type(), Vec3::default());
	sheep.metadata_mut().set(18, MetadataValue::Byte(0));
	load_mob(&mut sheep, &save_mob(&saved).unwrap()).unwrap();
	assert_eq!(sheep.metadata().get(index::SHEEP_WOOL), Some(&MetadataValue::Byte(color)));
}

/// The tests of the mob work of milestone 15 (the ocean mobs, variants, riding, bees, villagers).
mod milestone15;
