//! Selection commands: positions, the region size and shape, and block counts.

use super::navigation::trace;
use super::{Actor, actor, add, args, fmt_pos, height_of, info, run_edit, selection, with_session};
use crate::args::{Args, Slot, parse_int};
use crate::pattern::Mask;
use crate::region::{Cuboid, Direction};
use scaffolding_core::instance::block::{block_name, state_string};
use scaffolding_core::{BlockPos, ChunkPos, CommandContext, CommandError, CommandResult, GameContext};
use std::collections::HashMap;

const AMOUNTS: Slot = Slot::Words(&["1", "5", "10", "vert"]);
const NUMBERS: Slot = Slot::Words(&["1", "5", "10"]);

pub(super) fn register(ctx: &mut GameContext) {
	add(ctx, &["/pos1"], "selection.pos", &[Slot::Words(&["~"])], &[], pos1);
	add(ctx, &["/pos2"], "selection.pos", &[Slot::Words(&["~"])], &[], pos2);
	add(ctx, &["/hpos1"], "selection.hpos", &[], &[], hpos1);
	add(ctx, &["/hpos2"], "selection.hpos", &[], &[], hpos2);
	add(ctx, &["/sel", "/;", "/desel", "/deselect"], "analysis.sel", &[Slot::Words(&["cuboid"])], &[], sel);
	add(ctx, &["/chunk"], "selection.chunk", &[], &[], chunk);
	add(ctx, &["/expand"], "selection.expand", &[AMOUNTS, Slot::Direction, Slot::Direction], &[], expand);
	add(ctx, &["/contract"], "selection.contract", &[NUMBERS, Slot::Direction, Slot::Direction], &[], contract);
	add(ctx, &["/shift"], "selection.shift", &[NUMBERS, Slot::Direction], &[], shift);
	add(ctx, &["/outset"], "selection.outset", &[NUMBERS], &["-h", "-v"], outset);
	add(ctx, &["/inset"], "selection.inset", &[NUMBERS], &["-h", "-v"], inset);
	add(ctx, &["/size"], "selection.size", &[], &[], size);
	add(ctx, &["/count"], "analysis.count", &[Slot::Mask], &[], count);
	add(ctx, &["/distr"], "analysis.distr", &[], &["-d"], distr);
}

/// Read a position from `x,y,z` or `x y z`. `~` is the position of the player on an axis.
fn parse_position(args: &Args, actor: &Actor) -> Result<BlockPos, CommandError> {
	let here = actor.block();
	if args.is_empty() {
		return Ok(here);
	}
	let joined = args.words.join(",");
	let parts: Vec<&str> = joined.split(',').filter(|p| !p.is_empty()).collect();
	let [x, y, z] = parts[..] else {
		return Err("Use a position such as 10,64,-20".into());
	};
	let axis = |text: &str, base: i32| -> Result<i32, CommandError> {
		match text.strip_prefix('~') {
			Some("") => Ok(base),
			Some(rest) => Ok(base + parse_int(rest)?),
			None => parse_int(text),
		}
	};
	Ok(BlockPos::new(axis(x, here.x)?, axis(y, here.y)?, axis(z, here.z)?))
}

fn set_position(ctx: &mut GameContext, cmd: &CommandContext, actor: &Actor, first: bool, pos: BlockPos) -> CommandResult {
	let region = with_session(ctx, actor.id, |s| {
		s.set_position(actor.instance, first, pos);
		s.region(actor.instance)
	})?;
	let size = region.map_or(String::new(), |r| format!(" ({} blocks)", r.volume()));
	info(
		ctx,
		cmd,
		format!(
			"{} position set to {}{size}.",
			if first {
				"First"
			} else {
				"Second"
			},
			fmt_pos(pos)
		),
	);
	Ok(())
}

fn pos1(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let pos = parse_position(&args(cmd), &actor)?;
	set_position(ctx, cmd, &actor, true, pos)
}

fn pos2(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let pos = parse_position(&args(cmd), &actor)?;
	set_position(ctx, cmd, &actor, false, pos)
}

fn hpos(ctx: &mut GameContext, cmd: &CommandContext, first: bool) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let pos = trace(ctx, &actor, 300.0).ok_or("No block in sight")?.0;
	set_position(ctx, cmd, &actor, first, pos)
}

fn hpos1(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	hpos(ctx, cmd, true)
}

fn hpos2(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	hpos(ctx, cmd, false)
}

fn sel(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	match args(cmd).get(0).map(str::to_ascii_lowercase).as_deref() {
		None => {
			with_session(ctx, actor.id, |s| s.clear_selection())?;
			info(ctx, cmd, "Selection cleared.");
		}
		Some("cuboid") => info(ctx, cmd, "Cuboid: left click for point 1, right click for point 2."),
		Some(other) => return Err(CommandError::new(format!("The {other} selection is not supported. Only cuboid selections are supported"))),
	}
	Ok(())
}

fn chunk(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let block = actor.block();
	let chunk = ChunkPos::of_block(block.x, block.z);
	let (min_y, max_y) = height_of(ctx, &actor);
	let (x, z) = (block.x.div_euclid(16) * 16, block.z.div_euclid(16) * 16);
	let region = Cuboid::new(BlockPos::new(x, min_y, z), BlockPos::new(x + 15, max_y, z + 15));
	with_session(ctx, actor.id, |s| s.select(actor.instance, region))?;
	info(ctx, cmd, format!("Chunk selected: {}, {}", chunk.x, chunk.z));
	Ok(())
}

/// The amount, the amount in the opposite direction, and the direction of `//expand` and
/// `//contract`: `<amount> [reverse amount] [direction]`.
fn amounts(args: &Args, actor: &Actor) -> Result<(i32, i32, Direction), CommandError> {
	let amount = parse_int(args.required(0, "<amount> [reverse amount] [direction]")?)?;
	let (reverse, direction) = match args.get(1) {
		Some(text) if parse_int(text).is_ok() => (parse_int(text)?, args.get(2)),
		other => (0, other),
	};
	Ok((amount, reverse, actor.direction(direction)?))
}

/// Change the region of the player with `f`, then report it.
fn change_region(ctx: &mut GameContext, cmd: &CommandContext, actor: &Actor, f: impl FnOnce(&mut Cuboid), verb: &str) -> CommandResult {
	let mut region = selection(ctx, actor)?;
	let before = region.volume();
	f(&mut region);
	let (min_y, max_y) = height_of(ctx, actor);
	region.clamp_y(min_y, max_y);
	with_session(ctx, actor.id, |s| s.select(actor.instance, region))?;
	let after = region.volume();
	info(ctx, cmd, format!("Region {verb} {} blocks.", after.abs_diff(before)));
	Ok(())
}

fn expand(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	if args.get(0).is_some_and(|a| a.eq_ignore_ascii_case("vert")) {
		let (min_y, max_y) = height_of(ctx, &actor);
		return change_region(
			ctx,
			cmd,
			&actor,
			|r| {
				r.min.y = min_y;
				r.max.y = max_y;
			},
			"expanded",
		);
	}
	let (amount, reverse, direction) = amounts(&args, &actor)?;
	change_region(
		ctx,
		cmd,
		&actor,
		|r| {
			r.expand(direction, amount);
			if reverse != 0 {
				r.expand(direction.opposite(), reverse);
			}
		},
		"expanded",
	)
}

fn contract(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let (amount, reverse, direction) = amounts(&args(cmd), &actor)?;
	change_region(
		ctx,
		cmd,
		&actor,
		|r| {
			r.contract(direction, amount);
			if reverse != 0 {
				r.contract(direction.opposite(), reverse);
			}
		},
		"contracted",
	)
}

fn shift(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let amount = parse_int(args.required(0, "//shift <amount> [direction]")?)?;
	let (dx, dy, dz) = actor.direction(args.get(1))?.times(amount);
	let mut region = selection(ctx, &actor)?;
	region.shift(dx, dy, dz);
	with_session(ctx, actor.id, |s| s.select(actor.instance, region))?;
	info(ctx, cmd, "Region shifted.");
	Ok(())
}

fn outset_by(ctx: &mut GameContext, cmd: &CommandContext, sign: i32) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let amount = parse_int(args.required(0, "<amount> [-h] [-v]")?)? * sign;
	let (h, v) = (args.flag('h'), args.flag('v'));
	let (horizontal, vertical) = if h || v {
		(h, v)
	} else {
		(true, true)
	};
	change_region(
		ctx,
		cmd,
		&actor,
		|r| r.outset(amount, horizontal, vertical),
		if sign > 0 {
			"outset"
		} else {
			"inset"
		},
	)
}

fn outset(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	outset_by(ctx, cmd, 1)
}

fn inset(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	outset_by(ctx, cmd, -1)
}

fn size(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let (pos1, pos2) = with_session(ctx, actor.id, |s| (s.pos1, s.pos2))?;
	let region = selection(ctx, &actor)?;
	let (w, h, l) = region.size();
	if let (Some(a), Some(b)) = (pos1, pos2) {
		info(ctx, cmd, format!("Positions: {} - {}", fmt_pos(a), fmt_pos(b)));
	}
	info(ctx, cmd, format!("Size: {w} x {h} x {l}"));
	info(
		ctx,
		cmd,
		format!("Distance between the corners: {:.2}", (((w - 1).pow(2) + (h - 1).pow(2) + (l - 1).pow(2)) as f64).sqrt()),
	);
	info(ctx, cmd, format!("Blocks: {}", region.volume()));
	Ok(())
}

fn count(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let mask: Mask = actor.mask(args(cmd).required(0, "//count <mask>")?)?;
	let region = selection(ctx, &actor)?;
	let found = run_edit(ctx, &actor, |edit| Ok(region.iter().filter(|p| mask.test(edit.get_or_air(*p))).count()))?;
	info(ctx, cmd, format!("Counted: {found}"));
	Ok(())
}

fn distr(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	// With `-d`, the block states count separately.
	let by_state = args(cmd).flag('d');
	let region = selection(ctx, &actor)?;
	let counts = run_edit(ctx, &actor, |edit| {
		let mut counts: HashMap<String, u64> = HashMap::new();
		for pos in region.iter() {
			let state = edit.get_or_air(pos);
			let name = if by_state {
				state_string(state)
			} else {
				block_name(state).map(str::to_string)
			};
			*counts.entry(name.unwrap_or_else(|| "unknown".into())).or_default() += 1;
		}
		Ok(counts)
	})?;
	let total: u64 = counts.values().sum();
	let mut sorted: Vec<(String, u64)> = counts.into_iter().collect();
	sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
	info(ctx, cmd, format!("# total blocks: {total}"));
	for (name, n) in sorted.iter().take(20) {
		let name = name.strip_prefix("minecraft:").unwrap_or(name);
		info(ctx, cmd, format!("{n:>8} ({:.3}%) {name}", *n as f64 * 100.0 / total.max(1) as f64));
	}
	if sorted.len() > 20 {
		info(ctx, cmd, format!("and {} more block types", sorted.len() - 20));
	}
	Ok(())
}
