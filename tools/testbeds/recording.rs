//! A server that records the packets of each session, for repeatable test scenarios with the
//! `replay_client` headless client.
//!
//! Usage: `cargo run -p scaffolding-testbeds --bin recording`, then connect to `127.0.0.1:25565`.
//! The server sets `[recording] mode = "world"`, so it writes one file for each session to
//! `recordings/` (the player name, the time and the connection number).
//!
//! 1. Join with a client and play a scenario: walk, fly, place and break blocks, punch the NPC,
//!    and run `/where` (the reply has your block position, so it shows if a replay moves the
//!    same way). Quit to close the recording.
//! 2. Restart this server, so the world is the same as at the start of the scenario.
//! 3. Run the scenario again without a client:
//!    `cargo run -p scaffolding-testbeds --bin replay_client -- recordings/<file>.screc`.
//!    The client logs in with the recorded name, sends the recorded packets at their recorded
//!    times, and compares what the server sends with the recording. It prints `PASS` or the
//!    differences and exits with an error.
//!
//! To read a recording as text: `cargo run -p scaffolding-testbeds --bin replay_client -- dump
//! recordings/<file>.screc`.
use scaffolding::command::literal;
use scaffolding::event::PlayerPreJoin;
use scaffolding::instance::dimension::DimensionType;
use scaffolding::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding::player::gamemode::GameMode;
use scaffolding::sandstone::protocol::game::world::block_states::{BEDROCK, GRASS_BLOCK, STONE};
use scaffolding::{GameContext, Instance, NpcLook, PlayerNpc, Plugin, RecordingMode, Server, ServerConfig, Vec3};
use scaffolding_example_tools::ExampleTools;

/// The spawn point. It is fixed, so each run of a scenario starts at the same place.
const SPAWN: Vec3 = Vec3 {
	x: 0.5,
	y: -60.0,
	z: 0.5,
};

struct Scenario;

impl Plugin for Scenario {
	fn name(&self) -> &str {
		"recording-testbed"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let dimension = DimensionType::OVERWORLD;
		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(STONE, 2), FlatLayer::new(GRASS_BLOCK, 1)];
		let world = ctx.instances.add(Instance::new(dimension, FlatGenerator::new(&dimension, &layers, "minecraft:plains")));
		PlayerNpc::new("Guide", Vec3::new(4.5, SPAWN.y, 4.5)).look(NpcLook::NearestPlayer(16.0)).spawn(ctx, world);

		ctx.events.on(move |_, e: &mut PlayerPreJoin| {
			e.set_instance(world);
			e.position = Some(SPAWN);
			e.rotation = Some((0.0, 0.0));
			e.game_mode = GameMode::Creative;
		});
		ctx.commands.register(literal("where").executes(|ctx, cmd| {
			let p = ctx.players.get(cmd.player()?).ok_or("You are not online")?;
			let position = p.location().position;
			let text = format!("{} is at {}, {}, {}", p.name, position.x.floor(), position.y.floor(), position.z.floor());
			cmd.reply(ctx, text);
			Ok(())
		}));
	}
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let mut config = ServerConfig::load_or_create("scaffolding.toml")?;
	config.recording.mode = RecordingMode::World;
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;
	Server::builder(config).plugin(Scenario).plugin(ExampleTools::new().operator_by_default()).build().run().await
}
