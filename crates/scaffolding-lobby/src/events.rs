//! The typed events of the lobby plugin.

use crate::servers::ServerState;
use scaffolding_core::{Cancellable, Event, InstanceId, PlayerId};

/// The state of a backend server changed.
#[derive(Debug, Clone)]
pub struct ServerStatusUpdate {
	pub server: String,
	pub previous: ServerState,
	pub state: ServerState,
}

impl Event for ServerStatusUpdate {}

/// A player selected a backend server in the menu, on an NPC or with a hotbar item. If no
/// listener cancels the event, the plugin sends the player to `host:port` with the Transfer
/// packet. A listener can change the address, or cancel the event and move the player itself
/// (for example to an instance of this server).
#[derive(Debug, Clone)]
pub struct ServerConnect {
	pub player: PlayerId,
	pub server: String,
	pub host: String,
	pub port: u16,
	cancelled: bool,
}

impl ServerConnect {
	pub(crate) fn new(player: PlayerId, server: String, host: String, port: u16) -> Self {
		Self {
			player,
			server,
			host,
			port,
			cancelled: false,
		}
	}
}

impl Event for ServerConnect {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}

	fn is_cancelled(&self) -> bool {
		self.cancelled
	}
}

impl Cancellable for ServerConnect {
	fn set_cancelled(&mut self, cancelled: bool) {
		self.cancelled = cancelled;
	}
}

/// A player came into a lobby instance (a join or a transfer). It has the hotbar items of the
/// lobby.
#[derive(Debug, Clone, Copy)]
pub struct LobbyEnter {
	pub player: PlayerId,
	pub instance: InstanceId,
}

impl Event for LobbyEnter {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}

	fn instance(&self) -> Option<InstanceId> {
		Some(self.instance)
	}
}

/// A player left a lobby instance for another instance. The plugin took the hotbar items of the
/// lobby away. A player that quits fires no `LobbyExit`.
#[derive(Debug, Clone, Copy)]
pub struct LobbyExit {
	pub player: PlayerId,
	/// The lobby that the player left.
	pub instance: InstanceId,
}

impl Event for LobbyExit {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}

	fn instance(&self) -> Option<InstanceId> {
		Some(self.instance)
	}
}

/// A player used a hotbar item with `HotbarAction::Event`.
#[derive(Debug, Clone)]
pub struct LobbyItemUse {
	pub player: PlayerId,
	/// The ID of the item.
	pub id: String,
}

impl Event for LobbyItemUse {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}
}

/// A player fell below the void level of a lobby. If no listener cancels the event, the plugin
/// puts the player at the spawn of the lobby. A listener can cancel the event and put the player
/// at another position (for example the last checkpoint of a parkour course).
#[derive(Debug, Clone, Copy)]
pub struct LobbyFall {
	pub player: PlayerId,
	pub instance: InstanceId,
	cancelled: bool,
}

impl LobbyFall {
	pub(crate) fn new(player: PlayerId, instance: InstanceId) -> Self {
		Self {
			player,
			instance,
			cancelled: false,
		}
	}
}

impl Event for LobbyFall {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}

	fn instance(&self) -> Option<InstanceId> {
		Some(self.instance)
	}

	fn is_cancelled(&self) -> bool {
		self.cancelled
	}
}

impl Cancellable for LobbyFall {
	fn set_cancelled(&mut self, cancelled: bool) {
		self.cancelled = cancelled;
	}
}
