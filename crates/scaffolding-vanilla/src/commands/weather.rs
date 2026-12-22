//! `/weather`: set the rain and the thunder.
//!
//! ```text
//! /weather clear|rain|thunder [<duration>]
//! ```
//!
//! As in vanilla, the command changes all instances that have a sky light (the nether and the
//! end have no weather). The rain starts and stops slowly (see
//! `scaffolding_core::instance::weather`).
//!
//! The core has no weather cycle. Without `<duration>`, the weather stays until a command or a
//! plugin changes it. With `<duration>` (a time, for example `600`, `30s` or `1d`), the rain and
//! the thunder stop when the time ends, if no other change came first. A clear duration has no
//! end effect. A new `/weather` replaces the old duration. `set_weather` does the same for one
//! instance.

use super::tell;
use scaffolding_core::command::{ArgumentType, CommandContext, CommandResult, Commands, argument, literal};
use scaffolding_core::scheduler::TaskId;
use scaffolding_core::{GameContext, InstanceId};
use std::collections::HashMap;

/// The weather that `/weather` sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WeatherKind {
	Clear,
	Rain,
	Thunder,
}

impl WeatherKind {
	/// The rain and the thunder of the weather.
	pub fn targets(self) -> (bool, bool) {
		match self {
			WeatherKind::Clear => (false, false),
			WeatherKind::Rain => (true, false),
			WeatherKind::Thunder => (true, true),
		}
	}

	/// The vanilla name in the reply.
	fn description(self) -> &'static str {
		match self {
			WeatherKind::Clear => "clear",
			WeatherKind::Rain => "rain",
			WeatherKind::Thunder => "rain & thunder",
		}
	}
}

/// The scheduled end of the timed weather of each instance.
#[derive(Default)]
struct WeatherTimers(HashMap<InstanceId, TaskId>);

pub(super) fn register(commands: &mut Commands) {
	let mut weather = literal("weather").requires_permission_or_level("scaffolding.command.weather", 2);
	for (name, kind) in [("clear", WeatherKind::Clear), ("rain", WeatherKind::Rain), ("thunder", WeatherKind::Thunder)] {
		weather = weather.then(
			literal(name).executes(move |ctx, cmd| weather_command(ctx, cmd, kind)).then(
				argument(
					"duration",
					ArgumentType::Time {
						min: 1,
					},
				)
				.executes(move |ctx, cmd| weather_command(ctx, cmd, kind)),
			),
		);
	}
	commands.register(weather);
}

fn weather_command(ctx: &mut GameContext, cmd: &CommandContext, kind: WeatherKind) -> CommandResult {
	let duration = match cmd.args.integer("duration") {
		Some(ticks) => Some(u64::try_from(ticks).map_err(|_| "The duration must be positive")?),
		None => None,
	};
	let ids: Vec<InstanceId> = ctx.instances.iter().filter(|(_, i)| i.dimension_type.has_skylight).map(|(id, _)| id).collect();
	if ids.is_empty() {
		return Err("There is no world with weather".into());
	}
	for id in ids {
		set_weather(ctx, id, kind, duration);
	}
	tell(ctx, cmd, format!("Set the weather to {}", kind.description()));
	Ok(())
}

/// Set the weather of an instance. With `duration` (ticks), the rain and the thunder stop when
/// the time ends, if the weather is still `kind` then. A call replaces the duration of the last
/// call for the instance. Returns false if the instance does not exist.
pub fn set_weather(ctx: &mut GameContext, instance: InstanceId, kind: WeatherKind, duration: Option<u64>) -> bool {
	let (rain, thunder) = kind.targets();
	let Some(world) = ctx.instances.get_mut(instance) else { return false };
	let weather = world.weather_mut();
	weather.set_raining(rain);
	weather.set_thundering(thunder);

	let old = ctx.resources.get_or_insert_with(WeatherTimers::default).0.remove(&instance);
	if let Some(task) = old {
		ctx.scheduler.cancel(task);
	}
	if let Some(ticks) = duration
		&& kind != WeatherKind::Clear
	{
		let task = ctx.scheduler.run_later(ticks, move |ctx| {
			if let Some(timers) = ctx.resources.get_mut::<WeatherTimers>() {
				timers.0.remove(&instance);
			}
			if let Some(world) = ctx.instances.get_mut(instance) {
				let weather = world.weather_mut();
				if (weather.rain_target(), weather.thunder_target()) == (rain, thunder) {
					weather.set_raining(false);
					weather.set_thundering(false);
				}
			}
		});
		ctx.resources.get_or_insert_with(WeatherTimers::default).0.insert(instance, task);
	}
	true
}
