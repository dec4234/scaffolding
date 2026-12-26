//! The events of the minigame plugin. Listen to them with `ctx.events.on`.

use crate::{LeaveReason, MatchId, MatchState};
use scaffolding_core::{Cancellable, Event, InstanceId, PlayerId};

/// A player wants to join the queue of a game (`join_queue`). Cancel it to refuse the player.
#[derive(Debug, Clone)]
pub struct QueueJoin {
	pub player: PlayerId,
	/// The ID of the game.
	pub game: String,
	cancelled: bool,
}

impl QueueJoin {
	pub(crate) fn new(player: PlayerId, game: String) -> Self {
		Self {
			player,
			game,
			cancelled: false,
		}
	}
}

impl Event for QueueJoin {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}

	fn is_cancelled(&self) -> bool {
		self.cancelled
	}
}

impl Cancellable for QueueJoin {
	fn set_cancelled(&mut self, cancelled: bool) {
		self.cancelled = cancelled;
	}
}

/// The plugin made a match for the players in a queue. The match waits for players.
#[derive(Debug, Clone)]
pub struct MatchCreate {
	pub match_id: MatchId,
	/// The ID of the game.
	pub game: String,
	/// The instance of the arena.
	pub instance: InstanceId,
}

impl Event for MatchCreate {
	fn instance(&self) -> Option<InstanceId> {
		Some(self.instance)
	}
}

/// The state of a match changed. When it changes to `MatchState::Running`, the players are at
/// their spawns and have their kits.
#[derive(Debug, Clone, Copy)]
pub struct MatchStateChange {
	pub match_id: MatchId,
	pub instance: InstanceId,
	pub from: MatchState,
	pub to: MatchState,
}

impl Event for MatchStateChange {
	fn instance(&self) -> Option<InstanceId> {
		Some(self.instance)
	}
}

/// A player joined a match as a participant (from a queue). It is in the waiting area.
#[derive(Debug, Clone, Copy)]
pub struct PlayerJoinMatch {
	pub player: PlayerId,
	pub match_id: MatchId,
}

impl Event for PlayerJoinMatch {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}
}

/// A player left a match: it left the server, used "Leave", or the match closed. A player that
/// is still online is back in the lobby (`set_lobby`), with no items, in the lobby game mode.
#[derive(Debug, Clone, Copy)]
pub struct PlayerLeaveMatch {
	pub player: PlayerId,
	pub match_id: MatchId,
	pub reason: LeaveReason,
}

impl Event for PlayerLeaveMatch {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}
}

/// A player of a match that runs died and has no lives left. It is a spectator now.
#[derive(Debug, Clone, Copy)]
pub struct PlayerEliminate {
	pub player: PlayerId,
	pub match_id: MatchId,
	/// The player that killed it, if a player did.
	pub killer: Option<PlayerId>,
}

impl Event for PlayerEliminate {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}
}

/// A match ended (`end_match`, the last team alive, or the time limit). The match is in
/// `MatchState::Ending`, and the plugin closes it after `Minigame::end_delay_secs`.
#[derive(Debug, Clone)]
pub struct MatchEnd {
	pub match_id: MatchId,
	pub instance: InstanceId,
	/// The ID of the team that won, or `None` for a draw. In a free-for-all, the team of a
	/// player has the name of the player as its ID.
	pub winner: Option<String>,
	/// The players of the team that won.
	pub winners: Vec<PlayerId>,
}

impl Event for MatchEnd {
	fn instance(&self) -> Option<InstanceId> {
		Some(self.instance)
	}
}

/// The plugin closed a match and reset its arena. The instance is free for the next match.
#[derive(Debug, Clone)]
pub struct ArenaReset {
	pub match_id: MatchId,
	pub instance: InstanceId,
	/// The name of the arena.
	pub arena: String,
	/// The blocks that the reset changed back.
	pub changed_blocks: usize,
}

impl Event for ArenaReset {
	fn instance(&self) -> Option<InstanceId> {
		Some(self.instance)
	}
}
