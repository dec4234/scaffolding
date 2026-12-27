//! The listeners of the wands and the brushes, and the session cleanup.

use crate::commands::{Actor, info_to, jump_to, pass_through, use_brush};
use crate::session::{Sessions, config, session};
use scaffolding_core::event::{BlockAttack, BlockBreak, ItemUse, PlayerInteractBlock, PlayerLeave, PlayerSwing, ServerTick};
use scaffolding_core::instance::block::item_by_name;
use scaffolding_core::{BlockPos, Cancellable, GameContext, Hand, InstanceId, PlayerId, Priority, TextColor};

/// The kind of tool in the main hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
	Wand,
	Navigation,
	Other,
}

fn tool(ctx: &GameContext, player: PlayerId) -> Tool {
	let Some(item) = ctx.players.get(player).and_then(|p| p.item_in_hand(Hand::Main)).map(|s| s.item()) else {
		return Tool::Other;
	};
	let config = config(ctx);
	if item_by_name(&config.wand_item) == Some(item) {
		let disabled = ctx.players.get(player).and_then(|p| ctx.resources.get::<Sessions>()?.get(p.uuid)).is_some_and(|s| s.wand_disabled);
		if !disabled && ctx.has_permission_or_level(player, "worldedit.selection.pos", 2) {
			return Tool::Wand;
		}
	}
	if item_by_name(&config.navigation_item) == Some(item) && ctx.has_permission_or_level(player, "worldedit.navigation.wand", 2) {
		return Tool::Navigation;
	}
	Tool::Other
}

/// Set a position with the wand. One click can fire two events (an attack and a break), so a
/// second event for the same block in the same tick does nothing.
fn select(ctx: &mut GameContext, player: PlayerId, instance: InstanceId, first: bool, pos: BlockPos) {
	let tick = ctx.tick;
	let Some(session) = session(ctx, player) else { return };
	if first {
		if session.last_click == Some((tick, pos)) {
			return;
		}
		session.last_click = Some((tick, pos));
	}
	session.set_position(instance, first, pos);
	let size = session.region(instance).map_or(String::new(), |r| format!(" ({} blocks)", r.volume()));
	info_to(
		ctx,
		player,
		format!(
			"{} position set to ({}, {}, {}){size}.",
			if first {
				"First"
			} else {
				"Second"
			},
			pos.x,
			pos.y,
			pos.z
		),
	);
}

fn show_error(ctx: &GameContext, player: PlayerId, result: Result<(), scaffolding_core::CommandError>) {
	if let Err(e) = result
		&& let Some(p) = ctx.players.get(player)
	{
		p.send_message(e.0.color(TextColor::Red));
	}
}

pub(crate) fn register(ctx: &mut GameContext) {
	// A survival player hits a block with the wand.
	ctx.events.listen::<BlockAttack>().priority(Priority::HIGH).handle(|ctx, e| {
		if tool(ctx, e.player) == Tool::Wand {
			select(ctx, e.player, e.instance, true, e.position);
		}
	});
	// A creative player breaks a block at once, so the break is the click.
	ctx.events.listen::<BlockBreak>().priority(Priority::HIGH).handle(|ctx, e| match tool(ctx, e.player) {
		Tool::Wand => {
			e.cancel();
			select(ctx, e.player, e.instance, true, e.position);
		}
		Tool::Navigation => e.cancel(),
		Tool::Other => {}
	});
	ctx.events.listen::<PlayerInteractBlock>().priority(Priority::HIGH).handle(|ctx, e| {
		if e.hand != Hand::Main {
			return;
		}
		match tool(ctx, e.player) {
			Tool::Wand => {
				e.cancel();
				select(ctx, e.player, e.instance, false, e.position);
			}
			Tool::Navigation => {
				e.cancel();
				if let Ok(actor) = Actor::of(ctx, e.player) {
					let result = pass_through(ctx, &actor);
					show_error(ctx, e.player, result);
				}
			}
			Tool::Other => {
				if use_brush(ctx, e.player) {
					e.cancel();
				}
			}
		}
	});
	ctx.events.listen::<ItemUse>().priority(Priority::HIGH).handle(|ctx, e| {
		if e.hand != Hand::Main {
			return;
		}
		match tool(ctx, e.player) {
			Tool::Navigation => {
				e.cancel();
				if let Ok(actor) = Actor::of(ctx, e.player) {
					let result = pass_through(ctx, &actor);
					show_error(ctx, e.player, result);
				}
			}
			Tool::Other => {
				if use_brush(ctx, e.player) {
					e.cancel();
				}
			}
			Tool::Wand => {}
		}
	});
	// A left click with the navigation wand jumps to the block in view.
	ctx.events.listen::<PlayerSwing>().priority(Priority::HIGH).handle(|ctx, e| {
		if e.hand == Hand::Main
			&& tool(ctx, e.player) == Tool::Navigation
			&& let Ok(actor) = Actor::of(ctx, e.player)
		{
			let result = jump_to(ctx, &actor);
			show_error(ctx, e.player, result);
		}
	});

	ctx.events.listen::<PlayerLeave>().handle(|ctx, e| {
		let (uuid, tick) = (e.player.uuid, ctx.tick);
		if let Some(sessions) = ctx.resources.get_mut::<Sessions>() {
			sessions.mark_left(uuid, tick);
		}
	});
	ctx.events.listen::<ServerTick>().handle(|ctx, _| {
		if !ctx.tick.is_multiple_of(1200) {
			return;
		}
		let (tick, timeout) = (ctx.tick, config(ctx).session_timeout_ticks);
		if let Some(sessions) = ctx.resources.get_mut::<Sessions>() {
			sessions.expire(tick, timeout);
		}
	});
}
