//! A vanilla-style server: the three vanilla dimensions, vanilla player data and vanilla
//! commands, the vanilla placement rules (fences connect, doors open, torches hang on walls),
//! flowing water and lava, survival, death and respawn, mobs and combat. All of it comes from the optional
//! `scaffolding-vanilla` crate. The server is in online mode (`scaffolding-online`), so each
//! player must have a Mojang account. It also has skins and `/skin` (`scaffolding-skins`).
//!
//! Run with `cargo run --release --features full --example vanilla`. The world folder is `level-name` in
//! `scaffolding.toml`. The structures (villages, mansions, and others) use the vanilla templates that
//! Scaffolding includes. To use other templates, pass a server jar after `--`. Add your player name
//! to `operators` in `scaffolding.toml` to try `/locate structure #village`.
//!
//! Maps: right click with an empty map to make a vanilla map of the area (`MapsPlugin`). For
//! maps with custom images, see the `wild` example.

use scaffolding::daylight::DaylightCyclePlugin;
use scaffolding::plugin::builtin::LoggingPlugin;
use scaffolding::skins::SkinsPlugin;
use scaffolding::vanilla::worldgen::structure::template::StructureTemplates;
use scaffolding::vanilla::{
	BlocksPlugin, CraftingPlugin, DeathPlugin, FluidPlugin, LevelPlugin, MapsPlugin, MobsPlugin, PvpPlugin, RespawnPlugin, SurvivalPlugin, VanillaCommandsPlugin,
};
use scaffolding::{Server, ServerConfig};
use scaffolding_example_tools::ExampleTools;
use std::path::Path;

#[global_allocator]
static ALLOCATOR: scaffolding::TrackingAllocator = scaffolding::TrackingAllocator::new();

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let config = ServerConfig::load_or_create("scaffolding.toml")?;
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;

	// `LevelPlugin` opens (or makes) the world folder. `VanillaCommandsPlugin` adds the vanilla
	// commands, such as `/tp`, `/gamemode`, `/give`, `/locate`, `/ban`, `/op` and `/whitelist`.
	// `BlocksPlugin` adds the placement rules, and `FluidPlugin` makes water and lava flow.
	// `CraftingPlugin` adds the vanilla recipes, crafting tables, furnaces, stonecutters and
	// smithing tables. `MapsPlugin` adds the vanilla maps and saves them in
	// the world folder, so it comes after `LevelPlugin`.
	//
	// `SurvivalPlugin` adds fall damage, hunger and the damage of the world. `DeathPlugin` adds the
	// death messages and drops the items. `RespawnPlugin` adds beds and respawn anchors.
	// `MobsPlugin` adds the vanilla mobs and natural spawning. `PvpPlugin` adds vanilla combat.
	//
	// `DaylightCyclePlugin` moves the time of day. `LoggingPlugin` logs joins and leaves.
	let level = match std::env::args_os().nth(1) {
		Some(jar) => LevelPlugin::open_with_structure_templates(&config.level_name, StructureTemplates::from_jar(Path::new(&jar))?)?,
		None => LevelPlugin::open(&config.level_name)?,
	};
	Server::builder(config)
		.plugin(level)
		.plugin(VanillaCommandsPlugin::new())
		.plugin(BlocksPlugin)
		.plugin(CraftingPlugin)
		.plugin(FluidPlugin)
		.plugin(MapsPlugin)
		.plugin(SurvivalPlugin::new())
		.plugin(DeathPlugin::new())
		.plugin(RespawnPlugin)
		.plugin(MobsPlugin::new())
		.plugin(PvpPlugin::default())
		.plugin(SkinsPlugin::new())
		.plugin(DaylightCyclePlugin::new())
		.plugin(LoggingPlugin)
		.plugin(ExampleTools::new().operator_by_default())
		.build()
		.run()
		.await
}
