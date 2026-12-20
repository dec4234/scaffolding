//! The default permission provider: groups and players in a TOML file.

use super::{PermissionProvider, PermissionSet, PermissionSubject, PermissionValue};
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// The group that applies to all players.
pub const DEFAULT_GROUP: &str = "default";

/// The most levels of `inherits` that a check follows. It stops loops and very long chains.
const MAX_INHERIT_DEPTH: usize = 16;

/// A group of permissions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Group {
	/// The groups that this group gets its permissions from. Its own entries come first.
	pub inherits: Vec<String>,
	/// If set, all players with this operator level or higher are in the group.
	pub op_level: Option<u8>,
	pub permissions: PermissionSet,
}

#[derive(Debug, Clone, Default)]
struct PlayerEntry {
	groups: Vec<String>,
	permissions: PermissionSet,
}

/// The default permission provider. It reads `permissions.toml` (see
/// `ServerConfig::permissions_file`):
///
/// ```toml
/// [groups.default]          # All players are in the `default` group.
/// permissions = ["scaffolding.command.list"]
///
/// [groups.moderator]
/// inherits = ["default"]
/// op_level = 2              # All operators with level 2 or higher are in this group.
/// permissions = ["scaffolding.command.gamemode", "scaffolding.command.kick"]
///
/// [groups.admin]
/// inherits = ["moderator"]
/// permissions = ["*", "-scaffolding.command.stop"]
///
/// [players.Steve]           # A player name (case is ignored) or a UUID.
/// groups = ["moderator"]
/// permissions = ["-scaffolding.command.kick"]
/// ```
///
/// The first match wins, in this order: the entries of the player, the groups of the player
/// (in the order of the list), the groups of the operator level (the highest `op_level`
/// first), and the `default` group. A group checks its own entries before the groups that it
/// inherits. In one list of entries, the most specific pattern wins.
#[derive(Debug, Clone, Default)]
pub struct TomlPermissions {
	groups: HashMap<String, Group>,
	/// The keys are UUIDs (hyphenated, lowercase) or lowercase names.
	players: HashMap<String, PlayerEntry>,
	/// The file that `save` writes.
	path: Option<PathBuf>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct FileData {
	groups: BTreeMap<String, FileGroup>,
	players: BTreeMap<String, FilePlayer>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct FileGroup {
	#[serde(skip_serializing_if = "Vec::is_empty")]
	inherits: Vec<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	op_level: Option<u8>,
	permissions: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct FilePlayer {
	#[serde(skip_serializing_if = "Vec::is_empty")]
	groups: Vec<String>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	permissions: Vec<String>,
}

/// The key of a player: a UUID (hyphenated, lowercase) or a lowercase name.
fn player_key(player: &str) -> String {
	let player = player.trim();
	match Uuid::parse_str(player) {
		Ok(uuid) => uuid.to_string(),
		Err(_) => player.to_ascii_lowercase(),
	}
}

fn group_key(group: &str) -> String {
	group.trim().to_ascii_lowercase()
}

impl TomlPermissions {
	/// No groups and no players.
	pub fn new() -> Self {
		Self::default()
	}

	/// Read a file. If it does not exist, the result is empty, and `save` makes the file.
	pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Self> {
		let path = path.as_ref();
		let mut permissions = if path.exists() {
			let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
			Self::from_toml_str(&text).with_context(|| format!("incorrect permissions in {}", path.display()))?
		} else {
			Self::new()
		};
		permissions.path = Some(path.to_path_buf());
		Ok(permissions)
	}

	/// Read the TOML text of a permissions file.
	pub fn from_toml_str(text: &str) -> anyhow::Result<Self> {
		let data: FileData = toml::from_str(text)?;
		let mut permissions = Self::new();
		for (name, group) in data.groups {
			if group.op_level.is_some_and(|level| level > 4) {
				anyhow::bail!("the op_level of group `{name}` is more than 4");
			}
			let set = PermissionSet::from_entries(&group.permissions).with_context(|| format!("in group `{name}`"))?;
			permissions.groups.insert(
				group_key(&name),
				Group {
					inherits: group.inherits.iter().map(|g| group_key(g)).collect(),
					op_level: group.op_level,
					permissions: set,
				},
			);
		}
		for (name, player) in data.players {
			let set = PermissionSet::from_entries(&player.permissions).with_context(|| format!("in player `{name}`"))?;
			permissions.players.insert(
				player_key(&name),
				PlayerEntry {
					groups: player.groups.iter().map(|g| group_key(g)).collect(),
					permissions: set,
				},
			);
		}
		Ok(permissions)
	}

	/// The TOML text of the groups and players.
	pub fn to_toml_string(&self) -> anyhow::Result<String> {
		let data = FileData {
			groups: self
				.groups
				.iter()
				.map(|(name, group)| {
					(
						name.clone(),
						FileGroup {
							inherits: group.inherits.clone(),
							op_level: group.op_level,
							permissions: group.permissions.to_entries(),
						},
					)
				})
				.collect(),
			players: self
				.players
				.iter()
				.map(|(key, player)| {
					(
						key.clone(),
						FilePlayer {
							groups: player.groups.clone(),
							permissions: player.permissions.to_entries(),
						},
					)
				})
				.collect(),
		};
		Ok(toml::to_string_pretty(&data)?)
	}

	/// The file that `save` writes, if there is one.
	pub fn path(&self) -> Option<&Path> {
		self.path.as_deref()
	}

	pub fn set_path(&mut self, path: impl Into<PathBuf>) {
		self.path = Some(path.into());
	}

	/// Write the groups and players to the file that `load` read. Does nothing if there is no
	/// file.
	pub fn save(&self) -> anyhow::Result<()> {
		match &self.path {
			Some(path) => self.save_to(path),
			None => Ok(()),
		}
	}

	pub fn save_to(&self, path: impl AsRef<Path>) -> anyhow::Result<()> {
		let path = path.as_ref();
		std::fs::write(path, self.to_toml_string()?).with_context(|| format!("cannot write {}", path.display()))
	}

	/// The group names, sorted.
	pub fn group_names(&self) -> Vec<&str> {
		let mut names: Vec<&str> = self.groups.keys().map(String::as_str).collect();
		names.sort_unstable();
		names
	}

	pub fn group(&self, name: &str) -> Option<&Group> {
		self.groups.get(&group_key(name))
	}

	pub fn group_mut(&mut self, name: &str) -> Option<&mut Group> {
		self.groups.get_mut(&group_key(name))
	}

	/// The group, made empty if it does not exist.
	pub fn group_or_create(&mut self, name: &str) -> &mut Group {
		self.groups.entry(group_key(name)).or_default()
	}

	/// Remove a group. The players and groups that refer to it keep the name, and the check
	/// ignores it. Returns false if there was no such group.
	pub fn remove_group(&mut self, name: &str) -> bool {
		self.groups.remove(&group_key(name)).is_some()
	}

	/// The groups that the file gives to a player (a name or a UUID). This does not include the
	/// groups of the operator level and the `default` group.
	pub fn player_groups(&self, player: &str) -> &[String] {
		self.players.get(&player_key(player)).map_or(&[], |p| p.groups.as_slice())
	}

	/// The entries of a player (a name or a UUID), if it has any.
	pub fn player_permissions(&self, player: &str) -> Option<&PermissionSet> {
		self.players.get(&player_key(player)).map(|p| &p.permissions)
	}

	/// The entries of a player (a name or a UUID), to change them.
	pub fn player_permissions_mut(&mut self, player: &str) -> &mut PermissionSet {
		&mut self.players.entry(player_key(player)).or_default().permissions
	}

	/// Put a player (a name or a UUID) in a group. Returns false if it was in the group.
	pub fn add_player_group(&mut self, player: &str, group: &str) -> bool {
		let group = group_key(group);
		let entry = self.players.entry(player_key(player)).or_default();
		if entry.groups.contains(&group) {
			return false;
		}
		entry.groups.push(group);
		true
	}

	/// Take a player (a name or a UUID) out of a group. Returns false if it was not in the
	/// group.
	pub fn remove_player_group(&mut self, player: &str, group: &str) -> bool {
		let group = group_key(group);
		let key = player_key(player);
		let Some(entry) = self.players.get_mut(&key) else { return false };
		let before = entry.groups.len();
		entry.groups.retain(|g| *g != group);
		let removed = entry.groups.len() != before;
		if entry.groups.is_empty() && entry.permissions.is_empty() {
			self.players.remove(&key);
		}
		removed
	}

	/// The entry of a player: by UUID first, then by name.
	fn player_entry(&self, subject: &PermissionSubject<'_>) -> Option<&PlayerEntry> {
		self.players.get(&subject.uuid.to_string()).or_else(|| self.players.get(&subject.name.to_ascii_lowercase()))
	}

	/// The value of `node` in a group and the groups that it inherits.
	fn check_group(&self, name: &str, node: &str, visited: &mut HashSet<String>, depth: usize) -> PermissionValue {
		if depth > MAX_INHERIT_DEPTH || !visited.insert(name.to_string()) {
			return PermissionValue::Unset;
		}
		let Some(group) = self.groups.get(name) else { return PermissionValue::Unset };
		let value = group.permissions.check(node);
		if value.is_set() {
			return value;
		}
		for parent in &group.inherits {
			let value = self.check_group(parent, node, visited, depth + 1);
			if value.is_set() {
				return value;
			}
		}
		PermissionValue::Unset
	}
}

impl PermissionProvider for TomlPermissions {
	fn check(&self, subject: &PermissionSubject<'_>, node: &str) -> PermissionValue {
		let mut visited = HashSet::new();
		if let Some(entry) = self.player_entry(subject) {
			let value = entry.permissions.check(node);
			if value.is_set() {
				return value;
			}
			for group in &entry.groups {
				let value = self.check_group(group, node, &mut visited, 0);
				if value.is_set() {
					return value;
				}
			}
		}
		let mut op_groups: Vec<(&str, u8)> = self
			.groups
			.iter()
			.filter_map(|(name, group)| group.op_level.filter(|level| *level <= subject.op_level).map(|level| (name.as_str(), level)))
			.collect();
		// The highest level first, then by name so that the order is always the same.
		op_groups.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
		for (group, _) in op_groups {
			let value = self.check_group(group, node, &mut visited, 0);
			if value.is_set() {
				return value;
			}
		}
		self.check_group(DEFAULT_GROUP, node, &mut visited, 0)
	}

	fn name(&self) -> &str {
		"toml"
	}
}
