//! Manual test for vehicles and passengers (milestone 27): boats, rafts, minecarts on rails,
//! saddled pigs and striders, dismounts, removal and instance changes. It uses `VehiclesPlugin`,
//! `MobsPlugin` (no natural spawning), `SurvivalPlugin`, `PvpPlugin`, `DeathPlugin` and
//! `BlocksPlugin` from `scaffolding-vanilla`.
//!
//! Usage: `cargo run -p scaffolding-testbeds --bin vehicles`, then in the game (survival mode):
//! - `/kit`: boats, a raft, a chest boat, minecarts, a chest minecart, saddles, a carrot on a
//!   stick, a warped fungus on a stick and a sword.
//! - Boats: the pool east of the spawn (x 6 to 30). Look at the water and right-click with a
//!   boat. Right-click the boat to get in, and drive it with the movement keys: the paddles move.
//!   Sneak to get off. A boat with no driver floats on the water and drifts. Hit a boat 5 times
//!   (or once with the sword): it breaks and drops its item. `/boat`: a boat on the water.
//! - Minecarts: the rail loop west of the spawn (x -30 to -10, z -10 to 10). Right-click a rail
//!   with a minecart, then right-click the minecart to get in. Hold the forward key: you push it.
//!   The powered rails on the north side push it fast. It goes up and down the hill on the south
//!   side and round the four curves. `/minecart`: a minecart on the north side with a push.
//! - `/pig` and `/strider`: a saddled pig or strider. Right-click it to get on. With the carrot on
//!   a stick (pig) or the warped fungus on a stick (strider) in a hand, you steer it; a
//!   right-click with the stick boosts it.
//! - `/travel`: the vehicle that you ride (with all its passengers) goes to the other instance
//!   (a copy of this world 1000 blocks away), or back. You stay on it.
//! - `/clearvehicles`: remove all boats, minecarts, pigs and striders. The riders get off.
//!
//! Two clients: join with a second client and look at the first player. Check that the second
//! client shows the rider on its seat while the boat, minecart or pig moves, that a boat shows
//! the paddles of its driver, and that both clients show the vehicle at the same place (also
//! after `/travel`, when both players go).

use scaffolding::command::{CommandContext, CommandResult, literal};
use scaffolding::entity::EquipmentSlot;
use scaffolding::event::{PlayerJoin, PlayerPreJoin};
use scaffolding::instance::block::{default_state, with_property};
use scaffolding::instance::dimension::DimensionType;
use scaffolding::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding::player::gamemode::GameMode;
use scaffolding::plugin::builtin::LoggingPlugin;
use scaffolding::sandstone::protocol::game::world::block_states::{BEDROCK, DIRT, GRASS_BLOCK, STONE, WATER};
use scaffolding::vanilla::mobs::{MobKind, spawn};
use scaffolding::vanilla::vehicles::minecart::Minecart;
use scaffolding::vanilla::vehicles::{spawn_boat, spawn_minecart};
use scaffolding::vanilla::{BlocksPlugin, DeathPlugin, MobsPlugin, PvpPlugin, SurvivalPlugin, VehiclesPlugin};
use scaffolding::{BlockPos, EntityRef, EntityType, GameContext, Instance, InstanceId, ItemStack, Plugin, Server, ServerConfig, TextColor, TextComponent, Vec3};
use scaffolding_example_tools::ExampleTools;

/// The top of the ground: the first block above the grass.
const TOP: i32 = -60;
/// The other instance is a copy of this world, this far away on X.
const OTHER_OFFSET: f64 = 1000.0;

/// The two instances of the testbed.
struct Worlds {
	main: InstanceId,
	other: InstanceId,
}

fn player_position(ctx: &GameContext, cmd: &CommandContext) -> Result<(InstanceId, Vec3, f32), scaffolding::CommandError> {
	let p = ctx.players.get(cmd.player()?).ok_or("You are not online")?;
	Ok((p.instance(), p.position, p.yaw))
}

fn tell(ctx: &GameContext, cmd: &CommandContext, text: impl Into<TextComponent>) -> CommandResult {
	ctx.players.get(cmd.player()?).ok_or("You are not online")?.send_message(text);
	Ok(())
}

fn rail(shape: &str, powered: bool) -> i32 {
	let name = if powered {
		"powered_rail"
	} else {
		"rail"
	};
	let state = default_state(name).and_then(|s| with_property(s, "shape", shape)).expect("vanilla rail");
	if powered {
		with_property(state, "powered", "true").expect("vanilla rail")
	} else {
		state
	}
}

/// A pool east of the spawn, and a rail loop with powered rails, a hill and four curves west of
/// it. `dx` moves everything on X.
fn build(instance: &mut Instance, dx: i32) {
	for x in 6..=30 {
		for z in -10..=10 {
			for y in TOP - 3..TOP {
				instance.set_block(BlockPos::new(x + dx, y, z), WATER);
			}
		}
	}
	let (west, east, north, south) = (-30, -10, -10, 10);
	for x in west + 1..east {
		let powered = (-26..=-22).contains(&x);
		instance.set_block(BlockPos::new(x + dx, TOP, north), rail("east_west", powered));
		instance.set_block(BlockPos::new(x + dx, TOP, south), rail("east_west", false));
	}
	for z in north + 1..south {
		instance.set_block(BlockPos::new(west + dx, TOP, z), rail("north_south", false));
		instance.set_block(BlockPos::new(east + dx, TOP, z), rail("north_south", false));
	}
	instance.set_block(BlockPos::new(west + dx, TOP, north), rail("south_east", false));
	instance.set_block(BlockPos::new(east + dx, TOP, north), rail("south_west", false));
	instance.set_block(BlockPos::new(east + dx, TOP, south), rail("north_west", false));
	instance.set_block(BlockPos::new(west + dx, TOP, south), rail("north_east", false));
	// The hill on the south side: up to the east at x -21, two rails on stone, down at x -18.
	instance.set_block(BlockPos::new(-21 + dx, TOP, south), rail("ascending_east", false));
	for x in [-20, -19] {
		instance.set_block(BlockPos::new(x + dx, TOP, south), STONE);
		instance.set_block(BlockPos::new(x + dx, TOP + 1, south), rail("east_west", false));
	}
	instance.set_block(BlockPos::new(-18 + dx, TOP, south), rail("ascending_west", false));
}

fn saddled(ctx: &mut GameContext, cmd: &CommandContext, kind: MobKind) -> CommandResult {
	let (instance, position, _) = player_position(ctx, cmd)?;
	let mob = spawn(ctx, instance, kind, Vec3::new(position.x + 2.0, TOP as f64, position.z)).ok_or("No spawn")?;
	if let Some(e) = ctx.entities.get_mut(mob) {
		e.set_equipment(EquipmentSlot::Saddle, ItemStack::of("saddle"));
	}
	tell(ctx, cmd, "Right-click it to get on.")
}

fn travel(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let player = cmd.player()?;
	let worlds = ctx.resources.get::<Worlds>().ok_or("No worlds")?;
	let (main, other) = (worlds.main, worlds.other);
	let p = ctx.players.get(player).ok_or("You are not online")?;
	// The bottom vehicle of the stack.
	let mut root = p.vehicle().ok_or("You ride nothing")?;
	while let Some(v) = match root {
		EntityRef::Entity(id) => ctx.entities.get(id).and_then(|e| e.vehicle()),
		EntityRef::Player(id) => ctx.players.get(id).and_then(|p| p.vehicle()),
	} {
		root = v;
	}
	let EntityRef::Entity(vehicle) = root else { return Err("You ride a player".into()) };
	let e = ctx.entities.get(vehicle).ok_or("No vehicle")?;
	let at = e.position();
	let (to, dx) = if e.instance() == main {
		(other, OTHER_OFFSET)
	} else {
		(main, -OTHER_OFFSET)
	};
	ctx.transfer_vehicle(vehicle, to, Vec3::new(at.x + dx, at.y, at.z));
	tell(ctx, cmd, "The vehicle goes to the other instance with all its passengers.")
}

struct VehiclesTestbed;

impl Plugin for VehiclesTestbed {
	fn name(&self) -> &str {
		"vehicles-testbed"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(DIRT, 2), FlatLayer::new(GRASS_BLOCK, 1)];
		let dimension = DimensionType::OVERWORLD;
		let main = ctx.instances.add(Instance::new(dimension, FlatGenerator::new(&dimension, &layers, "minecraft:plains")));
		let other = ctx.instances.add(Instance::new(dimension, FlatGenerator::new(&dimension, &layers, "minecraft:plains")));
		build(ctx.instances.get_mut(main).expect("just added"), 0);
		build(ctx.instances.get_mut(other).expect("just added"), OTHER_OFFSET as i32);
		ctx.resources.insert(Worlds {
			main,
			other,
		});

		ctx.commands.register(literal("kit").executes(|ctx, cmd| {
			let p = ctx.players.get_mut(cmd.player()?).ok_or("You are not online")?;
			let items = [
				("oak_boat", 1),
				("bamboo_raft", 1),
				("cherry_chest_boat", 1),
				("minecart", 4),
				("chest_minecart", 1),
				("saddle", 2),
				("carrot_on_a_stick", 1),
				("warped_fungus_on_a_stick", 1),
				("iron_sword", 1),
			];
			for (i, (name, n)) in items.into_iter().enumerate() {
				p.inventory_mut().set(36 + i, ItemStack::of(name).map(|s| s.with_count(n)));
			}
			Ok(())
		}));
		ctx.commands.register(literal("boat").executes(|ctx, cmd| {
			let (instance, position, yaw) = player_position(ctx, cmd)?;
			let ty = EntityType::from_name("oak_boat").ok_or("No boat type")?;
			let x = position.x.max(8.0);
			spawn_boat(ctx, instance, ty, Vec3::new(x + 2.0, (TOP - 1) as f64, position.z), yaw).ok_or("No spawn")?;
			tell(ctx, cmd, "A boat on the water.")
		}));
		ctx.commands.register(literal("minecart").executes(|ctx, cmd| {
			let (instance, position, _) = player_position(ctx, cmd)?;
			let dx = if position.x > OTHER_OFFSET / 2.0 {
				OTHER_OFFSET
			} else {
				0.0
			};
			let ty = EntityType::from_name("minecart").ok_or("No minecart type")?;
			let cart = spawn_minecart(ctx, instance, ty, Vec3::new(-28.5 + dx, TOP as f64 + 0.0625, -9.5), 0.0).ok_or("No spawn")?;
			if let Some(m) = ctx.entities.get_mut(cart).and_then(|e| e.behavior_mut::<Minecart>()) {
				m.set_motion(Vec3::new(0.4, 0.0, 0.0));
			}
			tell(ctx, cmd, "A minecart on the north side of the loop, going east.")
		}));
		ctx.commands.register(literal("pig").executes(|ctx, cmd| saddled(ctx, cmd, MobKind::Pig)));
		ctx.commands.register(literal("strider").executes(|ctx, cmd| saddled(ctx, cmd, MobKind::Strider)));
		ctx.commands.register(literal("travel").executes(travel));
		ctx.commands.register(literal("clearvehicles").executes(|ctx, cmd| {
			let ids: Vec<_> = ctx
				.entities
				.iter()
				.filter(|(_, e)| {
					let name = e.entity_type().name();
					name.ends_with("_boat") || name.ends_with("_raft") || name.ends_with("minecart") || name == "minecraft:pig" || name == "minecraft:strider"
				})
				.map(|(id, _)| id)
				.collect();
			let n = ids.len();
			for id in ids {
				ctx.remove_entity(id);
			}
			tell(ctx, cmd, format!("Removed {n} vehicles."))
		}));

		ctx.events.on(move |_, e: &mut PlayerPreJoin| {
			e.set_instance(main);
			e.position = Some(Vec3::new(0.5, TOP as f64, 0.5));
			e.game_mode = GameMode::Survival;
		});
		ctx.events.on(|ctx, e: &mut PlayerJoin| {
			if let Some(p) = ctx.players.get(e.player) {
				p.send_message(TextComponent::new("Vehicles: /kit, /boat, /minecart, /pig, /strider, /travel, /clearvehicles. The pool is east, the rail loop west.").color(TextColor::Aqua));
			}
		});
	}
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let config = ServerConfig::load_or_create("scaffolding.toml")?;
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;
	Server::builder(config)
		.plugin(VehiclesTestbed)
		.plugin(VehiclesPlugin)
		.plugin(SurvivalPlugin::new())
		.plugin(PvpPlugin::default())
		.plugin(DeathPlugin::new())
		.plugin(MobsPlugin::new().natural_spawning(false))
		.plugin(BlocksPlugin)
		.plugin(ExampleTools::new())
		.plugin(LoggingPlugin)
		.build()
		.run()
		.await
}
