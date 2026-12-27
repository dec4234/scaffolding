//! How well a bot plays (`Skill`) and how it acts (`Personality`).
//!
//! The skill controls the human limits of a bot: the reaction time, the speed and the error of
//! the aim, and the combat techniques that it knows. The presets go from `Skill::novice` to
//! `Skill::expert`, and `Skill::level` mixes them. `Skill::vary` changes each value a little, so
//! that two bots of the same level do not play the same.
//!
//! A `SkillLevel` is one number from 0 (novice) to 1 (expert) for all of these values. It is the
//! easy way to set the skill of a bot: `BotSpec::skill_level`, `set_skill_level` and
//! `BotsPlugin::skill_level`.

use scaffolding_core::entity::ai::Random;
use std::fmt;

/// The vanilla entity interaction range of a player in survival mode, in blocks.
pub const VANILLA_REACH: f64 = 3.0;

/// How well a bot plays. All chances and amounts are from 0 to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Skill {
	/// The ticks between a move of the target and the reaction of the bot. Players react in 4
	/// to 6 ticks (200 to 300 ms).
	pub reaction_ticks: u32,
	/// The largest turn of the view in one tick, in degrees.
	pub turn_speed: f32,
	/// The part of the aim error that the bot corrects in each tick. Lower values give a slower,
	/// smoother aim.
	pub aim_smoothing: f32,
	/// The random error of the aim, in degrees.
	pub aim_error: f32,
	/// How much the bot leads a moving target: 0 aims at the position that it saw (late by the
	/// reaction time), 1 aims where the target is now.
	pub prediction: f32,
	/// The attack strength that the bot waits for before it hits (modern combat). 1 waits for
	/// the full charge, low values spam clicks.
	pub charge: f32,
	/// The clicks in each second when the bot does not wait for the charge (legacy combat).
	pub clicks_per_second: f32,
	/// The chance of a jump for a critical hit when the attack is ready.
	pub crits: f32,
	/// The chance that the bot sprints again at once after a sprint hit (a W-tap), for the
	/// sprint knockback of the next hit.
	pub sprint_resets: f32,
	/// How much the bot strafes around its target.
	pub strafing: f32,
	/// The chance that the bot keeps out of the reach of its target while its attack charges,
	/// and comes in when the attack is ready.
	pub spacing: f32,
	/// The chance that the bot holds up a shield (in the off hand) while its attack charges.
	pub shielding: f32,
	/// The skill with a bow: the aim of the arrows and the use of the bow at range.
	pub archery: f32,
	/// The reach that the bot uses for hits, in blocks (at most `VANILLA_REACH` by default, so
	/// that reach checks never fail).
	pub reach: f64,
}

impl Skill {
	/// A new player: slow and late aim, no techniques, spam clicks.
	pub fn novice() -> Self {
		Self {
			reaction_ticks: 8,
			turn_speed: 14.0,
			aim_smoothing: 0.25,
			aim_error: 7.0,
			prediction: 0.0,
			charge: 0.45,
			clicks_per_second: 5.0,
			crits: 0.0,
			sprint_resets: 0.1,
			strafing: 0.1,
			spacing: 0.0,
			shielding: 0.0,
			archery: 0.1,
			reach: 2.6,
		}
	}

	/// A player that plays from time to time.
	pub fn casual() -> Self {
		Self {
			reaction_ticks: 6,
			turn_speed: 22.0,
			aim_smoothing: 0.4,
			aim_error: 4.0,
			prediction: 0.3,
			charge: 0.75,
			clicks_per_second: 7.0,
			crits: 0.15,
			sprint_resets: 0.35,
			strafing: 0.4,
			spacing: 0.1,
			shielding: 0.15,
			archery: 0.35,
			reach: 2.85,
		}
	}

	/// A good player: fast aim, crits and strafing.
	pub fn skilled() -> Self {
		Self {
			reaction_ticks: 4,
			turn_speed: 35.0,
			aim_smoothing: 0.6,
			aim_error: 2.0,
			prediction: 0.65,
			charge: 0.92,
			clicks_per_second: 10.0,
			crits: 0.5,
			sprint_resets: 0.7,
			strafing: 0.75,
			spacing: 0.45,
			shielding: 0.4,
			archery: 0.65,
			reach: 2.95,
		}
	}

	/// A very good player: quick reactions, exact aim, all techniques.
	pub fn expert() -> Self {
		Self {
			reaction_ticks: 3,
			turn_speed: 50.0,
			aim_smoothing: 0.75,
			aim_error: 1.0,
			prediction: 0.9,
			charge: 0.97,
			clicks_per_second: 13.0,
			crits: 0.75,
			sprint_resets: 0.95,
			strafing: 0.95,
			spacing: 0.8,
			shielding: 0.7,
			archery: 0.9,
			reach: VANILLA_REACH,
		}
	}

	/// A skill between `novice` (0) and `expert` (1). The presets are at their `SkillLevel`:
	/// `casual` at 1/3 and `skilled` at 2/3, and a level between two presets mixes them. Values
	/// out of 0 to 1 are clamped.
	pub fn level(level: f32) -> Self {
		let t = SkillLevel::new(level).value() * 3.0;
		let presets = [Self::novice(), Self::casual(), Self::skilled(), Self::expert()];
		let i = (t.floor() as usize).min(2);
		Self::mix(&presets[i], &presets[i + 1], t - i as f32)
	}

	/// The skill at `t` from `a` (0) to `b` (1).
	fn mix(a: &Self, b: &Self, t: f32) -> Self {
		let mix = |x: f32, y: f32| x + (y - x) * t;
		Self {
			reaction_ticks: mix(a.reaction_ticks as f32, b.reaction_ticks as f32).round() as u32,
			turn_speed: mix(a.turn_speed, b.turn_speed),
			aim_smoothing: mix(a.aim_smoothing, b.aim_smoothing),
			aim_error: mix(a.aim_error, b.aim_error),
			prediction: mix(a.prediction, b.prediction),
			charge: mix(a.charge, b.charge),
			clicks_per_second: mix(a.clicks_per_second, b.clicks_per_second),
			crits: mix(a.crits, b.crits),
			sprint_resets: mix(a.sprint_resets, b.sprint_resets),
			strafing: mix(a.strafing, b.strafing),
			spacing: mix(a.spacing, b.spacing),
			shielding: mix(a.shielding, b.shielding),
			archery: mix(a.archery, b.archery),
			reach: a.reach + (b.reach - a.reach) * t as f64,
		}
	}

	/// The same skill with each value changed by up to about 15%, so that bots of one level
	/// play a little differently.
	pub fn vary(&self, rng: &mut Random) -> Self {
		let mut f = |v: f32| (v * rng.range(0.85, 1.15) as f32).max(0.0);
		let mut s = Self {
			reaction_ticks: self.reaction_ticks,
			turn_speed: f(self.turn_speed),
			aim_smoothing: f(self.aim_smoothing).min(1.0),
			aim_error: f(self.aim_error),
			prediction: f(self.prediction).min(1.0),
			charge: f(self.charge).min(1.0),
			clicks_per_second: f(self.clicks_per_second),
			crits: f(self.crits).min(1.0),
			sprint_resets: f(self.sprint_resets).min(1.0),
			strafing: f(self.strafing).min(1.0),
			spacing: f(self.spacing).min(1.0),
			shielding: f(self.shielding).min(1.0),
			archery: f(self.archery).min(1.0),
			reach: self.reach,
		};
		s.reaction_ticks = (self.reaction_ticks as i64 + rng.spread(1) as i64).max(1) as u32;
		s.reach = (self.reach - rng.range(0.0, 0.15)).max(1.5);
		s
	}

	/// The values in their allowed ranges (for a skill that a plugin made by hand).
	pub(crate) fn sanitized(&self) -> Self {
		let unit = |v: f32| {
			if v.is_finite() {
				v.clamp(0.0, 1.0)
			} else {
				0.0
			}
		};
		Self {
			reaction_ticks: self.reaction_ticks.clamp(1, 40),
			turn_speed: if self.turn_speed.is_finite() {
				self.turn_speed.clamp(1.0, 180.0)
			} else {
				20.0
			},
			aim_smoothing: if self.aim_smoothing.is_finite() {
				self.aim_smoothing.clamp(0.05, 1.0)
			} else {
				0.5
			},
			aim_error: if self.aim_error.is_finite() {
				self.aim_error.clamp(0.0, 45.0)
			} else {
				3.0
			},
			prediction: unit(self.prediction),
			charge: unit(self.charge),
			clicks_per_second: if self.clicks_per_second.is_finite() {
				self.clicks_per_second.clamp(1.0, 20.0)
			} else {
				6.0
			},
			crits: unit(self.crits),
			sprint_resets: unit(self.sprint_resets),
			strafing: unit(self.strafing),
			spacing: unit(self.spacing),
			shielding: unit(self.shielding),
			archery: unit(self.archery),
			reach: if self.reach.is_finite() {
				self.reach.clamp(1.0, 6.0)
			} else {
				VANILLA_REACH
			},
		}
	}
}

impl Default for Skill {
	fn default() -> Self {
		Self::casual()
	}
}

impl From<SkillLevel> for Skill {
	fn from(level: SkillLevel) -> Self {
		level.skill()
	}
}

/// How well a bot plays, as one number from 0 (novice) to 1 (expert). The constants are the
/// levels of the presets of `Skill`.
///
/// ```ignore
/// BotSpec::new().skill_level(SkillLevel::SKILLED)
/// BotSpec::new().skill_level(0.8)
/// ```
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct SkillLevel(f32);

impl SkillLevel {
	/// `Skill::novice`.
	pub const NOVICE: Self = Self(0.0);
	/// `Skill::casual`.
	pub const CASUAL: Self = Self(1.0 / 3.0);
	/// `Skill::skilled`.
	pub const SKILLED: Self = Self(2.0 / 3.0);
	/// `Skill::expert`.
	pub const EXPERT: Self = Self(1.0);

	/// A level from 0 to 1. Values out of 0 to 1 are clamped, and a value that is not a number
	/// gives 0.5.
	pub fn new(level: f32) -> Self {
		if level.is_finite() {
			Self(level.clamp(0.0, 1.0))
		} else {
			Self(0.5)
		}
	}

	/// The level, from 0 to 1.
	pub fn value(self) -> f32 {
		self.0
	}

	/// The skill of this level (`Skill::level`), with no random changes.
	pub fn skill(self) -> Skill {
		Skill::level(self.0)
	}

	/// The name of the nearest preset: `novice`, `casual`, `skilled` or `expert`.
	pub fn name(self) -> &'static str {
		match (self.0 * 3.0).round() as u32 {
			0 => "novice",
			1 => "casual",
			2 => "skilled",
			_ => "expert",
		}
	}

	/// A level from text: the name of a preset (`novice`, `casual`, `skilled`, `expert`, any
	/// case) or a number from 0 to 1.
	pub fn parse(text: &str) -> Option<Self> {
		match text.trim().to_ascii_lowercase().as_str() {
			"novice" => Some(Self::NOVICE),
			"casual" => Some(Self::CASUAL),
			"skilled" => Some(Self::SKILLED),
			"expert" => Some(Self::EXPERT),
			other => other.parse::<f32>().ok().filter(|v| v.is_finite() && (0.0..=1.0).contains(v)).map(Self),
		}
	}
}

impl Default for SkillLevel {
	fn default() -> Self {
		Self::CASUAL
	}
}

impl From<f32> for SkillLevel {
	fn from(level: f32) -> Self {
		Self::new(level)
	}
}

impl fmt::Display for SkillLevel {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{:.2} ({})", self.0, self.name())
	}
}

/// How a bot acts when it does not fight: how much it fights, when it runs, and what it does
/// when it has nothing to do.
#[derive(Debug, Clone, PartialEq)]
pub struct Personality {
	/// How much the bot wants to fight (0 to 1). An aggressive bot fights at a greater range
	/// and follows its target farther.
	pub aggression: f32,
	/// The part of the max health under which the bot runs from a fight (0 never runs).
	pub flee_health: f32,
	/// The chance that the bot says something in the chat when something happens (a greeting,
	/// "gg" after a match).
	pub chattiness: f32,
	/// How far the bot walks from its home when it has nothing to do, in blocks.
	pub wander_range: f64,
	/// How often the bot jumps, sneaks and looks around when it has nothing to do (0 to 1).
	pub fidget: f32,
	/// The latency of the bot in the tab list, in milliseconds: the bot answers the keep-alive
	/// packets after this time.
	pub ping_ms: u32,
}

impl Default for Personality {
	fn default() -> Self {
		Self {
			aggression: 0.5,
			flee_health: 0.2,
			chattiness: 0.15,
			wander_range: 10.0,
			fidget: 0.3,
			ping_ms: 40,
		}
	}
}

impl Personality {
	/// A random personality.
	pub fn random(rng: &mut Random) -> Self {
		// Most players have a ping from 20 to 120 ms, some more.
		let ping = if rng.chance(0.85) {
			rng.range(15.0, 120.0)
		} else {
			rng.range(120.0, 260.0)
		};
		Self {
			aggression: rng.range(0.25, 0.95) as f32,
			flee_health: if rng.chance(0.3) {
				0.0
			} else {
				rng.range(0.1, 0.35) as f32
			},
			chattiness: rng.range(0.0, 0.35) as f32,
			wander_range: rng.range(5.0, 16.0),
			fidget: rng.range(0.05, 0.6) as f32,
			ping_ms: ping as u32,
		}
	}

	pub(crate) fn sanitized(&self) -> Self {
		let unit = |v: f32| {
			if v.is_finite() {
				v.clamp(0.0, 1.0)
			} else {
				0.0
			}
		};
		Self {
			aggression: unit(self.aggression),
			flee_health: unit(self.flee_health),
			chattiness: unit(self.chattiness),
			wander_range: if self.wander_range.is_finite() {
				self.wander_range.clamp(0.0, 64.0)
			} else {
				8.0
			},
			fidget: unit(self.fidget),
			ping_ms: self.ping_ms.min(2_000),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn levels_go_from_novice_to_expert() {
		assert_eq!(Skill::level(0.0), Skill::novice());
		let expert = Skill::level(1.0);
		assert_eq!(expert.reaction_ticks, Skill::expert().reaction_ticks);
		assert!((expert.turn_speed - Skill::expert().turn_speed).abs() < 1e-4);
		let mid = Skill::level(0.5);
		assert!(mid.aim_error < Skill::novice().aim_error && mid.aim_error > Skill::expert().aim_error);
		assert_eq!(Skill::level(f32::NAN), Skill::level(0.5));
	}

	#[test]
	fn the_presets_are_at_their_levels() {
		assert_eq!(SkillLevel::NOVICE.skill(), Skill::novice());
		for (level, preset) in [(SkillLevel::CASUAL, Skill::casual()), (SkillLevel::SKILLED, Skill::skilled()), (SkillLevel::EXPERT, Skill::expert())] {
			let skill = level.skill();
			assert_eq!(skill.reaction_ticks, preset.reaction_ticks);
			assert!((skill.aim_error - preset.aim_error).abs() < 1e-3, "{level}");
			assert!((skill.reach - preset.reach).abs() < 1e-3, "{level}");
		}
		// A higher level never plays worse.
		let mut last = Skill::novice();
		for i in 1..=30 {
			let s = Skill::level(i as f32 / 30.0);
			assert!(s.aim_error <= last.aim_error && s.turn_speed >= last.turn_speed && s.reaction_ticks <= last.reaction_ticks);
			last = s;
		}
	}

	#[test]
	fn levels_parse_from_names_and_numbers() {
		assert_eq!(SkillLevel::parse("Expert"), Some(SkillLevel::EXPERT));
		assert_eq!(SkillLevel::parse("0.25"), Some(SkillLevel::new(0.25)));
		assert_eq!(SkillLevel::parse("2"), None);
		assert_eq!(SkillLevel::parse("good"), None);
		assert_eq!(SkillLevel::new(7.0), SkillLevel::EXPERT);
		assert_eq!(SkillLevel::new(0.3).name(), "casual");
		assert_eq!(SkillLevel::SKILLED.to_string(), "0.67 (skilled)");
	}

	#[test]
	fn variations_stay_in_range() {
		let mut rng = Random::new(7);
		for _ in 0..100 {
			let s = Skill::expert().vary(&mut rng);
			assert!(s.charge <= 1.0 && s.reach <= VANILLA_REACH && s.reaction_ticks >= 1);
			let p = Personality::random(&mut rng);
			assert_eq!(p.sanitized(), p);
		}
	}
}
