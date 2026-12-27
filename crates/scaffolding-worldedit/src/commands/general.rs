//! General commands: history, limit, global mask, the wand and the plugin information.

use super::{actor, add, args, info, sessions_and_instances, with_session};
use crate::args::Slot;
use crate::session::config;
use scaffolding_core::{CommandContext, CommandError, CommandResult, GameContext, ItemStack, TextComponent};

const COUNTS: Slot = Slot::Words(&["1", "5", "10"]);

pub(super) fn register(ctx: &mut GameContext) {
	add(ctx, &["/undo", "undo"], "history.undo", &[COUNTS], &[], undo);
	add(ctx, &["/redo", "redo"], "history.redo", &[COUNTS], &[], redo);
	add(ctx, &["/clearhistory", "clearhistory"], "history.clear", &[], &[], clear_history);
	add(ctx, &["/limit"], "limit", &[Slot::Words(&["10000", "100000", "-1"])], &[], limit);
	add(ctx, &["/gmask", "gmask"], "global-mask", &[Slot::Mask], &[], global_mask);
	add(ctx, &["/wand"], "wand", &[], &[], wand);
	add(ctx, &["toggleeditwand"], "wand.toggle", &[], &[], toggle_wand);
	add(ctx, &["worldedit", "we"], "version", &[Slot::Words(&["version", "help"])], &[], worldedit);
}

fn undo(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let uuid = ctx.players.get(actor.id).ok_or("You are not online")?.uuid;
	let times = args(cmd).int_or(0, 1)?.max(1);
	crate::session::session(ctx, actor.id);
	let (sessions, instances) = sessions_and_instances(ctx);
	let session = sessions.get_mut(uuid).ok_or("You have no session")?;
	let mut done = 0;
	for _ in 0..times {
		let Some(set) = session.history.undo() else { break };
		if let Some(instance) = instances.get_mut(set.instance) {
			set.undo(instance);
		}
		done += 1;
	}
	if done == 0 {
		return Err("Nothing left to undo".into());
	}
	info(ctx, cmd, format!("Undid {done} available edits."));
	Ok(())
}

fn redo(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let uuid = ctx.players.get(actor.id).ok_or("You are not online")?.uuid;
	let times = args(cmd).int_or(0, 1)?.max(1);
	crate::session::session(ctx, actor.id);
	let (sessions, instances) = sessions_and_instances(ctx);
	let session = sessions.get_mut(uuid).ok_or("You have no session")?;
	let mut done = 0;
	for _ in 0..times {
		let Some(set) = session.history.redo() else { break };
		if let Some(instance) = instances.get_mut(set.instance) {
			set.redo(instance);
		}
		done += 1;
	}
	if done == 0 {
		return Err("Nothing left to redo".into());
	}
	info(ctx, cmd, format!("Redid {done} available edits."));
	Ok(())
}

fn clear_history(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	with_session(ctx, actor.id, |s| s.history.clear())?;
	info(ctx, cmd, "History cleared.");
	Ok(())
}

fn limit(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let max = config(ctx).max_limit;
	let Some(text) = args.get(0) else {
		let current = with_session(ctx, actor.id, |s| s.limit)?;
		info(ctx, cmd, format!("Your block change limit is {}.", current.map_or("not set".to_string(), |l| l.to_string())));
		return Ok(());
	};
	let value: i64 = text.parse().map_err(|_| CommandError::new(format!("Not a whole number: {text}")))?;
	let limit = if value < 0 {
		None
	} else {
		Some(value as usize)
	};
	if let Some(max) = max
		&& limit.is_none_or(|l| l > max)
	{
		return Err(CommandError::new(format!("The limit cannot be more than {max}")));
	}
	with_session(ctx, actor.id, |s| s.limit = limit)?;
	match limit {
		Some(l) => info(ctx, cmd, format!("Block change limit set to {l}.")),
		None => info(ctx, cmd, "Block change limit removed."),
	}
	Ok(())
}

fn global_mask(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let text = cmd.args.string("args").map(str::trim).filter(|t| !t.is_empty());
	let mask = text.map(|t| actor.mask(t)).transpose()?;
	let set = mask.is_some();
	with_session(ctx, actor.id, |s| s.global_mask = mask)?;
	info(
		ctx,
		cmd,
		if set {
			"Global mask set."
		} else {
			"Global mask disabled."
		},
	);
	Ok(())
}

fn wand(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let item = config(ctx).wand_item;
	let stack = ItemStack::of(&item).ok_or_else(|| CommandError::new(format!("The wand item {item} does not exist")))?;
	let player = ctx.players.get_mut(actor.id).ok_or("You are not online")?;
	if player.inventory_mut().add_item(stack).is_some() {
		return Err("Your inventory is full".into());
	}
	info(ctx, cmd, "Left click: select pos #1; Right click: select pos #2");
	Ok(())
}

fn toggle_wand(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let disabled = with_session(ctx, actor.id, |s| {
		s.wand_disabled = !s.wand_disabled;
		s.wand_disabled
	})?;
	info(
		ctx,
		cmd,
		if disabled {
			"Edit wand disabled."
		} else {
			"Edit wand enabled."
		},
	);
	Ok(())
}

/// The command groups for `/worldedit help`.
const HELP: &[(&str, &str)] = &[
	("General", "//undo //redo /clearhistory //limit //gmask //wand /toggleeditwand"),
	(
		"Selection",
		"//pos1 //pos2 //hpos1 //hpos2 //sel //desel //chunk //expand //contract //shift //outset //inset //size //count //distr",
	),
	(
		"Region",
		"//set //replace //overlay //walls //outline //faces //center //naturalize //line //smooth //move //stack //hollow //regen //forest //flora",
	),
	("Generation", "//sphere //hsphere //cyl //hcyl //pyramid //hpyramid"),
	("Clipboard", "//copy //cut //paste //rotate //flip /clearclipboard //schematic"),
	(
		"Utility",
		"//fill //fillr //drain /fixwater /fixlava /removeabove /removebelow /removenear /replacenear /snow /thaw /ex /green /butcher /remove //calc",
	),
	("Navigation", "/unstuck /ascend /descend /ceil /thru /jumpto /up"),
	("Brushes", "/brush sphere|cylinder|smooth /mask /none"),
];

fn worldedit(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	if args(cmd).get(0).is_some_and(|a| a.eq_ignore_ascii_case("help")) {
		for (group, commands) in HELP {
			cmd.reply(
				ctx,
				TextComponent::new(format!("{group}: "))
					.color(scaffolding_core::TextColor::Gold)
					.append(TextComponent::new(*commands).color(scaffolding_core::TextColor::Gray)),
			);
		}
		return Ok(());
	}
	info(ctx, cmd, format!("Scaffolding WorldEdit {}. Use /worldedit help for the commands.", env!("CARGO_PKG_VERSION")));
	Ok(())
}
