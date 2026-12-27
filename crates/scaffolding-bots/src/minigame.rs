//! Bots for the matches of `scaffolding-minigame`: `MinigameBots` fills a match with bots when
//! its players waited too long, and takes a bot out when a player wants its place.
//!
//! - When a match waits (or counts down) with at least one player for `wait_secs`, a bot joins
//!   the queue of the game every `add_interval_secs`, until the match has the players of `fill`.
//!   Bots join one by one, like players.
//! - When a player joins the queue of a game and all matches that wait are full, a bot leaves
//!   one of them, so that the player gets its place (`make_room`).
//! - When the last player leaves a match that waits, its bots leave too: bots never play alone.
//! - A bot chooses a random kit, says "gl" or "gg" now and then, and leaves the server when its
//!   match is over.
//! - In a match that runs, bots fight the players and bots of the other teams (never their own
//!   team), and they know where their enemies are (`Targets::hunt`), as players in a small arena
//!   do. They do not fight in the waiting area, and they do not fight spectators.
//!
//! ```ignore
//! Server::builder(config)
//!     .plugin(MinigamePlugin::new().game(game))
//!     .plugin(BotsPlugin::new())
//!     .plugin(MinigameBots::new().wait_secs(15).fill(Fill::Needed).skill(0.3, 0.8))
//! ```
//!
//! Register `MinigameBots` after `BotsPlugin` and `MinigamePlugin`. The `/botfill <game>
//! [count]` command (level 2) sends bots to the queue of a game at once.

use crate::{BotId, BotJoin, BotSpec, Moment, Relation, SkillLevel, Targets};
use scaffolding_core::command::{ArgumentType, CommandContext, CommandResult, argument, literal};
use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::{Priority, ServerTick};
use scaffolding_core::plugin::Plugin;
use scaffolding_core::{EntityRef, GameContext, PlayerId, TextColor, TextComponent};
use scaffolding_minigame::events::{MatchEnd, MatchStateChange, PlayerJoinMatch, PlayerLeaveMatch, QueueJoin};
use scaffolding_minigame::{MatchId, MatchState};
use std::collections::HashMap;

/// The tag of the bots of `MinigameBots`.
pub const TAG: &str = "minigame";

/// How many players a match gets with bots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fill {
	/// The players that the match needs to start (`ArenaTemplate::needed_players`).
	#[default]
	Needed,
	/// All places of the match (`ArenaTemplate::max_players`).
	Full,
	/// This number of players (at most the places of the match).
	Count(usize),
}

/// The settings of `MinigameBots`.
#[derive(Debug, Clone, PartialEq)]
pub struct FillConfig {
	/// The seconds that the first player of a match waits before bots come. The default is 10.
	pub wait_secs: u32,
	/// The seconds between two bots for one match. The default is 2.
	pub add_interval_secs: u32,
	pub fill: Fill,
	/// The lowest and the highest skill level of the bots (0 to 1). The default is 0.25 to 0.75.
	pub skill: (f32, f32),
	/// The most bots in one match. The default has no limit.
	pub max_bots_per_match: usize,
	/// The games to fill (by ID). `None` fills all games. The default is `None`.
	pub games: Option<Vec<String>>,
	/// A bot leaves a full match that waits when a player joins the queue. The default is true.
	pub make_room: bool,
	/// Show the bots in the tab list. `None` gives `BotsPlugin::listed`.
	pub listed: Option<bool>,
	/// Let the bots send chat messages ("gl", "gg"). `None` gives `BotsPlugin::chat`.
	pub chat: Option<bool>,
	/// Show the names above the heads of the bots. `None` gives `BotsPlugin::name_tags`.
	pub name_tags: Option<bool>,
}

impl Default for FillConfig {
	fn default() -> Self {
		Self {
			wait_secs: 10,
			add_interval_secs: 2,
			fill: Fill::Needed,
			skill: (0.25, 0.75),
			max_bots_per_match: usize::MAX,
			games: None,
			make_room: true,
			listed: None,
			chat: None,
			name_tags: None,
		}
	}
}

/// The plugin. See the module documentation.
#[derive(Debug, Clone, Default)]
pub struct MinigameBots {
	pub config: FillConfig,
}

impl MinigameBots {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn with_config(config: FillConfig) -> Self {
		Self {
			config,
		}
	}

	pub fn wait_secs(mut self, secs: u32) -> Self {
		self.config.wait_secs = secs;
		self
	}

	pub fn add_interval_secs(mut self, secs: u32) -> Self {
		self.config.add_interval_secs = secs;
		self
	}

	pub fn fill(mut self, fill: Fill) -> Self {
		self.config.fill = fill;
		self
	}

	/// The range of the skill levels of the bots (0 to 1, or `SkillLevel` constants). Each bot
	/// gets a random level in the range.
	pub fn skill(mut self, min: impl Into<SkillLevel>, max: impl Into<SkillLevel>) -> Self {
		let (min, max) = (min.into().value(), max.into().value());
		self.config.skill = (min.min(max), min.max(max));
		self
	}

	pub fn max_bots_per_match(mut self, max: usize) -> Self {
		self.config.max_bots_per_match = max;
		self
	}

	/// Fill only these games.
	pub fn games(mut self, games: impl IntoIterator<Item = impl Into<String>>) -> Self {
		self.config.games = Some(games.into_iter().map(Into::into).collect());
		self
	}

	pub fn make_room(mut self, on: bool) -> Self {
		self.config.make_room = on;
		self
	}

	/// Show the bots in the tab list (true) or not (false).
	pub fn listed(mut self, listed: bool) -> Self {
		self.config.listed = Some(listed);
		self
	}

	/// Let the bots send chat messages (true) or not (false).
	pub fn chat(mut self, chat: bool) -> Self {
		self.config.chat = Some(chat);
		self
	}

	/// Show the names above the heads of the bots (true) or not (false).
	pub fn name_tags(mut self, name_tags: bool) -> Self {
		self.config.name_tags = Some(name_tags);
		self
	}
}

/// The state of the plugin: a resource.
struct Filler {
	config: FillConfig,
	/// The tick when each waiting match first had a player, and the tick of its last bot.
	waiting: HashMap<MatchId, (u64, u64)>,
	/// The bots that join and then go to the queue of a game.
	queued: HashMap<BotId, String>,
	/// The kits to select: (bot player, tick).
	kits: Vec<(PlayerId, u64)>,
	/// The bots that leave the server at a tick.
	leaving: Vec<(BotId, u64)>,
	rng: Random,
}

impl Plugin for MinigameBots {
	fn name(&self) -> &str {
		"minigame_bots"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		ctx.resources.insert(Filler {
			config: self.config.clone(),
			waiting: HashMap::new(),
			queued: HashMap::new(),
			kits: Vec::new(),
			leaving: Vec::new(),
			rng: Random::from_counter(),
		});
		crate::add_relation(ctx, relation);
		crate::add_spectator_check(ctx, scaffolding_spectator::is_spectating);
		ctx.events.listen::<ServerTick>().priority(Priority::LOW).handle(|ctx, _| tick(ctx));
		ctx.events.on(|ctx, e: &mut BotJoin| on_bot_join(ctx, e.bot, e.player));
		// HIGH: free a place before matchmaking puts the player in a match.
		ctx.events
			.listen::<QueueJoin>()
			.priority(Priority::HIGH)
			.ignore_cancelled()
			.handle(|ctx, e| make_room(ctx, e.player, &e.game));
		ctx.events.on(|ctx, e: &mut PlayerJoinMatch| on_join_match(ctx, e.player));
		ctx.events.listen::<PlayerLeaveMatch>().priority(Priority::MONITOR).handle(|ctx, e| on_leave_match(ctx, e.player));
		ctx.events
			.listen::<MatchStateChange>()
			.priority(Priority::MONITOR)
			.handle(|ctx, e| on_state_change(ctx, e.match_id, e.to));
		ctx.events.listen::<MatchEnd>().priority(Priority::MONITOR).handle(|ctx, e| on_match_end(ctx, e.match_id, &e.winners));
		ctx.commands.register(
			literal("botfill").requires_permission_or_level("scaffolding.command.botfill", 2).then(
				argument("game", ArgumentType::Word)
					.suggests(|ctx, _, _| scaffolding_minigame::games(ctx).into_iter().map(|(id, _)| id).collect())
					.executes(|ctx, cmd| botfill(ctx, cmd, 1))
					.then(
						argument(
							"count",
							ArgumentType::Integer {
								min: Some(1),
								max: Some(64),
							},
						)
						.executes(|ctx, cmd| botfill(ctx, cmd, cmd.args.integer("count").unwrap_or(1))),
					),
			),
		);
	}
}

/// Bots fight the other teams of their match while it runs, and nobody else.
fn relation(ctx: &GameContext, bot: PlayerId, target: EntityRef) -> Option<Relation> {
	let id = scaffolding_minigame::match_of(ctx, bot)?;
	let m = scaffolding_minigame::get_match(ctx, id)?;
	let EntityRef::Player(other) = target else {
		// Mobs follow the targets of the bot.
		return None;
	};
	if m.state() != MatchState::Running || scaffolding_minigame::match_of(ctx, other) != Some(id) || !m.is_alive(other) || !m.is_alive(bot) {
		return Some(Relation::Neutral);
	}
	match (m.team_of(bot), m.team_of(other)) {
		(Some(a), Some(b)) if a == b => Some(Relation::Friend),
		_ => Some(Relation::Enemy),
	}
}

fn fills(config: &FillConfig, game: &str) -> bool {
	config.games.as_ref().is_none_or(|g| g.iter().any(|id| id == game))
}

/// The bot of a player, if `MinigameBots` made it.
fn our_bot(ctx: &GameContext, player: PlayerId) -> Option<BotId> {
	let bot = crate::bot_of(ctx, player)?;
	(crate::info(ctx, bot)?.tag.as_deref() == Some(TAG)).then_some(bot)
}

/// Make a bot for the queue of a game.
fn send_bot(ctx: &mut GameContext, game: &str) -> Option<BotId> {
	let filler = ctx.resources.get_mut::<Filler>()?;
	let (min, max) = filler.config.skill;
	let (listed, chat, name_tags) = (filler.config.listed, filler.config.chat, filler.config.name_tags);
	let level = filler.rng.range(min as f64, max.max(min) as f64 + 1e-6) as f32;
	let seed = filler.rng.next_u64();
	let targets = Targets {
		players: false,
		monsters: true,
		retaliate: true,
		range: 64.0,
		hunt: true,
	};
	let mut spec = BotSpec::new().skill_level(level).targets(targets).tag(TAG).seed(seed);
	spec.listed = listed;
	spec.chat = chat;
	spec.name_tag = name_tags;
	match crate::spawn(ctx, spec) {
		Ok(bot) => {
			if let Some(filler) = ctx.resources.get_mut::<Filler>() {
				filler.queued.insert(bot, game.to_string());
			}
			Some(bot)
		}
		Err(e) => {
			log::warn!("Could not add a bot to {game}: {e}");
			None
		}
	}
}

fn on_bot_join(ctx: &mut GameContext, bot: BotId, player: PlayerId) {
	let Some(game) = ctx.resources.get_mut::<Filler>().and_then(|f| f.queued.remove(&bot)) else {
		return;
	};
	if let Err(e) = scaffolding_minigame::join_queue(ctx, player, &game) {
		log::debug!("A bot could not join the queue of {game}: {e}");
		crate::remove(ctx, bot);
	}
}

/// The players of a match: (humans, bots of the plugin).
fn members(ctx: &GameContext, id: MatchId) -> (Vec<PlayerId>, Vec<PlayerId>) {
	let Some(m) = scaffolding_minigame::get_match(ctx, id) else { return (Vec::new(), Vec::new()) };
	m.players().iter().copied().partition(|p| our_bot(ctx, *p).is_none())
}

fn tick(ctx: &mut GameContext) {
	let now = ctx.tick;
	let Some(filler) = ctx.resources.get_mut::<Filler>() else { return };
	// Kits and departures that are due.
	let due_kits: Vec<PlayerId> = take_due(&mut filler.kits, now);
	let due_leaves: Vec<BotId> = take_due(&mut filler.leaving, now);
	let config = filler.config.clone();
	for player in due_kits {
		choose_kit(ctx, player);
	}
	for bot in due_leaves {
		crate::remove(ctx, bot);
	}
	if !now.is_multiple_of(10) {
		return;
	}

	let waiting: Vec<(MatchId, String)> = scaffolding_minigame::matches(ctx)
		.into_iter()
		.filter(|m| matches!(m.state(), MatchState::Waiting | MatchState::Starting) && fills(&config, m.game()))
		.map(|m| (m.id(), m.game().to_string()))
		.collect();
	let pending: HashMap<String, usize> = ctx.resources.get::<Filler>().map_or_else(HashMap::new, |f| {
		let mut counts = HashMap::new();
		for game in f.queued.values() {
			*counts.entry(game.clone()).or_insert(0) += 1;
		}
		counts
	});
	if let Some(filler) = ctx.resources.get_mut::<Filler>() {
		filler.waiting.retain(|id, _| waiting.iter().any(|(w, _)| w == id));
	}
	for (id, game) in waiting {
		let (humans, bots) = members(ctx, id);
		if humans.is_empty() {
			// Bots never play alone: they leave a match with no players.
			for player in bots {
				let _ = scaffolding_minigame::leave(ctx, player);
				if let Some(bot) = crate::bot_of(ctx, player) {
					crate::remove(ctx, bot);
				}
			}
			if let Some(filler) = ctx.resources.get_mut::<Filler>() {
				filler.waiting.remove(&id);
			}
			continue;
		}
		let Some(filler) = ctx.resources.get_mut::<Filler>() else { return };
		let (since, last) = *filler.waiting.entry(id).or_insert((now, 0));
		if now.saturating_sub(since) < config.wait_secs as u64 * 20 || now.saturating_sub(last) < config.add_interval_secs.max(1) as u64 * 20 {
			continue;
		}
		let max = scaffolding_minigame::max_players(ctx, id).unwrap_or(0);
		let target = match config.fill {
			Fill::Needed => scaffolding_minigame::needed_players(ctx, id).unwrap_or(max),
			Fill::Full => max,
			Fill::Count(n) => n,
		}
		.min(max);
		let joining = pending.get(&game).copied().unwrap_or(0);
		if humans.len() + bots.len() + joining >= target || bots.len() + joining >= config.max_bots_per_match {
			continue;
		}
		if let Some(filler) = ctx.resources.get_mut::<Filler>() {
			filler.waiting.insert(id, (since, now));
		}
		send_bot(ctx, &game);
	}
}

fn take_due<T: Copy>(list: &mut Vec<(T, u64)>, now: u64) -> Vec<T> {
	let due = list.iter().filter(|(_, t)| *t <= now).map(|(v, _)| *v).collect();
	list.retain(|(_, t)| *t > now);
	due
}

/// A player wants to play: a bot leaves a full match that waits, so the player gets its place.
fn make_room(ctx: &mut GameContext, player: PlayerId, game: &str) {
	if crate::is_bot(ctx, player) {
		return;
	}
	let Some(config) = ctx.resources.get::<Filler>().map(|f| f.config.clone()) else { return };
	if !config.make_room || !fills(&config, game) {
		return;
	}
	let open: Vec<MatchId> = scaffolding_minigame::matches(ctx)
		.into_iter()
		.filter(|m| m.game() == game && matches!(m.state(), MatchState::Waiting | MatchState::Starting))
		.map(|m| m.id())
		.collect();
	let mut full_with_bots = None;
	for id in open {
		let count = scaffolding_minigame::get_match(ctx, id).map_or(0, |m| m.players().len());
		let max = scaffolding_minigame::max_players(ctx, id).unwrap_or(0);
		if count < max {
			// A place is free: no bot needs to leave.
			return;
		}
		let (_, bots) = members(ctx, id);
		if let Some(&bot) = bots.last() {
			full_with_bots.get_or_insert(bot);
		}
	}
	if let Some(bot_player) = full_with_bots {
		// `leave` takes the bot out of the match at once, before matchmaking.
		let _ = scaffolding_minigame::leave(ctx, bot_player);
		if let Some(bot) = crate::bot_of(ctx, bot_player) {
			crate::remove(ctx, bot);
		}
	}
}

fn on_join_match(ctx: &mut GameContext, player: PlayerId) {
	if our_bot(ctx, player).is_none() {
		return;
	}
	let now = ctx.tick;
	if let Some(filler) = ctx.resources.get_mut::<Filler>() {
		// A player looks at the kits for a moment.
		let delay = 20 + filler.rng.below(80) as u64;
		filler.kits.push((player, now + delay));
	}
}

/// Select a random kit, like a player that tries one.
fn choose_kit(ctx: &mut GameContext, player: PlayerId) {
	let Some(id) = scaffolding_minigame::match_of(ctx, player) else { return };
	let Some(game) = scaffolding_minigame::get_match(ctx, id)
		.filter(|m| matches!(m.state(), MatchState::Waiting | MatchState::Starting))
		.map(|m| m.game().to_string())
	else {
		return;
	};
	let kits = scaffolding_minigame::kits(ctx, &game);
	if kits.len() < 2 {
		return;
	}
	let Some(filler) = ctx.resources.get_mut::<Filler>() else { return };
	let index = filler.rng.below(kits.len() as u32) as usize;
	if let Some((kit, _)) = kits.get(index) {
		let _ = scaffolding_minigame::select_kit(ctx, player, kit);
	}
}

/// A bot that left its match (it is over) leaves the server a moment later.
fn on_leave_match(ctx: &mut GameContext, player: PlayerId) {
	let Some(bot) = our_bot(ctx, player) else { return };
	let now = ctx.tick;
	if let Some(filler) = ctx.resources.get_mut::<Filler>() {
		let delay = 20 + filler.rng.below(100) as u64;
		filler.leaving.push((bot, now + delay));
	}
}

fn on_state_change(ctx: &mut GameContext, id: MatchId, to: MatchState) {
	if to != MatchState::Running {
		return;
	}
	let (_, bots) = members(ctx, id);
	for player in bots {
		if let Some(bot) = crate::bot_of(ctx, player) {
			crate::react(ctx, bot, Moment::MatchStart);
		}
	}
}

fn on_match_end(ctx: &mut GameContext, id: MatchId, winners: &[PlayerId]) {
	let players: Vec<PlayerId> = scaffolding_minigame::get_match(ctx, id).map(|m| m.players().to_vec()).unwrap_or_default();
	for player in players {
		if let Some(bot) = our_bot(ctx, player) {
			let moment = if winners.contains(&player) {
				Moment::Won
			} else {
				Moment::Lost
			};
			crate::react(ctx, bot, moment);
		}
	}
}

fn botfill(ctx: &mut GameContext, cmd: &CommandContext, count: i32) -> CommandResult {
	let game = cmd.args.string("game").ok_or("Specify a game")?.to_string();
	if !scaffolding_minigame::games(ctx).iter().any(|(id, _)| *id == game) {
		return Err(format!("No game has the ID {game}").into());
	}
	let sent = (0..count.clamp(1, 64)).filter(|_| send_bot(ctx, &game).is_some()).count();
	cmd.reply(ctx, TextComponent::new(format!("Sent {sent} bot(s) to the queue of {game}")).color(TextColor::Green));
	Ok(())
}
