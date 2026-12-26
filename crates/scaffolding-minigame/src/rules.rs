//! The listeners of the plugin: the protection of the players that wait, the chat, deaths,
//! leaves, and the spectator items.

use crate::game::{self, is_protected};
use crate::{MatchState, state};
use scaffolding_core::entity::damage::KILL_CREDIT_TICKS;
use scaffolding_core::event::{
	BlockBreak, BlockPlace, EntityDamage, EntityDeath, InventoryClick, ItemUse, PlayerAttackEntity, PlayerChat, PlayerDropItem, PlayerInteractBlock, PlayerLeave, PlayerPickupItem, PlayerSwapHands, Priority,
	ServerTick,
};
use scaffolding_core::{Cancellable, EntityRef, Event, GameContext, Hand, PlayerId};
use scaffolding_spectator::{self as spectator, SpectatorLeave, SpectatorTarget};

pub(crate) fn listen(ctx: &mut GameContext) {
	ctx.events.listen::<ServerTick>().handle(|ctx, _| game::tick(ctx));

	// LOW: before the listeners of games, after the spectator plugin (LOWEST).
	macro_rules! protect {
		($($event:ty),* $(,)?) => {
			$(ctx.events.listen::<$event>().priority(Priority::LOW).handle(|ctx, e| {
				if is_protected(ctx, e.player) {
					e.cancel();
				}
			});)*
		};
	}
	protect!(BlockBreak, BlockPlace, PlayerAttackEntity, PlayerDropItem, PlayerSwapHands, PlayerPickupItem);

	ctx.events.listen::<InventoryClick>().priority(Priority::LOW).handle(|ctx, e| {
		if is_protected(ctx, e.player) && e.menu_slot().is_none() {
			e.cancel();
		}
	});
	ctx.events.listen::<EntityDamage>().priority(Priority::LOW).handle(|ctx, e| {
		if let EntityRef::Player(player) = e.target
			&& is_protected(ctx, player)
		{
			e.cancel();
		}
	});
	ctx.events.listen::<ItemUse>().priority(Priority::LOW).handle(|ctx, e| {
		if e.is_cancelled() || !is_protected(ctx, e.player) {
			return;
		}
		e.cancel();
		if e.hand == Hand::Main {
			let item = e.item.clone();
			game::use_control(ctx, e.player, Some(&item));
		}
	});
	ctx.events.listen::<PlayerInteractBlock>().priority(Priority::LOW).handle(|ctx, e| {
		if e.is_cancelled() || !is_protected(ctx, e.player) {
			return;
		}
		e.cancel();
		if e.hand == Hand::Main {
			let item = e.item.clone();
			game::use_control(ctx, e.player, item.as_ref());
		}
	});

	ctx.events.listen::<PlayerChat>().handle(|ctx, e| {
		if e.is_cancelled() {
			return;
		}
		if let Some(route) = game::chat_route(ctx, e.player, &e.message) {
			e.recipients = route.recipients;
			if route.display.is_some() {
				e.display = route.display;
			}
		}
	});

	// HIGH: after the listeners that keep a player alive (for example a totem of undying), and
	// before `DeathPlugin` (MONITOR), which drops the items.
	ctx.events.listen::<EntityDeath>().priority(Priority::HIGH).handle(|ctx, e| {
		if e.is_cancelled() {
			return;
		}
		let EntityRef::Player(player) = e.target else { return };
		if !game::is_fighting(ctx, player) {
			return;
		}
		e.cancel();
		let killer = killer(ctx, player, e.source.attacker);
		if let Some(p) = ctx.players.get_mut(player) {
			let max = p.health().max();
			p.health_mut().set(max);
		}
		if let Some(text) = e.message.clone()
			&& let Some(id) = crate::match_of(ctx, player)
		{
			game::broadcast(ctx, id, text);
		}
		game::player_died(ctx, player, killer);
	});

	// LOW: after the spectator plugin gives the state back (LOWEST).
	ctx.events.listen::<PlayerLeave>().priority(Priority::LOW).handle(|ctx, e| {
		let (id, name) = (e.player.id, e.player.name.clone());
		game::forget(ctx, id, &name);
	});

	// "Return to Lobby" of a spectator in a match leaves the match.
	ctx.events.on(|ctx, e: &mut SpectatorLeave| {
		if crate::match_of(ctx, e.player).is_some() {
			e.cancel();
			if let Err(error) = game::leave(ctx, e.player)
				&& let Some(p) = ctx.players.get(e.player)
			{
				p.send_message(error.to_string());
			}
		}
	});
	spectator::set_target_provider(ctx, targets);
}

/// The player that killed a player: the attacker of the damage, or its last attacker in the
/// last `KILL_CREDIT_TICKS` ticks.
fn killer(ctx: &GameContext, player: PlayerId, attacker: Option<EntityRef>) -> Option<PlayerId> {
	if let Some(EntityRef::Player(attacker)) = attacker
		&& attacker != player
	{
		return Some(attacker);
	}
	let (attacker, tick) = ctx.players.get(player)?.health().last_attacker()?;
	match attacker {
		EntityRef::Player(attacker) if attacker != player && ctx.tick.saturating_sub(tick) <= KILL_CREDIT_TICKS => Some(attacker),
		_ => None,
	}
}

/// The teleporter targets of a spectator: in a match, the players of the match that fight.
/// Outside a match, the players of its instance.
pub fn targets(ctx: &GameContext, viewer: PlayerId) -> Vec<SpectatorTarget> {
	let Some(state) = state(ctx) else { return spectator::player_targets(ctx, viewer) };
	let Some(m) = state.match_of(viewer).and_then(|id| state.matches.get(id)) else {
		return spectator::player_targets(ctx, viewer);
	};
	if m.state() == MatchState::Waiting || m.state() == MatchState::Starting {
		return Vec::new();
	}
	m.alive()
		.filter(|p| *p != viewer && !m.is_respawning(*p))
		.filter_map(|p| ctx.players.get(p))
		.map(|p| {
			let mut target = SpectatorTarget::player(p);
			if let Some(team) = m.team_of(p.id).and_then(|i| m.teams().get(i)).filter(|t| t.scoreboard_team.is_some()) {
				target.details.insert(0, format!("Team: {}", team.name));
			}
			target
		})
		.collect()
}
