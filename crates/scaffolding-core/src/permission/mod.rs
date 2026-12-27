//! Permissions: named nodes such as `scaffolding.command.stop`, with wildcards.
//!
//! ```ignore
//! if sender.has_permission(ctx, "myplugin.kit.diamond") {
//!     // ...
//! }
//! ```
//!
//! A node is a list of segments with dots between them. A pattern is a node, or a node prefix
//! that ends with `.*`, or only `*`. `myplugin.*` matches `myplugin.kit` and
//! `myplugin.kit.diamond`, but not `myplugin`. `*` matches all nodes. Case is ignored. In a list of
//! entries (for example in `permissions.toml`), an entry that starts with `-` denies the
//! pattern.
//!
//! When more than one pattern in a `PermissionSet` matches a node, the most specific pattern
//! wins: the node itself, then the longest wildcard, then `*`.
//!
//! The answers come from a `PermissionProvider` in `GameContext::permissions`. The default
//! provider is `TomlPermissions`, which reads groups and players from a TOML file
//! (`ServerConfig::permissions_file`). A plugin can replace it with
//! `Permissions::set_provider`, for example with a provider that reads a database.
//!
//! The console and remote senders (RCON) have all permissions. A player that no grant matches
//! does not have the permission, except for a node with a default level (see below).
//!
//! # The nodes of Scaffolding
//!
//! Each command of Scaffolding and of its bundled plugins has a node with a default operator
//! level (`CommandNode::requires_permission_or_level`). If no grant matches the node, a player
//! with the default level or higher has it, so a server with no `permissions.toml` works like
//! vanilla. A grant gives the node to a player with a lower level, and a denial (`-node`) takes it
//! from an operator.
//!
//! | Node | Default level | Where |
//! |---|---|---|
//! | `scaffolding.command.list` | 0 | core |
//! | `scaffolding.command.tps` | 2 | core |
//! | `scaffolding.command.kick` | 3 | core |
//! | `scaffolding.command.timings` | 3 | core (`timings` feature) |
//! | `scaffolding.command.stop` | 4 | core |
//! | `scaffolding.command.pregen` | 4 | core |
//! | `scaffolding.game_mode_switcher` | 2 | core (F3 + F4) |
//! | `scaffolding.command.gamemode`, `scaffolding.command.gamemode.others` | 2 | vanilla |
//! | `scaffolding.command.teleport` (`/tp` and `/teleport`) | 2 | vanilla |
//! | `scaffolding.command.give`, `.clear`, `.say`, `.time`, `.locate` | 2 | vanilla |
//! | `scaffolding.command.ban`, `.ban-ip`, `.pardon`, `.pardon-ip`, `.banlist` | 3 | vanilla |
//! | `scaffolding.command.op`, `.deop`, `.whitelist` | 3 | vanilla |
//! | `scaffolding.command.broadcast` | 2 | admin |
//! | `scaffolding.command.tempban` | 3 | admin |
//! | `scaffolding.command.picture` | 0 | pictures |
//! | `scaffolding.command.picture.url` | 2 | pictures |
//! | `scaffolding.command.skin` | 0 | skins (`SkinsPlugin::permission_levels`) |
//! | `scaffolding.command.skin.others` | 2 | skins (`SkinsPlugin::permission_levels`) |
//! | `scaffolding.command.debugscoreboard` | 0 | debug |
//! | `worldedit.*` (see the crate docs of `scaffolding-worldedit`) | 2 | worldedit |
//!
//! A child node needs its parent too: `scaffolding.command.picture.url` is only for players that
//! can use `/picture`. Use `scaffolding.command.*` to give all commands.

mod toml_provider;

#[cfg(test)]
mod tests;

pub use toml_provider::{DEFAULT_GROUP, Group, TomlPermissions};

use crate::config::ServerConfig;
use crate::player::Player;
use log::{info, warn};
use std::any::Any;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::{Display, Formatter};
use std::path::Path;
use uuid::Uuid;

/// The answer of a permission check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PermissionValue {
	/// A grant allows the node.
	Allow,
	/// A grant denies the node.
	Deny,
	/// No grant matches the node.
	#[default]
	Unset,
}

impl PermissionValue {
	/// True only for `Allow`.
	pub fn is_allowed(self) -> bool {
		self == PermissionValue::Allow
	}

	/// True if a grant matched (`Allow` or `Deny`).
	pub fn is_set(self) -> bool {
		self != PermissionValue::Unset
	}

	/// `Allow` for true, `Deny` for false.
	pub fn from_bool(allow: bool) -> Self {
		if allow {
			PermissionValue::Allow
		} else {
			PermissionValue::Deny
		}
	}

	/// `self` if it is set, else `other`.
	pub fn or(self, other: PermissionValue) -> PermissionValue {
		if self.is_set() {
			self
		} else {
			other
		}
	}

	/// `self` if it is set, else the result of `f`.
	pub fn or_else(self, f: impl FnOnce() -> PermissionValue) -> PermissionValue {
		if self.is_set() {
			self
		} else {
			f()
		}
	}
}

/// An error in a permission node or an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionError {
	/// The text that is not correct.
	pub input: String,
	pub reason: &'static str,
}

impl Display for PermissionError {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		write!(f, "incorrect permission `{}`: {}", self.input, self.reason)
	}
}

impl std::error::Error for PermissionError {}

/// Make sure that `pattern` is a correct node or wildcard pattern, and return it in lowercase.
pub fn normalize_pattern(pattern: &str) -> Result<String, PermissionError> {
	let error = |reason| PermissionError {
		input: pattern.to_string(),
		reason,
	};
	let pattern = pattern.trim();
	if pattern.is_empty() {
		return Err(error("it is empty"));
	}
	if pattern == "*" {
		return Ok(pattern.to_string());
	}
	let segments: Vec<&str> = pattern.split('.').collect();
	let last = segments.len() - 1;
	for (i, segment) in segments.iter().enumerate() {
		if segment.is_empty() {
			return Err(error("it has an empty segment"));
		}
		if *segment == "*" {
			if i != last {
				return Err(error("only the last segment can be `*`"));
			}
			continue;
		}
		if !segment.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':')) {
			return Err(error("a segment can have only letters, digits, `_`, `-` and `:`"));
		}
	}
	Ok(pattern.to_ascii_lowercase())
}

/// Read an entry: a pattern, or `-` and a pattern to deny it. Returns the pattern in lowercase,
/// and true if the entry allows it.
pub fn parse_entry(entry: &str) -> Result<(String, bool), PermissionError> {
	let entry = entry.trim();
	match entry.strip_prefix('-') {
		Some(pattern) => Ok((normalize_pattern(pattern)?, false)),
		None => Ok((normalize_pattern(entry)?, true)),
	}
}

/// Grants and denials of patterns. See the module documentation for the wildcard rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PermissionSet {
	entries: HashMap<String, bool>,
}

impl PermissionSet {
	pub fn new() -> Self {
		Self::default()
	}

	/// Read entries such as `myplugin.*` and `-myplugin.admin`.
	pub fn from_entries<S: AsRef<str>>(entries: impl IntoIterator<Item = S>) -> Result<Self, PermissionError> {
		let mut set = Self::new();
		for entry in entries {
			let (pattern, allow) = parse_entry(entry.as_ref())?;
			set.entries.insert(pattern, allow);
		}
		Ok(set)
	}

	/// The entries, sorted, with `-` before the denied patterns.
	pub fn to_entries(&self) -> Vec<String> {
		let mut entries: Vec<String> = self
			.entries
			.iter()
			.map(|(pattern, allow)| {
				if *allow {
					pattern.clone()
				} else {
					format!("-{pattern}")
				}
			})
			.collect();
		entries.sort();
		entries
	}

	/// Allow (`true`) or deny (`false`) a pattern.
	pub fn set(&mut self, pattern: &str, allow: bool) -> Result<(), PermissionError> {
		self.entries.insert(normalize_pattern(pattern)?, allow);
		Ok(())
	}

	/// Remove the entry of a pattern. Returns false if it had no entry.
	pub fn unset(&mut self, pattern: &str) -> bool {
		self.entries.remove(&pattern.trim().to_ascii_lowercase()).is_some()
	}

	/// The entry of this exact pattern, with no wildcard matching.
	pub fn get(&self, pattern: &str) -> Option<bool> {
		self.entries.get(lowercase(pattern.trim()).as_ref()).copied()
	}

	/// The value of a node: the entry of the most specific pattern that matches it.
	pub fn check(&self, node: &str) -> PermissionValue {
		if self.entries.is_empty() {
			return PermissionValue::Unset;
		}
		let node = lowercase(node.trim());
		let node = node.as_ref();
		if let Some(allow) = self.entries.get(node) {
			return PermissionValue::from_bool(*allow);
		}
		let mut key = String::with_capacity(node.len() + 2);
		let mut end = node.len();
		while let Some(dot) = node[..end].rfind('.') {
			key.clear();
			key.push_str(&node[..dot]);
			key.push_str(".*");
			if let Some(allow) = self.entries.get(&key) {
				return PermissionValue::from_bool(*allow);
			}
			end = dot;
		}
		match self.entries.get("*") {
			Some(allow) => PermissionValue::from_bool(*allow),
			None => PermissionValue::Unset,
		}
	}

	/// The patterns and their values (true allows).
	pub fn iter(&self) -> impl Iterator<Item = (&str, bool)> {
		self.entries.iter().map(|(pattern, allow)| (pattern.as_str(), *allow))
	}

	pub fn len(&self) -> usize {
		self.entries.len()
	}

	pub fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	pub fn clear(&mut self) {
		self.entries.clear();
	}
}

fn lowercase(text: &str) -> Cow<'_, str> {
	if text.bytes().any(|b| b.is_ascii_uppercase()) {
		Cow::Owned(text.to_ascii_lowercase())
	} else {
		Cow::Borrowed(text)
	}
}

/// The player that a permission check is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionSubject<'a> {
	pub uuid: Uuid,
	pub name: &'a str,
	/// The vanilla operator level (0 to 4).
	pub op_level: u8,
}

impl<'a> PermissionSubject<'a> {
	pub fn new(uuid: Uuid, name: &'a str, op_level: u8) -> Self {
		Self {
			uuid,
			name,
			op_level,
		}
	}

	/// The subject of an online player.
	pub fn of(player: &'a Player) -> Self {
		Self::new(player.uuid, &player.name, player.permission_level())
	}
}

/// The source of the permissions of players. Put a provider in the game context with
/// `Permissions::set_provider`.
///
/// A provider that changes (for example, a group change) must call `Permissions::mark_changed`,
/// or be changed through `Permissions::provider_mut` or `Permissions::get_mut`, so that the
/// server sends the players their new commands.
pub trait PermissionProvider: Any + Send {
	/// The value of `node` for `subject`. `node` is a node, not a pattern. The server treats
	/// `Unset` as no permission.
	fn check(&self, subject: &PermissionSubject<'_>, node: &str) -> PermissionValue;

	/// A short name for logs and commands.
	fn name(&self) -> &str {
		"custom"
	}
}

/// The permission provider of the server, in `GameContext::permissions`.
pub struct Permissions {
	provider: Box<dyn PermissionProvider>,
	changed: bool,
}

impl Default for Permissions {
	fn default() -> Self {
		Self::new(TomlPermissions::default())
	}
}

impl Permissions {
	pub fn new(provider: impl PermissionProvider) -> Self {
		Self {
			provider: Box::new(provider),
			changed: false,
		}
	}

	/// Replace the provider.
	pub fn set_provider(&mut self, provider: impl PermissionProvider) {
		self.set_boxed_provider(Box::new(provider));
	}

	/// Replace the provider with one that is already in a box.
	pub fn set_boxed_provider(&mut self, provider: Box<dyn PermissionProvider>) {
		self.provider = provider;
		self.changed = true;
	}

	pub fn provider(&self) -> &dyn PermissionProvider {
		self.provider.as_ref()
	}

	/// The provider, to change it. The server sends the commands to all players again at the end
	/// of the tick.
	pub fn provider_mut(&mut self) -> &mut dyn PermissionProvider {
		self.changed = true;
		self.provider.as_mut()
	}

	/// The provider if it is a `T`.
	pub fn get<T: PermissionProvider>(&self) -> Option<&T> {
		let provider: &dyn Any = self.provider.as_ref();
		provider.downcast_ref()
	}

	/// The provider if it is a `T`, to change it. The server sends the commands to all players
	/// again at the end of the tick.
	///
	/// ```ignore
	/// if let Some(toml) = ctx.permissions.get_mut::<TomlPermissions>() {
	///     toml.add_player_group(&player_uuid.to_string(), "builder");
	/// }
	/// ```
	pub fn get_mut<T: PermissionProvider>(&mut self) -> Option<&mut T> {
		let provider: &mut dyn Any = self.provider.as_mut();
		let provider = provider.downcast_mut();
		if provider.is_some() {
			self.changed = true;
		}
		provider
	}

	/// Ask the provider.
	pub fn check(&self, subject: &PermissionSubject<'_>, node: &str) -> PermissionValue {
		self.provider.check(subject, node)
	}

	/// Tell the server that the permissions changed outside `provider_mut` and `get_mut` (for
	/// example, a provider with shared data). The server sends the commands to all players again
	/// at the end of the tick.
	pub fn mark_changed(&mut self) {
		self.changed = true;
	}

	pub(crate) fn take_changed(&mut self) -> bool {
		std::mem::replace(&mut self.changed, false)
	}
}

/// The default provider of a server: `TomlPermissions` with `ServerConfig::permissions_file`. If
/// the file is not correct, the server logs a warning and starts with no groups.
pub(crate) fn load_default(config: &ServerConfig) -> Permissions {
	let file = config.permissions_file.trim();
	if file.is_empty() {
		return Permissions::default();
	}
	match TomlPermissions::load(file) {
		Ok(permissions) => {
			if permissions.path().is_some_and(Path::exists) {
				info!("Loaded the permissions from {file}");
			}
			Permissions::new(permissions)
		}
		Err(e) => {
			warn!("The permissions are not loaded: {e:#}");
			Permissions::default()
		}
	}
}
