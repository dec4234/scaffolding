//! Clipboard commands: copy, cut, paste, rotate and flip.

use super::{actor, add, args, info, run_edit, selection, with_session};
use crate::args::{Slot, parse_int};
use crate::clipboard::Clipboard;
use crate::pattern::Pattern;
use crate::region::Direction;
use crate::transform::Axis;
use scaffolding_core::{CommandContext, CommandError, CommandResult, GameContext};
use std::sync::Arc;

pub(super) fn register(ctx: &mut GameContext) {
	add(ctx, &["/copy"], "clipboard.copy", &[], &[], copy);
	add(ctx, &["/cut"], "clipboard.cut", &[Slot::Pattern], &[], cut);
	add(ctx, &["/paste"], "clipboard.paste", &[], &["-a", "-o", "-s"], paste);
	add(ctx, &["/rotate"], "clipboard.rotate", &[Slot::Words(&["90", "180", "270", "-90"])], &[], rotate);
	add(ctx, &["/flip"], "clipboard.flip", &[Slot::Direction], &[], flip);
	add(ctx, &["clearclipboard"], "clipboard.clear", &[], &[], clear);
}

fn copy_selection(ctx: &mut GameContext, cmd: &CommandContext, cut: bool) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let leave = match args(cmd).get(0) {
		Some(text) => actor.pattern(text)?,
		None => Pattern::Single(0),
	};
	let region = selection(ctx, &actor)?;
	let origin = actor.block();
	let clipboard = run_edit(ctx, &actor, |edit| {
		let clipboard = Clipboard::copy(edit.instance(), region, origin);
		if cut {
			for pos in region.iter() {
				edit.set_pattern(pos, &leave)?;
			}
		}
		Ok(clipboard)
	})?;
	let volume = clipboard.volume();
	with_session(ctx, actor.id, |s| {
		s.clipboard = Some(Arc::new(clipboard));
		s.clipboard_origin = Some(origin);
	})?;
	info(
		ctx,
		cmd,
		format!(
			"{volume} blocks {} to the clipboard.",
			if cut {
				"cut"
			} else {
				"copied"
			}
		),
	);
	Ok(())
}

fn copy(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	copy_selection(ctx, cmd, false)
}

fn cut(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	copy_selection(ctx, cmd, true)
}

fn clipboard_of(ctx: &mut GameContext, player: scaffolding_core::PlayerId) -> Result<Arc<Clipboard>, CommandError> {
	with_session(ctx, player, |s| s.clipboard.clone())?.ok_or_else(|| CommandError::new("Your clipboard is empty. Use //copy first"))
}

fn paste(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let clipboard = clipboard_of(ctx, actor.id)?;
	let origin = if args.flag('o') {
		with_session(ctx, actor.id, |s| s.clipboard_origin)?.ok_or("The clipboard has no original position")?
	} else {
		actor.block()
	};
	let region = run_edit(ctx, &actor, |edit| clipboard.paste(edit, origin, args.flag('a')))?;
	if args.flag('s') {
		with_session(ctx, actor.id, |s| s.select(actor.instance, region))?;
	}
	info(ctx, cmd, format!("The clipboard has been pasted at {}.", super::fmt_pos(origin)));
	Ok(())
}

fn rotate(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let degrees = parse_int(args.required(0, "//rotate <y degrees>")?)?;
	for extra in [args.get(1), args.get(2)].into_iter().flatten() {
		if parse_int(extra)? % 360 != 0 {
			return Err("Only turns around the Y axis are supported".into());
		}
	}
	if degrees % 90 != 0 {
		return Err("The angle must be a multiple of 90".into());
	}
	let clipboard = clipboard_of(ctx, actor.id)?;
	let turned = clipboard.rotate(degrees / 90);
	with_session(ctx, actor.id, |s| s.clipboard = Some(Arc::new(turned)))?;
	info(ctx, cmd, "The clipboard copy has been rotated.");
	Ok(())
}

fn flip(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let direction: Direction = actor.direction(args(cmd).get(0))?;
	let axis = if direction.dx != 0 {
		Axis::X
	} else if direction.dy != 0 {
		Axis::Y
	} else {
		Axis::Z
	};
	let clipboard = clipboard_of(ctx, actor.id)?;
	let flipped = clipboard.flip(axis);
	with_session(ctx, actor.id, |s| s.clipboard = Some(Arc::new(flipped)))?;
	info(ctx, cmd, "The clipboard copy has been flipped.");
	Ok(())
}

fn clear(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	with_session(ctx, actor.id, |s| {
		s.clipboard = None;
		s.clipboard_origin = None;
	})?;
	info(ctx, cmd, "Clipboard cleared.");
	Ok(())
}
