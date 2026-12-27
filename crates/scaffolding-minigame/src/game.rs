//! The match engine: queues, matchmaking, countdowns, the start, deaths, the end and the reset.

use crate::events::{ArenaReset, MatchCreate, MatchEnd, MatchStateChange, PlayerEliminate, PlayerJoinMatch, PlayerLeaveMatch, QueueJoin};
use crate::stats;
use crate::{Arena, ArenaTemplate, LeaveReason, Match, MatchId, MatchState, MatchTeam, MinigameError, Role, Spawn, State, state, state_mut};
use scaffolding_core::entity::damage::DamageSource;
use scaffolding_core::inventory::slot;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::NbtTag;
use scaffolding_core::ui::bossbar::{BossBar, BossBarColor};
use scaffolding_core::ui::sound::Sound;
use scaffolding_core::ui::team::Team;
use scaffolding_core::ui::title::Title;
use scaffolding_core::{EntityRef, Event, GameContext, ItemStack, Menu, Player, PlayerId, TextColor, TextComponent};
use scaffolding_spectator as spectator;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

/// The key in the custom data of a control item of the plugin that holds its ID.
pub const CONTROL_KEY: &str = "scaffolding:minigame";
/// The ID of the kit selector control item.
pub const KIT_SELECTOR: &str = "kits";
/// The ID of the "Leave" control item.
pub const LEAVE_ITEM: &str = "leave";
/// The ticks between two uses of control items. A right click on a block can send two packets.
const USE_COOLDOWN: u64 = 4;
/// The most seconds of the countdown when a match is forced to start.
const FORCED_COUNTDOWN: u32 = 3;

fn tps(ctx: &GameContext) -> u64 {
	u64::from(ctx.config.tps.max(1))
}

pub(crate) fn template<'a>(state: &'a State, m: &Match) -> Option<&'a ArenaTemplate> {
	let arena = state.arenas.get(m.arena)?;
	state.games.get(arena.game)?.arenas.get(arena.template)
}

/// Send a message to the participants and the watchers of a match.
pub(crate) fn broadcast(ctx: &GameContext, id: MatchId, text: TextComponent) {
	let Some(m) = state(ctx).and_then(|s| s.matches.get(id)) else { return };
	for player in m.members() {
		if let Some(p) = ctx.players.get(player) {
			p.send_message(text.clone());
		}
	}
}

fn message(ctx: &GameContext, player: PlayerId, text: impl Into<String>, color: TextColor) {
	if let Some(p) = ctx.players.get(player) {
		p.send_message(TextComponent::new(text.into()).color(color));
	}
}

/// A control item of the plugin, or `None` if `item` is not an item.
fn control_item(item: &str, name: &str, color: TextColor, lore: &str, id: &str) -> Option<ItemStack> {
	Some(
		ItemStack::of(item)?
			.with_name(TextComponent::new(name).color(color).italic(false))
			.with_lore([TextComponent::new(lore).color(TextColor::Gray).italic(false)])
			.with_custom_tag(CONTROL_KEY, id),
	)
}

/// The ID of the control item in a stack.
pub(crate) fn control_id(item: &ItemStack) -> Option<&str> {
	match item.custom_tag(CONTROL_KEY) {
		Some(NbtTag::String(id)) => Some(id.as_str()),
		_ => None,
	}
}

/// Clear the items, set the game mode, and give full health and food.
fn reset_player(p: &mut Player, mode: GameMode) {
	let inventory = p.inventory_mut();
	inventory.clear();
	inventory.set_cursor(None);
	p.set_game_mode(mode);
	p.set_flying(false);
	p.set_allow_flight(matches!(mode, GameMode::Creative | GameMode::Spectator));
	let max = p.health().max();
	p.health_mut().set(max);
	p.set_food(20);
	p.set_saturation(5.0);
	p.set_fall_distance(0.0);
}

/// Make the instances that the arenas preload.
pub(crate) fn preload(ctx: &mut GameContext) {
	let Some(state) = state(ctx) else { return };
	let wanted: Vec<(usize, usize, usize)> = state
		.games
		.iter()
		.enumerate()
		.flat_map(|(g, game)| game.arenas.iter().enumerate().map(move |(t, arena)| (g, t, arena.preload.min(arena.max_instances))))
		.collect();
	for (game, template, count) in wanted {
		for _ in 0..count {
			new_arena(ctx, game, template);
		}
	}
}

/// Make a new instance of an arena, if it has fewer than `max_instances`. Returns the index of
/// the arena.
fn new_arena(ctx: &mut GameContext, game: usize, template: usize) -> Option<usize> {
	let instance = {
		let state = ctx.resources.get::<State>()?;
		let minigame = state.games.get(game)?;
		let arena = minigame.arenas.get(template)?;
		let count = state.arenas.iter().filter(|a| a.game == game && a.template == template).count();
		if count >= arena.max_instances {
			return None;
		}
		arena.make().with_name(format!("{}-{}-{}", minigame.id, arena.name, count + 1))
	};
	let instance = ctx.instances.add(instance);
	let state = state_mut(ctx)?;
	state.arenas.push(Arena {
		game,
		template,
		instance,
		in_use: None,
	});
	Some(state.arenas.len() - 1)
}

pub(crate) fn join_queue(ctx: &mut GameContext, player: PlayerId, game_id: &str) -> Result<(), MinigameError> {
	let state = state(ctx).ok_or(MinigameError::NotEnabled)?;
	let game = state.game_index(game_id).ok_or_else(|| MinigameError::UnknownGame(game_id.to_string()))?;
	match state.roles.get(&player) {
		Some(Role::Queued(_)) => return Err(MinigameError::AlreadyQueued),
		Some(_) => return Err(MinigameError::InMatch),
		None => {}
	}
	if !ctx.players.contains(player) {
		return Err(MinigameError::NotOnline);
	}
	let mut event = QueueJoin::new(player, game_id.to_string());
	ctx.fire(&mut event);
	if event.is_cancelled() {
		return Err(MinigameError::Cancelled);
	}
	let state = state_mut(ctx).ok_or(MinigameError::NotEnabled)?;
	if state.roles.contains_key(&player) {
		return Err(MinigameError::AlreadyQueued);
	}
	let queue = state.queues.get_mut(game).ok_or(MinigameError::NotEnabled)?;
	queue.push_back(player);
	state.roles.insert(player, Role::Queued(game));
	let name = state.games.get(game).map(|g| g.name.clone()).unwrap_or_default();
	message(ctx, player, format!("You joined the queue for {name}."), TextColor::Gray);
	matchmake(ctx, game);
	Ok(())
}

/// Put the players in the queue of a game in matches, while there is room.
pub(crate) fn matchmake(ctx: &mut GameContext, game: usize) {
	loop {
		let Some(state) = state(ctx) else { return };
		let Some(&player) = state.queues.get(game).and_then(|q| q.front()) else { return };
		let target = state
			.matches
			.values()
			.filter(|m| m.game == game && matches!(m.state, MatchState::Waiting | MatchState::Starting))
			.filter(|m| template(state, m).is_some_and(|t| m.players.len() < t.max_players()))
			.max_by_key(|m| (m.players.len(), Reverse(m.number)))
			.map(|m| m.id);
		let id = match target {
			Some(id) => id,
			None => match create_match(ctx, game) {
				Some(id) => id,
				None => return,
			},
		};
		let Some(state) = state_mut(ctx) else { return };
		if let Some(queue) = state.queues.get_mut(game) {
			queue.pop_front();
		}
		state.roles.remove(&player);
		if ctx.players.contains(player) {
			add_participant(ctx, id, player);
		}
	}
}

/// Make a match of a game in a free arena instance, or `None` if all instances are in use.
fn create_match(ctx: &mut GameContext, game: usize) -> Option<MatchId> {
	let state = state(ctx)?;
	let templates = state.games.get(game)?.arenas.len();
	if templates == 0 {
		return None;
	}
	let next = state.next_template.get(game).copied().unwrap_or(0) % templates;
	let free = |a: &Arena| a.game == game && a.in_use.is_none();
	let arena = match state.arenas.iter().position(|a| free(a) && a.template == next).or_else(|| state.arenas.iter().position(free)) {
		Some(arena) => arena,
		None => (0..templates).find_map(|k| new_arena(ctx, game, (next + k) % templates))?,
	};
	let state = crate::state(ctx)?;
	let minigame = state.games.get(game)?;
	let instance = state.arenas.get(arena)?.instance;
	let template = state.arenas.get(arena)?.template;
	let arena_name = minigame.arenas.get(template)?.name.clone();
	let (game_id, game_name, number) = (minigame.id.clone(), minigame.name.clone(), state.next_number);
	let bar = ctx.boss_bars.add(BossBar::new(format!("{game_name} - Waiting for players")).color(BossBarColor::Yellow).progress(0.0));
	let state = state_mut(ctx)?;
	state.next_number += 1;
	if let Some(next) = state.next_template.get_mut(game) {
		*next = (template + 1) % templates;
	}
	let id = state.matches.insert_with_key(|id| Match {
		id,
		number,
		game,
		game_id: game_id.clone(),
		arena,
		arena_name,
		instance,
		state: MatchState::Waiting,
		players: Vec::new(),
		watchers: Vec::new(),
		teams: Vec::new(),
		alive: HashSet::new(),
		lives: HashMap::new(),
		kits: HashMap::new(),
		respawns: HashMap::new(),
		timer: 0,
		started_at: 0,
		forced: false,
		contested: false,
		winner: None,
		bar: Some(bar),
	});
	if let Some(a) = state.arenas.get_mut(arena) {
		a.in_use = Some(id);
	}
	ctx.fire(&mut MatchCreate {
		match_id: id,
		game: game_id,
		instance,
	});
	Some(id)
}

/// Give a waiting player the kit selector and the "Leave" item.
fn prepare_waiting(ctx: &mut GameContext, player: PlayerId, selector: bool) {
	ctx.close_menu(player);
	let Some(p) = ctx.players.get_mut(player) else { return };
	reset_player(p, GameMode::Adventure);
	let inventory = p.inventory_mut();
	if selector {
		inventory.set(slot::hotbar(0), control_item("chest", "Kit Selector", TextColor::Aqua, "Right-click to select a kit", KIT_SELECTOR));
	}
	inventory.set(slot::hotbar(8), control_item("red_bed", "Leave", TextColor::Red, "Right-click to leave the match", LEAVE_ITEM));
	p.set_held_slot(0);
}

fn add_participant(ctx: &mut GameContext, id: MatchId, player: PlayerId) {
	let Some(state) = state_mut(ctx) else { return };
	let lives = state.matches.get(id).and_then(|m| state.games.get(m.game)).map_or(1, |g| g.lives);
	let Some(m) = state.matches.get_mut(id) else { return };
	m.players.push(player);
	m.lives.insert(player, lives);
	state.roles.insert(player, Role::Playing(id));
	let Some(state) = crate::state(ctx) else { return };
	let Some(m) = state.matches.get(id) else { return };
	let Some(t) = template(state, m) else { return };
	let selector = state.games.get(m.game).is_some_and(|g| g.kits.len() >= 2);
	let (instance, spawn, count, max, bar) = (m.instance, t.waiting_spawn, m.players.len(), t.max_players(), m.bar);
	if let Some(bar) = bar.and_then(|bar| ctx.boss_bars.get_mut(bar)) {
		bar.add_viewer(player);
	}
	prepare_waiting(ctx, player, selector);
	ctx.transfer_with_rotation(player, instance, spawn.position, spawn.yaw, spawn.pitch);
	let name = ctx.players.get(player).map(|p| p.name.clone()).unwrap_or_default();
	broadcast(ctx, id, TextComponent::new(format!("{name} joined ({count}/{max})")).color(TextColor::Yellow));
	ctx.fire(&mut PlayerJoinMatch {
		player,
		match_id: id,
	});
	update_bar(ctx, id);
}

/// Take a player out of the plugin: its queue, or its match (the lists, the team and the boss
/// bar). Returns its match.
fn detach(ctx: &mut GameContext, player: PlayerId, name: Option<&str>) -> Option<MatchId> {
	let state = state_mut(ctx)?;
	state.last_use.remove(&player);
	let role = state.roles.remove(&player)?;
	let id = match role {
		Role::Queued(game) => {
			if let Some(queue) = state.queues.get_mut(game) {
				queue.retain(|p| *p != player);
			}
			return None;
		}
		Role::Playing(id) | Role::Watching(id) => id,
	};
	let m = state.matches.get_mut(id)?;
	m.players.retain(|p| *p != player);
	m.watchers.retain(|p| *p != player);
	m.alive.remove(&player);
	m.respawns.remove(&player);
	m.kits.remove(&player);
	m.lives.remove(&player);
	let mut in_team = false;
	for team in &mut m.teams {
		let before = team.members.len();
		team.members.retain(|p| *p != player);
		in_team |= before != team.members.len() && team.scoreboard_team.is_some();
	}
	let bar = m.bar;
	if let Some(bar) = bar.and_then(|bar| ctx.boss_bars.get_mut(bar)) {
		bar.remove_viewer(player);
	}
	let name = name.map(str::to_string).or_else(|| ctx.players.get(player).map(|p| p.name.clone()));
	if in_team && let Some(name) = name {
		ctx.teams.remove_member(&name);
	}
	Some(id)
}

/// Send a player of a match back to the lobby.
fn return_to_lobby(ctx: &mut GameContext, player: PlayerId, reason: LeaveReason) -> Option<MatchId> {
	let id = detach(ctx, player, None)?;
	ctx.close_menu(player);
	let _ = spectator::stop(ctx, player);
	let (lobby, mode) = state(ctx).map_or((None, GameMode::Adventure), |s| (s.lobby, s.lobby_game_mode));
	if let Some(p) = ctx.players.get_mut(player) {
		reset_player(p, mode);
		p.clear_title();
	}
	if let Some((instance, spawn)) = lobby {
		ctx.transfer_with_rotation(player, instance, spawn.position, spawn.yaw, spawn.pitch);
	}
	ctx.fire(&mut PlayerLeaveMatch {
		player,
		match_id: id,
		reason,
	});
	Some(id)
}

/// After a player left a match: tell the others, check for a winner, and close an empty match
/// that did not start.
fn after_departure(ctx: &mut GameContext, id: MatchId, name: &str, participant: bool) {
	let Some(m) = state(ctx).and_then(|s| s.matches.get(id)) else { return };
	let (match_state, empty) = (m.state, m.players.is_empty());
	if participant {
		broadcast(ctx, id, TextComponent::new(format!("{name} left the match")).color(TextColor::Yellow));
	}
	match match_state {
		MatchState::Running => check_win(ctx, id),
		MatchState::Waiting | MatchState::Starting if empty => close(ctx, id),
		_ => {}
	}
	update_bar(ctx, id);
}

pub(crate) fn leave(ctx: &mut GameContext, player: PlayerId) -> Result<(), MinigameError> {
	let state = state(ctx).ok_or(MinigameError::NotEnabled)?;
	let role = *state.roles.get(&player).ok_or(MinigameError::NotInGame)?;
	let name = ctx.players.get(player).map(|p| p.name.clone()).unwrap_or_default();
	match role {
		Role::Queued(_) => {
			detach(ctx, player, None);
			message(ctx, player, "You left the queue.", TextColor::Gray);
		}
		Role::Playing(_) | Role::Watching(_) => {
			if let Some(id) = return_to_lobby(ctx, player, LeaveReason::Left) {
				after_departure(ctx, id, &name, matches!(role, Role::Playing(_)));
			}
		}
	}
	Ok(())
}

/// A player left the server.
pub(crate) fn forget(ctx: &mut GameContext, player: PlayerId, name: &str) {
	let participant = state(ctx).is_some_and(|s| matches!(s.roles.get(&player), Some(Role::Playing(_))));
	if let Some(id) = detach(ctx, player, Some(name)) {
		ctx.fire(&mut PlayerLeaveMatch {
			player,
			match_id: id,
			reason: LeaveReason::Disconnected,
		});
		after_departure(ctx, id, name, participant);
	}
}

pub(crate) fn watch(ctx: &mut GameContext, player: PlayerId, id: MatchId) -> Result<(), MinigameError> {
	let state = state(ctx).ok_or(MinigameError::NotEnabled)?;
	match state.roles.get(&player) {
		Some(Role::Queued(_)) => return Err(MinigameError::AlreadyQueued),
		Some(_) => return Err(MinigameError::InMatch),
		None => {}
	}
	let m = state.matches.get(id).ok_or(MinigameError::UnknownMatch)?;
	let spawn = template(state, m).map(|t| t.waiting_spawn).ok_or(MinigameError::UnknownMatch)?;
	let (instance, number, bar) = (m.instance, m.number, m.bar);
	if !ctx.players.contains(player) {
		return Err(MinigameError::NotOnline);
	}
	let state = state_mut(ctx).ok_or(MinigameError::NotEnabled)?;
	if let Some(m) = state.matches.get_mut(id) {
		m.watchers.push(player);
	}
	state.roles.insert(player, Role::Watching(id));
	if let Some(bar) = bar.and_then(|bar| ctx.boss_bars.get_mut(bar)) {
		bar.add_viewer(player);
	}
	let _ = spectator::start(ctx, player);
	ctx.transfer_with_rotation(player, instance, spawn.position, spawn.yaw, spawn.pitch);
	message(ctx, player, format!("You are watching match #{number}."), TextColor::Gray);
	Ok(())
}

fn set_state(ctx: &mut GameContext, id: MatchId, to: MatchState) {
	let Some(m) = state_mut(ctx).and_then(|s| s.matches.get_mut(id)) else { return };
	let from = m.state;
	if from == to {
		return;
	}
	m.state = to;
	let instance = m.instance;
	ctx.fire(&mut MatchStateChange {
		match_id: id,
		instance,
		from,
		to,
	});
}

pub(crate) fn force_start(ctx: &mut GameContext, id: MatchId) -> Result<(), MinigameError> {
	let tps = tps(ctx);
	let state = state_mut(ctx).ok_or(MinigameError::NotEnabled)?;
	let m = state.matches.get_mut(id).ok_or(MinigameError::UnknownMatch)?;
	if !matches!(m.state, MatchState::Waiting | MatchState::Starting) {
		return Err(MinigameError::WrongState(m.state));
	}
	if m.players.is_empty() {
		return Err(MinigameError::NoPlayers);
	}
	m.forced = true;
	let limit = u64::from(FORCED_COUNTDOWN) * tps;
	if m.state == MatchState::Waiting {
		m.timer = limit;
		set_state(ctx, id, MatchState::Starting);
	} else {
		m.timer = m.timer.min(limit);
	}
	update_bar(ctx, id);
	Ok(())
}

/// The tick work of the plugin.
pub(crate) fn tick(ctx: &mut GameContext) {
	let Some(state) = state(ctx) else { return };
	let queued: Vec<usize> = state.queues.iter().enumerate().filter(|(_, q)| !q.is_empty()).map(|(i, _)| i).collect();
	let ids: Vec<MatchId> = state.matches.keys().collect();
	for game in queued {
		matchmake(ctx, game);
	}
	for id in ids {
		advance(ctx, id);
	}
	check_void(ctx);
	if ctx.tick.is_multiple_of(tps(ctx)) {
		queue_action_bars(ctx);
	}
}

fn queue_action_bars(ctx: &GameContext) {
	let Some(state) = state(ctx) else { return };
	for (game, queue) in state.queues.iter().enumerate() {
		let name = state.games.get(game).map_or("", |g| g.name.as_str());
		for (i, player) in queue.iter().enumerate() {
			if let Some(p) = ctx.players.get(*player) {
				p.send_action_bar(TextComponent::new(format!("In the queue for {name}: {} of {}. All arenas are in use.", i + 1, queue.len())).color(TextColor::Yellow));
			}
		}
	}
}

/// Advance the countdown, the time limit, the respawns or the end delay of a match.
fn advance(ctx: &mut GameContext, id: MatchId) {
	let tps = tps(ctx);
	let tick = ctx.tick;
	let Some(state) = state(ctx) else { return };
	let Some(m) = state.matches.get(id) else { return };
	let Some(game) = state.games.get(m.game) else { return };
	let Some(t) = template(state, m) else { return };
	let (needed, max, count) = (t.needed_players(), t.max_players(), m.players.len());
	let countdown = u64::from(game.countdown_secs) * tps;
	let full = u64::from(game.full_countdown_secs) * tps;
	let limit = game.time_limit_secs.map(|l| u64::from(l) * tps);
	match m.state {
		MatchState::Waiting => {
			if count >= needed || (m.forced && count > 0) {
				if let Some(m) = state_mut(ctx).and_then(|s| s.matches.get_mut(id)) {
					m.timer = countdown;
				}
				set_state(ctx, id, MatchState::Starting);
				update_bar(ctx, id);
			}
		}
		MatchState::Starting => {
			if count == 0 || (!m.forced && count < needed) {
				set_state(ctx, id, MatchState::Waiting);
				broadcast(ctx, id, TextComponent::new("There are not enough players. The countdown stopped.").color(TextColor::Red));
				update_bar(ctx, id);
				return;
			}
			let Some(m) = state_mut(ctx).and_then(|s| s.matches.get_mut(id)) else { return };
			if count >= max && m.timer > full {
				m.timer = full;
			}
			m.timer = m.timer.saturating_sub(1);
			let timer = m.timer;
			if timer == 0 {
				start(ctx, id);
			} else if timer.is_multiple_of(tps) {
				update_bar(ctx, id);
				let secs = timer / tps;
				if secs <= 5 || secs == 10 {
					countdown_title(ctx, id, secs);
				}
			}
		}
		MatchState::Running => {
			let elapsed = tick.saturating_sub(m.started_at);
			if let Some(limit) = limit
				&& elapsed >= limit
			{
				end_by_time(ctx, id);
				return;
			}
			let due: Vec<PlayerId> = m.respawns.iter().filter(|(_, at)| **at <= tick).map(|(p, _)| *p).collect();
			for player in due {
				respawn(ctx, id, player);
			}
			if elapsed.is_multiple_of(tps) {
				update_bar(ctx, id);
			}
		}
		MatchState::Ending => {
			let Some(m) = state_mut(ctx).and_then(|s| s.matches.get_mut(id)) else { return };
			m.timer = m.timer.saturating_sub(1);
			if m.timer == 0 {
				close(ctx, id);
			}
		}
	}
}

fn countdown_title(ctx: &GameContext, id: MatchId, secs: u64) {
	let Some(m) = state(ctx).and_then(|s| s.matches.get(id)) else { return };
	let color = if secs <= 3 { TextColor::Red } else { TextColor::Yellow };
	let title = Title::new(TextComponent::new(secs.to_string()).color(color)).subtitle(TextComponent::new("The match starts soon").color(TextColor::Gray)).times(0, 25, 5);
	let sound = Sound::new("minecraft:block.note_block.hat");
	for player in m.members() {
		if let Some(p) = ctx.players.get(player) {
			p.show_title(&title);
			p.play_sound(&sound);
			if secs == 10 || secs == 5 {
				p.send_message(TextComponent::new(format!("The match starts in {secs} seconds.")).color(TextColor::Yellow));
			}
		}
	}
}

/// The spawn of a player in a match that runs.
fn spawn_for(m: &Match, t: &ArenaTemplate, player: PlayerId) -> Spawn {
	let Some(team) = m.team_of(player).and_then(|i| m.teams.get(i)) else { return t.waiting_spawn };
	if !team.spawns.is_empty() {
		let k = team.members.iter().position(|p| *p == player).unwrap_or(0);
		return team.spawns[k % team.spawns.len()];
	}
	if team.scoreboard_team.is_none() && !t.spawns.is_empty() {
		let k = m.players.iter().position(|p| *p == player).unwrap_or(0);
		return t.spawns[k % t.spawns.len()];
	}
	t.waiting_spawn
}

/// Put a player at its spawn with its kit, in the game mode of the game.
fn deploy(ctx: &mut GameContext, id: MatchId, player: PlayerId) {
	let Some(state) = state(ctx) else { return };
	let Some(m) = state.matches.get(id) else { return };
	let Some(game) = state.games.get(m.game) else { return };
	let Some(t) = template(state, m) else { return };
	let spawn = spawn_for(m, t, player);
	let kit = game.kits.get(m.kits.get(&player).copied().unwrap_or(0)).cloned();
	let mode = game.game_mode;
	ctx.close_menu(player);
	let Some(p) = ctx.players.get_mut(player) else { return };
	reset_player(p, mode);
	if let Some(kit) = kit {
		kit.apply(p.inventory_mut());
	}
	p.set_held_slot(0);
	p.teleport(spawn.position, spawn.yaw, spawn.pitch);
}

/// Start a match: make the teams, and put the players at their spawns with their kits.
fn start(ctx: &mut GameContext, id: MatchId) {
	let tick = ctx.tick;
	let Some(state) = state(ctx) else { return };
	let Some(m) = state.matches.get(id) else { return };
	let Some(t) = template(state, m) else { return };
	let lives = state.games.get(m.game).map_or(1, |g| g.lives);
	let players = m.players.clone();
	let mut teams: Vec<MatchTeam> = if t.teams.is_empty() {
		players
			.iter()
			.filter_map(|p| ctx.players.get(*p))
			.map(|p| MatchTeam {
				id: p.name.clone(),
				name: p.name.clone(),
				color: TextColor::White,
				scoreboard_team: None,
				members: vec![p.id],
				spawns: Vec::new(),
			})
			.collect()
	} else {
		t.teams
			.iter()
			.map(|spec| MatchTeam {
				id: spec.id.clone(),
				name: spec.name.clone(),
				color: spec.color,
				scoreboard_team: Some(format!("mg{}_{}", m.number, spec.id)),
				members: Vec::new(),
				spawns: spec.spawns.clone(),
			})
			.collect()
	};
	if !t.teams.is_empty() {
		for player in &players {
			if let Some(team) = teams.iter_mut().min_by_key(|team| team.members.len()) {
				team.members.push(*player);
			}
		}
	}
	for team in &teams {
		let Some(name) = &team.scoreboard_team else { continue };
		let prefix = TextComponent::new(format!("[{}] ", team.name)).color(team.color);
		ctx.teams.add(name.clone(), Team::new().display_name(TextComponent::new(team.name.as_str()).color(team.color)).color(team.color).prefix(prefix).friendly_fire(false));
		for member in &team.members {
			if let Some(player_name) = ctx.players.get(*member).map(|p| p.name.clone()) {
				ctx.teams.add_member(name, player_name);
			}
		}
	}
	let contested = teams.iter().filter(|t| !t.members.is_empty()).count() >= 2;
	let titles: Vec<(PlayerId, TextComponent)> = teams
		.iter()
		.flat_map(|team| {
			let subtitle = match team.scoreboard_team {
				Some(_) => TextComponent::new(format!("You are on the {} team", team.name)).color(team.color),
				None => TextComponent::new("The last player alive wins").color(TextColor::Gray),
			};
			team.members.iter().map(move |p| (*p, subtitle.clone()))
		})
		.collect();
	let Some(m) = state_mut(ctx).and_then(|s| s.matches.get_mut(id)) else { return };
	m.alive = players.iter().copied().collect();
	m.lives = players.iter().map(|p| (*p, lives)).collect();
	m.teams = std::mem::take(&mut teams);
	m.respawns.clear();
	m.started_at = tick;
	m.contested = contested;
	let game_id = m.game_id.clone();
	for player in &players {
		stats::update(ctx, *player, &game_id, |s| s.played += 1);
		deploy(ctx, id, *player);
	}
	let sound = Sound::new("minecraft:entity.ender_dragon.growl").volume(0.5);
	for (player, subtitle) in titles {
		if let Some(p) = ctx.players.get(player) {
			p.show_title(&Title::new(TextComponent::new("Fight!").color(TextColor::Gold).bold(true)).subtitle(subtitle).times(5, 40, 10));
			p.play_sound(&sound);
		}
	}
	set_state(ctx, id, MatchState::Running);
	update_bar(ctx, id);
}

/// True if the player plays in a match that runs, is alive and does not wait to respawn.
pub(crate) fn is_fighting(ctx: &GameContext, player: PlayerId) -> bool {
	let Some(state) = state(ctx) else { return false };
	let Some(m) = state.match_of(player).and_then(|id| state.matches.get(id)) else { return false };
	m.state == MatchState::Running && m.alive.contains(&player) && !m.respawns.contains_key(&player)
}

/// A player that fights died: it loses a life, and spectates until it respawns or the match
/// closes. Returns false if the player does not fight.
pub(crate) fn player_died(ctx: &mut GameContext, player: PlayerId, killer: Option<PlayerId>) -> bool {
	if !is_fighting(ctx, player) {
		return false;
	}
	let tps = tps(ctx);
	let tick = ctx.tick;
	let Some(state) = state_mut(ctx) else { return false };
	let Some(id) = state.match_of(player) else { return false };
	let delay = state.matches.get(id).and_then(|m| state.games.get(m.game)).map_or(3, |g| g.respawn_delay_secs);
	let Some(m) = state.matches.get_mut(id) else { return false };
	let lives = m.lives(player).saturating_sub(1);
	m.lives.insert(player, lives);
	if lives > 0 {
		m.respawns.insert(player, tick + (u64::from(delay) * tps).max(1));
	}
	record_death(ctx, id, player, killer);
	to_spectator(ctx, player);
	if lives > 0 {
		if let Some(p) = ctx.players.get(player) {
			let subtitle = format!("You respawn in {delay} seconds. Lives left: {lives}");
			p.show_title(&Title::new(TextComponent::new("You died!").color(TextColor::Red)).subtitle(TextComponent::new(subtitle).color(TextColor::Gray)).times(5, 40, 10));
		}
	} else {
		eliminated(ctx, id, player, killer);
	}
	true
}

/// Make a player of a match a spectator, with no items.
fn to_spectator(ctx: &mut GameContext, player: PlayerId) {
	ctx.close_menu(player);
	if let Some(p) = ctx.players.get_mut(player) {
		p.inventory_mut().clear();
		p.inventory_mut().set_cursor(None);
		let max = p.health().max();
		p.health_mut().set(max);
		p.set_food(20);
	}
	if !spectator::is_spectating(ctx, player) {
		let _ = spectator::start(ctx, player);
	}
}

fn respawn(ctx: &mut GameContext, id: MatchId, player: PlayerId) {
	let Some(m) = state_mut(ctx).and_then(|s| s.matches.get_mut(id)) else { return };
	m.respawns.remove(&player);
	if !m.alive.contains(&player) {
		return;
	}
	let _ = spectator::stop(ctx, player);
	deploy(ctx, id, player);
	if let Some(p) = ctx.players.get(player) {
		p.show_title(&Title::new(TextComponent::new("Respawned").color(TextColor::Green)).times(0, 20, 10));
	}
}

pub(crate) fn eliminate(ctx: &mut GameContext, player: PlayerId, killer: Option<PlayerId>) -> Result<(), MinigameError> {
	let state = state(ctx).ok_or(MinigameError::NotEnabled)?;
	let id = match state.roles.get(&player) {
		Some(Role::Playing(id)) => *id,
		_ => return Err(MinigameError::NotInGame),
	};
	let m = state.matches.get(id).ok_or(MinigameError::UnknownMatch)?;
	if m.state != MatchState::Running {
		return Err(MinigameError::WrongState(m.state));
	}
	if !m.alive.contains(&player) {
		return Ok(());
	}
	record_death(ctx, id, player, killer);
	to_spectator(ctx, player);
	eliminated(ctx, id, player, killer);
	Ok(())
}

/// Add a death to the stats of a player, and a kill to the stats of its killer if the killer
/// plays in the same match.
fn record_death(ctx: &mut GameContext, id: MatchId, player: PlayerId, killer: Option<PlayerId>) {
	let Some(m) = state(ctx).and_then(|s| s.matches.get(id)) else { return };
	let game_id = m.game_id.clone();
	let killer = killer.filter(|k| *k != player && m.players.contains(k));
	stats::update(ctx, player, &game_id, |s| s.deaths += 1);
	if let Some(killer) = killer {
		stats::update(ctx, killer, &game_id, |s| s.kills += 1);
	}
}

/// A player has no lives left.
fn eliminated(ctx: &mut GameContext, id: MatchId, player: PlayerId, killer: Option<PlayerId>) {
	let Some(m) = state_mut(ctx).and_then(|s| s.matches.get_mut(id)) else { return };
	m.alive.remove(&player);
	m.respawns.remove(&player);
	let name = ctx.players.get(player).map(|p| p.name.clone()).unwrap_or_default();
	let killer_name = killer.and_then(|k| ctx.players.get(k)).map(|p| p.name.clone());
	if let Some(p) = ctx.players.get(player) {
		p.show_title(&Title::new(TextComponent::new("Eliminated").color(TextColor::Red).bold(true)).subtitle(TextComponent::new("You are a spectator now").color(TextColor::Gray)).times(5, 50, 10));
	}
	let text = match killer_name {
		Some(killer) => format!("{name} was eliminated by {killer}"),
		None => format!("{name} was eliminated"),
	};
	broadcast(ctx, id, TextComponent::new(text).color(TextColor::Red));
	ctx.fire(&mut PlayerEliminate {
		player,
		match_id: id,
		killer,
	});
	check_win(ctx, id);
	update_bar(ctx, id);
}

/// End a match that runs if one team is left (or none).
fn check_win(ctx: &mut GameContext, id: MatchId) {
	let Some(m) = state(ctx).and_then(|s| s.matches.get(id)) else { return };
	if m.state != MatchState::Running {
		return;
	}
	let alive: Vec<usize> = m.teams.iter().enumerate().filter(|(_, t)| t.members.iter().any(|p| m.alive.contains(p))).map(|(i, _)| i).collect();
	if (m.contested && alive.len() <= 1) || alive.is_empty() {
		let _ = end(ctx, id, alive.first().copied());
	}
}

/// The time limit is over: the team with the most players alive wins.
fn end_by_time(ctx: &mut GameContext, id: MatchId) {
	let Some(m) = state(ctx).and_then(|s| s.matches.get(id)) else { return };
	let counts: Vec<usize> = m.teams.iter().map(|t| t.members.iter().filter(|p| m.alive.contains(p)).count()).collect();
	let best = counts.iter().copied().max().unwrap_or(0);
	let leaders: Vec<usize> = counts.iter().enumerate().filter(|(_, c)| **c == best && best > 0).map(|(i, _)| i).collect();
	broadcast(ctx, id, TextComponent::new("The time is over.").color(TextColor::Yellow));
	let winner = if leaders.len() == 1 { leaders.first().copied() } else { None };
	let _ = end(ctx, id, winner);
}

pub(crate) fn end(ctx: &mut GameContext, id: MatchId, winner: Option<usize>) -> Result<(), MinigameError> {
	let tps = tps(ctx);
	let state = state_mut(ctx).ok_or(MinigameError::NotEnabled)?;
	let delay = state.matches.get(id).and_then(|m| state.games.get(m.game)).map_or(5, |g| g.end_delay_secs);
	let m = state.matches.get_mut(id).ok_or(MinigameError::UnknownMatch)?;
	if m.state == MatchState::Ending {
		return Err(MinigameError::WrongState(m.state));
	}
	let winner = winner.filter(|i| *i < m.teams.len());
	// Only a match that ran counts in the stats.
	let started = m.state == MatchState::Running;
	let participants = m.players.clone();
	let game_id = m.game_id.clone();
	m.winner = winner;
	m.timer = (u64::from(delay) * tps).max(1);
	m.respawns.clear();
	let instance = m.instance;
	let members: Vec<PlayerId> = m.members().collect();
	let team = winner.and_then(|i| m.teams.get(i)).map(|t| (t.id.clone(), t.name.clone(), t.color, t.members.clone(), t.scoreboard_team.is_some()));
	set_state(ctx, id, MatchState::Ending);
	let (headline, winners) = match &team {
		Some((_, name, color, winners, true)) => (TextComponent::new(format!("The {name} team won the match!")).color(*color), winners.clone()),
		Some((_, name, color, winners, false)) => (TextComponent::new(format!("{name} won the match!")).color(*color), winners.clone()),
		None => (TextComponent::new("The match is a draw.").color(TextColor::Yellow), Vec::new()),
	};
	if started {
		for player in &participants {
			let won = winners.contains(player);
			let draw = team.is_none();
			stats::update(ctx, *player, &game_id, |s| match (draw, won) {
				(true, _) => s.draws += 1,
				(false, true) => s.wins += 1,
				(false, false) => s.losses += 1,
			});
		}
	}
	for player in &members {
		let Some(p) = ctx.players.get(*player) else { continue };
		let title = if winners.contains(player) {
			Title::new(TextComponent::new("Victory!").color(TextColor::Gold).bold(true))
		} else if team.is_some() {
			Title::new(TextComponent::new("Game Over").color(TextColor::Red).bold(true))
		} else {
			Title::new(TextComponent::new("Draw").color(TextColor::Yellow).bold(true))
		};
		p.show_title(&title.subtitle(headline.clone()).times(5, 60, 10));
		p.send_message(headline.clone());
	}
	ctx.fire(&mut MatchEnd {
		match_id: id,
		instance,
		winner: team.map(|t| t.0),
		winners,
	});
	update_bar(ctx, id);
	Ok(())
}

/// Close a match: send its players to the lobby, remove its teams and its boss bar, and reset
/// its arena for the next match.
pub(crate) fn close(ctx: &mut GameContext, id: MatchId) {
	let Some(m) = state(ctx).and_then(|s| s.matches.get(id)) else { return };
	let members: Vec<PlayerId> = m.members().collect();
	for player in members {
		return_to_lobby(ctx, player, LeaveReason::MatchOver);
	}
	let Some(state) = state_mut(ctx) else { return };
	let Some(m) = state.matches.remove(id) else { return };
	let arena_name = template(state, &m).map(|t| t.name.clone()).unwrap_or_default();
	if let Some(arena) = state.arenas.get_mut(m.arena) {
		arena.in_use = None;
	}
	for team in &m.teams {
		if let Some(name) = &team.scoreboard_team {
			ctx.teams.remove(name);
		}
	}
	if let Some(bar) = m.bar {
		ctx.boss_bars.remove(bar);
	}
	let changed_blocks = ctx.reset_instance(m.instance).unwrap_or(0);
	ctx.fire(&mut ArenaReset {
		match_id: id,
		instance: m.instance,
		arena: arena_name,
		changed_blocks,
	});
	matchmake(ctx, m.game);
}

/// Update the boss bar of a match.
fn update_bar(ctx: &mut GameContext, id: MatchId) {
	let tps = tps(ctx);
	let tick = ctx.tick;
	let Some(state) = ctx.resources.get::<State>() else { return };
	let Some(m) = state.matches.get(id) else { return };
	let Some(game) = state.games.get(m.game) else { return };
	let Some(t) = template(state, m) else { return };
	let Some(bar) = m.bar else { return };
	let name = &game.name;
	let (title, progress, color) = match m.state {
		MatchState::Waiting => (
			format!("{name} - Waiting for players ({}/{})", m.players.len(), t.max_players()),
			m.players.len() as f32 / t.needed_players().max(1) as f32,
			BossBarColor::Yellow,
		),
		MatchState::Starting => {
			let total = (u64::from(game.countdown_secs) * tps).max(1);
			(format!("{name} - Starting in {}s ({}/{})", m.timer.div_ceil(tps), m.players.len(), t.max_players()), m.timer as f32 / total as f32, BossBarColor::Green)
		}
		MatchState::Running => {
			let alive = m.alive.len();
			match game.time_limit_secs {
				Some(limit) => {
					let left = (u64::from(limit) * tps).saturating_sub(tick.saturating_sub(m.started_at)).div_ceil(tps);
					(format!("{name} - {alive} alive - {}:{:02}", left / 60, left % 60), left as f32 / limit.max(1) as f32, BossBarColor::Red)
				}
				None => (format!("{name} - {alive} alive"), alive as f32 / m.players.len().max(1) as f32, BossBarColor::Red),
			}
		}
		MatchState::Ending => {
			let title = match m.winner() {
				Some(team) if team.scoreboard_team.is_some() => format!("{name} - The {} team won!", team.name),
				Some(team) => format!("{name} - {} won!", team.name),
				None => format!("{name} - Draw"),
			};
			(title, 1.0, BossBarColor::Purple)
		}
	};
	if let Some(bar) = ctx.boss_bars.get_mut(bar) {
		bar.set_title(title);
		bar.set_progress(progress.clamp(0.0, 1.0));
		bar.set_color(color);
	}
}

/// Kill the players that fight below the void level of their arena. Put the other players of
/// the match back at a spawn.
fn check_void(ctx: &mut GameContext) {
	let Some(state) = state(ctx) else { return };
	let mut kill = Vec::new();
	let mut back = Vec::new();
	for m in state.matches.values() {
		let Some(t) = template(state, m) else { continue };
		let Some(level) = t.void_level else { continue };
		for player in m.members() {
			let Some(p) = ctx.players.get(player) else { continue };
			if p.instance() != m.instance || p.position.y >= level {
				continue;
			}
			if m.state == MatchState::Running && m.alive.contains(&player) && !m.respawns.contains_key(&player) && !spectator::is_spectating(ctx, player) {
				kill.push(player);
			} else {
				let spawn = if m.state == MatchState::Running && m.alive.contains(&player) { spawn_for(m, t, player) } else { t.waiting_spawn };
				back.push((player, spawn));
			}
		}
	}
	for player in kill {
		ctx.kill(EntityRef::Player(player), DamageSource::out_of_world());
	}
	for (player, spawn) in back {
		if let Some(p) = ctx.players.get_mut(player) {
			p.teleport(spawn.position, spawn.yaw, spawn.pitch);
			p.set_fall_distance(0.0);
		}
	}
}

/// The match of a participant that did not start (for the kit menu).
fn waiting_match(ctx: &GameContext, player: PlayerId) -> Result<MatchId, MinigameError> {
	let state = state(ctx).ok_or(MinigameError::NotEnabled)?;
	let id = match state.roles.get(&player) {
		Some(Role::Playing(id)) => *id,
		_ => return Err(MinigameError::NotInGame),
	};
	let m = state.matches.get(id).ok_or(MinigameError::UnknownMatch)?;
	if !matches!(m.state, MatchState::Waiting | MatchState::Starting) {
		return Err(MinigameError::WrongState(m.state));
	}
	Ok(id)
}

pub(crate) fn open_kit_menu(ctx: &mut GameContext, player: PlayerId) -> Result<(), MinigameError> {
	let id = waiting_match(ctx, player)?;
	let state = state(ctx).ok_or(MinigameError::NotEnabled)?;
	let m = state.matches.get(id).ok_or(MinigameError::UnknownMatch)?;
	let kits = state.games.get(m.game).map(|g| g.kits.clone()).unwrap_or_default();
	if kits.is_empty() {
		message(ctx, player, "This game has no kits.", TextColor::Red);
		return Ok(());
	}
	let selected = m.kits.get(&player).copied().unwrap_or(0);
	let rows = kits.len().div_ceil(9).clamp(1, 6) as u8;
	let mut menu = Menu::chest(rows, "Select a Kit").read_only();
	let mut ids = Vec::new();
	for (i, kit) in kits.iter().take(menu.size()).enumerate() {
		menu.set(i, kit.menu_item(i == selected));
		ids.push(kit.id.clone());
	}
	let menu = menu.on_click(move |ctx, click| {
		let Some(kit) = ids.get(click.slot) else { return };
		ctx.close_menu(click.player);
		if let Err(e) = select_kit(ctx, click.player, kit) {
			message(ctx, click.player, format!("Cannot select the kit: {e}"), TextColor::Red);
		}
	});
	ctx.open_menu(player, menu);
	Ok(())
}

pub(crate) fn select_kit(ctx: &mut GameContext, player: PlayerId, kit: &str) -> Result<(), MinigameError> {
	let id = waiting_match(ctx, player)?;
	let state = state_mut(ctx).ok_or(MinigameError::NotEnabled)?;
	let game = state.matches.get(id).map(|m| m.game).ok_or(MinigameError::UnknownMatch)?;
	let (index, name) = state
		.games
		.get(game)
		.and_then(|g| g.kits.iter().enumerate().find(|(_, k)| k.id == kit))
		.map(|(i, k)| (i, k.name.clone()))
		.ok_or_else(|| MinigameError::UnknownKit(kit.to_string()))?;
	if let Some(m) = state.matches.get_mut(id) {
		m.kits.insert(player, index);
	}
	message(ctx, player, format!("You selected the {name} kit."), TextColor::Green);
	Ok(())
}

/// Run the action of a control item of the plugin.
pub(crate) fn use_control(ctx: &mut GameContext, player: PlayerId, item: Option<&ItemStack>) {
	let Some(id) = item.and_then(control_id).map(str::to_string) else { return };
	let tick = ctx.tick;
	let Some(state) = state_mut(ctx) else { return };
	if let Some(last) = state.last_use.get(&player)
		&& tick.saturating_sub(*last) < USE_COOLDOWN
	{
		return;
	}
	state.last_use.insert(player, tick);
	let result = match id.as_str() {
		KIT_SELECTOR => open_kit_menu(ctx, player),
		LEAVE_ITEM => leave(ctx, player),
		_ => Ok(()),
	};
	if let Err(e) = result {
		message(ctx, player, e.to_string(), TextColor::Red);
	}
}

/// True if a player of a match must not change the world or take damage: the match did not
/// start, or it ended.
pub(crate) fn is_protected(ctx: &GameContext, player: PlayerId) -> bool {
	let Some(state) = state(ctx) else { return false };
	let Some(Role::Playing(id)) = state.roles.get(&player) else { return false };
	state.matches.get(*id).is_some_and(|m| m.state != MatchState::Running)
}

/// Where a chat message goes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChatRoute {
	pub recipients: Vec<PlayerId>,
	/// The text that the recipients see, or `None` for the vanilla format.
	pub display: Option<TextComponent>,
}

fn line(tag: Option<(&str, TextColor)>, name: &str, color: TextColor, text: &str) -> TextComponent {
	let mut line = TextComponent::empty();
	if let Some((tag, tag_color)) = tag {
		line = line.append(TextComponent::new(format!("[{tag}] ")).color(tag_color));
	}
	line.append(TextComponent::new(name).color(color)).append(TextComponent::new(": ").color(TextColor::Gray)).append(TextComponent::new(text).color(TextColor::White))
}

/// The recipients and the text of a chat message. The players in the lobby and the players of
/// each match do not see the messages of each other.
pub(crate) fn chat_route(ctx: &GameContext, sender: PlayerId, text: &str) -> Option<ChatRoute> {
	let state = state(ctx)?;
	let Some(m) = state.match_of(sender).and_then(|id| state.matches.get(id)) else {
		let recipients = ctx.players.values().map(|p| p.id).filter(|p| state.match_of(*p).is_none()).collect();
		return Some(ChatRoute {
			recipients,
			display: None,
		});
	};
	let name = ctx.players.get(sender).map(|p| p.name.clone())?;
	let team = m.team_of(sender).and_then(|i| m.teams.get(i));
	let color = team.filter(|t| t.scoreboard_team.is_some()).map_or(TextColor::White, |t| t.color);
	let team_chat = state.games.get(m.game).is_some_and(|g| g.team_chat);
	let route = if m.state == MatchState::Running && !m.alive.contains(&sender) {
		ChatRoute {
			recipients: m.members().filter(|p| !m.alive.contains(p)).collect(),
			display: Some(line(Some(("SPECTATOR", TextColor::Gray)), &name, TextColor::Gray, text)),
		}
	} else if m.state == MatchState::Running && team_chat && let Some(team) = team.filter(|t| t.scoreboard_team.is_some()) {
		match text.strip_prefix('!').map(str::trim).filter(|t| !t.is_empty()) {
			Some(shout) => ChatRoute {
				recipients: m.members().collect(),
				display: Some(line(Some(("ALL", TextColor::Gold)), &name, color, shout)),
			},
			None => ChatRoute {
				recipients: team.members.clone(),
				display: Some(line(Some(("TEAM", team.color)), &name, color, text)),
			},
		}
	} else {
		ChatRoute {
			recipients: m.members().collect(),
			display: Some(line(None, &name, color, text)),
		}
	};
	Some(route)
}
