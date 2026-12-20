//! `/worldborder`: the vanilla 26.3 command for the world border of an instance (see
//! `scaffolding_core::instance::border`).
//!
//! ```text
//! /worldborder add <distance> [<time>]
//! /worldborder set <distance> [<time>]
//! /worldborder center <pos>
//! /worldborder damage amount <damagePerBlock>
//! /worldborder damage buffer <distance>
//! /worldborder get
//! /worldborder warning distance <distance>
//! /worldborder warning time <time>
//! ```
//!
//! As in vanilla 26.3, each dimension has its own border, and the times are durations in ticks
//! (`10s`, `1d` or `200`). The command changes the border of the instance of the sender. The
//! console uses the default instance of `LevelPlugin`, or the first instance.
//!
//! The replies and the errors are the vanilla translations, with the English text as the
//! fallback (the console shows the English text).

use crate::VanillaLevel;
use log::info;
use scaffolding_core::command::{ArgumentType, CommandContext, CommandError, CommandResult, Commands, argument, literal};
use scaffolding_core::instance::border::{MAX_CENTER, MAX_SIZE, WorldBorder};
use scaffolding_core::sandstone::protocol_types::datatypes::chat::{ComponentType, TranslatableContent};
use scaffolding_core::text::TextComponent;
use scaffolding_core::{CommandSender, GameContext, InstanceId};

/// The permission node of `/worldborder`.
pub const PERMISSION: &str = "scaffolding.command.worldborder";

pub(super) fn register(commands: &mut Commands) {
	let distance = || ArgumentType::float_range(-MAX_SIZE, MAX_SIZE);
	let add = argument("distance", distance())
		.executes(|ctx, cmd| {
			let border = border(ctx, cmd)?;
			let size = border.size() + float(cmd, "distance")?;
			set_size(ctx, cmd, size, 0)
		})
		.then(argument("time", ArgumentType::time()).executes(|ctx, cmd| {
			let border = border(ctx, cmd)?;
			let size = border.size() + float(cmd, "distance")?;
			let ticks = border.remaining_ticks().saturating_add(ticks(cmd, "time")?);
			set_size(ctx, cmd, size, ticks)
		}));
	let set = argument("distance", distance())
		.executes(|ctx, cmd| set_size(ctx, cmd, float(cmd, "distance")?, 0))
		.then(argument("time", ArgumentType::time()).executes(|ctx, cmd| set_size(ctx, cmd, float(cmd, "distance")?, ticks(cmd, "time")?)));
	let center = argument("pos", ArgumentType::Vec2).executes(|ctx, cmd| {
		let (x, z) = cmd.args.vec2("pos").ok_or("Specify a position")?;
		set_center(ctx, cmd, x as f32, z as f32)
	});
	let non_negative = || ArgumentType::Float {
		min: Some(0.0),
		max: None,
	};
	let damage = literal("damage")
		.then(literal("amount").then(argument("damagePerBlock", non_negative()).executes(|ctx, cmd| set_damage_amount(ctx, cmd, float_arg(cmd, "damagePerBlock")?))))
		.then(literal("buffer").then(argument("distance", non_negative()).executes(|ctx, cmd| set_damage_buffer(ctx, cmd, float_arg(cmd, "distance")?))));
	let non_negative_integer = ArgumentType::Integer {
		min: Some(0),
		max: None,
	};
	let warning = literal("warning")
		.then(literal("distance").then(argument("distance", non_negative_integer).executes(|ctx, cmd| {
			let distance = cmd.args.integer("distance").ok_or("Specify a distance")?;
			set_warning_distance(ctx, cmd, distance)
		})))
		.then(literal("time").then(argument("time", ArgumentType::time()).executes(|ctx, cmd| {
			let time = cmd.args.integer("time").ok_or("Specify a time")?;
			set_warning_time(ctx, cmd, time)
		})));

	commands.register(
		literal("worldborder")
			.requires_permission_or_level(PERMISSION, 2)
			.then(literal("add").then(add))
			.then(literal("set").then(set))
			.then(literal("center").then(center))
			.then(damage)
			.then(literal("get").executes(get_size))
			.then(warning),
	);
}

/// A decimal argument.
fn float(cmd: &CommandContext, name: &str) -> Result<f64, CommandError> {
	cmd.args.float(name).ok_or_else(|| CommandError::from(format!("Specify the {name}")))
}

/// A decimal argument read as a Java `float`, like the vanilla `FloatArgumentType`.
fn float_arg(cmd: &CommandContext, name: &str) -> Result<f32, CommandError> {
	let value = float(cmd, name)? as f32;
	if value.is_finite() {
		Ok(value)
	} else {
		let text = float(cmd, name)?.to_string();
		Err(translated("parsing.float.invalid", &[text], "Invalid float '%s'").into())
	}
}

/// A time argument in ticks.
fn ticks(cmd: &CommandContext, name: &str) -> Result<i64, CommandError> {
	cmd.args.integer(name).map(i64::from).ok_or_else(|| CommandError::from("Specify a time"))
}

/// The instance whose border the command changes: the instance of the player, or for the
/// console the default instance, or the first instance.
fn target_instance(ctx: &GameContext, cmd: &CommandContext) -> Option<InstanceId> {
	if let CommandSender::Player(id) = cmd.sender
		&& let Some(player) = ctx.players.get(id)
	{
		return Some(player.instance());
	}
	VanillaLevel::get(ctx)
		.and_then(VanillaLevel::default_instance)
		.or_else(|| ctx.instances.iter().map(|(id, _)| id).next())
}

fn no_world() -> CommandError {
	CommandError::from("There is no world")
}

fn border<'a>(ctx: &'a GameContext, cmd: &CommandContext) -> Result<&'a WorldBorder, CommandError> {
	let id = target_instance(ctx, cmd).ok_or_else(no_world)?;
	ctx.instances.get(id).map(|i| i.world_border()).ok_or_else(no_world)
}

fn border_mut<'a>(ctx: &'a mut GameContext, cmd: &CommandContext) -> Result<&'a mut WorldBorder, CommandError> {
	let id = target_instance(ctx, cmd).ok_or_else(no_world)?;
	ctx.instances.get_mut(id).map(|i| i.world_border_mut()).ok_or_else(no_world)
}

/// A translatable component with the English text as the fallback. Each `%s` in `english` is
/// the next argument.
fn translated(key: &str, args: &[String], english: &str) -> TextComponent {
	let mut fallback = String::new();
	let mut rest = english;
	let mut next = args.iter();
	while let Some(at) = rest.find("%s") {
		fallback.push_str(&rest[..at]);
		fallback.push_str(next.next().map_or("", String::as_str));
		rest = &rest[at + 2..];
	}
	fallback.push_str(rest);
	let with: Vec<TextComponent> = args.iter().map(|a| TextComponent::new(a.clone())).collect();
	TextComponent::from_content(ComponentType::Translatable(Box::new(TranslatableContent {
		translate: key.to_string(),
		fallback: Some(fallback),
		with: (!with.is_empty()).then_some(with),
	})))
}

/// Show the reply to the sender, and write it in the log if a player sent it.
fn success(ctx: &GameContext, cmd: &CommandContext, text: TextComponent) {
	if cmd.sender != CommandSender::Console {
		info!("[{}: {}]", cmd.sender.name(ctx), text.to_plain());
	}
	cmd.reply(ctx, text);
}

/// A number as Java `String.format(Locale.ROOT, "%.<digits>f", value)` writes it: the shortest
/// decimal form of the value, rounded half up.
pub fn java_fixed(value: f64, digits: usize) -> String {
	if !value.is_finite() {
		return if value.is_nan() {
			"NaN".to_string()
		} else if value > 0.0 {
			"Infinity".to_string()
		} else {
			"-Infinity".to_string()
		};
	}
	let text = format!("{}", value.abs());
	let (int_part, frac_part) = text.split_once('.').unwrap_or((&text, ""));
	let mut number: Vec<u8> = int_part.bytes().chain(frac_part.bytes().chain(std::iter::repeat(b'0')).take(digits)).collect();
	if frac_part.as_bytes().get(digits).is_some_and(|d| *d >= b'5') {
		// Add 1 to the last digit, with the carry.
		let mut i = number.len();
		loop {
			if i == 0 {
				number.insert(0, b'1');
				break;
			}
			i -= 1;
			if number[i] == b'9' {
				number[i] = b'0';
			} else {
				number[i] += 1;
				break;
			}
		}
	}
	let split = number.len() - digits;
	let mut out = String::new();
	if value.is_sign_negative() {
		out.push('-');
	}
	out.push_str(std::str::from_utf8(&number[..split]).unwrap_or("0"));
	if digits > 0 {
		out.push('.');
		out.push_str(std::str::from_utf8(&number[split..]).unwrap_or("0"));
	}
	out
}

/// Ticks as seconds with 2 decimals (vanilla `formatTicksToSeconds`).
fn ticks_to_seconds(ticks: i64) -> String {
	java_fixed(ticks as f64 / 20.0, 2)
}

fn set_size(ctx: &mut GameContext, cmd: &CommandContext, size: f64, ticks: i64) -> CommandResult {
	let border = border_mut(ctx, cmd)?;
	let current = border.size();
	if current == size {
		return Err(translated("commands.worldborder.set.failed.nochange", &[], "Nothing changed. The world border is already that size").into());
	}
	if size < 1.0 {
		return Err(translated("commands.worldborder.set.failed.small", &[], "World border cannot be smaller than 1 block wide").into());
	}
	if size > MAX_SIZE {
		// Vanilla gives the limit as a Java `Double`.
		return Err(translated("commands.worldborder.set.failed.big", &["5.9999968E7".to_string()], "World border cannot be bigger than %s blocks wide").into());
	}
	let size_text = java_fixed(size, 1);
	let reply = if ticks > 0 {
		border.lerp_size(current, size, ticks);
		let args = [size_text, ticks_to_seconds(ticks)];
		if size > current {
			translated("commands.worldborder.set.grow", &args, "Growing the world border to %s block(s) wide over %s second(s)")
		} else {
			translated("commands.worldborder.set.shrink", &args, "Shrinking the world border to %s block(s) wide over %s second(s)")
		}
	} else {
		border.set_size(size);
		translated("commands.worldborder.set.immediate", &[size_text], "Set the world border to %s block(s) wide")
	};
	success(ctx, cmd, reply);
	Ok(())
}

/// The center is a Java `float` pair (vanilla `Vec2`).
fn set_center(ctx: &mut GameContext, cmd: &CommandContext, x: f32, z: f32) -> CommandResult {
	let border = border_mut(ctx, cmd)?;
	if border.center_x() == f64::from(x) && border.center_z() == f64::from(z) {
		return Err(translated("commands.worldborder.center.failed", &[], "Nothing changed. The world border is already centered there").into());
	}
	if f64::from(x.abs()) > MAX_CENTER || f64::from(z.abs()) > MAX_CENTER {
		return Err(translated("commands.worldborder.set.failed.far", &["2.9999984E7".to_string()], "World border cannot be further out than %s blocks").into());
	}
	border.set_center(f64::from(x), f64::from(z));
	let args = [java_fixed(f64::from(x), 2), java_fixed(f64::from(z), 2)];
	success(ctx, cmd, translated("commands.worldborder.center.success", &args, "Set the center of the world border to %s, %s"));
	Ok(())
}

fn set_damage_amount(ctx: &mut GameContext, cmd: &CommandContext, amount: f32) -> CommandResult {
	let border = border_mut(ctx, cmd)?;
	if border.damage_per_block() == f64::from(amount) {
		return Err(translated("commands.worldborder.damage.amount.failed", &[], "Nothing changed. The world border damage is already that amount").into());
	}
	border.set_damage_per_block(f64::from(amount));
	let args = [java_fixed(f64::from(amount), 2)];
	success(
		ctx,
		cmd,
		translated("commands.worldborder.damage.amount.success", &args, "Set the world border damage to %s per block each second"),
	);
	Ok(())
}

fn set_damage_buffer(ctx: &mut GameContext, cmd: &CommandContext, distance: f32) -> CommandResult {
	let border = border_mut(ctx, cmd)?;
	if border.safe_zone() == f64::from(distance) {
		return Err(translated(
			"commands.worldborder.damage.buffer.failed",
			&[],
			"Nothing changed. The world border damage buffer is already that distance",
		)
		.into());
	}
	border.set_safe_zone(f64::from(distance));
	let args = [java_fixed(f64::from(distance), 2)];
	success(
		ctx,
		cmd,
		translated("commands.worldborder.damage.buffer.success", &args, "Set the world border damage buffer to %s block(s)"),
	);
	Ok(())
}

fn get_size(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let size = border(ctx, cmd)?.size();
	cmd.reply(ctx, translated("commands.worldborder.get", &[java_fixed(size, 0)], "The world border is currently %s block(s) wide"));
	Ok(())
}

fn set_warning_distance(ctx: &mut GameContext, cmd: &CommandContext, distance: i32) -> CommandResult {
	let border = border_mut(ctx, cmd)?;
	if border.warning_blocks() == distance {
		return Err(translated(
			"commands.worldborder.warning.distance.failed",
			&[],
			"Nothing changed. The world border warning is already that distance",
		)
		.into());
	}
	border.set_warning_blocks(distance);
	success(
		ctx,
		cmd,
		translated(
			"commands.worldborder.warning.distance.success",
			&[distance.to_string()],
			"Set the world border warning distance to %s block(s)",
		),
	);
	Ok(())
}

fn set_warning_time(ctx: &mut GameContext, cmd: &CommandContext, ticks: i32) -> CommandResult {
	let border = border_mut(ctx, cmd)?;
	if border.warning_time() == ticks {
		return Err(translated(
			"commands.worldborder.warning.time.failed",
			&[],
			"Nothing changed. The world border warning is already that amount of time",
		)
		.into());
	}
	border.set_warning_time(ticks);
	let args = [ticks_to_seconds(i64::from(ticks))];
	success(
		ctx,
		cmd,
		translated("commands.worldborder.warning.time.success", &args, "Set the world border warning time to %s second(s)"),
	);
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::java_fixed;

	#[test]
	fn numbers_like_java_string_format() {
		assert_eq!(java_fixed(0.15, 1), "0.2", "Java rounds the shortest decimal form half up");
		assert_eq!(java_fixed(0.25, 1), "0.3");
		assert_eq!(java_fixed(2.5, 0), "3");
		assert_eq!(java_fixed(9.995, 2), "10.00");
		assert_eq!(java_fixed(59999968.0, 1), "59999968.0");
		assert_eq!(java_fixed(-0.004, 2), "-0.00", "Java keeps the sign");
		assert_eq!(java_fixed(-1.5, 2), "-1.50");
		assert_eq!(java_fixed(f64::from(0.1_f32), 2), "0.10");
		assert_eq!(java_fixed(1e21, 0), "1000000000000000000000");
	}
}
