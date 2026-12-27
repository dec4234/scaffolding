//! Scaffolding: a framework for building custom Minecraft: Java Edition servers, such as
//! minigames and lobbies, built on sandstone.
//!
//! This crate re-exports the engine (`scaffolding-core`) at its root, and each bundled plugin
//! crate as a module behind a crate feature:
//!
//! | Module | Feature | What it has |
//! |---|---|---|
//! | `debug` | `debug` (default) | The debug scoreboard: TPS, tick time, memory and CPU. |
//! | `admin` | `admin` | Operator commands that vanilla does not have: `/broadcast` and `/tempban`. |
//! | `online` | `online` | Online mode with Mojang authentication. |
//! | `skins` | `skins` | Skins from Mojang for players and NPCs. |
//! | `daylight` | `daylight` | A daylight cycle with a day length and a night length that you set. |
//! | `pictures` | `pictures` | `/picture`: maps with custom images, walls of maps, live maps and images from URLs. |
//! | `spectator` | `spectator` | Minigame spectators with hotbar control items: a teleporter, settings and "Return to Lobby". |
//! | `minigame` | `minigame` | Arena templates, queues, matchmaking, countdowns, teams, kits, spectators after death, and player stats. |
//! | `lobby` | `lobby` | Lobbies: server menus, NPC transfers, protected hotbar items, live player counts on holograms, and protection. |
//! | `bots` | `bots` | Bots that look and act like players: they move, fight, eat and follow orders, and fill minigame matches (with `minigame`). |
//! | `storage` | `storage` | A key-value store in a SQLite file, off the game loop, and player attachments that stay after a restart. |
//! | `worldedit` | `worldedit` | In-game world editing with the WorldEdit commands: selections, patterns, undo, clipboards, schematics and brushes. |
//! | `vanilla` | `vanilla` | Vanilla folder layout, Anvil storage, player data, survival, and the vanilla commands with bans, operators and the whitelist. |
//!
//! The vanilla parts have more features: `world-generation`, `mobs`, `blocks` and `pvp`. The
//! engine has the features `velocity` (default), `timings` (default), `rcon`, `images`, `pack-server` and `testing`. The `full` feature turns on all of them.
//!
//! The engine does very little by default: it has no worlds and no vanilla mechanics. Add a
//! plugin that makes instances and listens for `event::PlayerPreJoin` to select the instance of
//! each new player (see the `instances` example).

pub use scaffolding_core::*;

#[cfg(feature = "admin")]
pub use scaffolding_admin as admin;
#[cfg(feature = "bots")]
pub use scaffolding_bots as bots;
#[cfg(feature = "daylight")]
pub use scaffolding_daylight as daylight;
#[cfg(feature = "debug")]
pub use scaffolding_debug as debug;
#[cfg(feature = "lobby")]
pub use scaffolding_lobby as lobby;
#[cfg(feature = "minigame")]
pub use scaffolding_minigame as minigame;
#[cfg(feature = "online")]
pub use scaffolding_online as online;
#[cfg(feature = "pictures")]
pub use scaffolding_pictures as pictures;
#[cfg(feature = "skins")]
pub use scaffolding_skins as skins;
#[cfg(feature = "spectator")]
pub use scaffolding_spectator as spectator;
#[cfg(feature = "storage")]
pub use scaffolding_storage as storage;
#[cfg(feature = "vanilla")]
pub use scaffolding_vanilla as vanilla;
#[cfg(feature = "worldedit")]
pub use scaffolding_worldedit as worldedit;
