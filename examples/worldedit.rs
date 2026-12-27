//! Build with the WorldEdit commands in a flat creative world.
//!
//! Run: `cargo run --example worldedit`, then connect to `localhost` with a 26.3 client.
//!
//! Try these steps:
//! 1. `//wand` gives the wooden axe. Left click a block for position 1, right click another
//!    block for position 2.
//! 2. `//set 50%stone,50%cobblestone` fills the selection, `//walls oak_planks` makes walls, and
//!    `//undo` undoes the last change.
//! 3. `//copy`, then walk away and `//paste`. `//rotate 90` turns the clipboard.
//! 4. `//schem save house` writes `schematics/house.schem`. `//schem load house` reads it.
//! 5. `//sphere glass 5`, `//cyl stone 3 10`, and `/brush sphere gold_block 2` on any item.
//! 6. `/worldedit help` lists all commands.

use scaffolding::event::PlayerPreJoin;
use scaffolding::instance::dimension::DimensionType;
use scaffolding::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding::player::gamemode::GameMode;
use scaffolding::sandstone::protocol::game::world::block_states::{BEDROCK, DIRT, GRASS_BLOCK};
use scaffolding::worldedit::WorldEditPlugin;
use scaffolding::{GameContext, Instance, Plugin, Server, ServerConfig};
use scaffolding_example_tools::ExampleTools;

struct BuildWorld;

impl Plugin for BuildWorld {
	fn name(&self) -> &str {
		"build_world"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(DIRT, 2), FlatLayer::new(GRASS_BLOCK, 1)];
		let dimension = DimensionType::OVERWORLD;
		let world = ctx.instances.add(Instance::new(dimension, FlatGenerator::new(&dimension, &layers, "minecraft:plains")));
		ctx.events.on(move |_, e: &mut PlayerPreJoin| {
			e.set_instance(world);
			e.game_mode = GameMode::Creative;
		});
	}
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let config = ServerConfig::load_or_create("scaffolding.toml")?;
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;
	// The WorldEdit commands need operator level 2. `operator_by_default` makes each player an
	// operator, for the example.
	Server::builder(config)
		.plugin(BuildWorld)
		.plugin(WorldEditPlugin::new().schematic_dir("schematics"))
		.plugin(ExampleTools::new().operator_by_default())
		.build()
		.run()
		.await
}
