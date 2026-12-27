//! Player stats: games played, wins, losses, draws, kills and deaths of each game.

use scaffolding_core::{GameContext, PlayerId};
use scaffolding_storage::StoredAttachment;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::AddAssign;

/// The stats of a player in one game.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameStats {
	/// The matches that started with the player.
	pub played: u32,
	pub wins: u32,
	pub losses: u32,
	pub draws: u32,
	/// The players of the same match that the player killed.
	pub kills: u32,
	/// The deaths in matches that ran (each lost life).
	pub deaths: u32,
}

impl AddAssign for GameStats {
	fn add_assign(&mut self, other: Self) {
		self.played = self.played.saturating_add(other.played);
		self.wins = self.wins.saturating_add(other.wins);
		self.losses = self.losses.saturating_add(other.losses);
		self.draws = self.draws.saturating_add(other.draws);
		self.kills = self.kills.saturating_add(other.kills);
		self.deaths = self.deaths.saturating_add(other.deaths);
	}
}

/// The stats of a player in all games (an attachment of the player). With `StoragePlugin`
/// (`scaffolding-storage`), the stats stay after a restart: the plugin loads them when the
/// player joins and saves them when it leaves. Without it, they stay until the player leaves.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MinigameStats {
	/// The name of the player at the last change, for leaderboards of offline players.
	pub name: String,
	/// The stats of each game, by the ID of the game.
	pub games: BTreeMap<String, GameStats>,
}

impl MinigameStats {
	/// The stats of one game.
	pub fn game(&self, id: &str) -> GameStats {
		self.games.get(id).copied().unwrap_or_default()
	}

	/// The sum of the stats of all games.
	pub fn total(&self) -> GameStats {
		let mut total = GameStats::default();
		for stats in self.games.values() {
			total += *stats;
		}
		total
	}
}

impl StoredAttachment for MinigameStats {
	const KEY: &'static str = "minigame:stats";

	/// A match can end before the stored stats are loaded: add the two values.
	fn merge(&mut self, stored: Self) {
		if self.name.is_empty() {
			self.name = stored.name;
		}
		for (game, stats) in stored.games {
			*self.games.entry(game).or_default() += stats;
		}
	}
}

/// Change the stats of a player in a game.
pub(crate) fn update(ctx: &mut GameContext, player: PlayerId, game: &str, f: impl FnOnce(&mut GameStats)) {
	let Some(p) = ctx.players.get_mut(player) else { return };
	let name = p.name.clone();
	let stats = p.attachments_mut().get_or_insert_with(MinigameStats::default);
	stats.name = name;
	f(stats.games.entry(game.to_string()).or_default());
}
