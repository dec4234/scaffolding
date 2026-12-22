//! Vanilla commands. Enable `VanillaCommandsPlugin` to add all of them. Each command has a
//! permission node (see `scaffolding_core::permission`) with the vanilla permission level as the
//! default. All nodes start with `scaffolding.command.`:
//!
//! | Command | Node | Level | What it does |
//! |---|---|---|---|
//! | `/gamemode <gamemode> [<target>]` | `gamemode` (`gamemode.others` for `<target>`) | 2 | Change the game mode. |
//! | `/tp`, `/teleport` | `teleport` | 2 | Teleport (the vanilla forms with entities, positions and facing). |
//! | `/give <targets> <item> [<count>]` | `give` | 2 | Give items. |
//! | `/clear [<targets>] [<item>] [<maxCount>]` | `clear` | 2 | Remove items. |
//! | `/locate` | `locate` | 2 | Find a structure or a biome (the `world-generation` feature). |
//! | `/say <message>` | `say` | 2 | Send `[name] message` to all players. |
//! | `/time set\|add\|query` | `time` | 2 | Set, add to or show the clock of the sky (see `time`). |
//! | `/worldborder add\|set\|center\|damage\|get\|warning` | `worldborder` | 2 | The world border of the instance of the sender (see `worldborder`). |
//! | `/seed` | `seed` | 2 | Show the seed of the level (needs `LevelPlugin`). |
//! | `/setworldspawn [<pos>] [<rotation>]` | `setworldspawn` | 2 | Set the spawn point of the instance of the sender (see `spawn`). |
//! | `/spawnpoint [<targets>] [<pos>] [<rotation>]` | `spawnpoint` | 2 | Set a forced respawn point. `RespawnPlugin` registers it, not this plugin. |
//! | `/summon <entity> [<pos>]` | `summon` | 2 | Summon a vanilla mob or a lightning bolt (the `mobs` feature, see `summon`). |
//! | `/kill [<targets>]` | `kill` | 2 | Kill players and living entities, and remove other entities (see `kill`). |
//! | `/effect give\|clear` | `effect` | 2 | Give or remove status effects (see `effect`). |
//! | `/weather clear\|rain\|thunder [<duration>]` | `weather` | 2 | Set the weather of all instances with a sky (see `weather`). |
//! | `/experience`, `/xp` `add\|set\|query` | `experience` | 2 | Change or show the experience of players (see `experience`). |
//! | `/save-all [flush]` | `save-all` | 4 | Save the players and the instances, and reply again when the writes are complete. |
//! | `/ban <targets> [<reason>]` | `ban` | 3 | Ban players (also a player who is not online, by name). |
//! | `/ban-ip <target> [<reason>]` | `ban-ip` | 3 | Ban an address, or the address of an online player. |
//! | `/pardon <targets>`, `/pardon-ip <target>` | `pardon`, `pardon-ip` | 3 | Remove a ban. |
//! | `/banlist [ips\|players]` | `banlist` | 3 | Show the bans. |
//! | `/op <targets>`, `/deop <targets>` | `op`, `deop` | 3 | Add or remove operators. |
//! | `/whitelist on\|off\|list\|add\|remove\|reload` | `whitelist` | 3 | The whitelist. |
//!
//! The core has `/kick`, `/list` and `/stop`.
//!
//! The lists are in the vanilla files (`ops.json`, `banned-players.json`, `banned-ips.json`,
//! `whitelist.json`) in the data folder, so the files of a vanilla server work (see `lists`). The
//! whitelist switch (`whitelist_enabled`) and the vanilla `enforce-whitelist` (`enforce_whitelist`)
//! are in `admin.json`. The plugin refuses banned players with a `LoginCheck`
//! (`ctx.login`), before Login Success.
//!
//! Call `register` to add only the commands that need no lists.

mod clear;
mod effect;
mod experience;
mod gamemode;
mod give;
mod kill;
#[cfg(feature = "world-generation")]
mod locate;
mod moderation;
mod save_all;
mod say;
mod spawn;
#[cfg(feature = "mobs")]
mod summon;
mod target;
mod teleport;
pub mod time;
pub mod weather;
pub mod worldborder;

pub use clear::clear_items;
pub use effect::effect_command;
pub use experience::experience_command;
pub use gamemode::game_mode_command;
pub use give::give_to;
pub use kill::{kill_command, kill_target};
pub use moderation::{DEFAULT_BAN_REASON, Profile, add_ban, game_profiles, kick_unlisted_players};

#[cfg(feature = "world-generation")]
pub use locate::locate_command;
pub use spawn::spawnpoint_command;
#[cfg(feature = "mobs")]
pub use summon::summon_command;
pub use teleport::teleport_command;

use crate::lists::{Lists, ServerLists, refusal};
use log::info;
use scaffolding_core::command::{CommandContext, Commands};
use scaffolding_core::event::PlayerPreJoin;
use scaffolding_core::network::login::GameProfile;
use scaffolding_core::text::TextComponent;
use scaffolding_core::{CommandSender, GameContext, Plugin};
use std::net::SocketAddr;
use std::path::PathBuf;

/// Register the commands that need no lists: `/tp`, `/teleport`, `/gamemode`, `/give`, `/clear`,
/// `/say`, `/time`, `/worldborder`, `/seed`, `/setworldspawn`, `/kill`, `/effect`, `/weather`,
/// `/experience`, `/xp`, `/save-all`, `/summon` and `/locate`, with their permission nodes
/// (default: level 2, and level 4 for `/save-all`). `/summon` needs the `mobs` feature, and
/// `/locate` needs the `world-generation` feature. For saved experience, also call
/// `crate::experience::enable`.
pub fn register(commands: &mut Commands) {
	teleport::register(commands);
	gamemode::register(commands);
	give::register(commands);
	clear::register(commands);
	say::register(commands);
	time::register(commands);
	worldborder::register(commands);
	spawn::register(commands);
	kill::register(commands);
	effect::register(commands);
	weather::register(commands);
	experience::register(commands);
	save_all::register(commands);
	#[cfg(feature = "mobs")]
	commands.register(summon_command());
	#[cfg(feature = "world-generation")]
	commands.register(locate_command().requires_permission_or_level("scaffolding.command.locate", 2));
}

/// Tell the sender, and write it in the log if a player sent it (the console sees its reply).
pub(crate) fn tell(ctx: &GameContext, cmd: &CommandContext, text: impl Into<TextComponent>) {
	let text = text.into();
	if cmd.sender != CommandSender::Console {
		info!("[{}: {}]", cmd.sender.name(ctx), text.to_plain());
	}
	cmd.reply(ctx, text);
}

/// Adds all vanilla commands (see the module docs), the bans, the operators and the whitelist. It
/// does not need `LevelPlugin`. Without `LevelPlugin`, `/locate` from the console searches the
/// first instance.
///
/// When it is enabled, the plugin puts the lists in `ctx.resources` as `ServerLists`.
///
/// ```ignore
/// Server::builder(config).plugin(VanillaCommandsPlugin::new().data_dir("server")).build().run().await
/// ```
pub struct VanillaCommandsPlugin {
	dir: PathBuf,
}

impl Default for VanillaCommandsPlugin {
	fn default() -> Self {
		Self::new()
	}
}

impl VanillaCommandsPlugin {
	/// The list files are in the working folder, as in vanilla.
	pub fn new() -> Self {
		Self {
			dir: PathBuf::from("."),
		}
	}

	/// The folder of the list files.
	pub fn data_dir(mut self, dir: impl Into<PathBuf>) -> Self {
		self.dir = dir.into();
		self
	}
}

impl Plugin for VanillaCommandsPlugin {
	fn name(&self) -> &str {
		"vanilla-commands"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let mut lists = Lists::load(&self.dir);
		for list in lists.remove_expired() {
			lists.save(list);
		}
		let lists = ServerLists::new(lists);

		let check = lists.clone();
		ctx.login
			.add_check(move |profile: &GameProfile, address: SocketAddr| match refusal(&check.read(), profile, Some(address)) {
				Some(reason) => Err(reason),
				None => Ok(()),
			});

		// Operators get their level, and the entries that have only a name get the UUID.
		let join = lists.clone();
		ctx.events.on(move |_, e: &mut PlayerPreJoin| {
			let mut lists = join.write();
			for list in lists.learn_profile(&e.profile) {
				lists.save(list);
			}
			if let Some(op) = lists.op(&e.profile) {
				e.permission_level = e.permission_level.max(op.level.min(4));
			}
		});

		register(&mut ctx.commands);
		crate::experience::enable(ctx);
		moderation::register(ctx, &lists);
		ctx.resources.insert(lists);
	}
}

#[cfg(test)]
mod tests;
