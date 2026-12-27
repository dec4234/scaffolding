//! In-game world editing for Scaffolding, with the commands of the WorldEdit plugin.
//!
//! `WorldEditPlugin` adds cuboid selections, patterns, masks, an undo history, clipboards,
//! Sponge schematics, brushes and the navigation commands. Each player has a session with a
//! selection, a clipboard and a history. The session stays for some minutes after the player
//! leaves (`WorldEditConfig::session_timeout_ticks`).
//!
//! ```ignore
//! Server::builder(config).plugin(WorldEditPlugin::new().schematic_dir("schematics")).build().run().await
//! ```
//!
//! # Wands
//!
//! - The wooden axe (`//wand`): a left click sets position 1, a right click sets position 2.
//! - The compass: a left click jumps to the block in view, a right click goes through walls.
//! - An item with a brush (`/brush`): a right click edits the block in view.
//!
//! # Patterns and masks
//!
//! A pattern is the blocks to put: `stone`, `oak_stairs[facing=east]`, `50%stone,50%dirt`, or
//! `hand` (the block in the main hand). A mask is the blocks to change: `stone,dirt`,
//! `oak_slab[type=top]`, `#existing`, `#solid`, and `!` before an entry to negate it.
//!
//! # Commands
//!
//! All commands need the operator level 2, or the permission node `worldedit.<name>`.
//!
//! | Group | Commands |
//! |---|---|
//! | General | `//undo [times]`, `//redo [times]`, `/clearhistory`, `//limit [blocks]`, `//gmask [mask]`, `//wand`, `/toggleeditwand`, `/worldedit [help]` |
//! | Selection | `//pos1 [x,y,z]`, `//pos2 [x,y,z]`, `//hpos1`, `//hpos2`, `//sel [cuboid]`, `//desel`, `//chunk`, `//expand <amount> [reverse] [direction]`, `//expand vert`, `//contract <amount> [reverse] [direction]`, `//shift <amount> [direction]`, `//outset <amount> [-hv]`, `//inset <amount> [-hv]`, `//size`, `//count <mask>`, `//distr [-d]` |
//! | Region | `//set <pattern>`, `//replace [from] <to>`, `//overlay <pattern>`, `//walls <pattern>`, `//outline <pattern>` (`//faces`), `//center <pattern>`, `//naturalize`, `//line <pattern> [thickness]`, `//smooth [iterations] [mask]`, `//move [count] [direction] [leave] [-sa]`, `//stack [count] [direction] [-sa]`, `//hollow [thickness] [pattern]`, `//regen`, `//forest [type] [density]`, `//flora [density]` |
//! | Generation | `//sphere <pattern> <radius>[,<y>,<z>] [raised]`, `//hsphere`, `//cyl <pattern> <radius>[,<z>] [height]`, `//hcyl`, `//pyramid <pattern> <size>`, `//hpyramid` |
//! | Clipboard | `//copy`, `//cut [leave]`, `//paste [-aos]`, `//rotate <degrees>`, `//flip [direction]`, `/clearclipboard` |
//! | Schematics | `//schematic save <name> [-f]`, `//schematic load <name>`, `//schematic list`, `//schematic delete <name>`, `//schematic formats` (alias `//schem`) |
//! | Utility | `//fill <pattern> <radius> [depth]`, `//fillr <pattern> <radius> [depth]`, `//drain [radius] [-w]`, `/fixwater [radius]`, `/fixlava [radius]`, `/removeabove [size] [height]`, `/removebelow [size] [height]`, `/removenear <mask> [radius]`, `/replacenear <radius> [from] <to>`, `/snow [radius]`, `/thaw [radius]`, `/ex [radius]`, `/green [radius]`, `/butcher [radius]`, `/remove <items\|arrows\|all\|type> [radius]`, `//calc <expression>` |
//! | Navigation | `/unstuck` (`/!`), `/ascend [levels]`, `/descend [levels]`, `/ceil [clearance]`, `/thru`, `/jumpto` (`/j`), `/up <distance>` |
//! | Brushes | `/brush sphere <pattern> [radius] [-h]`, `/brush cylinder <pattern> [radius] [height] [-h]`, `/brush smooth [radius] [iterations]`, `/mask [mask]`, `/none` |
//!
//! # Permissions
//!
//! Each command has a node `worldedit.<name>` (for example `worldedit.region.set`,
//! `worldedit.history.undo` or `worldedit.clipboard.paste`) with the default operator level 2.
//! Use `worldedit.*` to give all of them. These nodes have other uses:
//!
//! | Node | Use |
//! |---|---|
//! | `worldedit.selection.pos` | `//pos1`, `//pos2` and the selection wand |
//! | `worldedit.navigation.wand` | the navigation wand |
//! | `worldedit.brush` | `/brush`, and the use of a brush |
//! | `worldedit.brush.sphere`, `.cylinder`, `.smooth` | the brush shapes of `/brush` |
//! | `worldedit.schematic` | `//schematic` |
//! | `worldedit.schematic.save`, `.load`, `.list`, `.delete`, `.formats` | the subcommands of `//schematic` |
//!
//! A subcommand node also needs the node of its command.
//!
//! Directions are `me` (the look direction, the default), `back`, `left`, `right`, `up`,
//! `down`, `north`, `south`, `east` and `west`.
//!
//! # Limits
//!
//! Each operation runs in one tick on the game loop. The block change limit of a session
//! (`//limit`, default `WorldEditConfig::default_limit`) stops an operation that is too large;
//! the changes before the stop stay and `//undo` undoes them. Only cuboid selections are
//! supported, and `//rotate` turns only around the Y axis. The history keeps block entities
//! (for example the items of a chest), but not entities.

mod args;
mod calc;
mod clipboard;
mod commands;
mod edit;
mod pattern;
mod region;
mod session;
mod shapes;
mod transform;
mod wand;

#[cfg(test)]
mod tests;

pub use args::Args;
pub use calc::evaluate;
pub use clipboard::Clipboard;
pub use edit::{Change, ChangeSet, EditSession, History};
pub use pattern::{Mask, Pattern, Rng};
pub use region::{Cuboid, Direction};
pub use session::{Brush, BrushShape, LocalSession, Sessions, WorldEditConfig, session};
pub use transform::{Axis, flip_state, rotate_state};

use scaffolding_core::{GameContext, Plugin};
use std::path::PathBuf;

/// The WorldEdit commands, wands and brushes. See the crate docs.
#[derive(Debug, Clone, Default)]
pub struct WorldEditPlugin {
	config: WorldEditConfig,
}

impl WorldEditPlugin {
	pub fn new() -> Self {
		Self::default()
	}

	/// All settings at once.
	pub fn config(mut self, config: WorldEditConfig) -> Self {
		self.config = config;
		self
	}

	/// The folder of the `//schematic` files. The default is `schematics`.
	pub fn schematic_dir(mut self, dir: impl Into<PathBuf>) -> Self {
		self.config.schematic_dir = dir.into();
		self
	}

	/// The block change limit of a new session (`None` for no limit). The default is one
	/// million.
	pub fn default_limit(mut self, limit: Option<usize>) -> Self {
		self.config.default_limit = limit;
		self
	}

	/// The highest limit that a player can set with `//limit` (`None` for no maximum).
	pub fn max_limit(mut self, limit: Option<usize>) -> Self {
		self.config.max_limit = limit;
		self
	}

	/// The selection wand item, for example `minecraft:wooden_axe` (the default).
	pub fn wand_item(mut self, item: impl Into<String>) -> Self {
		self.config.wand_item = item.into();
		self
	}

	/// The navigation wand item, for example `minecraft:compass` (the default).
	pub fn navigation_item(mut self, item: impl Into<String>) -> Self {
		self.config.navigation_item = item.into();
		self
	}

	/// The number of operations that `//undo` can undo. The default is 15.
	pub fn history_size(mut self, size: usize) -> Self {
		self.config.history_size = size;
		self
	}
}

impl Plugin for WorldEditPlugin {
	fn name(&self) -> &str {
		"worldedit"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		ctx.resources.insert(self.config.clone());
		ctx.resources.get_or_insert_with(Sessions::default);
		commands::register_all(ctx);
		wand::register(ctx);
	}
}
