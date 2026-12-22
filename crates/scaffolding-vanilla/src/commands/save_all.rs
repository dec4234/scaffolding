//! `/save-all [flush]`: save the players and the instances.
//!
//! The saves run on other threads (see `GameContext::save_all_then`), so the command replies two
//! times: `Saving the game (this may take a moment!)` when it queues the writes, and `Saved the
//! game` when all of them are complete. If a write failed, the second reply gives the number of
//! failed chunks and players, and the log has the errors. The failed chunks stay changed, so the
//! next save tries again.
//!
//! Each save writes and flushes its data before it is complete, so `flush` changes nothing. It
//! is accepted for vanilla scripts.

use super::tell;
use log::info;
use scaffolding_core::command::{CommandContext, CommandResult, CommandSender, Commands, literal};
use scaffolding_core::text::{TextColor, TextComponent};
use scaffolding_core::{GameContext, SaveReport};

pub(super) fn register(commands: &mut Commands) {
	commands.register(
		literal("save-all")
			.requires_permission_or_level("scaffolding.command.save-all", 4)
			.executes(save_all)
			.then(literal("flush").executes(save_all)),
	);
}

fn save_all(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	tell(ctx, cmd, "Saving the game (this may take a moment!)");
	let sender = cmd.sender;
	ctx.save_all_then(move |ctx, report| report_save(ctx, sender, report));
	Ok(())
}

/// The second reply, when the writes are complete.
fn report_save(ctx: &GameContext, sender: CommandSender, report: SaveReport) {
	let text = if report.is_ok() {
		TextComponent::new("Saved the game")
	} else {
		let mut parts = Vec::new();
		if report.failed_chunks > 0 {
			parts.push(format!("{} of {} chunks", report.failed_chunks, report.chunks));
		}
		if report.failed_players > 0 {
			parts.push(format!("{} of {} players", report.failed_players, report.players));
		}
		TextComponent::new(format!("Could not save {}; see the server log", parts.join(" and "))).color(TextColor::Red)
	};
	if sender != CommandSender::Console {
		info!("[{}: {}]", sender.name(ctx), text.to_plain());
	}
	ctx.send_to(sender, text);
}
