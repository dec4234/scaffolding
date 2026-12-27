//! `MinigameBots`: bots fill the matches of `scaffolding-minigame`, give their places to players,
//! and fight the other team.
#![cfg(feature = "minigame")]

use scaffolding_bots::BotsPlugin;
use scaffolding_bots::minigame::{Fill, MinigameBots};
use scaffolding_core::event::{EntityDamage, PlayerPreJoin};
use scaffolding_core::instance::block::BlockPos;
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::instance::generator::VoidGenerator;
use scaffolding_core::instance::template::InstanceTemplate;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::plugin::Plugin;
use scaffolding_core::sandstone::protocol::game::world::block_states::STONE;
use scaffolding_core::testing;
use scaffolding_core::{EntityRef, GameContext, Instance, ItemStack, PlayerId, TextColor, Vec3};
use scaffolding_minigame::{ArenaTemplate, Kit, MatchState, Minigame, MinigamePlugin, Spawn, TeamSpec};
use scaffolding_vanilla::PvpPlugin;
use std::sync::{Arc, Mutex};

/// A game of two teams. The countdown starts with 2 players and takes `countdown` seconds.
fn game(team_size: usize, countdown: u32) -> Minigame {
	let mut template = InstanceTemplate::new(DimensionType::OVERWORLD);
	for x in -12..=12 {
		for z in -12..=12 {
			template.set_block(BlockPos::new(x, 63, z), STONE);
		}
	}
	let arena = ArenaTemplate::new("Platform", Arc::new(template))
		.waiting_spawn(Spawn::at(0.5, 64.0, 0.5))
		.team(TeamSpec::new("red", "Red", TextColor::Red).spawn(Spawn::at(-4.5, 64.0, 0.5)).spawn(Spawn::at(-4.5, 64.0, 2.5)))
		.team(TeamSpec::new("blue", "Blue", TextColor::Blue).spawn(Spawn::at(4.5, 64.0, 0.5)).spawn(Spawn::at(4.5, 64.0, 2.5)))
		.team_size(team_size)
		.min_players(2)
		.void_level(40.0)
		.max_instances(2);
	let sword = Kit::new("sword", "Sword", ItemStack::of("iron_sword").unwrap()).hotbar(0, ItemStack::of("iron_sword").unwrap());
	let axe = Kit::new("axe", "Axe", ItemStack::of("iron_axe").unwrap()).hotbar(0, ItemStack::of("iron_axe").unwrap());
	Minigame::new("brawl", "Brawl")
		.arena(arena)
		.kit(sword)
		.kit(axe)
		.countdown_secs(countdown)
		.full_countdown_secs(countdown.min(1))
		.end_delay_secs(1)
		.time_limit_secs(120)
}

fn server(game: Minigame, mut bots: MinigameBots) -> GameContext {
	let mut ctx = testing::context();
	scaffolding_spectator::SpectatorPlugin::new().on_enable(&mut ctx);
	MinigamePlugin::new().game(game).on_enable(&mut ctx);
	PvpPlugin::default().on_enable(&mut ctx);
	BotsPlugin::new().on_enable(&mut ctx);
	bots.on_enable(&mut ctx);
	let lobby = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, VoidGenerator));
	scaffolding_minigame::set_lobby(&mut ctx, lobby, Spawn::at(0.5, 100.0, 0.5));
	// New players (and bots) join in the lobby.
	ctx.events.on(move |_, e: &mut PlayerPreJoin| {
		e.instance = Some(lobby);
		e.position = Some(Vec3::new(0.5, 100.0, 0.5));
		e.game_mode = GameMode::Adventure;
	});
	ctx
}

fn human(ctx: &mut GameContext, name: &str) -> PlayerId {
	let lobby = ctx.instances.iter().map(|(id, _)| id).last().unwrap();
	testing::add_player(ctx, name, lobby, Vec3::new(0.5, 100.0, 0.5), GameMode::Adventure).0
}

fn run(ctx: &mut GameContext, ticks: u32) {
	for _ in 0..ticks {
		testing::tick(ctx);
	}
}

#[test]
fn a_bot_fills_the_match_of_a_waiting_player_and_fights_it() {
	let mut ctx = server(game(1, 2), MinigameBots::new().wait_secs(1).add_interval_secs(1).skill(0.9, 1.0));
	let hits = Arc::new(Mutex::new(Vec::new()));
	let h = hits.clone();
	ctx.events.on(move |_, e: &mut EntityDamage| h.lock().unwrap().push((e.target, e.source.attacker)));
	let player = human(&mut ctx, "Alice");
	scaffolding_minigame::join_queue(&mut ctx, player, "brawl").unwrap();
	let id = scaffolding_minigame::match_of(&ctx, player).unwrap();
	run(&mut ctx, 10);
	assert_eq!(scaffolding_minigame::get_match(&ctx, id).unwrap().players().len(), 1, "the player waits alone first");

	run(&mut ctx, 40);
	let m = scaffolding_minigame::get_match(&ctx, id).unwrap();
	assert_eq!(m.players().len(), 2, "a bot joined the match");
	let bot_player = *m.players().iter().find(|p| **p != player).unwrap();
	assert!(scaffolding_bots::is_bot(&ctx, bot_player));

	// The countdown, then the fight. The player stands still; the bot comes and hits.
	let started = (0..20 * 5).any(|_| {
		testing::tick(&mut ctx);
		scaffolding_minigame::get_match(&ctx, id).is_some_and(|m| m.state() == MatchState::Running)
	});
	assert!(started, "the match started");
	let ended = (0..20 * 30).any(|_| {
		testing::tick(&mut ctx);
		scaffolding_minigame::get_match(&ctx, id).is_none_or(|m| m.state() != MatchState::Running)
	});
	assert!(ended, "the bot won the match against a player that stands still");
	let hits = hits.lock().unwrap();
	assert!(
		hits.iter()
			.any(|(target, attacker)| *target == EntityRef::Player(player) && *attacker == Some(EntityRef::Player(bot_player))),
		"the bot hit the player: {hits:?}"
	);
}

#[test]
fn a_bot_gives_its_place_to_a_player_and_bots_never_play_alone() {
	let mut ctx = server(game(2, 60), MinigameBots::new().wait_secs(1).add_interval_secs(1).fill(Fill::Full));
	let alice = human(&mut ctx, "Alice");
	scaffolding_minigame::join_queue(&mut ctx, alice, "brawl").unwrap();
	let id = scaffolding_minigame::match_of(&ctx, alice).unwrap();
	let filled = (0..20 * 6).any(|_| {
		testing::tick(&mut ctx);
		scaffolding_minigame::get_match(&ctx, id).is_some_and(|m| m.players().len() == 4)
	});
	assert!(filled, "bots filled the match");
	let m = scaffolding_minigame::get_match(&ctx, id).unwrap();
	assert!(matches!(m.state(), MatchState::Waiting | MatchState::Starting));

	// Bob wants to play: a bot leaves, and Bob gets its place in the same match.
	let bob = human(&mut ctx, "Bob");
	scaffolding_minigame::join_queue(&mut ctx, bob, "brawl").unwrap();
	assert_eq!(scaffolding_minigame::match_of(&ctx, bob), Some(id));
	assert_eq!(scaffolding_minigame::get_match(&ctx, id).unwrap().players().len(), 4);
	run(&mut ctx, 5);
	assert_eq!(scaffolding_bots::count(&ctx), 2);
}

#[test]
fn bots_leave_a_waiting_match_when_its_players_leave() {
	let mut ctx = server(game(2, 60), MinigameBots::new().wait_secs(1).add_interval_secs(1).fill(Fill::Full));
	let alice = human(&mut ctx, "Alice");
	scaffolding_minigame::join_queue(&mut ctx, alice, "brawl").unwrap();
	run(&mut ctx, 20 * 2 + 5);
	assert!(scaffolding_bots::count(&ctx) >= 1);
	scaffolding_minigame::leave(&mut ctx, alice).unwrap();
	run(&mut ctx, 20);
	assert_eq!(scaffolding_bots::count(&ctx), 0, "no bots without players");
}
