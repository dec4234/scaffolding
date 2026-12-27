//! Generation commands: spheres, cylinders and pyramids at the position of the player.

use super::{actor, add, args, check_radius, info, run_edit};
use crate::args::{Slot, parse_float};
use crate::shapes;
use scaffolding_core::{CommandContext, CommandError, CommandResult, GameContext};

const RADII: Slot = Slot::Words(&["3", "5", "10"]);

pub(super) fn register(ctx: &mut GameContext) {
	add(ctx, &["/sphere"], "generation.sphere", &[Slot::Pattern, RADII, Slot::Words(&["no", "yes"])], &[], sphere);
	add(ctx, &["/hsphere"], "generation.sphere", &[Slot::Pattern, RADII, Slot::Words(&["no", "yes"])], &[], hsphere);
	add(ctx, &["/cyl"], "generation.cylinder", &[Slot::Pattern, RADII, Slot::Words(&["1", "5", "10"])], &[], cyl);
	add(ctx, &["/hcyl"], "generation.cylinder", &[Slot::Pattern, RADII, Slot::Words(&["1", "5", "10"])], &[], hcyl);
	add(ctx, &["/pyramid"], "generation.pyramid", &[Slot::Pattern, RADII], &[], pyramid);
	add(ctx, &["/hpyramid"], "generation.pyramid", &[Slot::Pattern, RADII], &[], hpyramid);
}

/// Read radii such as `5` or `5,3,5`: one value for all axes, or one value for each axis.
fn radii<const N: usize>(text: &str) -> Result<[f64; N], CommandError> {
	let values: Vec<f64> = text.split(',').map(parse_float).collect::<Result<_, _>>()?;
	match values[..] {
		[r] => Ok([r; N]),
		_ if values.len() == N => Ok(std::array::from_fn(|i| values[i])),
		_ => Err(CommandError::new(format!("Use one radius, or {N} radii separated by commas"))),
	}
}

fn sphere_command(ctx: &mut GameContext, cmd: &CommandContext, filled: bool) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let usage = "//sphere <pattern> <radius>[,<radius>,<radius>] [raised]";
	let pattern = actor.pattern(args.required(0, usage)?)?;
	let [rx, ry, rz] = radii::<3>(args.required(1, usage)?)?;
	for r in [rx, ry, rz] {
		check_radius(ctx, r)?;
	}
	let raised = args.get(2).is_some_and(|r| matches!(r.to_ascii_lowercase().as_str(), "yes" | "y" | "true"));
	let mut center = actor.block();
	if raised {
		center = center.offset(0, ry as i32, 0);
	}
	let changed = run_edit(ctx, &actor, |edit| shapes::sphere(edit, center, &pattern, (rx, ry, rz), filled))?;
	info(ctx, cmd, format!("{changed} blocks have been created."));
	Ok(())
}

fn sphere(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	sphere_command(ctx, cmd, true)
}

fn hsphere(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	sphere_command(ctx, cmd, false)
}

fn cyl_command(ctx: &mut GameContext, cmd: &CommandContext, filled: bool) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let usage = "//cyl <pattern> <radius>[,<radius>] [height]";
	let pattern = actor.pattern(args.required(0, usage)?)?;
	let [rx, rz] = radii::<2>(args.required(1, usage)?)?;
	check_radius(ctx, rx)?;
	check_radius(ctx, rz)?;
	let height = args.int_or(2, 1)?;
	let max = crate::session::config(ctx).max_radius * 2;
	if height == 0 || height.abs() > max {
		return Err(CommandError::new(format!("The height must be from 1 to {max} (or negative, to go down)")));
	}
	let base = actor.block();
	let changed = run_edit(ctx, &actor, |edit| shapes::cylinder(edit, base, &pattern, (rx, rz), height, filled))?;
	info(ctx, cmd, format!("{changed} blocks have been created."));
	Ok(())
}

fn cyl(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	cyl_command(ctx, cmd, true)
}

fn hcyl(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	cyl_command(ctx, cmd, false)
}

fn pyramid_command(ctx: &mut GameContext, cmd: &CommandContext, filled: bool) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let usage = "//pyramid <pattern> <size>";
	let pattern = actor.pattern(args.required(0, usage)?)?;
	let size = args.int_or(1, 0)?;
	check_radius(ctx, size as f64)?;
	if size < 1 {
		return Err("The size must be 1 or more".into());
	}
	let base = actor.block();
	let changed = run_edit(ctx, &actor, |edit| shapes::pyramid(edit, base, &pattern, size, filled))?;
	info(ctx, cmd, format!("{changed} blocks have been created."));
	Ok(())
}

fn pyramid(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	pyramid_command(ctx, cmd, true)
}

fn hpyramid(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	pyramid_command(ctx, cmd, false)
}
