//! Manual test for the vanilla mobs (milestones 15.4 and 15): the goal sets of all the mobs of
//! `MobKind` (monsters, animals, pets, golems, villagers, illagers and water mobs), their drops,
//! natural spawning, variants, bees, eggs, riding, trading and raids. It uses `MobsPlugin`, `SurvivalPlugin`, `PvpPlugin` and
//! `DeathPlugin` from `scaffolding-vanilla`.
//!
//! Usage: `cargo run -p scaffolding-testbeds --bin mobs`, then in the game (survival mode):
//! - `/zombie`, `/skeleton`, `/creeper`, `/spider`, `/cow`, `/pig`, `/sheep`, `/chicken`,
//!   `/husk`, `/stray`, `/zombie_villager`, `/villager`, each with an optional count: the mobs 6
//!   blocks away. Zombies, skeletons and strays burn in the sun (use `/night`); husks do not, and
//!   their hits give hunger. Stray arrows give slowness. A spider attacks only in the dark, and
//!   climbs the wall of the shelter (also to get to you on the roof). Villagers run from
//!   zombies; in normal or hard difficulty a zombie that kills a villager makes a zombie
//!   villager.
//! - `/witch`: it throws potions at you (poison, then harming; slowness from far away, weakness
//!   from near), and drinks healing when it is hurt. `/drowned`: it attacks you in the day only
//!   in water (the pool north of the spawn), and at night on land too. `/squid`, `/cod`,
//!   `/salmon`: put them in the pool. A zombie in the pool becomes a drowned after 45 seconds.
//! - Each other mob of `MobKind` has a command with its name (`/wolf`, `/iron_golem`, `/fox`,
//!   `/axolotl` and the others). Squid and fish suffocate on land: put them in the pool. At
//!   night (`/clock night`) a drowned in the pool swims up and walks out to the land.
//! - Pets: right-click a wolf with a bone, a cat or an ocelot with cod, a parrot with seeds (from
//!   `/kit`). Hearts show that it is tame. Right-click a tame pet with an empty hand: it sits or
//!   stands up. It follows you, and attacks what you attack.
//! - `/village`: a bed, a composter and a bell 5 blocks south of you. A `/villager` claims the
//!   bed and the composter (it becomes a farmer, with a new look). Use `/clock day`, `/clock noon`
//!   and `/clock night` to see it work, meet at the bell and sleep in the bed. Hit a villager: an
//!   `/iron_golem` near it attacks you. A right-click with an iron ingot heals the golem.
//! - `/door`: a wall with an oak door 4 blocks east of you. `/breaker`: a zombie that can break
//!   doors (only some natural zombies can). In hard difficulty (`/difficulty`), it breaks the
//!   door to get to you (cracks, then the door goes). A villager opens the door and closes it
//!   after it.
//! - `/cure`: a zombie villager with weakness. Right-click it with the golden apple of `/kit`: it
//!   shakes, and a few minutes later it is a villager and you get nausea.
//! - `/lightning`: a strike 4 blocks in front of you (5 damage and fire; a creeper there becomes
//!   charged, a villager a witch). `/charged`: a charged creeper. Its explosion drops the head of
//!   the first zombie, skeleton or creeper that it kills.
//! - Mobs that you kill drop experience orbs that fly to you; `/xp` shows your level. Explosions
//!   drop some of the blocks that they break.
//! - `/kit`: wheat, carrots, seeds, shears, a bucket, flint and steel, a sword, a bow and arrows,
//!   golden apples, bones, cod, iron ingots and bowls (for a mooshroom).
//!   Hold the food: the animals follow you. Right-click two adults of one kind with their food:
//!   hearts, then a baby. Shear a sheep, milk a cow, ignite a creeper.
//! - `/babies`: two babies of each animal. They follow the adults and grow up in 20 minutes.
//! - `/night` and `/day`: the sky darkness of the mob rules (the client sky does not change).
//! - `/spawning`: natural spawning on or off (on at the start). In the day, monsters spawn only
//!   in the dark shelter east of the spawn; at night they spawn on the grass too. Creatures spawn
//!   each 20 seconds on the grass, at least 24 blocks from you.
//! - `/difficulty`: peaceful, easy, normal, hard (peaceful removes the monsters).
//! - `/mode`, `/heal`, `/count` (the mobs, the caps and the tick time) and `/clearmobs`.
//! - `/variants`: a row of each mob with variants (cats, wolves, pandas, rabbits, frogs, foxes,
//!   parrots, axolotls, horses, llamas, goats, tropical fish, sheep, mooshrooms) 4 blocks south.
//!   Check that the client shows a different look for each one. A brown panda, a lazy panda
//!   that is slow and a playful panda that rolls come from the genes. Dye a tame wolf or cat
//!   with a dye: its collar changes.
//! - `/hive`: a bee nest with two bees, flowers and wheat crops 6 blocks west. The bees fly to
//!   the flowers, come back with pollen and grow the crops. Shears on a full nest give
//!   honeycombs, a glass bottle a honey bottle (the bees get angry without a campfire under it).
//! - `/horse`, `/donkey`, `/llama`, `/camel` and the `/kit` saddle, hay and golden carrots: tame a
//!   horse by riding it (it throws you off some times), then saddle it and ride it. A chest on a
//!   tame donkey or llama gives it an inventory (sneak and right-click).
//! - `/eggs`: turtle eggs, frogspawn and a sniffer egg 3 blocks north (they hatch with random
//!   ticks; turtle eggs at night).
//! - `/pillager`, `/vindicator`, `/evoker`, `/ravager`, `/vex`: the illagers. `/patrol`: a patrol
//!   with a captain 24 to 48 blocks away; kill the captain for an ominous bottle (drink it for Bad
//!   Omen). `/raid`: `/village`, a villager and a raid at once; the raid bar shows the waves. Win
//!   all waves for Hero of the Village (lower villager prices). `/raid <wave>` starts at a wave:
//!   wave 5 has a ravager with a pillager on it, and wave 4 has witches that heal hurt raiders.
//!   `/jockey`: a ravager with a pillager on it, 10 blocks east; the pillager shoots from its seat.
//! - `/food`: a villager and two bread 3 blocks from it; the villager walks to the bread and picks
//!   it up. In the trade window, a click on a trade moves its payment from your inventory into
//!   the payment slots.

use scaffolding::command::{ArgumentType, CommandContext, CommandResult, argument, literal};
use scaffolding::event::{PlayerJoin, PlayerPreJoin};
use scaffolding::instance::block::with_property;
use scaffolding::instance::dimension::DimensionType;
use scaffolding::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding::player::gamemode::GameMode;
use scaffolding::plugin::builtin::LoggingPlugin;
use scaffolding::sandstone::protocol::game::world::block_states::{BEDROCK, BELL, COMPOSTER, DIRT, GRASS_BLOCK, OAK_DOOR, RED_BED, STONE_BRICKS, WATER};
use scaffolding::vanilla::effects::{Effect, EffectType, add_effect};
use scaffolding::vanilla::lightning::{LightningOptions, strike};
use scaffolding::vanilla::mobs::raids::{Raids, spawn_patrol, start_raid};
use scaffolding::vanilla::mobs::spawning::count;
use scaffolding::vanilla::mobs::{MobCategory, MobKind, MobRules, MobState, charge_creeper, create_baby, mob_state_mut, spawn};
use scaffolding::vanilla::survival::{Difficulty, SurvivalRules};
use scaffolding::vanilla::{BlocksPlugin, DeathPlugin, MobsPlugin, PvpPlugin, SurvivalPlugin};
use scaffolding::{BlockPos, EntityId, GameContext, Instance, InstanceId, ItemStack, Plugin, Server, ServerConfig, TextColor, TextComponent, Vec3};
use scaffolding_example_tools::ExampleTools;

/// The top of the ground: the first block above the grass.
const TOP: i32 = -60;

fn player_position(ctx: &GameContext, cmd: &CommandContext) -> Result<(InstanceId, Vec3), scaffolding::CommandError> {
	let p = ctx.players.get(cmd.player()?).ok_or("You are not online")?;
	Ok((p.instance(), p.position))
}

fn tell(ctx: &GameContext, cmd: &CommandContext, text: impl Into<TextComponent>) -> CommandResult {
	ctx.players.get(cmd.player()?).ok_or("You are not online")?.send_message(text);
	Ok(())
}

fn spawn_ring(ctx: &mut GameContext, cmd: &CommandContext, kind: MobKind, n: usize) -> CommandResult {
	let (instance, position) = player_position(ctx, cmd)?;
	for i in 0..n {
		let angle = i as f64 / n as f64 * std::f64::consts::TAU;
		let at = Vec3::new(position.x + 6.0 * angle.cos(), TOP as f64, position.z + 6.0 * angle.sin());
		spawn(ctx, instance, kind, at).ok_or("No instance")?;
	}
	Ok(())
}

/// A dark shelter east of the spawn (x 20 to 30, z -5 to 5) with a door gap, some short grass
/// on the west side for the sheep, and a water pool in the north.
/// `/raid [wave]`: a bed, a bell, a villager and a raid 5 blocks south, that starts at `wave`.
fn raid(ctx: &mut GameContext, cmd: &CommandContext, wave: u32) -> CommandResult {
	let (instance, position) = player_position(ctx, cmd)?;
	let player = cmd.player()?;
	let (x, z) = (position.x.floor() as i32, position.z.floor() as i32 + 5);
	let world = ctx.instances.get_mut(instance).ok_or("No world")?;
	world.set_block(BlockPos::new(x, TOP, z), with_property(RED_BED, "part", "head").ok_or("No bed state")?);
	world.set_block(BlockPos::new(x, TOP, z + 1), RED_BED);
	world.set_block(BlockPos::new(x - 3, TOP, z), BELL);
	let villager = spawn(ctx, instance, MobKind::Villager, Vec3::new(x as f64 + 1.5, TOP as f64, z as f64 + 0.5)).ok_or("No spawn")?;
	mob_state_mut(ctx, villager).ok_or("No mob state")?.home = Some([x, TOP, z]);
	let id = start_raid(ctx, instance, BlockPos::new(x, TOP, z), 1, Some(player)).ok_or("No raids in peaceful difficulty")?;
	if let Some(r) = ctx.resources.get_mut::<Raids>().and_then(|r| r.raids.iter_mut().find(|r| r.id == id)) {
		// The raid spawns the wave after this one: set the waves that came before it.
		r.wave = (wave - 1).min(r.waves.saturating_sub(1));
	}
	tell(ctx, cmd, format!("A village and a raid. Wave {wave} comes in 15 seconds."))
}

fn build(instance: &mut Instance) {
	let grass = scaffolding::instance::block::default_state("short_grass").expect("vanilla block");
	for x in 20..=30 {
		for z in -5..=5 {
			let wall = x == 20 || x == 30 || z == -5 || z == 5;
			let door = x == 20 && (z == 0 || z == 1);
			for y in TOP..TOP + 3 {
				if wall && !(door && y < TOP + 2) {
					instance.set_block(BlockPos::new(x, y, z), STONE_BRICKS);
				}
			}
			instance.set_block(BlockPos::new(x, TOP + 3, z), STONE_BRICKS);
		}
	}
	for x in -12..=-4 {
		for z in -4..=4 {
			instance.set_block(BlockPos::new(x, TOP, z), grass);
		}
	}
	for x in -4..=4 {
		for z in -20..=-14 {
			for y in TOP - 2..TOP {
				instance.set_block(BlockPos::new(x, y, z), WATER);
			}
		}
	}
}

struct MobsTestbed;

impl Plugin for MobsTestbed {
	fn name(&self) -> &str {
		"mobs-testbed"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(DIRT, 2), FlatLayer::new(GRASS_BLOCK, 1)];
		let dimension = DimensionType::OVERWORLD;
		let world = ctx.instances.add(Instance::new(dimension, FlatGenerator::new(&dimension, &layers, "minecraft:plains")));
		build(ctx.instances.get_mut(world).expect("just added"));

		for kind in MobKind::ALL {
			ctx.commands.register(
				literal(kind.name())
					.executes(move |ctx, cmd| spawn_ring(ctx, cmd, kind, 1))
					.then(argument("count", ArgumentType::integer_range(1, 200)).executes(move |ctx, cmd| spawn_ring(ctx, cmd, kind, cmd.args.integer("count").expect("parsed") as usize))),
			);
		}
		ctx.commands.register(literal("door").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			let (x, z) = (position.x.floor() as i32 + 4, position.z.floor() as i32);
			let world = ctx.instances.get_mut(instance).ok_or("No world")?;
			for dz in -20..=20 {
				for y in TOP..TOP + 3 {
					world.set_block(BlockPos::new(x, y, z + dz), STONE_BRICKS);
				}
			}
			let door = with_property(OAK_DOOR, "facing", "west").ok_or("No door state")?;
			world.set_block(BlockPos::new(x, TOP, z), door);
			world.set_block(BlockPos::new(x, TOP + 1, z), with_property(door, "half", "upper").ok_or("No door state")?);
			tell(ctx, cmd, "A wall with a door. Stand on one side and spawn a zombie or a villager on the other.")
		}));
		ctx.commands.register(literal("village").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			let (x, z) = (position.x.floor() as i32, position.z.floor() as i32 + 5);
			let world = ctx.instances.get_mut(instance).ok_or("No world")?;
			let head = with_property(RED_BED, "part", "head").ok_or("No bed state")?;
			world.set_block(BlockPos::new(x, TOP, z), head);
			world.set_block(BlockPos::new(x, TOP, z + 1), RED_BED);
			world.set_block(BlockPos::new(x + 3, TOP, z), COMPOSTER);
			world.set_block(BlockPos::new(x - 3, TOP, z), BELL);
			tell(ctx, cmd, "A bed, a composter and a bell. Spawn a villager near them.")
		}));
		let mut clock = literal("clock");
		for (name, time) in [("day", 1000i64), ("noon", 10000), ("night", 13000)] {
			clock = clock.then(literal(name).executes(move |ctx, cmd| {
				let (instance, _) = player_position(ctx, cmd)?;
				ctx.instances.get_mut(instance).ok_or("No world")?.time_mut().set_time_of_day(time);
				MobRules::get_mut(ctx).ok_or("No MobsPlugin")?.sky_darkness = Some(if time >= 13000 {
					11
				} else {
					0
				});
				tell(ctx, cmd, format!("Time of day {time}."))
			}));
		}
		ctx.commands.register(clock);
		ctx.commands.register(literal("variants").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			let kinds = [
				MobKind::Cat,
				MobKind::Wolf,
				MobKind::Panda,
				MobKind::Rabbit,
				MobKind::Frog,
				MobKind::Fox,
				MobKind::Parrot,
				MobKind::Axolotl,
				MobKind::Horse,
				MobKind::Llama,
				MobKind::Goat,
				MobKind::Sheep,
				MobKind::Mooshroom,
			];
			for (i, kind) in kinds.into_iter().enumerate() {
				for j in 0..4 {
					let at = Vec3::new(position.x - 12.0 + i as f64 * 2.0, TOP as f64, position.z + 4.0 + j as f64 * 2.0);
					spawn(ctx, instance, kind, at).ok_or("No spawn")?;
				}
			}
			tell(ctx, cmd, "Four of each mob with variants, 4 blocks south of you.")
		}));
		ctx.commands.register(literal("hive").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			let (x, z) = (position.x.floor() as i32 - 6, position.z.floor() as i32);
			let nest = scaffolding::instance::block::default_state("bee_nest").ok_or("No bee nest")?;
			let flower = scaffolding::instance::block::default_state("dandelion").ok_or("No flower")?;
			let wheat = scaffolding::instance::block::default_state("wheat").ok_or("No wheat")?;
			let farmland = scaffolding::instance::block::default_state("farmland").ok_or("No farmland")?;
			let world = ctx.instances.get_mut(instance).ok_or("No world")?;
			world.set_block(BlockPos::new(x, TOP + 2, z), nest);
			for dz in -3..=3 {
				world.set_block(BlockPos::new(x - 3, TOP, z + dz), flower);
				world.set_block(BlockPos::new(x - 5, TOP - 1, z + dz), farmland);
				world.set_block(BlockPos::new(x - 5, TOP, z + dz), wheat);
			}
			for dz in [-1.0, 1.0] {
				spawn(ctx, instance, MobKind::Bee, Vec3::new(x as f64 + 0.5, TOP as f64 + 1.0, z as f64 + 0.5 + dz)).ok_or("No spawn")?;
			}
			tell(ctx, cmd, "A bee nest, two bees, flowers and wheat, 6 blocks west of you.")
		}));
		ctx.commands.register(literal("eggs").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			let (x, z) = (position.x.floor() as i32, position.z.floor() as i32 - 3);
			let world = ctx.instances.get_mut(instance).ok_or("No world")?;
			let sand = scaffolding::instance::block::default_state("sand").ok_or("No sand")?;
			world.set_block(BlockPos::new(x, TOP - 1, z), sand);
			for (dx, name, y) in [(0, "turtle_egg", TOP), (2, "sniffer_egg", TOP)] {
				let state = scaffolding::instance::block::default_state(name).ok_or("No egg")?;
				world.set_block(BlockPos::new(x + dx, y, z), state);
			}
			world.set_block(BlockPos::new(x - 2, TOP - 1, z), WATER);
			let spawn_block = scaffolding::instance::block::default_state("frogspawn").ok_or("No frogspawn")?;
			world.set_block(BlockPos::new(x - 2, TOP, z), spawn_block);
			tell(ctx, cmd, "A turtle egg, frogspawn and a sniffer egg, 3 blocks north of you.")
		}));
		ctx.commands.register(literal("patrol").executes(|ctx, cmd| {
			let (instance, _) = player_position(ctx, cmd)?;
			let seed = ctx.tick;
			let made = spawn_patrol(ctx, instance, &mut scaffolding::entity::ai::Random::new(seed));
			tell(ctx, cmd, format!("A patrol of {made} illagers, 24 to 48 blocks away."))
		}));
		ctx.commands.register(
			literal("raid")
				.executes(|ctx, cmd| raid(ctx, cmd, 1))
				.then(argument("wave", ArgumentType::integer_range(1, 8)).executes(|ctx, cmd| {
					let wave = cmd.args.integer("wave").ok_or("Missing wave")?;
					raid(ctx, cmd, wave as u32)
				})),
		);
		ctx.commands.register(literal("jockey").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			let at = Vec3::new(position.x + 10.0, TOP as f64, position.z);
			let ravager = spawn(ctx, instance, MobKind::Ravager, at).ok_or("No spawn")?;
			let pillager = spawn(ctx, instance, MobKind::Pillager, at).ok_or("No spawn")?;
			ctx.mount(ravager, pillager);
			tell(ctx, cmd, "A ravager with a pillager on it, 10 blocks east of you.")
		}));
		ctx.commands.register(literal("food").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			let at = Vec3::new(position.x + 4.0, TOP as f64, position.z);
			spawn(ctx, instance, MobKind::Villager, at).ok_or("No spawn")?;
			let bread = ItemStack::of("bread").ok_or("No bread item")?.with_count(2);
			ctx.spawn_item(instance, Vec3::new(at.x + 3.0, at.y, at.z), bread, Vec3::default());
			tell(ctx, cmd, "A villager and two bread, 4 and 7 blocks east of you.")
		}));
		ctx.commands.register(literal("breaker").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			let id = spawn(ctx, instance, MobKind::Zombie, Vec3::new(position.x + 8.0, TOP as f64, position.z)).ok_or("No spawn")?;
			mob_state_mut(ctx, id).ok_or("No mob state")?.can_break_doors = true;
			tell(ctx, cmd, "A zombie that can break doors, 8 blocks east of you.")
		}));
		ctx.commands.register(literal("cure").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			let id = spawn(ctx, instance, MobKind::ZombieVillager, Vec3::new(position.x + 3.0, TOP as f64, position.z)).ok_or("No spawn")?;
			add_effect(ctx, id, Effect::new(EffectType::WEAKNESS, 1800, 0));
			tell(ctx, cmd, "A zombie villager with weakness. Use a golden apple on it.")
		}));
		ctx.commands.register(literal("lightning").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			let yaw = ctx.players.get(cmd.player()?).ok_or("You are not online")?.yaw as f64;
			let at = Vec3::new(position.x - yaw.to_radians().sin() * 4.0, TOP as f64, position.z + yaw.to_radians().cos() * 4.0);
			let (_, hit) = strike(ctx, instance, at, LightningOptions::default());
			tell(ctx, cmd, format!("The strike hit {} players and mobs.", hit.len()))
		}));
		ctx.commands.register(literal("charged").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			let id = spawn(ctx, instance, MobKind::Creeper, Vec3::new(position.x + 6.0, TOP as f64, position.z)).ok_or("No spawn")?;
			charge_creeper(ctx, id);
			Ok(())
		}));
		ctx.commands.register(literal("xp").executes(|ctx, cmd| {
			let xp = scaffolding::vanilla::experience::experience(ctx, cmd.player()?);
			tell(ctx, cmd, format!("Level {}, {} points in the level, {} in all.", xp.level, xp.points, xp.total))
		}));
		ctx.commands.register(literal("babies").executes(|ctx, cmd| {
			let (instance, position) = player_position(ctx, cmd)?;
			for (i, kind) in [MobKind::Cow, MobKind::Pig, MobKind::Sheep, MobKind::Chicken].into_iter().enumerate() {
				for j in 0..2 {
					let at = Vec3::new(position.x + 3.0 + j as f64, TOP as f64, position.z - 3.0 + i as f64 * 2.0);
					ctx.spawn_entity(instance, create_baby(kind, at));
				}
			}
			Ok(())
		}));
		ctx.commands.register(literal("kit").executes(|ctx, cmd| {
			let p = ctx.players.get_mut(cmd.player()?).ok_or("You are not online")?;
			let items = [
				("wheat", 64),
				("carrot", 64),
				("wheat_seeds", 64),
				("shears", 1),
				("bucket", 1),
				("flint_and_steel", 1),
				("iron_sword", 1),
				("bow", 1),
				("arrow", 64),
				("golden_apple", 16),
				("bone", 64),
				("cod", 64),
				("iron_ingot", 64),
				("bowl", 16),
				("saddle", 1),
				("hay_block", 64),
				("golden_carrot", 64),
				("chest", 4),
				("glass_bottle", 16),
				("emerald", 64),
				("red_dye", 16),
				("bamboo", 64),
			];
			for (i, (name, n)) in items.into_iter().enumerate() {
				p.inventory_mut().set(36 + i, ItemStack::of(name).map(|s| s.with_count(n)));
			}
			Ok(())
		}));
		for (name, darkness) in [("night", 11u8), ("day", 0)] {
			ctx.commands.register(literal(name).executes(move |ctx, cmd| {
				MobRules::get_mut(ctx).ok_or("No MobsPlugin")?.sky_darkness = Some(darkness);
				tell(ctx, cmd, format!("Sky darkness {darkness}."))
			}));
		}
		ctx.commands.register(literal("spawning").executes(|ctx, cmd| {
			let rules = MobRules::get_mut(ctx).ok_or("No MobsPlugin")?;
			rules.natural_spawning = !rules.natural_spawning;
			let on = rules.natural_spawning;
			tell(ctx, cmd, format!("Natural spawning: {on}."))
		}));
		ctx.commands.register(literal("difficulty").executes(|ctx, cmd| {
			let rules = SurvivalRules::get_mut(ctx).ok_or("No SurvivalPlugin")?;
			rules.difficulty = match rules.difficulty {
				Difficulty::Peaceful => Difficulty::Easy,
				Difficulty::Easy => Difficulty::Normal,
				Difficulty::Normal => Difficulty::Hard,
				Difficulty::Hard => Difficulty::Peaceful,
			};
			let d = rules.difficulty;
			tell(ctx, cmd, format!("Difficulty: {d:?}."))
		}));
		ctx.commands.register(literal("mode").executes(|ctx, cmd| {
			let p = ctx.players.get_mut(cmd.player()?).ok_or("You are not online")?;
			let mode = if p.game_mode == GameMode::Creative {
				GameMode::Survival
			} else {
				GameMode::Creative
			};
			p.set_game_mode(mode);
			p.send_message(format!("Game mode: {mode:?}"));
			Ok(())
		}));
		ctx.commands.register(literal("heal").executes(|ctx, cmd| {
			let player = cmd.player()?;
			let max = ctx.players.get(player).ok_or("You are not online")?.health().max();
			ctx.heal(player, max);
			Ok(())
		}));
		ctx.commands.register(literal("count").executes(|ctx, cmd| {
			let (instance, _) = player_position(ctx, cmd)?;
			let (mean, max) = {
				let m = ctx.metrics();
				(m.mean_tick_time(), m.max_tick_time())
			};
			let mut kinds: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
			for (_, e) in ctx.entities.in_instance(instance) {
				if let Some(s) = e.get::<MobState>() {
					*kinds.entry(s.kind.name()).or_default() += 1;
				}
			}
			let rules = MobRules::get(ctx);
			let caps: Vec<String> = [MobCategory::Monster, MobCategory::Creature, MobCategory::WaterCreature, MobCategory::WaterAmbient]
				.into_iter()
				.map(|c| format!("{c:?} {} (cap {})", count(ctx, instance, c), rules.cap(c)))
				.collect();
			let text = format!("{} for 289 chunks. {:?}. Mean tick {mean:?}, longest {max:?}.", caps.join(", "), kinds);
			tell(ctx, cmd, text)
		}));
		ctx.commands.register(literal("clearmobs").executes(|ctx, cmd| {
			let ids: Vec<EntityId> = ctx.entities.iter().map(|(id, _)| id).collect();
			for id in &ids {
				ctx.remove_entity(*id);
			}
			tell(ctx, cmd, format!("Removed {} entities", ids.len()))
		}));

		ctx.events.on(move |_, e: &mut PlayerPreJoin| {
			e.set_instance(world);
			e.position = Some(Vec3::new(0.5, TOP as f64, 0.5));
			e.game_mode = GameMode::Survival;
		});
		ctx.events.on(|ctx, e: &mut PlayerJoin| {
			if let Some(p) = ctx.players.get(e.player) {
				p.send_message(
					TextComponent::new(
						"Mobs: /zombie /skeleton /creeper /spider /cow /pig /sheep /chicken /husk /stray /zombie_villager /villager /witch /drowned /squid /cod /salmon [count], /door, /breaker, /cure, /lightning, /charged, /xp, /kit, /babies, /variants, /hive, /eggs, /patrol, /raid [wave], /jockey, /food, /night, /day, /spawning, /difficulty, /mode, /heal, /count, /clearmobs.",
					)
					.color(TextColor::Aqua),
				);
			}
		});
	}
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let config = ServerConfig::load_or_create("scaffolding.toml")?;
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;
	Server::builder(config)
		.plugin(MobsTestbed)
		.plugin(SurvivalPlugin::new())
		.plugin(PvpPlugin::default())
		.plugin(DeathPlugin::new())
		.plugin(MobsPlugin::new())
		.plugin(BlocksPlugin)
		.plugin(ExampleTools::new())
		.plugin(LoggingPlugin)
		.build()
		.run()
		.await
}
