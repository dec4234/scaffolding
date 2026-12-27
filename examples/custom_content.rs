//! Custom content: a custom biome with a pink sky, a custom item with its own model from a
//! required resource pack, server links in the pause menu, and a server brand.
//!
//! Run: `cargo run --example custom_content`, then connect to `localhost` with a 26.3 client.
//! The client asks for the resource pack before the world loads. Accept it: the pack is required,
//! so a player who declines it cannot join.
//!
//! The server zips `examples/custom_content_pack` and hosts it on the pack web server. The example
//! uses port 25580 if `[resource_packs] port` in `scaffolding.toml` is empty. Set
//! `[resource_packs] public_host` to the address of the server for players on other computers.
//!
//! - The biome `example:pink_meadow` (`ctx.registries.register_biome`) has a pink sky, pink fog
//!   and pink grass. The whole world has this biome.
//! - The garden at the spawn (3 x 3 chunks with a few leaves) goes to the map file
//!   `maps/pink_meadow.emap` and comes back from it. The map file keeps the custom biome by its
//!   name, so the file stays correct when the plugins add the custom biomes in another order.
//! - `RegistryDataPlugin` gives the data of the vanilla registry entries, so a client without the
//!   vanilla `minecraft:core` pack can join too. The `registry_data_client` testbed is such a
//!   client. To test the data with a vanilla client, set `[network] send_registry_data = true` in
//!   `scaffolding.toml`.
//! - The item `example:ruby` (`ctx.custom_items`) is an emerald with the model
//!   `example:ruby` of the pack (`assets/example/items/ruby.json`). Each player gets three. A
//!   right click with a ruby is found again with `ctx.on_custom_item_use`.
//! - The pause menu has two links, and the debug screen (F3) shows the brand "Scaffolding custom
//!   content".

use scaffolding::event::{PlayerJoin, PlayerPreJoin, ResourcePackStatus};
use scaffolding::instance::dimension::DimensionType;
use scaffolding::instance::generator::{ChunkGenerator, FlatGenerator, FlatLayer};
use scaffolding::instance::template::InstanceTemplate;
use scaffolding::vanilla::RegistryDataPlugin;
use scaffolding::sandstone::protocol::game::world::block_states::{BEDROCK, DIRT, GRASS_BLOCK, OAK_LEAVES};
use scaffolding::ui::particle::Particle;
use scaffolding::ui::{ParticleEffect, Sound};
use scaffolding::{BlockPos, Chunk, ChunkPos, CustomBiome, CustomItem, GameContext, Instance, LinkLabel, Plugin, Server, ServerConfig, ServerLink, TextColor, TextComponent};
use std::sync::Arc;
use scaffolding_example_tools::ExampleTools;

/// The pack folder of this example.
const PACK_FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/custom_content_pack");
/// The pack web server port if the config has none.
const DEFAULT_PACK_PORT: &str = "25580";
/// The map file of the garden at the spawn.
const GARDEN_MAP: &str = "maps/pink_meadow.emap";

/// Write the garden (3 x 3 chunks of the pink meadow with a few leaves) to its map file, and read
/// it again. The file keeps the biome by its name, `example:pink_meadow`, not by its ID.
fn garden(ctx: &GameContext, generator: &FlatGenerator, dimension: DimensionType) -> anyhow::Result<InstanceTemplate> {
	let chunks = (-1..=1).flat_map(|x| (-1..=1).map(move |z| ChunkPos::new(x, z))).map(|pos| {
		let mut chunk = Chunk::new(pos, &dimension);
		generator.generate(pos, &mut chunk);
		chunk
	});
	let mut template = InstanceTemplate::from_chunks(dimension, chunks)?;
	// A few leaves to show the foliage color of the biome.
	for (x, z) in [(3, 3), (4, 3), (3, 4), (-4, 2), (-4, 3)] {
		template.set_block(BlockPos::new(x, -60, z), OAK_LEAVES);
	}
	template.write_map(GARDEN_MAP, &ctx.registries)?;
	InstanceTemplate::read_map(GARDEN_MAP, dimension, &ctx.registries)
}

struct CustomContent;

impl Plugin for CustomContent {
	fn name(&self) -> &str {
		"custom_content"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		// Registry entries go to the clients in the login, so add them here, before the server
		// accepts players.
		let biome = ctx
			.registries
			.register_biome(
				CustomBiome::new("example:pink_meadow")
					.with_sky_color(0xff7ad9)
					.with_fog_color(0xffc2ec)
					.with_grass_color(0xf27ac8)
					.with_foliage_color(0xd94fa8)
					.with_water_color(0xb84dff),
			)
			.expect("the biome is valid");

		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(DIRT, 2), FlatLayer::new(GRASS_BLOCK, 1)];
		let dimension = DimensionType::OVERWORLD;
		let mut instance = Instance::new(dimension, FlatGenerator::with_biome_id(&dimension, &layers, biome));
		match garden(ctx, &FlatGenerator::with_biome_id(&dimension, &layers, biome), dimension) {
			Ok(template) => {
				let read = template.chunk(ChunkPos::new(0, 0)).and_then(|c| c.biome(0, -60, 0)).and_then(|id| ctx.registries.biome_name(id));
				log::info!("The garden came back from {GARDEN_MAP} with the biome {read:?}");
				instance = instance.with_template(Arc::new(template));
			}
			Err(e) => log::error!("Cannot write and read {GARDEN_MAP}: {e:#}"),
		}
		let world = ctx.instances.add(instance);
		ctx.events.on(move |_, e: &mut PlayerPreJoin| e.set_instance(world));

		// The resource pack: the server zips the folder and hosts it. Each player gets it in the
		// login, and the login waits until the client loaded it.
		match ctx.resource_packs.host_folder(PACK_FOLDER) {
			Ok(pack) => {
				log::info!("The example resource pack is at {}", pack.url);
				ctx.resource_packs.add(pack.required(true).with_prompt(TextComponent::new("This server needs its resource pack for the ruby.").color(TextColor::Gold)));
			}
			Err(e) => log::error!("Cannot host the example resource pack: {e}"),
		}

		// The custom item. Its model is its ID, `example:ruby`, from the pack.
		let ruby = CustomItem::new("example:ruby", "emerald")
			.expect("the item is valid")
			.with_name(TextComponent::new("Ruby").color(TextColor::Red))
			.with_lore([TextComponent::new("Right click to use it").color(TextColor::Gray).italic(false)]);
		ctx.custom_items.register(ruby).expect("one ruby item");
		ctx.on_custom_item_use("example:ruby", |ctx, event| {
			let Some(player) = ctx.players.get(event.player) else { return };
			player.send_action_bar(TextComponent::new("The ruby shines!").color(TextColor::Red));
			player.play_sound(&Sound::new("minecraft:block.amethyst_block.chime"));
			let position = player.eye_position();
			ctx.spawn_particle(event.instance, position, &ParticleEffect::new(Particle::Heart).count(5).offset(0.5, 0.5, 0.5));
		});

		ctx.set_server_links(vec![
			ServerLink::new(LinkLabel::Website, "https://github.com/dec4234/scaffolding"),
			ServerLink::custom(TextComponent::new("Scaffolding examples").color(TextColor::Aqua), "https://github.com/dec4234/scaffolding/tree/master/examples"),
		]);

		ctx.events.on(|_, e: &mut ResourcePackStatus| log::info!("Resource pack {} of a player: {:?}", e.pack, e.status));
		ctx.events.on(|ctx, e: &mut PlayerJoin| {
			let Some(ruby) = ctx.custom_items.get("example:ruby").map(|item| item.create_count(3)) else { return };
			let Some(player) = ctx.players.get_mut(e.player) else { return };
			player.inventory_mut().add_item(ruby);
			player.send_message(TextComponent::new("Welcome to the pink meadow. You got three rubies.").color(TextColor::LightPurple));
		});
	}
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let mut config = ServerConfig::load_or_create("scaffolding.toml")?;
	if config.resource_packs.port.trim().is_empty() {
		config.resource_packs.port = DEFAULT_PACK_PORT.to_string();
	}
	config.server_brand = "Scaffolding custom content".to_string();
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;
	Server::builder(config)
		.plugin(RegistryDataPlugin)
		.plugin(CustomContent)
		.plugin(ExampleTools::new().operator_by_default())
		.build()
		.run()
		.await
}
