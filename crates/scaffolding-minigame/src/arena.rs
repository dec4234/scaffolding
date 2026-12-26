//! Arena templates: the maps of a minigame, their spawns and their teams.
//!
//! The plugin makes the instances of an arena from its template when matches need them, up to
//! `ArenaTemplate::max_instances` at the same time. After a match, the plugin resets the instance
//! (`GameContext::reset_instance`) and uses it again for the next match.

use scaffolding_core::instance::template::InstanceTemplate;
use scaffolding_core::{Instance, TextColor, Vec3};
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

/// A position and a look direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spawn {
	/// The position of the feet.
	pub position: Vec3,
	pub yaw: f32,
	pub pitch: f32,
}

impl Spawn {
	pub fn new(position: Vec3) -> Self {
		Self {
			position,
			yaw: 0.0,
			pitch: 0.0,
		}
	}

	/// A spawn at a position.
	pub fn at(x: f64, y: f64, z: f64) -> Self {
		Self::new(Vec3::new(x, y, z))
	}

	/// Set the look direction. The yaw 0 looks to +Z, 90 to -X, 180 to -Z and -90 to +X.
	pub fn facing(mut self, yaw: f32, pitch: f32) -> Self {
		self.yaw = yaw;
		self.pitch = pitch;
		self
	}
}

/// A team of an arena: an ID, a name, a color and the spawns of its members.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamSpec {
	/// A short ID, for example `red`.
	pub id: String,
	/// The name that the players see, for example `Red`.
	pub name: String,
	/// The color of the names. Only the 16 named colors (not `TextColor::Rgb`) color the name
	/// tags.
	pub color: TextColor,
	/// The spawns of the members. The first member gets the first spawn, the second member the
	/// second spawn, and so on. With no spawns, the members appear at the waiting spawn.
	pub spawns: Vec<Spawn>,
}

impl TeamSpec {
	pub fn new(id: impl Into<String>, name: impl Into<String>, color: TextColor) -> Self {
		Self {
			id: id.into(),
			name: name.into(),
			color,
			spawns: Vec::new(),
		}
	}

	/// Add a spawn.
	pub fn spawn(mut self, spawn: Spawn) -> Self {
		self.spawns.push(spawn);
		self
	}
}

/// The function that makes a new instance of an arena.
pub type ArenaFactory = Arc<dyn Fn() -> Instance + Send + Sync>;

/// A map of a minigame. See the module documentation.
#[derive(Clone)]
pub struct ArenaTemplate {
	/// The name that the players see.
	pub name: String,
	factory: ArenaFactory,
	/// Where the players wait for the start of a match. The spectators also appear here.
	pub waiting_spawn: Spawn,
	/// The teams. The plugin puts the players in the teams with the fewest members. An arena with
	/// no teams is a free-for-all: each player is alone, and the last player alive wins.
	pub teams: Vec<TeamSpec>,
	/// The players in each team. The default is 1. In a free-for-all, the most players.
	pub team_size: usize,
	/// The spawns of the players in a free-for-all (an arena with no teams).
	pub spawns: Vec<Spawn>,
	/// The players that a match needs before the countdown starts. The default is 2.
	pub min_players: usize,
	/// A player below this Y dies (in a match that runs) or goes back to a spawn. `None` (the
	/// default) has no limit.
	pub void_level: Option<f64>,
	/// The most instances of this arena at the same time. The default is 4.
	pub max_instances: usize,
	/// The instances that the plugin makes when it starts, so that the first matches do not wait.
	/// The default is 0.
	pub preload: usize,
}

impl Debug for ArenaTemplate {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("ArenaTemplate")
			.field("name", &self.name)
			.field("waiting_spawn", &self.waiting_spawn)
			.field("teams", &self.teams)
			.field("team_size", &self.team_size)
			.field("spawns", &self.spawns)
			.field("min_players", &self.min_players)
			.field("void_level", &self.void_level)
			.field("max_instances", &self.max_instances)
			.field("preload", &self.preload)
			.finish_non_exhaustive()
	}
}

impl ArenaTemplate {
	/// An arena with instances made from a template (copy on write, see `InstanceTemplate`). The
	/// waiting spawn is the spawn point of the template.
	pub fn new(name: impl Into<String>, template: Arc<InstanceTemplate>) -> Self {
		let waiting_spawn = template.spawn.map_or(Spawn::at(0.5, 64.0, 0.5), |s| Spawn::new(s.position()).facing(s.yaw, 0.0));
		Self {
			waiting_spawn,
			..Self::with_factory(name, move || Instance::from_template(template.clone()))
		}
	}

	/// An arena with instances that a function makes, for example from a generator.
	pub fn with_factory(name: impl Into<String>, factory: impl Fn() -> Instance + Send + Sync + 'static) -> Self {
		Self {
			name: name.into(),
			factory: Arc::new(factory),
			waiting_spawn: Spawn::at(0.5, 64.0, 0.5),
			teams: Vec::new(),
			team_size: 1,
			spawns: Vec::new(),
			min_players: 2,
			void_level: None,
			max_instances: 4,
			preload: 0,
		}
	}

	pub fn waiting_spawn(mut self, spawn: Spawn) -> Self {
		self.waiting_spawn = spawn;
		self
	}

	/// Add a team.
	pub fn team(mut self, team: TeamSpec) -> Self {
		self.teams.push(team);
		self
	}

	/// Add a spawn for a free-for-all.
	pub fn spawn(mut self, spawn: Spawn) -> Self {
		self.spawns.push(spawn);
		self
	}

	/// The players in each team (at least 1).
	pub fn team_size(mut self, size: usize) -> Self {
		self.team_size = size.max(1);
		self
	}

	/// The players that a match needs before the countdown starts (at least 1).
	pub fn min_players(mut self, players: usize) -> Self {
		self.min_players = players.max(1);
		self
	}

	pub fn void_level(mut self, y: f64) -> Self {
		self.void_level = Some(y);
		self
	}

	/// The most instances of this arena at the same time (at least 1).
	pub fn max_instances(mut self, instances: usize) -> Self {
		self.max_instances = instances.max(1);
		self
	}

	pub fn preload(mut self, instances: usize) -> Self {
		self.preload = instances;
		self
	}

	/// The most players in a match: the teams times the team size. A free-for-all has
	/// `team_size` players.
	pub fn max_players(&self) -> usize {
		self.teams.len().max(1) * self.team_size.max(1)
	}

	/// The players that a match needs, not more than `max_players`.
	pub fn needed_players(&self) -> usize {
		self.min_players.clamp(1, self.max_players())
	}

	/// Make a new instance of the arena.
	pub(crate) fn make(&self) -> Instance {
		(self.factory)()
	}
}
