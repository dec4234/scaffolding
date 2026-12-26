//! The engine of Scaffolding: the game loop, networking, instances, entities, players, events
//! and the plugin API. Most servers use it through the `scaffolding` crate, which re-exports it.
//!
//! The core does very little by default: it has no worlds and no vanilla mechanics. Add a plugin
//! that makes instances and listens for `event::PlayerPreJoin` to select the instance of each new
//! player (see the `instances` example). The optional `scaffolding-vanilla` crate has the vanilla
//! folder layout and player data.

pub mod attachment;
pub mod command;
pub mod config;
pub mod entity;
pub mod event;
pub mod game;
#[cfg(any(feature = "timings", feature = "pack-server"))]
pub(crate) mod http;
pub mod instance;
pub mod inventory;
pub mod item;
pub mod links;
pub mod network;
pub mod permission;
pub mod player;
pub mod plugin;
#[cfg(feature = "rcon")]
pub(crate) mod rcon;
pub mod registry;
pub mod resource_pack;
pub mod scheduler;
pub mod server;
pub mod skin;
pub mod tags;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod text;
#[cfg(feature = "timings")]
pub mod timings_web;
pub mod ui;

pub use attachment::Attachments;
pub use command::{CommandContext, CommandError, CommandResult, CommandSender, RemoteId};
pub use config::{
	ChunkSendConfig, ForwardingMode, NetworkConfig, NetworkLimits, ProxyConfig, QueryConfig, RconConfig, ResourcePackConfig, ServerConfig, ServerLinkConfig, ServerPackConfig, TimingsConfig,
};
#[cfg(feature = "recording")]
pub use config::{ChunkAreaConfig, RecordingConfig, RecordingMode};
pub use entity::npc::{NpcClick, NpcClickKind, NpcLook, NpcNameTag, PlayerNpc};
pub use entity::{Entity, EntityBehavior, EntityId, EntityRef, EntityType, PerViewerFacing};
pub use event::{Cancellable, Event, EventBus, Priority};
pub use game::{GameContext, SaveReport};
#[cfg(feature = "timings")]
pub use game::timings::memory::TrackingAllocator;
pub use instance::block::BlockPos;
pub use instance::chunk::{Chunk, ChunkPos};
pub use instance::light::Lighting;
pub use instance::loader::{ChunkLoader, MemoryChunkLoader};
pub use instance::schematic::{PasteOptions, Schematic};
pub use instance::template::InstanceTemplate;
pub use instance::{Instance, InstanceId, Instances, SavePolicy};
pub use inventory::{ClickType, Menu, MenuClick, MenuKind, MenuShare, PlayerInventory};
pub use item::{CustomItem, CustomItems, ItemStack};
pub use links::{LinkLabel, ServerLink};
pub use player::cookie::CookieError;
pub use player::store::{PlayerStore, SavedAttachment, SavedPlayer};
pub use player::{DeathLocation, Hand, Location, MovementSample, Player, PlayerId, PlayerInput, Players, Vec3};
pub use permission::{PermissionProvider, PermissionSet, PermissionSubject, PermissionValue, Permissions, TomlPermissions};
pub use plugin::Plugin;
pub use registry::{CustomBiome, CustomChatType, CustomDimensionType, CustomPaintingVariant, Registries, RegistryError};
pub use resource_pack::{PackStatus, ResourcePack, ResourcePacks};
pub use scheduler::{Scheduler, TaskId};
pub use server::{Server, ServerBuilder};
pub use skin::{EntityProfile, Skin};
pub use text::{ClickEvent, HoverEvent, TextColor, TextComponent};

/// The sandstone version that this Scaffolding uses, so plugins can use the same packet types.
pub use sandstone;
