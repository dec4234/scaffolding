//! The settings of the plugin and the session of each player: the selection, the clipboard, the
//! history, the limit, the global mask and the brushes.

use crate::clipboard::Clipboard;
use crate::edit::History;
use crate::pattern::{Mask, Pattern};
use crate::region::Cuboid;
use scaffolding_core::{BlockPos, GameContext, InstanceId, PlayerId};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

/// The settings of `WorldEditPlugin`. The plugin keeps them in `GameContext::resources`.
#[derive(Debug, Clone)]
pub struct WorldEditConfig {
	/// The selection wand: a left click sets position 1 and a right click sets position 2.
	pub wand_item: String,
	/// The navigation wand: a left click jumps to the block in view, a right click goes
	/// through walls.
	pub navigation_item: String,
	/// The block changes of one operation for a new session (`None` for no limit). A player
	/// changes it with `//limit`, up to `max_limit`.
	pub default_limit: Option<usize>,
	/// The highest limit that `//limit` accepts (`None` for no maximum).
	pub max_limit: Option<usize>,
	/// The number of operations that `//undo` can undo.
	pub history_size: usize,
	/// The folder of `//schematic` files.
	pub schematic_dir: PathBuf,
	/// The largest radius of the generation and utility commands.
	pub max_radius: i32,
	/// The largest radius of a brush.
	pub max_brush_radius: i32,
	/// The ticks that a session stays after its player leaves, so the clipboard and the history
	/// stay after a quick reconnect.
	pub session_timeout_ticks: u64,
}

impl Default for WorldEditConfig {
	fn default() -> Self {
		Self {
			wand_item: "minecraft:wooden_axe".into(),
			navigation_item: "minecraft:compass".into(),
			default_limit: Some(1_000_000),
			max_limit: None,
			history_size: 15,
			schematic_dir: PathBuf::from("schematics"),
			max_radius: 128,
			max_brush_radius: 12,
			session_timeout_ticks: 20 * 60 * 10,
		}
	}
}

/// The settings of the plugin, or the default settings.
pub fn config(ctx: &GameContext) -> WorldEditConfig {
	ctx.resources.get::<WorldEditConfig>().cloned().unwrap_or_default()
}

/// The shape of a brush.
#[derive(Debug, Clone, PartialEq)]
pub enum BrushShape {
	Sphere { hollow: bool },
	Cylinder { height: i32, hollow: bool },
	Smooth { iterations: i32 },
}

/// A brush on an item type: a right click with the item edits the block in view.
#[derive(Debug, Clone)]
pub struct Brush {
	pub shape: BrushShape,
	pub pattern: Option<Pattern>,
	pub radius: f64,
	/// The blocks that the brush can change (`/mask`).
	pub mask: Option<Mask>,
}

/// The WorldEdit data of one player.
#[derive(Debug, Clone, Default)]
pub struct LocalSession {
	/// The instance of the selection.
	pub instance: Option<InstanceId>,
	pub pos1: Option<BlockPos>,
	pub pos2: Option<BlockPos>,
	pub clipboard: Option<Arc<Clipboard>>,
	/// The world position of the clipboard origin at the copy, for `//paste -o`.
	pub clipboard_origin: Option<BlockPos>,
	pub history: History,
	/// The block changes of one operation (`None` for no limit).
	pub limit: Option<usize>,
	/// The mask of all edits (`//gmask`).
	pub global_mask: Option<Mask>,
	/// The brushes, by item ID.
	pub brushes: HashMap<i32, Brush>,
	/// False after `/toggleeditwand`: the wand is a normal item.
	pub wand_disabled: bool,
	/// The tick when the player left, or `None` while the player is online.
	pub(crate) left_at: Option<u64>,
	/// The last wand click (tick and position), so one click does not set a position twice.
	pub(crate) last_click: Option<(u64, BlockPos)>,
}

impl LocalSession {
	fn new(config: &WorldEditConfig) -> Self {
		Self {
			limit: config.default_limit,
			..Self::default()
		}
	}

	/// The selected region, if both positions are set in `instance`.
	pub fn region(&self, instance: InstanceId) -> Option<Cuboid> {
		if self.instance != Some(instance) {
			return None;
		}
		Some(Cuboid::new(self.pos1?, self.pos2?))
	}

	/// Set position 1 (`first`) or position 2. A position in another instance clears the
	/// selection first.
	pub fn set_position(&mut self, instance: InstanceId, first: bool, pos: BlockPos) {
		if self.instance != Some(instance) {
			self.instance = Some(instance);
			self.pos1 = None;
			self.pos2 = None;
		}
		if first {
			self.pos1 = Some(pos);
		} else {
			self.pos2 = Some(pos);
		}
	}

	/// Select a region: position 1 is the lowest corner and position 2 is the highest corner.
	pub fn select(&mut self, instance: InstanceId, region: Cuboid) {
		self.instance = Some(instance);
		self.pos1 = Some(region.min);
		self.pos2 = Some(region.max);
	}

	pub fn clear_selection(&mut self) {
		self.instance = None;
		self.pos1 = None;
		self.pos2 = None;
	}
}

/// The sessions of all players, by UUID. The plugin keeps it in `GameContext::resources`.
#[derive(Debug, Default)]
pub struct Sessions {
	map: HashMap<Uuid, LocalSession>,
}

impl Sessions {
	pub fn get(&self, uuid: Uuid) -> Option<&LocalSession> {
		self.map.get(&uuid)
	}

	pub fn get_mut(&mut self, uuid: Uuid) -> Option<&mut LocalSession> {
		self.map.get_mut(&uuid)
	}

	pub fn len(&self) -> usize {
		self.map.len()
	}

	pub fn is_empty(&self) -> bool {
		self.map.is_empty()
	}

	pub(crate) fn mark_left(&mut self, uuid: Uuid, tick: u64) {
		if let Some(session) = self.map.get_mut(&uuid) {
			session.left_at = Some(tick);
		}
	}

	/// Remove the sessions of players who left more than `timeout` ticks ago.
	pub(crate) fn expire(&mut self, tick: u64, timeout: u64) {
		self.map.retain(|_, s| s.left_at.is_none_or(|left| tick.saturating_sub(left) < timeout));
	}
}

/// The session of an online player. It makes a new session if the player has none. Returns
/// `None` if the player is not online.
pub fn session(ctx: &mut GameContext, player: PlayerId) -> Option<&mut LocalSession> {
	let uuid = ctx.players.get(player)?.uuid;
	let config = config(ctx);
	let sessions = ctx.resources.get_or_insert_with(Sessions::default);
	let session = sessions.map.entry(uuid).or_insert_with(|| LocalSession::new(&config));
	session.left_at = None;
	Some(session)
}
