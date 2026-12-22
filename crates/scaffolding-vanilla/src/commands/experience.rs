//! `/experience` and `/xp`: add, set and query the experience of players.
//!
//! ```text
//! /experience add <targets> <amount> [points|levels]
//! /experience set <targets> <amount> [points|levels]
//! /experience query <target> points|levels
//! ```
//!
//! The command uses `crate::experience` (`Experience::add_points`, `add_levels`, `set_level` and
//! `set_points`), and the client gets the new bar at once. The vanilla rules apply:
//!
//! - `add` with a negative amount removes points or levels. Below level 0, all values become 0.
//! - Levels keep the progress of the bar.
//! - `set ... points` sets the points in the current level. It fails for a player if the points
//!   fill the bar of the level.
//!
//! `VanillaCommandsPlugin` calls `crate::experience::enable`, so the experience is saved with
//! the player data. If you use only `register`, call `enable` yourself.

use super::target::{describe_players, players, players_argument};
use super::tell;
use crate::experience::{Experience, experience, set_experience};
use scaffolding_core::command::{ArgumentType, CommandContext, CommandNode, CommandResult, Commands, argument, literal};
use scaffolding_core::{GameContext, PlayerId};

/// The unit of the amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
	Points,
	Levels,
}

impl Unit {
	fn name(self) -> &'static str {
		match self {
			Unit::Points => "points",
			Unit::Levels => "levels",
		}
	}
}

pub(super) fn register(commands: &mut Commands) {
	commands.register(experience_command("experience"));
	commands.register(experience_command("xp"));
}

/// Build the vanilla `/experience` command with the name `name` (`experience` or `xp`), with the
/// permission node `scaffolding.command.experience` (default: level 2).
pub fn experience_command(name: &str) -> CommandNode {
	let amount = |min: i32, is_set: bool| {
		let run = move |unit: Unit| {
			move |ctx: &mut GameContext, cmd: &CommandContext| {
				if is_set {
					set(ctx, cmd, unit)
				} else {
					add(ctx, cmd, unit)
				}
			}
		};
		argument(
			"amount",
			ArgumentType::Integer {
				min: Some(min),
				max: None,
			},
		)
		.executes(run(Unit::Points))
		.then(literal("points").executes(run(Unit::Points)))
		.then(literal("levels").executes(run(Unit::Levels)))
	};
	let query = players_argument("target")
		.then(literal("points").executes(|ctx, cmd| query(ctx, cmd, Unit::Points)))
		.then(literal("levels").executes(|ctx, cmd| query(ctx, cmd, Unit::Levels)));
	literal(name)
		.requires_permission_or_level("scaffolding.command.experience", 2)
		.then(literal("add").then(players_argument("targets").then(amount(i32::MIN, false))))
		.then(literal("set").then(players_argument("targets").then(amount(0, true))))
		.then(literal("query").then(query))
}

fn change(ctx: &mut GameContext, targets: &[PlayerId], mut f: impl FnMut(&mut Experience) -> bool) -> Vec<PlayerId> {
	let mut changed = Vec::new();
	for &player in targets {
		let mut value = experience(ctx, player);
		if f(&mut value) && set_experience(ctx, player, value) {
			changed.push(player);
		}
	}
	changed
}

fn add(ctx: &mut GameContext, cmd: &CommandContext, unit: Unit) -> CommandResult {
	let amount = cmd.args.integer("amount").ok_or("Specify an amount")?;
	let targets = players(ctx, cmd, "targets")?;
	let changed = change(ctx, &targets, |value| {
		match unit {
			Unit::Points => value.add_points(amount),
			Unit::Levels => value.add_levels(amount),
		}
		true
	});
	tell(ctx, cmd, format!("Gave {amount} experience {} to {}", unit.name(), describe_players(ctx, &changed)));
	Ok(())
}

fn set(ctx: &mut GameContext, cmd: &CommandContext, unit: Unit) -> CommandResult {
	let amount = cmd.args.integer("amount").ok_or("Specify an amount")?;
	let targets = players(ctx, cmd, "targets")?;
	let changed = change(ctx, &targets, |value| match unit {
		Unit::Points => value.set_points(amount),
		Unit::Levels => {
			value.set_level(amount);
			true
		}
	});
	if changed.is_empty() {
		return Err("Unable to set experience points above the maximum points for the player's current level".into());
	}
	tell(ctx, cmd, format!("Set {amount} experience {} on {}", unit.name(), describe_players(ctx, &changed)));
	Ok(())
}

fn query(ctx: &mut GameContext, cmd: &CommandContext, unit: Unit) -> CommandResult {
	let target = match players(ctx, cmd, "target")?.as_slice() {
		[one] => *one,
		_ => return Err("Only one player is allowed, but the provided selector allows more than one".into()),
	};
	let value = experience(ctx, target);
	let amount = match unit {
		Unit::Points => value.points,
		Unit::Levels => value.level,
	};
	let name = describe_players(ctx, &[target]);
	cmd.reply(ctx, format!("{name} has {amount} experience {}", unit.name()));
	Ok(())
}
