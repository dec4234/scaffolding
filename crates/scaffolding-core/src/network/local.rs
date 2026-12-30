//! In-process connections: clients that run on the game loop and have no socket, such as bots.
//!
//! A `LocalConnection` is a client that finished the login. The server treats it like a network
//! client:
//!
//! - It joins at the start of the next tick, with `PlayerPreJoin` and then `PlayerJoin`, so the
//!   plugin that selects the instance of new players selects its instance too.
//! - The packets that it sends (`LocalConnection::send`) go through the same handlers as the
//!   packets of a network client, at the start of the next tick, in the order that it sent them.
//!   The movement, the attacks, the item use and the chat of a local client fire the same events.
//! - It gets the same packets as a network client (`LocalConnection::receive`). Chunks come as
//!   encoded frames (`Outbound::Frame`). Most local clients ignore the frames and read the world
//!   from the game state.
//! - It is a normal `Player` in `ctx.players`, in the tab list and in the player count of the
//!   server list. `Player::is_local` tells a plugin that it is not a network client.
//!
//! A local connection does not go through the login checks (bans, the whitelist, online mode)
//! and does not count for `max_players`, because the server itself makes it.
//!
//! When the server closes the connection (a kick, or the server stops), `receive` gives
//! `Outbound::Disconnect`, and the player leaves at the start of the next tick. `close` (or a
//! drop of the connection) makes the player leave like a client that closed its socket.

use crate::game::GameContext;
use crate::network::login::GameProfile;
use crate::network::{ConnectionHandle, ConnectionId, Inbound, Outbound};
use crate::player::PlayerId;
use sandstone::protocol::packets::Packet;
use std::fmt::{Display, Formatter};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::mpsc;

/// The connection IDs of local connections start here, far from the IDs of network connections
/// (they count up from 0) and of test connections.
const LOCAL_ID_BASE: u64 = 1 << 62;

static NEXT_LOCAL_ID: AtomicU64 = AtomicU64::new(LOCAL_ID_BASE);

/// The longest player name that the vanilla client accepts.
pub const MAX_NAME_LENGTH: usize = 16;

/// Why `GameContext::connect_local` did not connect a client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalConnectError {
	/// The game context has no game loop that can take new connections (for example, a context
	/// of tests that the `testing` module did not make).
	NoGameLoop,
	/// The name is empty, longer than 16 characters, or has characters other than letters,
	/// digits and `_` (the vanilla rule for player names).
	InvalidName(String),
	/// An online player has the same name or the same UUID.
	AlreadyOnline(String),
}

impl Display for LocalConnectError {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		match self {
			LocalConnectError::NoGameLoop => f.write_str("the game loop does not take new connections"),
			LocalConnectError::InvalidName(name) => write!(f, "'{name}' is not a valid player name"),
			LocalConnectError::AlreadyOnline(name) => write!(f, "a player with the name or the UUID of '{name}' is online"),
		}
	}
}

impl std::error::Error for LocalConnectError {}

/// True if `name` is a valid player name: 1 to 16 letters, digits or `_`.
pub fn is_valid_name(name: &str) -> bool {
	!name.is_empty() && name.len() <= MAX_NAME_LENGTH && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A client with no socket that runs on the game loop. See the module documentation.
#[derive(Debug)]
pub struct LocalConnection {
	id: ConnectionId,
	name: String,
	inbound: mpsc::UnboundedSender<Inbound>,
	outbound: mpsc::UnboundedReceiver<Outbound>,
	closed: bool,
}

impl LocalConnection {
	/// The ID of the connection. `ctx.players.by_connection` gives the player after the join.
	pub fn id(&self) -> ConnectionId {
		self.id
	}

	/// The player name of the client.
	pub fn name(&self) -> &str {
		&self.name
	}

	/// The player of this connection, after the join (the tick after `connect_local`). `None`
	/// before the join and after the player left.
	pub fn player(&self, ctx: &GameContext) -> Option<PlayerId> {
		ctx.players.by_connection(self.id)
	}

	/// Send a PLAY packet to the server. The server handles it at the start of the next tick.
	/// Returns false if the connection is closed.
	pub fn send(&self, packet: impl Into<Packet>) -> bool {
		!self.closed
			&& self
				.inbound
				.send(Inbound::Packet {
					id: self.id,
					packet: packet.into(),
				})
				.is_ok()
	}

	/// The next message of the server, or `None` if no message waits. After
	/// `Outbound::Disconnect` the connection is closed, and the player leaves at the start of
	/// the next tick.
	pub fn receive(&mut self) -> Option<Outbound> {
		let message = self.outbound.try_recv().ok()?;
		if matches!(message, Outbound::Disconnect) {
			self.close();
		}
		Some(message)
	}

	/// True after `close`, or after the server closed the connection.
	pub fn is_closed(&self) -> bool {
		self.closed
	}

	/// Close the connection, like a client that closes its socket: the player leaves at the
	/// start of the next tick (`PlayerLeave`). A second call does nothing.
	pub fn close(&mut self) {
		if std::mem::replace(&mut self.closed, true) {
			return;
		}
		let _ = self.inbound.send(Inbound::Left {
			id: self.id,
		});
	}
}

impl Drop for LocalConnection {
	fn drop(&mut self) {
		self.close();
	}
}

impl GameContext {
	/// Connect an in-process client with this profile (see `network::local`). The player joins
	/// at the start of the next tick, with `PlayerPreJoin` and `PlayerJoin`, like a client that
	/// finished the login.
	///
	/// # Errors
	/// If the name is not a valid player name, if an online player has the same name or UUID, or
	/// if the context has no game loop.
	pub fn connect_local(&mut self, profile: GameProfile) -> Result<LocalConnection, LocalConnectError> {
		if !is_valid_name(&profile.name) {
			return Err(LocalConnectError::InvalidName(profile.name));
		}
		if self.players.values().any(|p| p.uuid == profile.uuid || p.name.eq_ignore_ascii_case(&profile.name)) {
			return Err(LocalConnectError::AlreadyOnline(profile.name));
		}
		let Some(inbound) = self.inbound.clone() else {
			return Err(LocalConnectError::NoGameLoop);
		};
		let id = ConnectionId(NEXT_LOCAL_ID.fetch_add(1, Ordering::Relaxed));
		let (tx, rx) = mpsc::unbounded_channel();
		let handle = ConnectionHandle::new(id, tx).with_local(true);
		let name = profile.name.clone();
		inbound
			.send(Inbound::Joined {
				handle,
				profile,
			})
			.map_err(|_| LocalConnectError::NoGameLoop)?;
		Ok(LocalConnection {
			id,
			name,
			inbound,
			outbound: rx,
			closed: false,
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::event::{PlayerChat, PlayerJoin, PlayerLeave, PlayerPreJoin};
	use crate::instance::Instance;
	use crate::instance::dimension::DimensionType;
	use crate::instance::generator::{FlatGenerator, FlatLayer};
	use crate::player::Vec3;
	use crate::testing;
	use sandstone::protocol::game::world::block_states::STONE;
	use sandstone::protocol::packets::packet_parts::PlayerPositionFlags;
	use sandstone::protocol::packets::{ChatCommandPacket, ConfirmTeleportPacket, SetPlayerPositionPacket};
	use sandstone::protocol_types::datatypes::var_types::VarInt;
	use std::sync::{Arc, Mutex};

	fn context() -> GameContext {
		let mut ctx = testing::context();
		let dim = DimensionType::OVERWORLD;
		let instance = ctx.instances.add(Instance::new(dim, FlatGenerator::new(&dim, &[FlatLayer::new(STONE, 4)], "minecraft:plains")));
		ctx.events.on(move |_, e: &mut PlayerPreJoin| {
			e.instance = Some(instance);
			e.position = Some(Vec3::new(0.5, -60.0, 0.5));
		});
		ctx
	}

	#[test]
	fn a_local_client_joins_moves_and_leaves_like_a_network_client() {
		let mut ctx = context();
		let joins = Arc::new(Mutex::new(Vec::new()));
		let j = joins.clone();
		ctx.events.on(move |_, e: &mut PlayerJoin| j.lock().unwrap().push(e.player));
		let leaves = Arc::new(Mutex::new(0));
		let l = leaves.clone();
		ctx.events.on(move |_, _: &mut PlayerLeave| *l.lock().unwrap() += 1);

		let mut conn = ctx.connect_local(GameProfile::offline("Bot_1")).unwrap();
		assert!(conn.player(&ctx).is_none(), "the join waits for the next tick");
		testing::tick(&mut ctx);
		let player = conn.player(&ctx).expect("joined");
		assert_eq!(joins.lock().unwrap().as_slice(), &[player]);
		let p = ctx.players.get(player).unwrap();
		assert!(p.is_local());
		assert_eq!(p.name, "Bot_1");

		// The client gets the join packets, and confirms the join teleport.
		let mut teleport = None;
		while let Some(message) = conn.receive() {
			if let Some(Packet::SyncPlayerPosition(p)) = message.into_packet() {
				teleport = Some(p.teleport_id);
			}
		}
		conn.send(ConfirmTeleportPacket::new(teleport.expect("the join teleport"), 0.5, -60.0, 0.5, 0.0, 0.0));
		conn.send(SetPlayerPositionPacket::new(1.5, -60.0, 0.5, PlayerPositionFlags::new(true, false)));
		assert_eq!(ctx.players.get(player).unwrap().position.x, 0.5, "the packets wait for the next tick");
		testing::tick(&mut ctx);
		assert_eq!(ctx.players.get(player).unwrap().position.x, 1.5);

		conn.close();
		assert!(!conn.send(ChatCommandPacket::new("help".to_string())), "a closed connection sends nothing");
		testing::tick(&mut ctx);
		assert!(ctx.players.get(player).is_none());
		assert_eq!(*leaves.lock().unwrap(), 1);
	}

	#[test]
	fn a_kick_closes_the_connection_and_the_player_leaves() {
		let mut ctx = context();
		let mut conn = ctx.connect_local(GameProfile::offline("Kicked")).unwrap();
		testing::tick(&mut ctx);
		let player = conn.player(&ctx).unwrap();
		ctx.players.get(player).unwrap().kick("Bye");
		while conn.receive().is_some() {}
		assert!(conn.is_closed());
		testing::tick(&mut ctx);
		assert!(ctx.players.get(player).is_none());
	}

	#[test]
	fn a_dropped_connection_leaves() {
		let mut ctx = context();
		let conn = ctx.connect_local(GameProfile::offline("Dropped")).unwrap();
		testing::tick(&mut ctx);
		assert_eq!(ctx.players.len(), 1);
		drop(conn);
		testing::tick(&mut ctx);
		assert_eq!(ctx.players.len(), 0);
	}

	#[test]
	fn chat_from_a_local_client_fires_player_chat() {
		let mut ctx = context();
		let said = Arc::new(Mutex::new(Vec::new()));
		let s = said.clone();
		ctx.events.on(move |_, e: &mut PlayerChat| s.lock().unwrap().push(e.message.clone()));
		let conn = ctx.connect_local(GameProfile::offline("Chatty")).unwrap();
		testing::tick(&mut ctx);
		let packet = sandstone::protocol::packets::ChatMessagePacket::new(
			"gg".to_string(),
			0,
			0,
			sandstone::protocol::serialization::serializer_types::PrefixedOptional::new(None),
			VarInt(0),
			sandstone::util::java::bitset::FixedBitSet(sandstone::util::java::bitset::BitSet::new(20)),
			0,
		);
		conn.send(packet);
		testing::tick(&mut ctx);
		assert_eq!(said.lock().unwrap().as_slice(), &["gg".to_string()]);
	}

	#[test]
	fn bad_names_and_duplicates_are_refused() {
		let mut ctx = context();
		assert!(matches!(ctx.connect_local(GameProfile::offline("")), Err(LocalConnectError::InvalidName(_))));
		assert!(matches!(ctx.connect_local(GameProfile::offline("a name")), Err(LocalConnectError::InvalidName(_))));
		assert!(matches!(ctx.connect_local(GameProfile::offline("SeventeenLetters_")), Err(LocalConnectError::InvalidName(_))));
		let _conn = ctx.connect_local(GameProfile::offline("Twin")).unwrap();
		testing::tick(&mut ctx);
		assert!(matches!(ctx.connect_local(GameProfile::offline("twin")), Err(LocalConnectError::AlreadyOnline(_))));
	}
}
