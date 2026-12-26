//! A lobby with `scaffolding-lobby` and two backend servers, in one process.
//!
//! The lobby has:
//! - a server menu (the compass, or `/servers`) with the live player count of each backend,
//! - an NPC for each backend: a click sends you there, and the name tag shows the live count,
//! - a hologram with the players in the lobby and on the whole network,
//! - protected hotbar items (you cannot drop or move them), no block changes, no damage and no
//!   hunger,
//! - a parkour course with a checkpoint and a timer (the feather takes you to the start). A fall
//!   below Y 40 puts you back at the spawn, or at your last checkpoint.
//!
//! The lobby plugin has no parkour. The course is in `parkour.rs` of this example, and uses the
//! events of the lobby plugin (`LobbyFall`, `LobbyExit`, `LobbyItemUse`).
//!
//! The backends are "Arena" (adventure mode) and "Creative" (creative mode). Each has an NPC and
//! `/hub` to go back to the lobby. They accept transfers; the lobby pings them each 5 seconds.
//!
//! Run: `cargo run --example lobby`, then connect to `localhost` with a 26.3 client. The lobby
//! uses the port of `scaffolding.toml` (25565 by default), and the backends use the next two
//! ports. If the clients connect from another computer, give the host of this computer:
//! `cargo run --example lobby -- --host 192.168.1.20`.
//!
//! The console of the process reads commands for one of the three servers only, so type
//! commands in the game.

use scaffolding::command::literal;
use scaffolding::event::{PlayerJoin, PlayerPreJoin};
use scaffolding::instance::dimension::DimensionType;
use scaffolding::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding::instance::template::InstanceTemplate;
use scaffolding::lobby::events::LobbyItemUse;
use scaffolding::lobby::{self, BackendServer, HotbarAction, HotbarItem, Lobby, LobbyPlugin};
use scaffolding::player::gamemode::GameMode;
use scaffolding::sandstone::protocol::game::world::block_states::{BEDROCK, DIRT, GOLD_BLOCK, GRASS_BLOCK, LIGHT_WEIGHTED_PRESSURE_PLATE, PRISMARINE_BRICKS, SEA_LANTERN, SMOOTH_QUARTZ, SMOOTH_STONE};
use scaffolding::{BlockPos, GameContext, Instance, ItemStack, NpcLook, PlayerNpc, Plugin, Server, ServerConfig, TextColor, TextComponent, Vec3};
use scaffolding_example_tools::ExampleTools;
use std::sync::Arc;

mod parkour;
use parkour::Parkour;

/// The Y of the floor of the lobby. Players stand at Y 64.
const FLOOR: i32 = 63;
const SPAWN: Vec3 = Vec3 {
	x: 0.5,
	y: 64.0,
	z: 0.5,
};

/// The address that clients use for the lobby and the backends.
#[derive(Clone)]
struct Network {
	host: String,
	lobby_port: u16,
	arena_port: u16,
	creative_port: u16,
}

/// The parkour blocks after the start: (x, y, z) of the top block of each jump.
const JUMPS: [(i32, i32, i32); 9] = [(13, 63, 1), (15, 64, 1), (17, 64, -1), (20, 65, 0), (22, 66, 1), (24, 67, 0), (26, 67, -2), (28, 68, -1), (30, 68, 0)];
/// The index in `JUMPS` of the checkpoint and of the finish.
const CHECKPOINT: usize = 3;
const FINISH: usize = 8;
const PARKOUR_START: BlockPos = BlockPos {
	x: 11,
	y: 64,
	z: 0,
};

fn plate_on(top: (i32, i32, i32)) -> BlockPos {
	BlockPos::new(top.0, top.1 + 1, top.2)
}

/// The lobby world: a round platform of quartz with a ring of sea lanterns, two pads for the
/// NPCs, and the parkour course to the east. Under it is the void.
fn lobby_world() -> InstanceTemplate {
	let mut template = InstanceTemplate::new(DimensionType::OVERWORLD);
	for x in -10..=10 {
		for z in -10..=10 {
			let d = x * x + z * z;
			if d <= 100 {
				let block = if (81..=100).contains(&d) {
					SEA_LANTERN
				} else {
					SMOOTH_QUARTZ
				};
				template.set_block(BlockPos::new(x, FLOOR, z), block);
			}
		}
	}
	for x in [-5, 4] {
		for dx in 0..2 {
			for dz in 7..9 {
				template.set_block(BlockPos::new(x + dx, FLOOR, dz), PRISMARINE_BRICKS);
			}
		}
	}
	// The parkour: the start plate on a gold block at the edge, then the jumps.
	template.set_block(BlockPos::new(PARKOUR_START.x, FLOOR, PARKOUR_START.z), GOLD_BLOCK);
	template.set_block(PARKOUR_START, LIGHT_WEIGHTED_PRESSURE_PLATE);
	for (i, &(x, y, z)) in JUMPS.iter().enumerate() {
		let special = i == CHECKPOINT || i == FINISH;
		template.set_block(
			BlockPos::new(x, y, z),
			if special {
				GOLD_BLOCK
			} else {
				SMOOTH_STONE
			},
		);
		if special {
			template.set_block(plate_on((x, y, z)), LIGHT_WEIGHTED_PRESSURE_PLATE);
		}
	}
	template
}

fn item(name: &str) -> ItemStack {
	ItemStack::of(name).unwrap_or_else(|| panic!("{name} is a vanilla item"))
}

struct LobbyServer;

impl Plugin for LobbyServer {
	fn name(&self) -> &str {
		"lobby_example"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let world = ctx.instances.add(Instance::from_template(Arc::new(lobby_world())).with_name("lobby"));
		ctx.events.on(move |_, e: &mut PlayerPreJoin| e.set_instance(world));

		let parkour_item = item("feather").with_name(TextComponent::new("Parkour").color(TextColor::Gold).italic(false));
		// The bed fires an event (not `HotbarAction::Spawn`), so the example can stop the parkour
		// run before the teleport.
		let spawn_item = item("red_bed").with_name(TextComponent::new("Back to Spawn").color(TextColor::Yellow).italic(false));
		let settings = Lobby::new()
			.spawn(SPAWN, 0.0, 0.0)
			.void_level(Some(40.0))
			.hotbar(HotbarItem::server_menu(0))
			.hotbar(HotbarItem::new(4, parkour_item, HotbarAction::Event("parkour".into())))
			.hotbar(HotbarItem::new(8, spawn_item, HotbarAction::Event("spawn".into())));
		lobby::add_lobby(ctx, world, settings);
		let course = Parkour::new("Lantern Run", PARKOUR_START, plate_on(JUMPS[FINISH])).checkpoint(plate_on(JUMPS[CHECKPOINT]));
		parkour::install(ctx, world, course);

		// An NPC for each backend, on its pad, that faces the spawn.
		for (id, x) in [("arena", -4.0), ("creative", 5.0)] {
			let npc = PlayerNpc::new(id, Vec3::new(x, 64.0, 8.0)).rotation(180.0, 0.0).look(NpcLook::EachViewer(10.0));
			lobby::spawn_server_npc(ctx, world, npc, id);
		}
		// The counts of the lobby and of the network, above the spawn.
		lobby::spawn_hologram(ctx, world, Vec3::new(0.5, 67.0, 4.5), move |ctx| {
			let here = lobby::lobby_players(ctx, world);
			let network = here as i32 + lobby::total_players(ctx);
			TextComponent::new("Scaffolding Network")
				.color(TextColor::Gold)
				.bold(true)
				.append(TextComponent::new(format!("\n{here} in the lobby, {network} online")).color(TextColor::White).bold(false))
		});
		lobby::spawn_hologram(ctx, world, Vec3::new(11.5, 66.0, 0.5), |_| {
			TextComponent::new("Parkour\nStep on the plate to start").color(TextColor::Yellow)
		});

		ctx.events.on(move |ctx, e: &mut LobbyItemUse| match e.id.as_str() {
			"parkour" => {
				parkour::cancel_run(ctx, e.player);
				if let Some(p) = ctx.players.get_mut(e.player) {
					p.teleport(Vec3::new(PARKOUR_START.x as f64 - 1.5, 64.0, 0.5), -90.0, 0.0);
				}
			}
			"spawn" => {
				parkour::cancel_run(ctx, e.player);
				lobby::teleport_to_spawn(ctx, e.player);
			}
			_ => {}
		});
		ctx.events.on(|ctx, e: &mut PlayerJoin| {
			if let Some(p) = ctx.players.get(e.player) {
				p.send_message(TextComponent::new("Welcome! Use the compass or click an NPC to join a server.").color(TextColor::Aqua));
			}
		});
		ctx.commands.register(literal("servers").executes(|ctx, cmd| {
			lobby::open_server_menu(ctx, cmd.player()?);
			Ok(())
		}));
	}
}

/// A backend: a flat world with an NPC and `/hub` that go back to the lobby.
struct Backend {
	name: &'static str,
	game_mode: GameMode,
	top: i32,
	network: Network,
}

impl Plugin for Backend {
	fn name(&self) -> &str {
		"backend_example"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let dimension = DimensionType::OVERWORLD;
		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(DIRT, 2), FlatLayer::new(self.top, 1)];
		let world = ctx.instances.add(Instance::new(dimension, FlatGenerator::new(&dimension, &layers, "minecraft:plains")));
		let mode = self.game_mode;
		ctx.events.on(move |_, e: &mut PlayerPreJoin| {
			e.set_instance(world);
			e.game_mode = mode;
		});
		let name = self.name;
		ctx.events.on(move |ctx, e: &mut PlayerJoin| {
			if let Some(p) = ctx.players.get(e.player) {
				p.send_message(TextComponent::new(format!("Welcome to {name}! Use /hub or the NPC to go back to the lobby.")).color(TextColor::Green));
			}
		});
		let spawn = ctx.instances.get(world).map(|i| i.spawn.position()).unwrap_or(Vec3::new(0.5, 0.0, 0.5));
		let (host, port) = (self.network.host.clone(), self.network.lobby_port);
		let back = (host.clone(), port);
		PlayerNpc::new("§eBack to Lobby", Vec3::new(spawn.x + 3.0, spawn.y, spawn.z + 3.0))
			.on_click(move |ctx, click| {
				if let Some(p) = ctx.players.get(click.player) {
					p.send_to_server(back.0.clone(), back.1);
				}
			})
			.spawn(ctx, world);
		ctx.commands.register(literal("hub").executes(move |ctx, cmd| {
			let p = ctx.players.get(cmd.player()?).ok_or("You are not online")?;
			p.send_message(TextComponent::new("Sending you to the lobby...").color(TextColor::Green));
			p.send_to_server(host.clone(), port);
			Ok(())
		}));
	}
}

/// The config of a backend: the config of the lobby on another port, with transfers on and the
/// web servers and remote consoles off (their ports are taken by the lobby).
fn backend_config(lobby: &ServerConfig, port: u16, motd: &str) -> ServerConfig {
	let mut config = lobby.clone();
	let host = lobby.bind_address.rsplit_once(':').map_or("0.0.0.0", |(h, _)| h);
	config.bind_address = format!("{host}:{port}");
	config.motd = motd.to_string();
	config.accepts_transfers = true;
	config.rcon.enabled = false;
	config.query.enabled = false;
	config.timings.port = String::new();
	config.resource_packs.port = String::new();
	config
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let mut config = ServerConfig::load_or_create("scaffolding.toml")?;
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;
	// Players come back from the backends with a transfer.
	config.accepts_transfers = true;
	let args: Vec<String> = std::env::args().collect();
	let host = args
		.iter()
		.position(|a| a == "--host")
		.and_then(|i| args.get(i + 1))
		.cloned()
		.unwrap_or_else(|| "localhost".to_string());
	let lobby_port: u16 = config.bind_address.rsplit_once(':').and_then(|(_, p)| p.parse().ok()).unwrap_or(25565);
	let network = Network {
		host: host.clone(),
		lobby_port,
		arena_port: lobby_port + 1,
		creative_port: lobby_port + 2,
	};

	let arena_config = backend_config(&config, network.arena_port, "Arena");
	let creative_config = backend_config(&config, network.creative_port, "Creative");
	let lobby_plugin = LobbyPlugin::new()
		.server(
			BackendServer::new("arena", "Arena", host.as_str(), network.arena_port)
				.ping_address(format!("127.0.0.1:{}", network.arena_port))
				.icon("iron_sword")
				.description(["An adventure mode world"]),
		)
		.server(
			BackendServer::new("creative", "Creative", host.as_str(), network.creative_port)
				.ping_address(format!("127.0.0.1:{}", network.creative_port))
				.icon("grass_block")
				.description(["Build what you want"]),
		);

	let lobby = Server::builder(config)
		.plugin(lobby_plugin)
		.plugin(LobbyServer)
		.plugin(ExampleTools::new().operator_by_default())
		.build();
	let arena = Server::builder(arena_config)
		.plugin(Backend {
			name: "Arena",
			game_mode: GameMode::Adventure,
			top: SMOOTH_STONE,
			network: network.clone(),
		})
		.plugin(ExampleTools::new().operator_by_default())
		.build();
	let creative = Server::builder(creative_config)
		.plugin(Backend {
			name: "Creative",
			game_mode: GameMode::Creative,
			top: GRASS_BLOCK,
			network,
		})
		.plugin(ExampleTools::new().operator_by_default())
		.build();
	tokio::try_join!(lobby.run(), arena.run(), creative.run())?;
	Ok(())
}
