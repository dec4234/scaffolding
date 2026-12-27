//! The events of the bots. The events of players (`PlayerJoin`, `PlayerLeave`, `PlayerMove`,
//! `EntityDamage` and the others) fire for bots too, because a bot is a player: use
//! `bots::is_bot` in a listener to tell them apart.

use crate::BotId;
use scaffolding_core::{EntityRef, Event, GameContext, PlayerId};

/// A bot joined: its player exists now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotJoin {
	pub bot: BotId,
	pub player: PlayerId,
}

impl Event for BotJoin {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}
}

/// A bot was removed (`bots::remove`, a kick, or the end of its connection). Its player left
/// or leaves in this tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotLeave {
	pub bot: BotId,
	pub name: String,
	pub player: Option<PlayerId>,
	/// The tag of the bot (`BotSpec::tag`).
	pub tag: Option<String>,
}

impl Event for BotLeave {
	fn player(&self) -> Option<PlayerId> {
		self.player
	}
}

/// A bot chose a new target to fight, or stopped to fight (`target` is `None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotTargetChange {
	pub bot: BotId,
	pub player: PlayerId,
	pub target: Option<EntityRef>,
}

impl Event for BotTargetChange {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}
}

/// The events that wait for the end of the tick of a bot.
#[derive(Default)]
pub(crate) struct Pending {
	targets: Vec<(BotId, Option<EntityRef>)>,
}

/// Fire `BotTargetChange` after the tick of the bot (listeners may change the bots).
pub(crate) fn queue_target_change(ctx: &mut GameContext, bot: BotId, target: Option<EntityRef>) {
	ctx.resources.get_or_insert_with(Pending::default).targets.push((bot, target));
}

/// Fire the events that wait.
pub(crate) fn flush(ctx: &mut GameContext) {
	let Some(pending) = ctx.resources.get_mut::<Pending>() else { return };
	if pending.targets.is_empty() {
		return;
	}
	let targets = std::mem::take(&mut pending.targets);
	for (bot, target) in targets {
		let Some(player) = crate::player_of(ctx, bot) else { continue };
		ctx.fire(&mut BotTargetChange {
			bot,
			player,
			target,
		});
	}
}
