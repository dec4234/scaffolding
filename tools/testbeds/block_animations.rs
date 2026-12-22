//! Manual test for block animations (milestone 34). Use two clients.
//!
//! Usage: `cargo run -p scaffolding-testbeds --bin block_animations`, then join with two clients.
//! The players are in survival mode. A row of blocks is in front of the spawn (from west to
//! east): a chest, a large chest, an ender chest, a shulker box, a large copper chest, a barrel,
//! a bell, a note block and a decorated pot. Behind the row is a patch of dirt and stone to dig.
//!
//! Check with the two clients (A and B):
//! - A opens each container. B sees the lid open (both halves of a large chest), and hears one
//!   open sound. B opens it too: no second sound. A closes it: the lid stays open. B closes it:
//!   the lid closes, with one close sound. An ender chest lid opens for each block, though the
//!   items are for each player. The barrel shows its open texture while it has viewers.
//! - Put a block on top of the shulker box: it does not open. Take the block away: it opens.
//! - A rings the bell from its front or back: B sees the swing. The side does not ring it.
//! - A uses the note block: the note goes up, and B sees the note particle and hears the note.
//!   A hits it: it plays the note. A block on top stops the note. A zombie head on top plays
//!   the zombie sound (`/give @s zombie_head`).
//! - A puts the stone in the pot: B sees the pot wobble. With an empty hand, the pot wobbles the
//!   other way.
//! - A digs the dirt or the stone (slowly, by hand): B sees the crack grow. When A stops, the
//!   crack goes away.
//! - Swap A and B.

use scaffolding::event::{PlayerJoin, PlayerPreJoin};
use scaffolding::instance::SpawnPoint;
use scaffolding::instance::block::{BlockPos, default_state, with_property};
use scaffolding::instance::dimension::DimensionType;
use scaffolding::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding::inventory::slot;
use scaffolding::player::gamemode::GameMode;
use scaffolding::plugin::builtin::LoggingPlugin;
use scaffolding::sandstone::protocol::game::world::block_states::{BEDROCK, STONE};
use scaffolding::vanilla::{BlocksPlugin, VanillaCommandsPlugin};
use scaffolding::{GameContext, Instance, ItemStack, Plugin, Server, ServerConfig, TextColor, TextComponent};
use scaffolding_example_tools::ExampleTools;

/// The y of the first block above the floor.
const Y: i32 = -60;
/// The z of the row of blocks.
const ROW_Z: i32 = 4;

/// A state with some properties, or `None` if the block or a property does not exist.
fn state(name: &str, properties: &[(&str, &str)]) -> Option<i32> {
	properties.iter().try_fold(default_state(name)?, |s, (p, v)| with_property(s, p, v))
}

/// Put the row of blocks and the dig patch into the instance.
fn build(world: &mut Instance) {
	let facing = [("facing", "north")];
	// The blocks face north, to the spawn. A `left` half of a large chest has its other half to
	// the east (clockwise from north).
	let row: [(i32, Option<i32>); 11] = [
		(-10, state("chest", &facing)),
		(-8, state("chest", &[("facing", "north"), ("type", "left")])),
		(-7, state("chest", &[("facing", "north"), ("type", "right")])),
		(-5, state("ender_chest", &facing)),
		(-3, state("purple_shulker_box", &[("facing", "up")])),
		(-1, state("copper_chest", &[("facing", "north"), ("type", "left")])),
		(0, state("oxidized_copper_chest", &[("facing", "north"), ("type", "right")])),
		(2, state("barrel", &[("facing", "up")])),
		(4, state("bell", &[("facing", "north"), ("attachment", "floor")])),
		(6, state("note_block", &[("instrument", "basedrum")])),
		(8, state("decorated_pot", &facing)),
	];
	for (x, block) in row {
		match block {
			Some(block) => {
				world.set_block(BlockPos::new(x, Y, ROW_Z), block);
			}
			None => log::warn!("A block of the row at x = {x} does not exist in this version"),
		}
	}
	// The dig patch: dirt and stone in the floor.
	let dirt = default_state("dirt");
	for x in -3..=3 {
		for z in 7..=9 {
			let block = if (x + z) % 2 == 0 { dirt } else { Some(STONE) };
			if let Some(block) = block {
				world.set_block(BlockPos::new(x, Y - 1, z), block);
			}
		}
	}
}

struct BlockAnimations;

impl Plugin for BlockAnimations {
	fn name(&self) -> &str {
		"block-animations"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let ty = DimensionType::OVERWORLD;
		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(STONE, 3)];
		let mut world = Instance::new(ty, FlatGenerator::new(&ty, &layers, "minecraft:plains")).with_spawn(SpawnPoint {
			x: 0,
			y: Y,
			z: 0,
			yaw: 0.0,
		});
		build(&mut world);
		let world = ctx.instances.add(world);

		ctx.events.on(move |_, join: &mut PlayerPreJoin| {
			join.set_instance(world);
			join.game_mode = GameMode::Survival;
		});
		ctx.events.on(|ctx, e: &mut PlayerJoin| {
			let Some(p) = ctx.players.get_mut(e.player) else { return };
			if let Some(stone) = ItemStack::of("stone") {
				p.inventory_mut().set(slot::hotbar(0), stone.with_count(16));
			}
			if let Some(head) = ItemStack::of("zombie_head") {
				p.inventory_mut().set(slot::hotbar(1), head);
			}
			p.send_message(TextComponent::new("Use the blocks in the row with another player near you. Dig the patch behind the row.").color(TextColor::Aqua));
		});
	}
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let config = ServerConfig::load_or_create("scaffolding.toml")?;
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;
	Server::builder(config)
		.plugin(BlockAnimations)
		.plugin(BlocksPlugin)
		.plugin(VanillaCommandsPlugin::new())
		.plugin(ExampleTools::new().operator_by_default())
		.plugin(LoggingPlugin)
		.build()
		.run()
		.await
}
