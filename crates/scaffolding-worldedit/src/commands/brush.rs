//! Brushes: a right click with an item that has a brush edits the block in view.

use super::navigation::trace;
use super::{Actor, actor, add, args, info, info_to, require, run_edit_with, with_session};
use crate::args::{Slot, parse_float};
use crate::region::Cuboid;
use crate::session::{Brush, BrushShape, config};
use crate::shapes;
use scaffolding_core::{CommandContext, CommandError, CommandResult, GameContext, PlayerId};

const RADII: Slot = Slot::Words(&["2", "3", "5"]);

pub(super) fn register(ctx: &mut GameContext) {
	add(
		ctx,
		&["brush", "br", "/brush", "/br"],
		"brush",
		&[Slot::Words(&["sphere", "cylinder", "smooth"]), Slot::Pattern, RADII, Slot::Words(&["1", "3", "5"])],
		&["-h"],
		brush,
	);
	add(ctx, &["mask", "/mask"], "brush.options.mask", &[Slot::Mask], &[], mask);
	add(ctx, &["none", "/none"], "brush.none", &[], &[], none);
}

/// The item in the main hand, for a brush.
fn held_item(actor: &Actor) -> Result<i32, CommandError> {
	actor.item.ok_or_else(|| CommandError::new("Hold an item to bind the brush to"))
}

fn brush_radius(ctx: &GameContext, text: Option<&str>, default: f64) -> Result<f64, CommandError> {
	let radius = text.map_or(Ok(default), parse_float)?;
	let max = config(ctx).max_brush_radius as f64;
	if !(0.0..=max).contains(&radius) {
		return Err(CommandError::new(format!("The brush radius must be from 0 to {max}")));
	}
	Ok(radius)
}

fn brush(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let args = args(cmd);
	let item = held_item(&actor)?;
	let hollow = args.flag('h');
	let usage = "/brush <sphere|cylinder|smooth> ...";
	let shape = args.required(0, usage)?.to_ascii_lowercase();
	let node = match shape.as_str() {
		"sphere" | "s" => Some("brush.sphere"),
		"cylinder" | "cyl" | "c" => Some("brush.cylinder"),
		"smooth" => Some("brush.smooth"),
		_ => None,
	};
	if let Some(node) = node {
		require(ctx, cmd, node)?;
	}
	let brush = match shape.as_str() {
		"sphere" | "s" => Brush {
			shape: BrushShape::Sphere {
				hollow,
			},
			pattern: Some(actor.pattern(args.required(1, "/brush sphere <pattern> [radius] [-h]")?)?),
			radius: brush_radius(ctx, args.get(2), 2.0)?,
			mask: None,
		},
		"cylinder" | "cyl" | "c" => {
			let height = args.int_or(3, 1)?;
			if !(1..=config(ctx).max_brush_radius * 2).contains(&height) {
				return Err("The brush height is too large".into());
			}
			Brush {
				shape: BrushShape::Cylinder {
					height,
					hollow,
				},
				pattern: Some(actor.pattern(args.required(1, "/brush cylinder <pattern> [radius] [height] [-h]")?)?),
				radius: brush_radius(ctx, args.get(2), 2.0)?,
				mask: None,
			}
		}
		"smooth" => {
			// `/brush smooth [radius] [iterations]`: the pattern slot is the radius.
			let iterations = args.int_or(2, 4)?;
			if !(1..=32).contains(&iterations) {
				return Err("The iterations must be from 1 to 32".into());
			}
			Brush {
				shape: BrushShape::Smooth {
					iterations,
				},
				pattern: None,
				radius: brush_radius(ctx, args.get(1), 2.0)?,
				mask: None,
			}
		}
		other => return Err(CommandError::new(format!("Unknown brush: {other}. Use sphere, cylinder or smooth"))),
	};
	let radius = brush.radius;
	with_session(ctx, actor.id, |s| s.brushes.insert(item, brush))?;
	info(ctx, cmd, format!("Brush bound to your item (radius {radius}). Right click to use it."));
	Ok(())
}

fn mask(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let item = held_item(&actor)?;
	let text = cmd.args.string("args").map(str::trim).filter(|t| !t.is_empty());
	let mask = text.map(|t| actor.mask(t)).transpose()?;
	let set = mask.is_some();
	let found = with_session(ctx, actor.id, |s| s.brushes.get_mut(&item).map(|b| b.mask = mask))?;
	found.ok_or("Your item has no brush")?;
	info(
		ctx,
		cmd,
		if set {
			"Brush mask set."
		} else {
			"Brush mask disabled."
		},
	);
	Ok(())
}

fn none(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let actor = actor(ctx, cmd)?;
	let item = held_item(&actor)?;
	let removed = with_session(ctx, actor.id, |s| s.brushes.remove(&item))?;
	removed.ok_or("Your item has no brush")?;
	info(ctx, cmd, "Brush unbound from your item.");
	Ok(())
}

/// Use the brush of the item in the main hand. Returns false if the item has no brush.
pub(crate) fn use_brush(ctx: &mut GameContext, player: PlayerId) -> bool {
	let Ok(actor) = Actor::of(ctx, player) else { return false };
	let Some(item) = actor.item else { return false };
	let Ok(Some(brush)) = with_session(ctx, player, |s| s.brushes.get(&item).cloned()) else {
		return false;
	};
	if !ctx.has_permission_or_level(player, "worldedit.brush", 2) {
		return false;
	}
	let Some((target, _)) = trace(ctx, &actor, 300.0) else {
		info_to(ctx, player, "No block in sight!");
		return true;
	};
	let Ok((limit, global)) = with_session(ctx, player, |s| (s.limit, s.global_mask.clone())) else {
		return true;
	};
	let mask = brush.mask.clone().or(global);
	let result = run_edit_with(ctx, &actor, limit, mask, |edit| {
		let r = brush.radius;
		match &brush.shape {
			BrushShape::Sphere {
				hollow,
			} => {
				let pattern = brush.pattern.as_ref().ok_or("The brush has no pattern")?;
				shapes::sphere(edit, target, pattern, (r, r, r), !hollow)
			}
			BrushShape::Cylinder {
				height,
				hollow,
			} => {
				let pattern = brush.pattern.as_ref().ok_or("The brush has no pattern")?;
				shapes::cylinder(edit, target, pattern, (r, r), *height, !hollow)
			}
			BrushShape::Smooth {
				iterations,
			} => {
				let ri = r.ceil() as i32;
				let region = Cuboid::new(target.offset(-ri, -ri, -ri), target.offset(ri, ri, ri));
				shapes::smooth(edit, region, *iterations, None)
			}
		}
	});
	if let Err(e) = result
		&& let Some(p) = ctx.players.get(player)
	{
		p.send_message(e.0.color(scaffolding_core::TextColor::Red));
	}
	true
}
