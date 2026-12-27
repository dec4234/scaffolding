//! Minigames: arena templates, queues, matchmaking, countdowns, match states, teams, kits, and
//! spectators after death.
//!
//! A `Minigame` has arenas (`ArenaTemplate`), kits (`Kit`) and rules (countdown, time limit,
//! lives). The plugin runs many matches of many games at the same time, each in its own
//! instance:
//!
//! 1. A player joins the queue of a game (`join_queue`).
//! 2. Matchmaking puts the player in the match of that game that waits and has the most
//!    players. If no match waits, it makes one in a free arena instance. If all instances are
//!    in use (`ArenaTemplate::max_instances`), the player waits in the queue.
//! 3. The players wait in the arena with a kit selector and a "Leave" item. When the match has
//!    `ArenaTemplate::min_players`, the countdown starts. It is shorter when the match is full,
//!    and it stops when players leave.
//! 4. At the start, the plugin puts the players in teams (with the color, the prefix and no
//!    friendly fire), teleports them to the spawns of their teams, and gives them their kits.
//!    Team chat is on: a message goes to the team, and a message that starts with `!` goes to
//!    all players of the match.
//! 5. A player that dies loses a life. With lives left, it spectates and respawns after
//!    `Minigame::respawn_delay_secs`. With no lives left, it spectates
//!    (`scaffolding-spectator`) until the match closes. The last team alive wins.
//! 6. After `Minigame::end_delay_secs`, the plugin sends all players to the lobby (`set_lobby`)
//!    and resets the arena for the next match.
//!
//! ```ignore
//! let arena = ArenaTemplate::new("Islands", Arc::new(template))
//!     .team(TeamSpec::new("red", "Red", TextColor::Red).spawn(Spawn::at(-10.5, 65.0, 0.5)))
//!     .team(TeamSpec::new("blue", "Blue", TextColor::Blue).spawn(Spawn::at(10.5, 65.0, 0.5)))
//!     .void_level(40.0);
//! let game = Minigame::new("duels", "Duels").arena(arena).kit(fighter).time_limit_secs(300);
//! Server::builder(config).plugin(SpectatorPlugin::new()).plugin(MinigamePlugin::new().game(game))
//!
//! // In the lobby:
//! minigame::set_lobby(ctx, lobby, Spawn::at(0.5, 65.0, 0.5));
//! minigame::join_queue(ctx, player, "duels")?;
//! ```
//!
//! The plugin keeps the stats of each player in each game (`stats`): matches played, wins,
//! losses, draws, kills and deaths. Add `StoragePlugin` (`scaffolding-storage`) before
//! `MinigamePlugin` to keep them after a restart, with no storage code in the game.
//!
//! The game plugin listens to the events of `events` (for example `MatchStateChange` and
//! `PlayerEliminate`), and can end a match with `end_match`. The plugin does not change the
//! rules of a match that runs: a game cancels block changes or damage itself.
//!
//! Register `SpectatorPlugin` before `MinigamePlugin` to change its settings. Without it,
//! `MinigamePlugin` enables a `SpectatorPlugin` with the default settings. The plugin selects the
//! teleporter targets of the spectators (`spectator::set_target_provider`): the players of the
//! match that are alive.
//!
//! The `scaffolding` crate has it as `scaffolding::minigame` with the `minigame` feature.

pub mod arena;
pub mod events;
mod game;
pub mod kit;
mod rules;
pub mod stats;
#[cfg(test)]
mod tests;

pub use arena::{ArenaTemplate, Spawn, TeamSpec};
pub use game::{CONTROL_KEY, KIT_SELECTOR, LEAVE_ITEM};
pub use kit::Kit;
pub use stats::{GameStats, MinigameStats};

use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::ui::bossbar::BossBarId;
use scaffolding_core::{GameContext, InstanceId, PlayerId, Plugin, TextColor};
use scaffolding_spectator::{SpectatorConfig, SpectatorPlugin};
use slotmap::{SlotMap, new_key_type};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::{Display, Formatter};

new_key_type! {
	/// The ID of a match. It is not used again after the match closes.
	pub struct MatchId;
}

/// The state of a match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatchState {
	/// The match waits for `ArenaTemplate::min_players`.
	Waiting,
	/// The countdown runs. More players can join.
	Starting,
	/// The match runs. No players can join.
	Running,
	/// The match ended. The plugin closes it after `Minigame::end_delay_secs`.
	Ending,
}

impl Display for MatchState {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		f.write_str(match self {
			MatchState::Waiting => "waiting",
			MatchState::Starting => "starting",
			MatchState::Running => "running",
			MatchState::Ending => "ending",
		})
	}
}

/// Why a player left a match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaveReason {
	/// The player used "Leave" or `leave`.
	Left,
	/// The player left the server.
	Disconnected,
	/// The match closed.
	MatchOver,
}

/// Why a function of the plugin did nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MinigameError {
	/// The plugin is not enabled.
	NotEnabled,
	/// The player is not online.
	NotOnline,
	/// No game has this ID.
	UnknownGame(String),
	/// No match has this ID (or number).
	UnknownMatch,
	/// The game of the match has no kit with this ID.
	UnknownKit(String),
	/// The player is in a queue already.
	AlreadyQueued,
	/// The player is in a match already.
	InMatch,
	/// The player is not in a queue or a match.
	NotInGame,
	/// The match is not in a state that allows this.
	WrongState(MatchState),
	/// The match has no players.
	NoPlayers,
	/// A listener cancelled the event.
	Cancelled,
}

impl Display for MinigameError {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		match self {
			MinigameError::NotEnabled => f.write_str("the minigame plugin is not enabled"),
			MinigameError::NotOnline => f.write_str("the player is not online"),
			MinigameError::UnknownGame(id) => write!(f, "there is no game {id}"),
			MinigameError::UnknownMatch => f.write_str("there is no such match"),
			MinigameError::UnknownKit(id) => write!(f, "there is no kit {id}"),
			MinigameError::AlreadyQueued => f.write_str("you are in a queue already"),
			MinigameError::InMatch => f.write_str("you are in a match already"),
			MinigameError::NotInGame => f.write_str("you are not in a queue or a match"),
			MinigameError::WrongState(state) => write!(f, "the match is {state}"),
			MinigameError::NoPlayers => f.write_str("the match has no players"),
			MinigameError::Cancelled => f.write_str("the request was refused"),
		}
	}
}

impl std::error::Error for MinigameError {}

impl From<MinigameError> for scaffolding_core::CommandError {
	fn from(e: MinigameError) -> Self {
		let text = e.to_string();
		let mut chars = text.chars();
		let text = chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
		text.into()
	}
}

/// A minigame: its arenas, its kits and its rules.
#[derive(Debug, Clone)]
pub struct Minigame {
	/// A short ID, for example `duels`. `join_queue` uses it.
	pub id: String,
	/// The name that the players see.
	pub name: String,
	/// The arenas. Each new match uses the next arena in turn.
	pub arenas: Vec<ArenaTemplate>,
	/// The kits. The first kit is the default. With two kits or more, the waiting players get a
	/// kit selector.
	pub kits: Vec<Kit>,
	/// The countdown, in seconds. The default is 15.
	pub countdown_secs: u32,
	/// The countdown when the match is full, in seconds. The default is 5.
	pub full_countdown_secs: u32,
	/// The time limit of a match, in seconds. At the end, the team with the most players alive
	/// wins (a draw if two teams have the most). `None` (the default) has no limit.
	pub time_limit_secs: Option<u32>,
	/// The time from the end of a match to the return to the lobby, in seconds. The default is 5.
	pub end_delay_secs: u32,
	/// The lives of each player. The default is 1.
	pub lives: u32,
	/// The time that a player with lives left spectates before it respawns, in seconds. The
	/// default is 3.
	pub respawn_delay_secs: u32,
	/// The game mode of the players in a match that runs. The default is survival.
	pub game_mode: GameMode,
	/// A chat message of a player in a match that runs goes only to its team (`!` at the start
	/// sends it to all). The default is true.
	pub team_chat: bool,
}

impl Minigame {
	pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
		Self {
			id: id.into(),
			name: name.into(),
			arenas: Vec::new(),
			kits: Vec::new(),
			countdown_secs: 15,
			full_countdown_secs: 5,
			time_limit_secs: None,
			end_delay_secs: 5,
			lives: 1,
			respawn_delay_secs: 3,
			game_mode: GameMode::Survival,
			team_chat: true,
		}
	}

	/// Add an arena.
	pub fn arena(mut self, arena: ArenaTemplate) -> Self {
		self.arenas.push(arena);
		self
	}

	/// Add a kit. The first kit is the default.
	pub fn kit(mut self, kit: Kit) -> Self {
		self.kits.push(kit);
		self
	}

	pub fn countdown_secs(mut self, secs: u32) -> Self {
		self.countdown_secs = secs;
		self
	}

	pub fn full_countdown_secs(mut self, secs: u32) -> Self {
		self.full_countdown_secs = secs;
		self
	}

	pub fn time_limit_secs(mut self, secs: u32) -> Self {
		self.time_limit_secs = Some(secs);
		self
	}

	pub fn end_delay_secs(mut self, secs: u32) -> Self {
		self.end_delay_secs = secs;
		self
	}

	/// The lives of each player (at least 1).
	pub fn lives(mut self, lives: u32) -> Self {
		self.lives = lives.max(1);
		self
	}

	pub fn respawn_delay_secs(mut self, secs: u32) -> Self {
		self.respawn_delay_secs = secs;
		self
	}

	pub fn game_mode(mut self, mode: GameMode) -> Self {
		self.game_mode = mode;
		self
	}

	pub fn team_chat(mut self, on: bool) -> Self {
		self.team_chat = on;
		self
	}
}

/// A team in a match.
#[derive(Debug, Clone)]
pub struct MatchTeam {
	/// The ID of the `TeamSpec`, or the name of the player in a free-for-all.
	pub id: String,
	pub name: String,
	pub color: TextColor,
	/// The name of the team in `ctx.teams` (the name color, the prefix and no friendly fire).
	/// `None` in a free-for-all.
	pub scoreboard_team: Option<String>,
	members: Vec<PlayerId>,
	spawns: Vec<Spawn>,
}

impl MatchTeam {
	/// The players of the team, alive or not.
	pub fn members(&self) -> &[PlayerId] {
		&self.members
	}
}

/// A match of a minigame. Read it with `get_match` or `matches`.
#[derive(Debug)]
pub struct Match {
	id: MatchId,
	number: u32,
	game: usize,
	game_id: String,
	arena: usize,
	arena_name: String,
	instance: InstanceId,
	state: MatchState,
	/// The participants, in the order that they joined.
	players: Vec<PlayerId>,
	/// The players that watch and do not play.
	watchers: Vec<PlayerId>,
	teams: Vec<MatchTeam>,
	alive: HashSet<PlayerId>,
	lives: HashMap<PlayerId, u32>,
	/// The index of the selected kit of each player.
	kits: HashMap<PlayerId, usize>,
	/// The tick of the respawn of each player that waits to respawn.
	respawns: HashMap<PlayerId, u64>,
	/// The ticks left of the countdown, or of the end delay.
	timer: u64,
	started_at: u64,
	forced: bool,
	/// The match started with two teams or more.
	contested: bool,
	winner: Option<usize>,
	bar: Option<BossBarId>,
}

impl Match {
	pub fn id(&self) -> MatchId {
		self.id
	}

	/// A small number for commands and messages. It is not used again while the server runs.
	pub fn number(&self) -> u32 {
		self.number
	}

	/// The ID of the game.
	pub fn game(&self) -> &str {
		&self.game_id
	}

	/// The name of the arena.
	pub fn arena(&self) -> &str {
		&self.arena_name
	}

	pub fn instance(&self) -> InstanceId {
		self.instance
	}

	pub fn state(&self) -> MatchState {
		self.state
	}

	/// The participants, in the order that they joined, alive or not.
	pub fn players(&self) -> &[PlayerId] {
		&self.players
	}

	/// The players that watch the match and do not play (`spectate`).
	pub fn watchers(&self) -> &[PlayerId] {
		&self.watchers
	}

	/// The participants and the watchers.
	pub fn members(&self) -> impl Iterator<Item = PlayerId> + '_ {
		self.players.iter().chain(&self.watchers).copied()
	}

	/// The teams. They are empty until the match runs.
	pub fn teams(&self) -> &[MatchTeam] {
		&self.teams
	}

	/// The index of the team of a player in `teams`.
	pub fn team_of(&self, player: PlayerId) -> Option<usize> {
		self.teams.iter().position(|t| t.members.contains(&player))
	}

	/// True if the player plays and is not eliminated. A player that waits to respawn is alive.
	pub fn is_alive(&self, player: PlayerId) -> bool {
		self.alive.contains(&player)
	}

	/// The players that are not eliminated.
	pub fn alive(&self) -> impl Iterator<Item = PlayerId> + '_ {
		self.players.iter().copied().filter(|p| self.alive.contains(p))
	}

	/// The lives left of a player.
	pub fn lives(&self, player: PlayerId) -> u32 {
		self.lives.get(&player).copied().unwrap_or(0)
	}

	/// True if the player waits to respawn.
	pub fn is_respawning(&self, player: PlayerId) -> bool {
		self.respawns.contains_key(&player)
	}

	/// The team that won, after the end.
	pub fn winner(&self) -> Option<&MatchTeam> {
		self.winner.and_then(|i| self.teams.get(i))
	}

	/// The tick when the match started to run.
	pub fn started_at(&self) -> Option<u64> {
		matches!(self.state, MatchState::Running | MatchState::Ending).then_some(self.started_at)
	}
}

/// What a player does in the plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerStatus {
	/// In the queue of a game, at a position (1 is the first).
	Queued { game: String, position: usize },
	/// A participant of a match.
	Playing(MatchId),
	/// A watcher of a match (`spectate`).
	Watching(MatchId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
	Queued(usize),
	Playing(MatchId),
	Watching(MatchId),
}

impl Role {
	pub(crate) fn match_id(self) -> Option<MatchId> {
		match self {
			Role::Queued(_) => None,
			Role::Playing(id) | Role::Watching(id) => Some(id),
		}
	}
}

/// An instance of an arena.
#[derive(Debug)]
pub(crate) struct Arena {
	pub game: usize,
	pub template: usize,
	pub instance: InstanceId,
	pub in_use: Option<MatchId>,
}

/// The resource of the plugin.
pub(crate) struct State {
	pub games: Vec<Minigame>,
	pub arenas: Vec<Arena>,
	pub matches: SlotMap<MatchId, Match>,
	pub queues: Vec<VecDeque<PlayerId>>,
	pub roles: HashMap<PlayerId, Role>,
	pub lobby: Option<(InstanceId, Spawn)>,
	pub lobby_game_mode: GameMode,
	pub next_number: u32,
	pub next_template: Vec<usize>,
	/// The tick of the last use of a control item of each player.
	pub last_use: HashMap<PlayerId, u64>,
}

impl State {
	pub(crate) fn game_index(&self, id: &str) -> Option<usize> {
		self.games.iter().position(|g| g.id == id)
	}

	pub(crate) fn match_of(&self, player: PlayerId) -> Option<MatchId> {
		self.roles.get(&player).and_then(|r| r.match_id())
	}
}

pub(crate) fn state(ctx: &GameContext) -> Option<&State> {
	ctx.resources.get::<State>()
}

pub(crate) fn state_mut(ctx: &mut GameContext) -> Option<&mut State> {
	ctx.resources.get_mut::<State>()
}

/// Minigames with queues, matchmaking and teams. See the crate documentation.
#[derive(Debug, Clone)]
pub struct MinigamePlugin {
	games: Vec<Minigame>,
	lobby_game_mode: GameMode,
}

impl Default for MinigamePlugin {
	fn default() -> Self {
		Self {
			games: Vec::new(),
			lobby_game_mode: GameMode::Adventure,
		}
	}
}

impl MinigamePlugin {
	pub fn new() -> Self {
		Self::default()
	}

	/// Add a game. A game with the same ID as another game replaces it.
	pub fn game(mut self, game: Minigame) -> Self {
		self.games.retain(|g| g.id != game.id);
		self.games.push(game);
		self
	}

	/// The game mode of the players that go back to the lobby. The default is adventure.
	pub fn lobby_game_mode(mut self, mode: GameMode) -> Self {
		self.lobby_game_mode = mode;
		self
	}
}

impl Plugin for MinigamePlugin {
	fn name(&self) -> &str {
		"minigame"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		if ctx.resources.get::<SpectatorConfig>().is_none() {
			SpectatorPlugin::new().on_enable(ctx);
		}
		let games = std::mem::take(&mut self.games);
		let count = games.len();
		ctx.resources.insert(State {
			games,
			arenas: Vec::new(),
			matches: SlotMap::with_key(),
			queues: vec![VecDeque::new(); count],
			roles: HashMap::new(),
			lobby: None,
			lobby_game_mode: self.lobby_game_mode,
			next_number: 1,
			next_template: vec![0; count],
			last_use: HashMap::new(),
		});
		scaffolding_storage::register::<MinigameStats>(ctx);
		game::preload(ctx);
		rules::listen(ctx);
	}

	fn on_disable(&mut self, ctx: &mut GameContext) {
		let ids: Vec<MatchId> = state(ctx).map(|s| s.matches.keys().collect()).unwrap_or_default();
		for id in ids {
			game::close(ctx, id);
		}
	}
}

/// Set where the players go after a match: an instance and a spawn. With no lobby, the players
/// stay in the arena, and a listener of `PlayerLeaveMatch` moves them.
pub fn set_lobby(ctx: &mut GameContext, instance: InstanceId, spawn: Spawn) {
	if let Some(state) = state_mut(ctx) {
		state.lobby = Some((instance, spawn));
	}
}

/// The IDs and the names of the games.
pub fn games(ctx: &GameContext) -> Vec<(String, String)> {
	state(ctx).map(|s| s.games.iter().map(|g| (g.id.clone(), g.name.clone())).collect()).unwrap_or_default()
}

/// Put a player in the queue of a game. Matchmaking runs at once, so the player can be in a
/// match when this returns.
pub fn join_queue(ctx: &mut GameContext, player: PlayerId, game: &str) -> Result<(), MinigameError> {
	game::join_queue(ctx, player, game)
}

/// Take a player out of its queue or its match. A player in a match goes back to the lobby.
pub fn leave(ctx: &mut GameContext, player: PlayerId) -> Result<(), MinigameError> {
	game::leave(ctx, player)
}

/// What a player does in the plugin, or `None` if it is not in a queue or a match.
pub fn status(ctx: &GameContext, player: PlayerId) -> Option<PlayerStatus> {
	let state = state(ctx)?;
	Some(match *state.roles.get(&player)? {
		Role::Queued(game) => PlayerStatus::Queued {
			game: state.games.get(game)?.id.clone(),
			position: state.queues.get(game)?.iter().position(|p| *p == player)? + 1,
		},
		Role::Playing(id) => PlayerStatus::Playing(id),
		Role::Watching(id) => PlayerStatus::Watching(id),
	})
}

/// The match of a player (as a participant or a watcher).
pub fn match_of(ctx: &GameContext, player: PlayerId) -> Option<MatchId> {
	state(ctx)?.match_of(player)
}

pub fn get_match(ctx: &GameContext, id: MatchId) -> Option<&Match> {
	state(ctx)?.matches.get(id)
}

/// The match with a number (`Match::number`).
pub fn match_by_number(ctx: &GameContext, number: u32) -> Option<MatchId> {
	state(ctx)?.matches.values().find(|m| m.number == number).map(|m| m.id)
}

/// All matches, in no fixed order.
pub fn matches(ctx: &GameContext) -> Vec<&Match> {
	state(ctx).map(|s| s.matches.values().collect()).unwrap_or_default()
}

/// The players in the queue of a game, first first.
pub fn queue(ctx: &GameContext, game: &str) -> Vec<PlayerId> {
	state(ctx).and_then(|s| s.queues.get(s.game_index(game)?)).map(|q| q.iter().copied().collect()).unwrap_or_default()
}

/// Start the countdown of a match that waits, even with fewer than `min_players`, and make it at
/// most 3 seconds.
pub fn force_start(ctx: &mut GameContext, id: MatchId) -> Result<(), MinigameError> {
	game::force_start(ctx, id)
}

/// End a match. `winner` is the index of a team in `Match::teams`, or `None` for a draw. A match
/// that did not start closes after the end delay with no winner.
pub fn end_match(ctx: &mut GameContext, id: MatchId, winner: Option<usize>) -> Result<(), MinigameError> {
	game::end(ctx, id, winner)
}

/// Eliminate a player of a match that runs, as a death with no lives left.
pub fn eliminate(ctx: &mut GameContext, player: PlayerId, killer: Option<PlayerId>) -> Result<(), MinigameError> {
	game::eliminate(ctx, player, killer)
}

/// Watch a match as a spectator, with no part in it. "Return to Lobby" leaves.
pub fn spectate(ctx: &mut GameContext, player: PlayerId, id: MatchId) -> Result<(), MinigameError> {
	game::watch(ctx, player, id)
}

/// Open the kit menu of a player in a match that did not start.
pub fn open_kit_menu(ctx: &mut GameContext, player: PlayerId) -> Result<(), MinigameError> {
	game::open_kit_menu(ctx, player)
}

/// The stats of a player in all games, or `None` if it has none yet. With `StoragePlugin`, a
/// player has its stored stats after `scaffolding_storage::PlayerDataLoaded`.
pub fn stats(ctx: &GameContext, player: PlayerId) -> Option<&MinigameStats> {
	ctx.players.get(player)?.get::<MinigameStats>()
}

/// The most players that a match can have (`ArenaTemplate::max_players` of its arena).
pub fn max_players(ctx: &GameContext, id: MatchId) -> Option<usize> {
	let state = state(ctx)?;
	game::template(state, state.matches.get(id)?).map(ArenaTemplate::max_players)
}

/// The players that a match needs to start its countdown (`ArenaTemplate::needed_players` of its
/// arena).
pub fn needed_players(ctx: &GameContext, id: MatchId) -> Option<usize> {
	let state = state(ctx)?;
	game::template(state, state.matches.get(id)?).map(ArenaTemplate::needed_players)
}

/// The IDs and the names of the kits of a game. The first kit is the default.
pub fn kits(ctx: &GameContext, game: &str) -> Vec<(String, String)> {
	state(ctx)
		.and_then(|s| s.games.iter().find(|g| g.id == game))
		.map(|g| g.kits.iter().map(|k| (k.id.clone(), k.name.clone())).collect())
		.unwrap_or_default()
}

/// Select the kit of a player in a match that did not start, by its ID.
pub fn select_kit(ctx: &mut GameContext, player: PlayerId, kit: &str) -> Result<(), MinigameError> {
	game::select_kit(ctx, player, kit)
}
