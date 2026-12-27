use super::*;
use crate::game::{chat_route, control_id};
use scaffolding_core::entity::damage::DamageSource;
use scaffolding_core::instance::block::BlockPos;
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::instance::generator::VoidGenerator;
use scaffolding_core::instance::template::InstanceTemplate;
use scaffolding_core::inventory::slot;
use scaffolding_core::sandstone::protocol::game::world::block_states::{GLASS, STONE};
use scaffolding_core::{EntityRef, Instance, ItemStack, Vec3, testing};
use scaffolding_storage::StoredAttachment;
use std::sync::Arc;

const PLATFORM_Y: i32 = 63;

fn arena_template() -> Arc<InstanceTemplate> {
	let mut template = InstanceTemplate::new(DimensionType::OVERWORLD);
	for x in -8..=8 {
		for z in -8..=8 {
			template.set_block(BlockPos::new(x, PLATFORM_Y, z), STONE);
		}
	}
	Arc::new(template)
}

fn sword_kit() -> Kit {
	Kit::new("sword", "Sword", ItemStack::of("iron_sword").unwrap()).hotbar(0, ItemStack::of("iron_sword").unwrap())
}

fn bow_kit() -> Kit {
	Kit::new("bow", "Bow", ItemStack::of("bow").unwrap()).hotbar(0, ItemStack::of("bow").unwrap()).hotbar(1, ItemStack::of("arrow").unwrap().with_count(16))
}

/// A game of two teams with `team_size` players each, and at most `instances` arenas.
fn game(team_size: usize, instances: usize) -> Minigame {
	let arena = ArenaTemplate::new("Platform", arena_template())
		.waiting_spawn(Spawn::at(0.5, 64.0, 0.5))
		.team(TeamSpec::new("red", "Red", TextColor::Red).spawn(Spawn::at(-5.5, 64.0, 0.5)).spawn(Spawn::at(-5.5, 64.0, 2.5)))
		.team(TeamSpec::new("blue", "Blue", TextColor::Blue).spawn(Spawn::at(5.5, 64.0, 0.5)).spawn(Spawn::at(5.5, 64.0, 2.5)))
		.team_size(team_size)
		.min_players(2)
		.void_level(40.0)
		.max_instances(instances);
	Minigame::new("brawl", "Brawl").arena(arena).kit(sword_kit()).kit(bow_kit()).countdown_secs(2).full_countdown_secs(1).end_delay_secs(1)
}

struct Setup {
	ctx: GameContext,
	lobby: InstanceId,
	players: Vec<PlayerId>,
}

fn setup(game: Minigame, players: usize) -> Setup {
	let mut ctx = testing::context();
	scaffolding_spectator::SpectatorPlugin::new().on_enable(&mut ctx);
	MinigamePlugin::new().game(game).on_enable(&mut ctx);
	let lobby = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, VoidGenerator));
	set_lobby(&mut ctx, lobby, Spawn::at(0.5, 100.0, 0.5));
	let players = (0..players).map(|i| testing::add_player(&mut ctx, &format!("Player{i}"), lobby, Vec3::new(0.5, 100.0, 0.5), GameMode::Adventure).0).collect();
	Setup {
		ctx,
		lobby,
		players,
	}
}

fn ticks(ctx: &mut GameContext, n: u64) {
	for _ in 0..n {
		testing::tick(ctx);
	}
}

fn seconds(ctx: &mut GameContext, secs: u64) {
	let tps = u64::from(ctx.config.tps);
	ticks(ctx, secs * tps + 1);
}

fn the_match(ctx: &GameContext, player: PlayerId) -> &Match {
	get_match(ctx, match_of(ctx, player).expect("the player is in a match")).expect("the match exists")
}

#[test]
fn queue_fills_one_match_and_the_countdown_starts_it() {
	let Setup {
		mut ctx,
		players,
		..
	} = setup(game(2, 2), 3);
	join_queue(&mut ctx, players[0], "brawl").unwrap();
	assert_eq!(join_queue(&mut ctx, players[0], "brawl"), Err(MinigameError::InMatch));
	assert_eq!(join_queue(&mut ctx, players[1], "nothing"), Err(MinigameError::UnknownGame("nothing".into())));
	let first = match_of(&ctx, players[0]).unwrap();
	assert_eq!(get_match(&ctx, first).unwrap().state(), MatchState::Waiting);
	// The waiting player has the kit selector and the "Leave" item.
	let p = ctx.players.get(players[0]).unwrap();
	assert_eq!(p.inventory().get(slot::hotbar(0)).and_then(control_id), Some(KIT_SELECTOR));
	assert_eq!(p.inventory().get(slot::hotbar(8)).and_then(control_id), Some(LEAVE_ITEM));

	join_queue(&mut ctx, players[1], "brawl").unwrap();
	join_queue(&mut ctx, players[2], "brawl").unwrap();
	assert_eq!(match_of(&ctx, players[1]), Some(first), "matchmaking fills the match that waits");
	assert_eq!(match_of(&ctx, players[2]), Some(first));
	testing::tick(&mut ctx);
	let m = get_match(&ctx, first).unwrap();
	assert_eq!(m.state(), MatchState::Starting);
	let instance = m.instance();
	assert!(players.iter().all(|p| ctx.players.get(*p).unwrap().instance() == instance));

	select_kit(&mut ctx, players[2], "bow").unwrap();
	assert_eq!(select_kit(&mut ctx, players[2], "axe"), Err(MinigameError::UnknownKit("axe".into())));
	seconds(&mut ctx, 2);
	let m = get_match(&ctx, first).unwrap();
	assert_eq!(m.state(), MatchState::Running);
	let teams: Vec<usize> = m.teams().iter().map(|t| t.members().len()).collect();
	assert_eq!(teams, vec![2, 1], "the players are balanced over the teams");
	assert_eq!(ctx.teams.team_of("Player0"), m.teams()[0].scoreboard_team.as_deref());
	assert!(!ctx.teams.can_damage("Player0", "Player2"), "no friendly fire");
	// The kits: the default kit, and the selected kit.
	let held = |ctx: &GameContext, p: PlayerId| ctx.players.get(p).unwrap().inventory().get(slot::hotbar(0)).map(|i| i.name());
	assert_eq!(held(&ctx, players[0]), Some("minecraft:iron_sword"));
	assert_eq!(held(&ctx, players[2]), Some("minecraft:bow"));
	assert_eq!(ctx.players.get(players[1]).unwrap().game_mode, GameMode::Survival);
	// The teams fill in turn: Player1 is alone in team blue, at the first blue spawn.
	assert_eq!(ctx.players.get(players[1]).unwrap().position, Vec3::new(5.5, 64.0, 0.5));
	assert_eq!(ctx.players.get(players[2]).unwrap().position, Vec3::new(-5.5, 64.0, 2.5));
}

#[test]
fn the_countdown_stops_when_players_leave() {
	let Setup {
		mut ctx,
		players,
		..
	} = setup(game(2, 1), 2);
	join_queue(&mut ctx, players[0], "brawl").unwrap();
	join_queue(&mut ctx, players[1], "brawl").unwrap();
	testing::tick(&mut ctx);
	let id = match_of(&ctx, players[0]).unwrap();
	assert_eq!(get_match(&ctx, id).unwrap().state(), MatchState::Starting);
	leave(&mut ctx, players[1]).unwrap();
	testing::tick(&mut ctx);
	assert_eq!(get_match(&ctx, id).unwrap().state(), MatchState::Waiting);
	// The last player leaves: the match closes and the arena is free.
	leave(&mut ctx, players[0]).unwrap();
	assert!(get_match(&ctx, id).is_none());
	assert_eq!(status(&ctx, players[0]), None);
}

#[test]
fn three_matches_run_at_once_and_reset_their_arenas() {
	let Setup {
		mut ctx,
		players,
		lobby,
	} = setup(game(1, 3), 7);
	for player in &players {
		join_queue(&mut ctx, *player, "brawl").unwrap();
	}
	// Each match has 2 players. The seventh player waits: all 3 arenas are in use.
	assert_eq!(matches(&ctx).len(), 3);
	assert_eq!(status(&ctx, players[6]), Some(PlayerStatus::Queued { game: "brawl".into(), position: 1 }));
	seconds(&mut ctx, 1);
	let running: Vec<MatchId> = matches(&ctx).iter().filter(|m| m.state() == MatchState::Running).map(|m| m.id()).collect();
	assert_eq!(running.len(), 3);
	let instances: HashSet<InstanceId> = matches(&ctx).iter().map(|m| m.instance()).collect();
	assert_eq!(instances.len(), 3, "each match has its own instance");

	// Break a block in each arena.
	for m in matches(&ctx).iter().map(|m| m.instance()).collect::<Vec<_>>() {
		ctx.instances.get_mut(m).unwrap().set_block(BlockPos::new(0, PLATFORM_Y, 0), GLASS);
	}
	// In each match, the second player dies.
	let deaths: Vec<(PlayerId, PlayerId)> = running.iter().map(|id| get_match(&ctx, *id).unwrap().players()).map(|p| (p[0], p[1])).collect();
	for (_, loser) in &deaths {
		ctx.kill(EntityRef::Player(*loser), DamageSource::out_of_world());
	}
	for (winner, loser) in &deaths {
		let m = the_match(&ctx, *loser);
		assert_eq!(m.state(), MatchState::Ending);
		assert_eq!(m.winner().unwrap().members(), &[*winner]);
		assert!(scaffolding_spectator::is_spectating(&ctx, *loser), "a dead player spectates");
		assert!(!ctx.players.get(*loser).unwrap().is_dead(), "the death is cancelled");
	}
	seconds(&mut ctx, 1);
	// The matches closed and the players are in the lobby.
	for (winner, loser) in &deaths {
		for player in [winner, loser] {
			assert_eq!(ctx.players.get(*player).unwrap().instance(), lobby);
			assert!(!scaffolding_spectator::is_spectating(&ctx, *player));
			assert_eq!(ctx.players.get(*player).unwrap().game_mode, GameMode::Adventure);
		}
	}
	for instance in &instances {
		assert_eq!(ctx.instances.get(*instance).unwrap().get_block(BlockPos::new(0, PLATFORM_Y, 0)), Some(STONE), "the arena is reset");
	}
	assert!(ctx.teams.names().next().is_none(), "the teams of the matches are removed");
	// The queued player is in a match in one of the old arenas.
	let m = the_match(&ctx, players[6]);
	assert!(instances.contains(&m.instance()));
	assert_eq!(ctx.instances.len(), 4, "the lobby and 3 arenas");
}

#[test]
fn players_with_lives_respawn() {
	let Setup {
		mut ctx,
		players,
		..
	} = setup(game(1, 1).lives(2).respawn_delay_secs(1), 2);
	join_queue(&mut ctx, players[0], "brawl").unwrap();
	join_queue(&mut ctx, players[1], "brawl").unwrap();
	seconds(&mut ctx, 1);
	let id = match_of(&ctx, players[0]).unwrap();
	assert_eq!(get_match(&ctx, id).unwrap().state(), MatchState::Running);
	ctx.kill(EntityRef::Player(players[1]), DamageSource::out_of_world());
	let m = get_match(&ctx, id).unwrap();
	assert!(m.is_alive(players[1]) && m.is_respawning(players[1]));
	assert_eq!(m.lives(players[1]), 1);
	assert!(scaffolding_spectator::is_spectating(&ctx, players[1]));
	seconds(&mut ctx, 1);
	assert!(!scaffolding_spectator::is_spectating(&ctx, players[1]));
	let p = ctx.players.get(players[1]).unwrap();
	assert_eq!(p.position, Vec3::new(5.5, 64.0, 0.5));
	assert_eq!(p.inventory().get(slot::hotbar(0)).map(|i| i.name()), Some("minecraft:iron_sword"));
	// The second death eliminates the player.
	ctx.kill(EntityRef::Player(players[1]), DamageSource::out_of_world());
	assert_eq!(get_match(&ctx, id).unwrap().state(), MatchState::Ending);
}

#[test]
fn falling_into_the_void_kills() {
	let Setup {
		mut ctx,
		players,
		..
	} = setup(game(1, 1), 2);
	join_queue(&mut ctx, players[0], "brawl").unwrap();
	join_queue(&mut ctx, players[1], "brawl").unwrap();
	seconds(&mut ctx, 1);
	let id = match_of(&ctx, players[0]).unwrap();
	ctx.players.get_mut(players[0]).unwrap().teleport(Vec3::new(0.5, 10.0, 0.5), 0.0, 0.0);
	testing::tick(&mut ctx);
	let m = get_match(&ctx, id).unwrap();
	assert!(!m.is_alive(players[0]));
	assert_eq!(m.winner().unwrap().members(), &[players[1]]);
}

#[test]
fn a_player_that_leaves_the_server_loses() {
	let Setup {
		mut ctx,
		players,
		..
	} = setup(game(1, 1), 2);
	join_queue(&mut ctx, players[0], "brawl").unwrap();
	join_queue(&mut ctx, players[1], "brawl").unwrap();
	seconds(&mut ctx, 1);
	let id = match_of(&ctx, players[0]).unwrap();
	game::forget(&mut ctx, players[0], "Player0");
	let m = get_match(&ctx, id).unwrap();
	assert_eq!(m.state(), MatchState::Ending);
	assert_eq!(m.winner().unwrap().members(), &[players[1]]);
	assert_eq!(ctx.teams.team_of("Player0"), None);
}

#[test]
fn chat_goes_to_the_team_and_shouts_go_to_the_match() {
	let Setup {
		mut ctx,
		players,
		..
	} = setup(game(2, 1), 5);
	for player in &players[..4] {
		join_queue(&mut ctx, *player, "brawl").unwrap();
	}
	// The lobby does not see the match, and the match does not see the lobby.
	let route = chat_route(&ctx, players[4], "hello").unwrap();
	assert_eq!(route.recipients, vec![players[4]]);
	assert_eq!(chat_route(&ctx, players[0], "hi").unwrap().recipients.len(), 4);
	seconds(&mut ctx, 1);
	let m = the_match(&ctx, players[0]);
	let red: Vec<PlayerId> = m.teams()[0].members().to_vec();
	let route = chat_route(&ctx, red[0], "go left").unwrap();
	assert_eq!(route.recipients, red);
	assert!(route.display.unwrap().to_plain().starts_with("[TEAM] "));
	let route = chat_route(&ctx, red[0], "!good luck").unwrap();
	assert_eq!(route.recipients.len(), 4);
	assert_eq!(route.display.unwrap().to_plain(), format!("[ALL] {}: good luck", ctx.players.get(red[0]).unwrap().name));
	// A spectator talks only to the spectators.
	eliminate(&mut ctx, red[1], None).unwrap();
	let route = chat_route(&ctx, red[1], "gg").unwrap();
	assert_eq!(route.recipients, vec![red[1]]);
}

#[test]
fn spectators_watch_and_leave() {
	let Setup {
		mut ctx,
		players,
		lobby,
	} = setup(game(1, 1), 3);
	join_queue(&mut ctx, players[0], "brawl").unwrap();
	join_queue(&mut ctx, players[1], "brawl").unwrap();
	seconds(&mut ctx, 1);
	let id = match_of(&ctx, players[0]).unwrap();
	spectate(&mut ctx, players[2], id).unwrap();
	testing::tick(&mut ctx);
	assert_eq!(status(&ctx, players[2]), Some(PlayerStatus::Watching(id)));
	assert!(scaffolding_spectator::is_spectating(&ctx, players[2]));
	let targets = rules::targets(&ctx, players[2]);
	assert_eq!(targets.len(), 2, "the targets are the players that fight");
	leave(&mut ctx, players[2]).unwrap();
	testing::tick(&mut ctx);
	assert_eq!(ctx.players.get(players[2]).unwrap().instance(), lobby);
	assert!(!scaffolding_spectator::is_spectating(&ctx, players[2]));
	assert_eq!(get_match(&ctx, id).unwrap().state(), MatchState::Running, "a watcher does not change the match");
}

#[test]
fn force_start_and_free_for_all() {
	let arena = ArenaTemplate::new("Pit", arena_template()).team_size(4).spawn(Spawn::at(3.5, 64.0, 3.5)).min_players(3);
	let Setup {
		mut ctx,
		players,
		..
	} = setup(Minigame::new("ffa", "Free for All").arena(arena).countdown_secs(10).end_delay_secs(1), 2);
	join_queue(&mut ctx, players[0], "ffa").unwrap();
	join_queue(&mut ctx, players[1], "ffa").unwrap();
	testing::tick(&mut ctx);
	let id = match_of(&ctx, players[0]).unwrap();
	assert_eq!(get_match(&ctx, id).unwrap().state(), MatchState::Waiting);
	force_start(&mut ctx, id).unwrap();
	seconds(&mut ctx, 3);
	let m = get_match(&ctx, id).unwrap();
	assert_eq!(m.state(), MatchState::Running);
	assert_eq!(m.teams().len(), 2, "each player is alone");
	assert!(m.teams().iter().all(|t| t.scoreboard_team.is_none()));
	assert_eq!(ctx.players.get(players[1]).unwrap().position, Vec3::new(3.5, 64.0, 3.5));
	end_match(&mut ctx, id, None).unwrap();
	assert_eq!(end_match(&mut ctx, id, None), Err(MinigameError::WrongState(MatchState::Ending)));
	assert!(get_match(&ctx, id).unwrap().winner().is_none());
}

#[test]
fn stats_count_matches_kills_and_deaths() {
	let Setup {
		mut ctx,
		players,
		..
	} = setup(game(1, 1).lives(2), 2);
	assert_eq!(stats(&ctx, players[0]), None);
	join_queue(&mut ctx, players[0], "brawl").unwrap();
	join_queue(&mut ctx, players[1], "brawl").unwrap();
	seconds(&mut ctx, 1);
	ctx.kill(EntityRef::Player(players[1]), DamageSource::out_of_world());
	eliminate(&mut ctx, players[1], Some(players[0])).unwrap();
	let winner = stats(&ctx, players[0]).unwrap();
	assert_eq!(
		winner.game("brawl"),
		GameStats {
			played: 1,
			wins: 1,
			kills: 1,
			..GameStats::default()
		}
	);
	let loser = stats(&ctx, players[1]).unwrap();
	assert_eq!(
		loser.game("brawl"),
		GameStats {
			played: 1,
			losses: 1,
			deaths: 2,
			..GameStats::default()
		}
	);
	assert_eq!(loser.total(), loser.game("brawl"));
	assert_eq!(loser.game("other"), GameStats::default());

	// A match that ends before it runs does not count.
	seconds(&mut ctx, 2);
	join_queue(&mut ctx, players[0], "brawl").unwrap();
	let id = match_of(&ctx, players[0]).unwrap();
	end_match(&mut ctx, id, None).unwrap();
	assert_eq!(stats(&ctx, players[0]).unwrap().game("brawl").played, 1);
}

/// Run ticks until `done` is true (at most two seconds).
async fn until(ctx: &mut GameContext, done: impl Fn(&GameContext) -> bool) {
	for _ in 0..2000 {
		if done(ctx) {
			return;
		}
		tokio::time::sleep(std::time::Duration::from_millis(1)).await;
		testing::tick(ctx);
	}
	panic!("the condition did not become true");
}

#[tokio::test]
async fn stats_stay_after_a_restart_with_the_storage_plugin() {
	use scaffolding_core::event::PlayerJoin;
	use scaffolding_storage::{MemoryStore, StoragePlugin};

	let uuids = [uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2)];
	let memory = MemoryStore::new();
	/// A server with the storage, the spectators and the minigame, and the players with the
	/// fixed UUIDs, with their stored data loaded.
	async fn start(memory: &MemoryStore, uuids: [uuid::Uuid; 2]) -> (GameContext, StoragePlugin, Vec<PlayerId>) {
		let mut ctx = testing::context();
		let mut storage = StoragePlugin::new().store(memory.clone());
		storage.on_enable(&mut ctx);
		scaffolding_spectator::SpectatorPlugin::new().on_enable(&mut ctx);
		MinigamePlugin::new().game(game(1, 1)).on_enable(&mut ctx);
		let lobby = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, VoidGenerator));
		set_lobby(&mut ctx, lobby, Spawn::at(0.5, 100.0, 0.5));
		let mut players = Vec::new();
		for (i, uuid) in uuids.into_iter().enumerate() {
			let (player, _) = testing::add_player(&mut ctx, &format!("Player{i}"), lobby, Vec3::new(0.5, 100.0, 0.5), GameMode::Adventure);
			ctx.players.get_mut(player).unwrap().uuid = uuid;
			ctx.fire(&mut PlayerJoin {
				player,
				instance: lobby,
			});
			players.push(player);
		}
		until(&mut ctx, |ctx| players.iter().all(|p| scaffolding_storage::is_loaded(ctx, *p))).await;
		(ctx, storage, players)
	}

	let (mut ctx, mut storage, players) = start(&memory, uuids).await;
	join_queue(&mut ctx, players[0], "brawl").unwrap();
	join_queue(&mut ctx, players[1], "brawl").unwrap();
	seconds(&mut ctx, 1);
	eliminate(&mut ctx, players[1], Some(players[0])).unwrap();
	// Player1 leaves the server, and Player0 is online at the shutdown.
	assert!(testing::leave(&mut ctx, players[1]));
	storage.on_disable(&mut ctx);
	assert_eq!(memory.len(MinigameStats::KEY), 2);
	let mut stored = memory.clone();
	let all = scaffolding_storage::KeyValueStore::entries(&mut stored, MinigameStats::KEY).unwrap();
	let names: Vec<String> = all.iter().map(|(_, bytes)| serde_json::from_slice::<MinigameStats>(bytes).unwrap().name).collect();
	assert_eq!(names, ["Player0", "Player1"]);

	let (ctx, _storage, players) = start(&memory, uuids).await;
	let winner = stats(&ctx, players[0]).unwrap().game("brawl");
	assert_eq!((winner.played, winner.wins, winner.kills), (1, 1, 1));
	let loser = stats(&ctx, players[1]).unwrap().game("brawl");
	assert_eq!((loser.played, loser.losses, loser.deaths), (1, 1, 1));
}
