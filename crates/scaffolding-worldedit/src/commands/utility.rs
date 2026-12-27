//! Utility commands: fills, drains, removal and replacement near the player, snow, entities,
//! and the calculator.

use super::{Actor, actor, add, args, check_radius, height_of, info, run_edit};
use crate::args::{Slot, parse_float, parse_int};
use crate::calc;
use crate::edit::EditSession;
use crate::pattern::is_solid;
use crate::region::Cuboid;
use crate::shapes;
use scaffolding_core::instance::block::{block_name, default_state, is_air, property, with_property};
use scaffolding_core::{BlockPos, CommandContext, CommandError, CommandResult, EntityId, GameContext};

const RADII: Slot = Slot::Words(&["5", "10", "20"]);

pub(super) fn register(ctx: &mut GameContext) {
	add(ctx, &["/fill"], "fill", &[Slot::Pattern, RADII, Slot::Words(&["1", "5"])], &[], fill);
	add(ctx, &["/fillr"], "fill.recursive", &[Slot::Pattern, RADII, Slot::Words(&["5", "10"])], &[], fillr);
	add(ctx, &["/drain"], "drain", &[RADII], &["-w"], drain);
	add(ctx, &["fixwater", "/fixwater"], "fixwater", &[RADII], &[], fixwater);
	add(ctx, &["fixlava", "/fixlava"], "fixlava", &[RADII], &[], fixlava);
	add(
		ctx,
		&["removeabove", "/removeabove"],
		"removeabove",
		&[Slot::Words(&["1", "5"]), Slot::Words(&["10", "50"])],
		&[],
		remove_above,
	);
	add(
		ctx,
		&["removebelow", "/removebelow"],
		"removebelow",
		&[Slot::Words(&["1", "5"]), Slot::Words(&["10", "50"])],
		&[],
		remove_below,
	);
	add(ctx, &["removenear", "/removenear"], "removenear", &[Slot::Mask, RADII], &[], remove_near);
	add(ctx, &["replacenear", "/replacenear"], "replacenear", &[RADII, Slot::Mask, Slot::Pattern], &[], replace_near);
	add(ctx, &["snow", "/snow"], "snow", &[RADII], &[], snow);
	add(ctx, &["thaw", "/thaw"], "thaw", &[RADII], &[], thaw);
	add(ctx, &["ex", "/ex", "ext", "extinguish"], "extinguish", &[RADII], &[], extinguish);
	add(ctx, &["green", "/green"], "green", &[RADII], &[], green);
	add(ctx, &["butcher"], "butcher", &[Slot::Words(&["10", "50", "-1"])], &[], butcher);
	add(
		ctx,
		&["remove", "rem", "rement"],
		"remove",
		&[Slot::Words(&["items", "arrows", "all"]), Slot::Words(&["10", "50", "-1"])],
		&[],
		remove,
	);
	add(ctx, &["/calc", "/eval", "/calculate"], "calc", &[Slot::Words(&["1+1"])], &[], calculate);
}

fn done(ctx: &GameContext, cmd: &CommandContext, changed: usize) -> CommandResult {
	info(ctx, cmd, format!("{changed} blocks have been changed."));
	Ok(())
}

/// Read a radius at `index` and check it.
fn radius(ctx: &GameContext, args: &crate::args::Args, index: usize, default: i32) -> Result<i32, CommandError> {
	let radius = args.int_or(index, default)?;
	check_radius(ctx, radius as f64)?;
	Ok(radius)
}

fn fill_command(ctx: &mut GameContext, cmd: &CommandContext, default_depth: Option<i32>) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let usage = "//fill <pattern> <radius> [depth]";
	let pattern = actor.pattern(args.required(0, usage)?)?;
	let radius = parse_int(args.required(1, usage)?)?;
	check_radius(ctx, radius as f64)?;
	let depth = match args.get(2) {
		Some(text) => parse_int(text)?,
		None => default_depth.unwrap_or(radius),
	}
	.max(1);
	let start = actor.block();
	let changed = run_edit(ctx, &actor, |edit| {
		for pos in shapes::flood(edit, start, radius, depth, is_air) {
			edit.set_pattern(pos, &pattern)?;
		}
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

fn fill(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	fill_command(ctx, cmd, Some(1))
}

fn fillr(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	fill_command(ctx, cmd, None)
}

fn is_named(state: i32, name: &str) -> bool {
	block_name(state).and_then(|n| n.strip_prefix("minecraft:")) == Some(name)
}

fn drain(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let radius = radius(ctx, &args, 0, 10)?;
	let waterlogged = args.flag('w');
	let start = actor.block();
	let is_liquid = |s: i32| is_named(s, "water") || is_named(s, "lava") || (waterlogged && property(s, "waterlogged") == Some("true"));
	let changed = run_edit(ctx, &actor, |edit| {
		for pos in shapes::flood_sphere(edit, start, radius, is_liquid) {
			let state = edit.get_or_air(pos);
			let new = if property(state, "waterlogged") == Some("true") {
				with_property(state, "waterlogged", "false").unwrap_or(state)
			} else {
				0
			};
			edit.set(pos, new)?;
		}
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

/// Make the liquid near the player still: a fill of the liquid and the air at and below the
/// player with liquid sources.
fn fix_liquid(ctx: &mut GameContext, cmd: &CommandContext, liquid: &str) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let radius = radius(ctx, &args(cmd), 0, 10)?;
	let source = default_state(liquid).ok_or("Unknown liquid")?;
	let start = actor.block();
	let changed = run_edit(ctx, &actor, |edit| {
		let positions = shapes::flood(edit, start, radius, radius.max(1), |s| is_air(s) || is_named(s, liquid));
		for pos in positions {
			edit.set(pos, source)?;
		}
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

fn fixwater(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	fix_liquid(ctx, cmd, "water")
}

fn fixlava(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	fix_liquid(ctx, cmd, "lava")
}

/// Set the blocks of a box to air.
fn clear_box(ctx: &mut GameContext, cmd: &CommandContext, actor: &Actor, region: Cuboid) -> CommandResult {
	let changed = run_edit(ctx, actor, |edit| {
		for pos in region.iter() {
			edit.set(pos, 0)?;
		}
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

fn remove_vertical(ctx: &mut GameContext, cmd: &CommandContext, up: bool) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let size = (args.int_or(0, 1)? - 1).max(0);
	check_radius(ctx, size as f64)?;
	let (min_y, max_y) = height_of(ctx, &actor);
	let here = actor.block();
	let region = if up {
		let height = args.get(1).map(parse_int).transpose()?.unwrap_or(max_y - here.y);
		Cuboid::new(
			BlockPos::new(here.x - size, here.y, here.z - size),
			BlockPos::new(here.x + size, (here.y + height.max(1) - 1).min(max_y), here.z + size),
		)
	} else {
		let height = args.get(1).map(parse_int).transpose()?.unwrap_or(here.y - min_y);
		Cuboid::new(
			BlockPos::new(here.x - size, here.y - 1, here.z - size),
			BlockPos::new(here.x + size, (here.y - height.max(1)).max(min_y), here.z + size),
		)
	};
	clear_box(ctx, cmd, &actor, region)
}

fn remove_above(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	remove_vertical(ctx, cmd, true)
}

fn remove_below(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	remove_vertical(ctx, cmd, false)
}

/// The box with a radius around the player.
fn around(actor: &Actor, radius: i32) -> Cuboid {
	let here = actor.block();
	Cuboid::new(here.offset(-radius, -radius, -radius), here.offset(radius, radius, radius))
}

fn remove_near(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let mask = actor.mask(args.required(0, "/removenear <mask> [radius]")?)?;
	let radius = radius(ctx, &args, 1, 50)?;
	let region = around(&actor, radius);
	let changed = run_edit(ctx, &actor, |edit| {
		for pos in region.iter() {
			if mask.test(edit.get_or_air(pos)) {
				edit.set(pos, 0)?;
			}
		}
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

fn replace_near(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let usage = "/replacenear <radius> [from] <to>";
	let radius = parse_int(args.required(0, usage)?)?;
	check_radius(ctx, radius as f64)?;
	let (mask, pattern) = match args.len() {
		2 => (actor.mask("#existing")?, actor.pattern(args.required(1, usage)?)?),
		3 => (actor.mask(args.required(1, usage)?)?, actor.pattern(args.required(2, usage)?)?),
		_ => return Err(CommandError::new(format!("Usage: {usage}"))),
	};
	let region = around(&actor, radius);
	let changed = run_edit(ctx, &actor, |edit| {
		for pos in region.iter() {
			if mask.test(edit.get_or_air(pos)) {
				edit.set_pattern(pos, &pattern)?;
			}
		}
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

/// Run `f` on the columns of a cylinder around the player, with the top block of each column
/// (from the radius above the player down to the radius below).
fn each_column(edit: &mut EditSession, center: BlockPos, radius: i32, mut f: impl FnMut(&mut EditSession, BlockPos, i32) -> Result<(), CommandError>) -> Result<(), CommandError> {
	let (min_y, max_y) = edit.height();
	for x in -radius..=radius {
		for z in -radius..=radius {
			if x * x + z * z > radius * radius {
				continue;
			}
			let top = (center.y + radius).min(max_y);
			let bottom = (center.y - radius).max(min_y);
			if let Some((y, state)) = shapes::top_block(edit, center.x + x, center.z + z, bottom, top) {
				f(edit, BlockPos::new(center.x + x, y, center.z + z), state)?;
			}
		}
	}
	Ok(())
}

fn snow(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let radius = radius(ctx, &args(cmd), 0, 10)?;
	let (snow, ice) = (default_state("snow").unwrap_or(0), default_state("ice").unwrap_or(0));
	let water = default_state("water").unwrap_or(0);
	let center = actor.block();
	let changed = run_edit(ctx, &actor, |edit| {
		each_column(edit, center, radius, |edit, pos, state| {
			if state == water {
				edit.set(pos, ice)?;
			} else if is_solid(state) && !is_named(state, "snow") && !is_named(state, "ice") {
				edit.set(pos.offset(0, 1, 0), snow)?;
			}
			Ok(())
		})?;
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

fn thaw(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let radius = radius(ctx, &args(cmd), 0, 10)?;
	let water = default_state("water").unwrap_or(0);
	let center = actor.block();
	let changed = run_edit(ctx, &actor, |edit| {
		each_column(edit, center, radius, |edit, pos, state| {
			if is_named(state, "snow") {
				edit.set(pos, 0)?;
			} else if is_named(state, "ice") {
				edit.set(pos, water)?;
			}
			Ok(())
		})?;
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

fn green(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let radius = radius(ctx, &args(cmd), 0, 10)?;
	let grass = default_state("grass_block").unwrap_or(0);
	let center = actor.block();
	let changed = run_edit(ctx, &actor, |edit| {
		each_column(edit, center, radius, |edit, pos, state| {
			if is_named(state, "dirt") {
				edit.set(pos, grass)?;
			}
			Ok(())
		})?;
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

fn extinguish(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let radius = radius(ctx, &args(cmd), 0, 40)?;
	let region = around(&actor, radius);
	let changed = run_edit(ctx, &actor, |edit| {
		for pos in region.iter() {
			let state = edit.get_or_air(pos);
			if is_named(state, "fire") || is_named(state, "soul_fire") {
				edit.set(pos, 0)?;
			}
		}
		Ok(edit.changed())
	})?;
	done(ctx, cmd, changed)
}

/// Remove the entities near the player that `select` accepts. A radius of -1 is the whole
/// world.
fn remove_entities(ctx: &mut GameContext, actor: &Actor, radius: f64, select: impl Fn(&scaffolding_core::Entity) -> bool) -> usize {
	let ids: Vec<EntityId> = ctx
		.entities
		.in_instance(actor.instance)
		.filter(|(_, e)| {
			let p = e.position();
			let d2 = (p.x - actor.position.x).powi(2) + (p.y - actor.position.y).powi(2) + (p.z - actor.position.z).powi(2);
			(radius < 0.0 || d2 <= radius * radius) && select(e)
		})
		.map(|(id, _)| id)
		.collect();
	ids.into_iter().filter(|id| ctx.remove_entity(*id).is_some()).count()
}

fn entity_radius(ctx: &GameContext, text: Option<&str>) -> Result<f64, CommandError> {
	let radius = text.map_or(Ok(-1.0), parse_float)?;
	if radius >= 0.0 {
		check_radius(ctx, radius)?;
	}
	Ok(radius)
}

fn butcher(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let radius = entity_radius(ctx, args(cmd).get(0))?;
	// Mobs: entities with health. NPCs (with a player profile) stay.
	let killed = remove_entities(ctx, &actor, radius, |e| e.health().is_some() && e.profile().is_none());
	info(ctx, cmd, format!("Killed {killed} mobs."));
	Ok(())
}

fn remove(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let kind = args.required(0, "/remove <items|arrows|all|entity type> <radius>")?.to_ascii_lowercase();
	let radius = entity_radius(ctx, args.get(1))?;
	let removed = match kind.as_str() {
		"items" => remove_entities(ctx, &actor, radius, |e| e.dropped_item().is_some()),
		"arrows" => remove_entities(ctx, &actor, radius, |e| {
			matches!(e.entity_type().name(), "minecraft:arrow" | "minecraft:spectral_arrow" | "minecraft:trident")
		}),
		"all" => remove_entities(ctx, &actor, radius, |e| e.health().is_none() && e.profile().is_none()),
		name => {
			let kind = scaffolding_core::EntityType::from_name(name).ok_or_else(|| CommandError::new(format!("Unknown entity type: {name}")))?;
			if kind == scaffolding_core::EntityType::player() {
				return Err("Players cannot be removed".into());
			}
			remove_entities(ctx, &actor, radius, |e| e.entity_type() == kind)
		}
	};
	info(ctx, cmd, format!("Marked {removed} entities for removal."));
	Ok(())
}

fn calculate(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let text = cmd.args.string("args").ok_or("Usage: //calc <expression>")?;
	let value = calc::evaluate(text).map_err(CommandError::new)?;
	info(ctx, cmd, format!("{text} = {value}"));
	Ok(())
}
