//! A team minigame with `scaffolding-minigame`: queues, matchmaking, countdowns, teams, kits,
//! spectators after death, and arenas that reset after each match.
//!
//! "Team Brawl" has two arenas ("Islands" and "Ring"). A match has two teams (Red and Blue) of
//! up to two players. The last team alive wins, or the team with the most players alive after
//! 3 minutes. A fall into the void kills. Each arena can have three instances at the same time,
//! so up to six matches run at once. After a match, the players go back to the lobby, and the
//! arena gets its blocks back for the next match.
//!
//! Run: `cargo run --example minigame`, then in the game:
//! - `/play`: join the queue. Matchmaking puts you in a match that waits for players. A match
//!   starts with two players; the countdown is shorter when the match is full.
//! - While you wait: right-click the chest to select a kit (Fighter, Archer or Builder), or the
//!   red bed to leave. `/kit` also opens the kit menu.
//! - In a match: the chat goes to your team. Start a message with `!` to send it to all players
//!   of the match. When you die, you spectate the players that are alive.
//! - `/leave`: leave the queue or the match.
//! - `/matches`: show the matches, their arenas, states and players.
//! - `/match start <number>`: start the countdown of a match with fewer players (for tests).
//! - `/match end <number>`: end a match with no winner.
//! - `/spectate <number>`: watch a match. Use the red bed to go back to the lobby.
//! - `/stats [player]`: show the stats of an online player: matches, wins, losses, draws, kills
//!   and deaths.
//! - `/top`: show the five players with the most wins, from the storage.
//!
//! `StoragePlugin` keeps the stats in `minigame_storage.db`, so they stay after a restart. The
//! minigame plugin saves them with no storage code of its own.
//!
//! Bots fill the matches (`scaffolding-bots`): when you wait 10 seconds in a match that has not
//! started, bots join it one by one until the match has the players that it needs. The bots
//! choose kits, fight the other team, and leave when the match is over. When a player joins
//! the queue and the waiting matches are full, a bot gives its place to the player.
//! `/botfill brawl <count>` sends bots to the queue at once, and `/bot list` shows them.
//!
//! To see three matches at once, join with six or more players, or start the server with
//! `-- --auto-queue` (each player joins the queue when it joins the server) and connect test
//! clients: `cargo run --release -p scaffolding-testbeds --bin bot_swarm -- --bots 12 --duration 0`.
//! The test clients do not fight, so their matches end at the time limit.

use scaffolding::bots::BotsPlugin;
use scaffolding::bots::minigame::{Fill, MinigameBots};
use scaffolding::command::{ArgumentType, CommandResult, argument, literal};
use scaffolding::event::{PlayerJoin, PlayerPreJoin, ServerTick};
use scaffolding::instance::dimension::DimensionType;
use scaffolding::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding::instance::template::InstanceTemplate;
use scaffolding::minigame::events::{ArenaReset, MatchEnd, MatchStateChange, PlayerLeaveMatch};
use scaffolding::minigame::{self, ArenaTemplate, GameStats, Kit, MatchState, Minigame, MinigamePlugin, MinigameStats, Spawn, TeamSpec};
use scaffolding::player::gamemode::GameMode;
use scaffolding::sandstone::protocol::game::world::block_states::{BEDROCK, BLUE_CONCRETE, GLOWSTONE, GRASS_BLOCK, OAK_PLANKS, POLISHED_ANDESITE, QUARTZ_BLOCK, RED_CONCRETE, SMOOTH_STONE, STONE_BRICKS};
use scaffolding::spectator::SpectatorPlugin;
use scaffolding::storage::{self, PlayerDataLoaded, StoragePlugin};
use scaffolding::vanilla::{PvpPlugin, SurvivalPlugin};
use scaffolding::{BlockPos, ClickEvent, GameContext, Instance, ItemStack, Plugin, Server, ServerConfig, TextColor, TextComponent};
use scaffolding_example_tools::ExampleTools;
use std::sync::Arc;

const GAME: &str = "brawl";
/// The Y of the top blocks of the arenas.
const FLOOR: i32 = 64;

fn item(name: &str) -> ItemStack {
	ItemStack::of(name).unwrap_or_else(|| panic!("{name} is a vanilla item"))
}

/// Two islands with a bridge of planks between them.
fn islands() -> InstanceTemplate {
	let mut template = InstanceTemplate::new(DimensionType::OVERWORLD);
	for (center, block) in [(-14, RED_CONCRETE), (14, BLUE_CONCRETE)] {
		for x in -5..=5 {
			for z in -5..=5 {
				if x * x + z * z <= 26 {
					template.set_block(BlockPos::new(center + x, FLOOR, z), block);
					template.set_block(BlockPos::new(center + x, FLOOR - 1, z), STONE_BRICKS);
				}
			}
		}
	}
	for x in -9..=9 {
		template.set_block(BlockPos::new(x, FLOOR, 0), OAK_PLANKS);
	}
	// The waiting platform, high above the islands.
	waiting_platform(&mut template);
	template
}

/// A round platform with a ring of glowstone.
fn ring() -> InstanceTemplate {
	let mut template = InstanceTemplate::new(DimensionType::OVERWORLD);
	for x in -12..=12 {
		for z in -12..=12 {
			let d = x * x + z * z;
			if d <= 144 {
				let block = if (100..=121).contains(&d) { GLOWSTONE } else { SMOOTH_STONE };
				template.set_block(BlockPos::new(x, FLOOR, z), block);
			}
		}
	}
	waiting_platform(&mut template);
	template
}

/// The Y of the waiting platforms.
const WAITING: i32 = FLOOR + 30;

fn waiting_platform(template: &mut InstanceTemplate) {
	for x in -4..=4 {
		for z in -4..=4 {
			template.set_block(BlockPos::new(x, WAITING, z), if x.abs() == 4 || z.abs() == 4 { QUARTZ_BLOCK } else { POLISHED_ANDESITE });
		}
	}
}

fn arena(name: &str, template: InstanceTemplate, red: [Spawn; 2], blue: [Spawn; 2]) -> ArenaTemplate {
	let [r1, r2] = red;
	let [b1, b2] = blue;
	ArenaTemplate::new(name, Arc::new(template))
		.waiting_spawn(Spawn::at(0.5, f64::from(WAITING + 1), 0.5))
		.team(TeamSpec::new("red", "Red", TextColor::Red).spawn(r1).spawn(r2))
		.team(TeamSpec::new("blue", "Blue", TextColor::Blue).spawn(b1).spawn(b2))
		.team_size(2)
		.min_players(2)
		.void_level(f64::from(FLOOR - 20))
		.max_instances(3)
		.preload(1)
}

fn brawl() -> Minigame {
	let y = f64::from(FLOOR + 1);
	let islands = arena(
		"Islands",
		islands(),
		[Spawn::at(-14.5, y, -1.5).facing(-90.0, 0.0), Spawn::at(-14.5, y, 2.5).facing(-90.0, 0.0)],
		[Spawn::at(15.5, y, -1.5).facing(90.0, 0.0), Spawn::at(15.5, y, 2.5).facing(90.0, 0.0)],
	);
	let ring = arena(
		"Ring",
		ring(),
		[Spawn::at(-7.5, y, -1.5).facing(-90.0, 0.0), Spawn::at(-7.5, y, 2.5).facing(-90.0, 0.0)],
		[Spawn::at(8.5, y, -1.5).facing(90.0, 0.0), Spawn::at(8.5, y, 2.5).facing(90.0, 0.0)],
	);
	let fighter = Kit::new("fighter", "Fighter", item("stone_sword"))
		.description(["A stone sword and leather armor"])
		.hotbar(0, item("stone_sword"))
		.hotbar(1, item("golden_apple").with_count(2))
		.chestplate(item("leather_chestplate"))
		.leggings(item("leather_leggings"));
	let archer = Kit::new("archer", "Archer", item("bow"))
		.description(["A bow, arrows and a wooden sword"])
		.hotbar(0, item("bow"))
		.hotbar(1, item("wooden_sword"))
		.hotbar(2, item("arrow").with_count(24))
		.helmet(item("leather_helmet"));
	let builder = Kit::new("builder", "Builder", item("oak_planks"))
		.description(["Planks to build bridges, and shears"])
		.hotbar(0, item("wooden_sword"))
		.hotbar(1, item("oak_planks").with_count(64))
		.hotbar(2, item("shears"))
		.boots(item("leather_boots"));
	Minigame::new(GAME, "Team Brawl").arena(islands).arena(ring).kit(fighter).kit(archer).kit(builder).countdown_secs(15).full_countdown_secs(5).time_limit_secs(180).end_delay_secs(6)
}

fn list_matches(ctx: &GameContext) -> Vec<String> {
	let mut lines: Vec<(u32, String)> = minigame::matches(ctx)
		.into_iter()
		.map(|m| {
			let names: Vec<String> = m.players().iter().filter_map(|p| ctx.players.get(*p)).map(|p| p.name.clone()).collect();
			(m.number(), format!("#{} {} ({}): {} [{}]", m.number(), m.arena(), m.state(), names.len(), names.join(", ")))
		})
		.collect();
	lines.sort();
	let queued = minigame::queue(ctx, GAME).len();
	let mut lines: Vec<String> = lines.into_iter().map(|(_, line)| line).collect();
	lines.push(format!("{queued} player(s) in the queue"));
	lines
}

fn by_number(ctx: &GameContext, cmd: &scaffolding::CommandContext) -> Result<minigame::MatchId, scaffolding::CommandError> {
	let number = cmd.args.integer("number").ok_or("Name a match number")?;
	minigame::match_by_number(ctx, number as u32).ok_or_else(|| format!("There is no match #{number}").into())
}

fn stats_line(name: &str, s: GameStats) -> String {
	format!("{name}: {} played, {} wins, {} losses, {} draws, {} kills, {} deaths", s.played, s.wins, s.losses, s.draws, s.kills, s.deaths)
}

fn play_button() -> TextComponent {
	TextComponent::new("[Click to play Team Brawl]").color(TextColor::Green).bold(true).click(ClickEvent::run_command("/play")).hover("Join the queue")
}

struct Lobby {
	auto_queue: bool,
}

impl Plugin for Lobby {
	fn name(&self) -> &str {
		"minigame_lobby"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(GRASS_BLOCK, 3)];
		let lobby = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, FlatGenerator::new(&DimensionType::OVERWORLD, &layers, "minecraft:plains")).with_name("lobby"));
		let spawn = ctx.instances.get(lobby).map_or(Spawn::at(0.5, -60.0, 0.5), |i| Spawn::new(i.spawn.position()));
		minigame::set_lobby(ctx, lobby, spawn);

		let auto_queue = self.auto_queue;
		ctx.events.on(move |_, e: &mut PlayerPreJoin| {
			e.set_instance(lobby);
			e.game_mode = GameMode::Adventure;
		});
		ctx.events.on(move |ctx, e: &mut PlayerJoin| {
			// `MinigameBots` sends its bots to the queue itself.
			if scaffolding::bots::is_bot(ctx, e.player) {
				return;
			}
			if auto_queue {
				let _ = minigame::join_queue(ctx, e.player, GAME);
			} else if let Some(p) = ctx.players.get(e.player) {
				p.send_message(TextComponent::new("Welcome! ").color(TextColor::Gold).append(play_button()));
			}
		});
		// The stored stats are on the player after this event.
		ctx.events.on(|ctx, e: &mut PlayerDataLoaded| {
			let wins = minigame::stats(ctx, e.player).map_or(0, |s| s.game(GAME).wins);
			if let Some(p) = ctx.players.get(e.player)
				&& wins > 0
			{
				p.send_message(TextComponent::new(format!("Welcome back! You have {wins} wins.")).color(TextColor::Gold));
			}
		});
		ctx.events.on(|ctx, e: &mut PlayerLeaveMatch| {
			if let Some(p) = ctx.players.get(e.player) {
				p.send_message(TextComponent::new("You are back in the lobby. ").color(TextColor::Gray).append(play_button()));
			}
		});
		// The game listens to the events of the plugin.
		ctx.events.on(|_, e: &mut MatchStateChange| {
			if e.to == MatchState::Running {
				log::info!("Match {:?} started", e.match_id);
			}
		});
		ctx.events.on(|_, e: &mut MatchEnd| {
			log::info!("Match {:?} ended, winner: {}", e.match_id, e.winner.as_deref().unwrap_or("none"));
		});
		ctx.events.on(|_, e: &mut ArenaReset| {
			log::info!("Arena {} reset: {} blocks changed back", e.arena, e.changed_blocks);
		});
		// No hunger in the lobby.
		ctx.events.on(move |ctx, _: &mut ServerTick| {
			if ctx.tick.is_multiple_of(20) {
				for p in ctx.players.iter_mut().map(|(_, p)| p).filter(|p| p.instance() == lobby) {
					p.set_food(20);
				}
			}
		});

		ctx.commands.register(literal("play").executes(|ctx, cmd| -> CommandResult { Ok(minigame::join_queue(ctx, cmd.player()?, GAME)?) }));
		ctx.commands.register(literal("leave").executes(|ctx, cmd| -> CommandResult { Ok(minigame::leave(ctx, cmd.player()?)?) }));
		ctx.commands.register(literal("kit").executes(|ctx, cmd| -> CommandResult { Ok(minigame::open_kit_menu(ctx, cmd.player()?)?) }));
		ctx.commands.register(literal("matches").executes(|ctx, cmd| {
			for line in list_matches(ctx) {
				cmd.reply(ctx, line);
			}
			Ok(())
		}));
		let number = || argument("number", ArgumentType::integer_range(1, i32::MAX));
		ctx.commands.register(
			literal("match")
				.permission(2)
				.then(literal("start").then(number().executes(|ctx, cmd| {
					let id = by_number(ctx, cmd)?;
					minigame::force_start(ctx, id)?;
					cmd.reply(ctx, "The countdown started");
					Ok(())
				})))
				.then(literal("end").then(number().executes(|ctx, cmd| {
					let id = by_number(ctx, cmd)?;
					minigame::end_match(ctx, id, None)?;
					Ok(())
				}))),
		);
		ctx.commands.register(literal("stats").executes(|ctx, cmd| {
			let player = cmd.player()?;
			let name = ctx.players.get(player).map(|p| p.name.clone()).unwrap_or_default();
			let stats = minigame::stats(ctx, player).map(|s| s.game(GAME)).unwrap_or_default();
			cmd.reply(ctx, stats_line(&name, stats));
			Ok(())
		}).then(argument("player", ArgumentType::Player).executes(|ctx, cmd| {
			let player = cmd.args.player("player").ok_or("Name an online player")?;
			let name = ctx.players.get(player).map(|p| p.name.clone()).unwrap_or_default();
			let stats = minigame::stats(ctx, player).map(|s| s.game(GAME)).unwrap_or_default();
			cmd.reply(ctx, stats_line(&name, stats));
			Ok(())
		})));
		// The leaderboard reads the stored stats of all players off the game loop. The stats of
		// online players are saved when they leave, so save them first.
		ctx.commands.register(literal("top").executes(|ctx, cmd| {
			storage::save_players(ctx);
			let sender = cmd.sender;
			storage::load_all::<MinigameStats>(ctx, move |ctx, result| {
				let lines = match result {
					Ok(mut all) => {
						all.sort_by_key(|(_, s)| std::cmp::Reverse(s.game(GAME).wins));
						let mut lines = vec!["Most wins:".to_string()];
						lines.extend(all.iter().take(5).enumerate().map(|(i, (_, s))| format!("{}. {}: {} wins", i + 1, s.name, s.game(GAME).wins)));
						lines
					}
					Err(e) => vec![format!("Cannot read the stats: {e:#}")],
				};
				for line in lines {
					ctx.send_to(sender, line);
				}
			});
			Ok(())
		}));
		ctx.commands.register(literal("spectate").then(number().executes(|ctx, cmd| {
			let id = by_number(ctx, cmd)?;
			Ok(minigame::spectate(ctx, cmd.player()?, id)?)
		})));
	}
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let config = ServerConfig::load_or_create("scaffolding.toml")?;
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;
	let auto_queue = std::env::args().any(|a| a == "--auto-queue");
	// `StoragePlugin` comes first, so it stops last and saves the stats of all plugins.
	// `SpectatorPlugin` comes before `MinigamePlugin`. `PvpPlugin` adds vanilla combat and bows,
	// and `SurvivalPlugin` adds fall damage, hunger and the drops of broken blocks.
	Server::builder(config)
		.plugin(StoragePlugin::new().path("minigame_storage.db"))
		.plugin(SpectatorPlugin::new())
		.plugin(MinigamePlugin::new().game(brawl()))
		.plugin(BotsPlugin::new())
		.plugin(MinigameBots::new().wait_secs(10).fill(Fill::Needed).skill(0.3, 0.8))
		.plugin(Lobby {
			auto_queue,
		})
		.plugin(SurvivalPlugin::new())
		.plugin(PvpPlugin::default())
		.plugin(ExampleTools::new().operator_by_default())
		.build()
		.run()
		.await
}
