//! Manual test for world persistence: an Anvil world with full containers, dropped items and
//! mobs survives a restart, and an arena reset gives the template back to the connected players.
//!
//! The world is the flat vanilla overworld in the folder `persistence_world`. Natural mob
//! spawning is off, so all mobs come from `/setup`.
//!
//! Usage: `cargo run -p scaffolding-testbeds --bin persistence`, then in the game:
//! - `/setup`: put a full chest, a full barrel and a shulker box with items near you, drop
//!   items on the ground, and spawn a cow, a sheep and a zombie. Also open your ender chest
//!   (`/setup` puts one there) and put items in it. Take an effect (for example with
//!   `/effect`), and fly in creative mode.
//! - Stop the server (Ctrl+C) and start it again. The chests, the items on the ground, the
//!   mobs, your ender chest, your effects, your hunger and your flight are all still there.
//! - `/arena`: go to the arena (a template with a chest of loot and two cows). Break blocks,
//!   take the loot and kill the cows, then `/reset`: the arena goes back to its template while
//!   you stay in it. `/world` goes back to the world.

use scaffolding::command::{CommandResult, literal};
use scaffolding::entity::EntityType;
use scaffolding::event::PlayerJoin;
use scaffolding::instance::SpawnPoint;
use scaffolding::instance::block::{BlockPos, default_state};
use scaffolding::instance::chunk::{BlockEntity, GeneratedEntity};
use scaffolding::instance::dimension::DimensionType;
use scaffolding::instance::template::InstanceTemplate;
use scaffolding::plugin::builtin::LoggingPlugin;
use scaffolding::sandstone::protocol::game::world::block_states::{GLOWSTONE, SMOOTH_STONE};
use scaffolding::vanilla::blocks::container::{items_to_nbt, set_container_items};
use scaffolding::vanilla::mobs::{self, MobKind};
use scaffolding::vanilla::{BlocksPlugin, CraftingPlugin, DeathPlugin, LevelPlugin, MobsPlugin, RespawnPlugin, SurvivalPlugin, VanillaCommandsPlugin, VanillaLevel};
use scaffolding::{GameContext, InstanceId, ItemStack, Plugin, Server, ServerConfig, TextColor, TextComponent, Vec3};
use scaffolding_example_tools::ExampleTools;
use std::sync::Arc;

/// The arena instance, kept in the context resources.
struct Arena(InstanceId);

fn loot() -> Vec<Option<ItemStack>> {
	let names = ["diamond", "iron_ingot", "golden_apple", "arrow", "bread", "oak_log"];
	(0..27).map(|i| ItemStack::of(names[i % names.len()]).map(|s| s.with_count(i as i32 + 1))).collect()
}

/// A floor with a chest of loot in the middle, glowstone corners and two cows.
fn build_arena() -> InstanceTemplate {
	let mut template = InstanceTemplate::new(DimensionType::OVERWORLD);
	for x in -12i32..=12 {
		for z in -12i32..=12 {
			let corner = x.abs() == 12 && z.abs() == 12;
			template.set_block(BlockPos::new(x, 64, z), if corner { GLOWSTONE } else { SMOOTH_STONE });
		}
	}
	let chest = BlockPos::new(0, 65, 3);
	if let Some(state) = default_state("chest") {
		template.set_block(chest, state);
	}
	if let Some(mut entity) = BlockEntity::empty("minecraft:chest") {
		entity.data.add("Items", items_to_nbt(&loot()));
		template.set_block_entity(chest, entity);
	}
	if let Some(cow) = EntityType::from_name("cow") {
		template.add_entity(GeneratedEntity::new(cow, Vec3::new(5.5, 65.0, 5.5)));
		template.add_entity(GeneratedEntity::new(cow, Vec3::new(-4.5, 65.0, 6.5)));
	}
	template.with_spawn(SpawnPoint {
		x: 0,
		y: 65,
		z: 0,
		yaw: 0.0,
	})
}

fn setup(ctx: &mut GameContext, cmd: &scaffolding::CommandContext) -> CommandResult {
	let player = cmd.player()?;
	let p = ctx.players.get(player).ok_or("You are not online")?;
	let (instance, at) = (p.instance(), p.location().position);
	let base = BlockPos::containing(at.x, at.y, at.z);
	let world = ctx.instances.get_mut(instance).ok_or("No instance")?;
	let blocks = [("chest", 2), ("barrel", 3), ("shulker_box", 4), ("ender_chest", 5)];
	for (name, dx) in blocks {
		world.set_block(base.offset(dx, 0, 0), default_state(name).ok_or("Unknown block")?);
	}
	for (_, dx) in &blocks[..3] {
		set_container_items(ctx, instance, base.offset(*dx, 0, 0), &loot());
	}
	for (i, name) in ["emerald", "redstone", "apple"].iter().enumerate() {
		let position = Vec3::new(at.x - 2.0, at.y + 0.5, at.z + i as f64);
		if let Some(stack) = ItemStack::of(name) {
			ctx.spawn_item(instance, position, stack.with_count(5), Vec3::default());
		}
	}
	for (i, kind) in [MobKind::Cow, MobKind::Sheep, MobKind::Zombie].into_iter().enumerate() {
		mobs::spawn(ctx, instance, kind, Vec3::new(at.x - 6.0, at.y, at.z + 3.0 * i as f64));
	}
	cmd.reply(ctx, "Placed a chest, a barrel, a shulker box and an ender chest, dropped items and spawned 3 mobs. Restart the server.");
	Ok(())
}

fn reset(ctx: &mut GameContext, cmd: &scaffolding::CommandContext) -> CommandResult {
	let player = cmd.player()?;
	let instance = ctx.players.get(player).ok_or("You are not online")?.instance();
	let arena = ctx.resources.get::<Arena>().ok_or("No arena")?.0;
	if instance != arena {
		return Err("Use /reset in the arena (/arena).".into());
	}
	let changed = ctx.reset_instance(arena).ok_or("No arena")?;
	for p in ctx.players.in_instance(arena) {
		p.send_message(TextComponent::new(format!("Arena reset: {changed} block(s) changed back")).color(TextColor::Green));
	}
	Ok(())
}

struct Persistence;

impl Plugin for Persistence {
	fn name(&self) -> &str {
		"persistence"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let arena = ctx.instances.add(scaffolding::Instance::from_template(Arc::new(build_arena())));
		ctx.resources.insert(Arena(arena));
		ctx.commands.register(literal("setup").executes(setup));
		ctx.commands.register(literal("reset").executes(reset));
		ctx.commands.register(literal("arena").executes(|ctx, cmd| {
			let player = cmd.player()?;
			let arena = ctx.resources.get::<Arena>().ok_or("No arena")?.0;
			let spawn = ctx.instances.get(arena).ok_or("No arena")?.spawn.position();
			ctx.transfer(player, arena, spawn);
			Ok(())
		}));
		ctx.commands.register(literal("world").executes(|ctx, cmd| {
			let player = cmd.player()?;
			let world = VanillaLevel::get(ctx).and_then(|l| l.default_instance()).ok_or("No world")?;
			let spawn = ctx.instances.get(world).ok_or("No world")?.spawn.position();
			ctx.transfer(player, world, spawn);
			Ok(())
		}));
		ctx.events.on(|ctx, e: &mut PlayerJoin| {
			if let Some(p) = ctx.players.get(e.player) {
				p.send_message("/setup fills containers and spawns mobs: then restart the server. /arena and /reset test a template reset. /world goes back.");
			}
		});
	}
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let config = ServerConfig::load_or_create("scaffolding.toml")?;
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;
	let level = LevelPlugin::open_with_instances("persistence_world", scaffolding::vanilla::vanilla_instances())?;
	Server::builder(config)
		.plugin(level)
		.plugin(VanillaCommandsPlugin::new())
		.plugin(BlocksPlugin)
		.plugin(CraftingPlugin)
		.plugin(SurvivalPlugin::new())
		.plugin(DeathPlugin::new())
		.plugin(RespawnPlugin)
		.plugin(MobsPlugin::new().natural_spawning(false))
		.plugin(Persistence)
		.plugin(ExampleTools::new().operator_by_default())
		.plugin(LoggingPlugin)
		.build()
		.run()
		.await
}
