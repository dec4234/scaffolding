//! Region commands: they change the blocks of the selection.

use super::{actor, add, args, info, run_edit, selection, with_session};
use crate::args::{Slot, parse_float};
use crate::clipboard::Clipboard;
use crate::pattern::{Mask, Pattern};
use crate::region::{Cuboid, Direction};
use crate::shapes::{self, TREE_TYPES};
use scaffolding_core::instance::block::{block_name, default_state, is_air};
use scaffolding_core::{BlockPos, Chunk, ChunkPos, CommandContext, CommandError, CommandResult, GameContext};

const NUMBERS: Slot = Slot::Words(&["1", "2", "5"]);

pub(super) fn register(ctx: &mut GameContext) {
	add(ctx, &["/set"], "region.set", &[Slot::Pattern], &[], set);
	add(ctx, &["/replace", "/re", "/rep"], "region.replace", &[Slot::Mask, Slot::Pattern], &[], replace);
	add(ctx, &["/overlay"], "region.overlay", &[Slot::Pattern], &[], overlay);
	add(ctx, &["/walls"], "region.walls", &[Slot::Pattern], &[], walls);
	add(ctx, &["/outline", "/faces"], "region.faces", &[Slot::Pattern], &[], faces);
	add(ctx, &["/center", "/middle"], "region.center", &[Slot::Pattern], &[], center);
	add(ctx, &["/naturalize"], "region.naturalize", &[], &[], naturalize);
	add(ctx, &["/line"], "region.line", &[Slot::Pattern, NUMBERS], &[], line);
	add(ctx, &["/smooth"], "region.smooth", &[NUMBERS, Slot::Mask], &[], smooth);
	add(ctx, &["/move"], "region.move", &[NUMBERS, Slot::Direction, Slot::Pattern], &["-s", "-a"], move_region);
	add(ctx, &["/stack"], "region.stack", &[NUMBERS, Slot::Direction], &["-s", "-a"], stack);
	add(ctx, &["/hollow"], "region.hollow", &[NUMBERS, Slot::Pattern], &[], hollow);
	add(ctx, &["/regen"], "regen", &[], &[], regen);
	add(ctx, &["/forest"], "region.forest", &[Slot::Words(TREE_TYPES), Slot::Words(&["5", "10", "20"])], &[], forest);
	add(ctx, &["/flora"], "region.flora", &[Slot::Words(&["5", "10", "20"])], &[], flora);
}

fn done(ctx: &GameContext, cmd: &CommandContext, changed: usize) -> CommandResult {
	info(ctx, cmd, format!("Operation completed ({changed} blocks affected)."));
	Ok(())
}

/// Put a pattern at the positions of the selection that `include` accepts.
fn fill_region(ctx: &mut GameContext, cmd: &CommandContext, pattern_index: usize, usage: &str, include: impl Fn(&Cuboid, BlockPos) -> bool) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let pattern = actor.pattern(args(cmd).required(pattern_index, usage)?)?;
	let region = selection(ctx, &actor)?;
	let changed = run_edit(ctx, &actor, |edit| {
		for pos in region.iter().filter(|p| include(&region, *p)) {
			edit.set_pattern(pos, &pattern)?;
		}
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

fn set(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	fill_region(ctx, cmd, 0, "//set <pattern>", |_, _| true)
}

fn walls(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	fill_region(ctx, cmd, 0, "//walls <pattern>", |r, p| r.is_face(p, true))
}

fn faces(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	fill_region(ctx, cmd, 0, "//faces <pattern>", |r, p| r.is_face(p, false))
}

fn center(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	// The center is one block on an axis with an odd size, and two blocks on an axis with an
	// even size.
	let middle = |min: i32, max: i32, v: i32| {
		let sum = min + max;
		v == sum.div_euclid(2) || v == (sum + 1).div_euclid(2)
	};
	fill_region(ctx, cmd, 0, "//center <pattern>", move |r, p| {
		middle(r.min.x, r.max.x, p.x) && middle(r.min.y, r.max.y, p.y) && middle(r.min.z, r.max.z, p.z)
	})
}

fn replace(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let usage = "//replace [from] <to>";
	let (from, to) = match args.len() {
		0 => return Err(CommandError::new(format!("Usage: {usage}"))),
		1 => (Mask::parse("#existing", None).map_err(CommandError::new)?, actor.pattern(args.required(0, usage)?)?),
		_ => (actor.mask(args.required(0, usage)?)?, actor.pattern(args.required(1, usage)?)?),
	};
	let region = selection(ctx, &actor)?;
	let changed = run_edit(ctx, &actor, |edit| {
		for pos in region.iter() {
			if from.test(edit.get_or_air(pos)) {
				edit.set_pattern(pos, &to)?;
			}
		}
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

fn overlay(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let pattern = actor.pattern(args(cmd).required(0, "//overlay <pattern>")?)?;
	let region = selection(ctx, &actor)?;
	let changed = run_edit(ctx, &actor, |edit| {
		for (x, z) in region.columns() {
			let Some((y, _)) = shapes::top_block(edit, x, z, region.min.y, region.max.y) else { continue };
			edit.set_pattern(BlockPos::new(x, y + 1, z), &pattern)?;
		}
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

fn naturalize(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let region = selection(ctx, &actor)?;
	let natural = [
		"minecraft:grass_block",
		"minecraft:dirt",
		"minecraft:stone",
		"minecraft:coarse_dirt",
		"minecraft:podzol",
		"minecraft:mycelium",
		"minecraft:rooted_dirt",
	];
	let (grass, dirt, stone) = (default_state("grass_block").unwrap_or(0), default_state("dirt").unwrap_or(0), default_state("stone").unwrap_or(0));
	let changed = run_edit(ctx, &actor, |edit| {
		for (x, z) in region.columns() {
			// The depth below the first natural block of the column.
			let mut depth = None;
			for y in (region.min.y..=region.max.y).rev() {
				let pos = BlockPos::new(x, y, z);
				let state = edit.get_or_air(pos);
				if !block_name(state).is_some_and(|n| natural.contains(&n)) {
					if is_air(state) {
						depth = None;
					}
					continue;
				}
				let d = depth.map_or(0, |d: i32| d + 1);
				depth = Some(d);
				edit.set(
					pos,
					if d == 0 {
						grass
					} else if d <= 3 {
						dirt
					} else {
						stone
					},
				)?;
			}
		}
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

fn line(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let pattern = actor.pattern(args.required(0, "//line <pattern> [thickness]")?)?;
	let thickness = args.int_or(1, 0)?;
	if !(0..=16).contains(&thickness) {
		return Err("The thickness must be from 0 to 16".into());
	}
	selection(ctx, &actor)?;
	let (a, b) = with_session(ctx, actor.id, |s| (s.pos1, s.pos2))?;
	let (Some(a), Some(b)) = (a, b) else { return Err("Set both positions first".into()) };
	let changed = run_edit(ctx, &actor, |edit| shapes::line(edit, a, b, &pattern, thickness))?;
	done(ctx, cmd, changed)
}

fn smooth(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let iterations = args.int_or(0, 1)?;
	if !(1..=32).contains(&iterations) {
		return Err("The iterations must be from 1 to 32".into());
	}
	let mask = args.get(1).map(|m| actor.mask(m)).transpose()?;
	let region = selection(ctx, &actor)?;
	let changed = run_edit(ctx, &actor, |edit| shapes::smooth(edit, region, iterations, mask.as_ref()))?;
	done(ctx, cmd, changed)
}

fn move_region(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let count = args.int_or(0, 1)?;
	let direction: Direction = actor.direction(args.get(1))?;
	let leave = args.get(2).map(|p| actor.pattern(p)).transpose()?.unwrap_or(Pattern::Single(0));
	let (shift_selection, skip_air) = (args.flag('s'), args.flag('a'));
	let region = selection(ctx, &actor)?;
	let (dx, dy, dz) = direction.times(count);
	let changed = run_edit(ctx, &actor, |edit| {
		let copy = Clipboard::copy(edit.instance(), region, region.min);
		for pos in region.iter() {
			edit.set_pattern(pos, &leave)?;
		}
		copy.paste(edit, region.min.offset(dx, dy, dz), skip_air)?;
		Ok(edit.changed())
	})?;
	if shift_selection {
		let mut moved = region;
		moved.shift(dx, dy, dz);
		with_session(ctx, actor.id, |s| s.select(actor.instance, moved))?;
	}
	done(ctx, cmd, changed)
}

fn stack(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let count = args.int_or(0, 1)?;
	if !(1..=1000).contains(&count) {
		return Err("The count must be from 1 to 1000".into());
	}
	let direction = actor.direction(args.get(1))?;
	let (shift_selection, skip_air) = (args.flag('s'), args.flag('a'));
	let region = selection(ctx, &actor)?;
	let (w, h, l) = region.size();
	let step = (direction.dx * w, direction.dy * h, direction.dz * l);
	let changed = run_edit(ctx, &actor, |edit| {
		let copy = Clipboard::copy(edit.instance(), region, region.min);
		for i in 1..=count {
			copy.paste(edit, region.min.offset(step.0 * i, step.1 * i, step.2 * i), skip_air)?;
		}
		Ok(edit.changed())
	})?;
	if shift_selection {
		let mut moved = region;
		moved.shift(step.0 * count, step.1 * count, step.2 * count);
		with_session(ctx, actor.id, |s| s.select(actor.instance, moved))?;
	}
	done(ctx, cmd, changed)
}

fn hollow(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let thickness = args.int_or(0, 1)?;
	if !(1..=16).contains(&thickness) {
		return Err("The thickness must be from 1 to 16".into());
	}
	let pattern = args.get(1).map(|p| actor.pattern(p)).transpose()?.unwrap_or(Pattern::Single(0));
	let region = selection(ctx, &actor)?;
	let changed = run_edit(ctx, &actor, |edit| shapes::hollow(edit, region, thickness, &pattern))?;
	done(ctx, cmd, changed)
}

fn regen(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let region = selection(ctx, &actor)?;
	let changed = run_edit(ctx, &actor, |edit| {
		let generator = edit.instance().generator();
		let dimension = edit.instance().dimension_type;
		for cx in region.min.x.div_euclid(16)..=region.max.x.div_euclid(16) {
			for cz in region.min.z.div_euclid(16)..=region.max.z.div_euclid(16) {
				let pos = ChunkPos::new(cx, cz);
				let mut chunk = Chunk::new(pos, &dimension);
				generator.generate(pos, &mut chunk);
				let (x0, z0) = ((cx * 16).max(region.min.x), (cz * 16).max(region.min.z));
				let (x1, z1) = ((cx * 16 + 15).min(region.max.x), (cz * 16 + 15).min(region.max.z));
				for y in region.min.y..=region.max.y {
					for z in z0..=z1 {
						for x in x0..=x1 {
							let state = chunk.block((x & 15) as u8, y, (z & 15) as u8).unwrap_or(0);
							edit.set(BlockPos::new(x, y, z), state)?;
						}
					}
				}
			}
		}
		Ok(edit.changed())
	})?;
	info(ctx, cmd, format!("Region regenerated ({changed} blocks affected)."));
	Ok(())
}

fn density(text: Option<&str>, default: f64) -> Result<f64, CommandError> {
	let value = text.map_or(Ok(default), parse_float)?;
	if !(0.0..=100.0).contains(&value) {
		return Err("The density must be from 0 to 100".into());
	}
	Ok(value / 100.0)
}

fn forest(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let kind = args.get(0).unwrap_or("oak").to_ascii_lowercase();
	if !TREE_TYPES.contains(&kind.as_str()) {
		return Err(CommandError::new(format!("Unknown tree type. Use one of: {}", TREE_TYPES.join(", "))));
	}
	let density = density(args.get(1), 5.0)?;
	let region = selection(ctx, &actor)?;
	let trees = run_edit(ctx, &actor, |edit| shapes::forest(edit, region, &kind, density))?;
	info(ctx, cmd, format!("{trees} trees created."));
	Ok(())
}

fn flora(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let density = density(args(cmd).get(0), 10.0)?;
	let region = selection(ctx, &actor)?;
	let changed = run_edit(ctx, &actor, |edit| shapes::flora(edit, region, density))?;
	info(ctx, cmd, format!("{changed} flora created."));
	Ok(())
}
