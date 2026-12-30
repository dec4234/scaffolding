//! The network layer. Each client connection runs in its own task and talks to the game loop
//! only through channels. The game loop never touches a socket.

pub mod auth;
pub mod connection;
pub mod guard;
pub mod local;
pub mod login;
pub mod proxy;
#[cfg(feature = "recording")]
pub mod recording;
pub mod stats;

use crate::network::login::GameProfile;
use sandstone::network::network_error::NetworkError;
use sandstone::network::{BroadcastFrame, ConnectionRole, decode_frame};
use sandstone::protocol::packets::Packet;
use sandstone::protocol::packets::packet_definer::PacketState;
use sandstone::protocol_types::protocol_verison::ProtocolVerison;
use std::fmt::{Debug, Display, Formatter};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::mpsc;

/// The zlib level of compressed packets. It is the level of sandstone, for the whole process,
/// because the chunk workers encode frames with no access to the config. The server sets it from
/// `NetworkConfig::compression_level` when it starts.
pub use sandstone::network::{DEFAULT_COMPRESSION_LEVEL, MAX_COMPRESSION_LEVEL, compression_level, set_compression_level};

/// The client versions that the server can translate packets for, in addition to the latest
/// version. Empty without the `multiversion` feature.
pub fn supported_older_versions() -> &'static [ProtocolVerison] {
	sandstone::network::translation::Translator::supported_versions()
}

/// A unique ID for each connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConnectionId(pub u64);

impl Display for ConnectionId {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		write!(f, "#{}", self.0)
	}
}

/// A packet that is serialized and compressed already (not encrypted). Many connections can
/// send the same frame, so the server encodes a packet for many players only once. A frame is for
/// one compression threshold.
///
/// The frame for the latest version is made in `Frame::encode`. With the `multiversion` feature,
/// the frame for each older client version is made the first time that a connection of that
/// version sends it, and then the other connections of that version use it again (see
/// `sandstone::network::BroadcastFrame`).
#[derive(Clone)]
pub struct Frame {
	inner: Arc<BroadcastFrame>,
	compression: Option<u32>,
	packet_id: i32,
	len: usize,
}

impl Frame {
	/// Serialize and compress a packet for connections with this compression threshold, at the
	/// zlib level of `set_compression_level`.
	pub fn encode(packet: &Packet, compression: Option<u32>) -> Result<Self, NetworkError> {
		let inner = BroadcastFrame::new(packet, compression)?;
		// Make the frame of the latest version now, on the thread that encodes the packet, and not
		// on a connection task.
		let len = inner.latest()?.len();
		Ok(Self {
			inner: Arc::new(inner),
			compression,
			packet_id: stats::note_outbound_type(packet),
			len,
		})
	}

	/// The packet ID of the packet in the frame (in the latest version).
	pub fn packet_id(&self) -> i32 {
		self.packet_id
	}

	/// The compression threshold of the connections that can send this frame.
	pub fn compression(&self) -> Option<u32> {
		self.compression
	}

	/// The size of the frame for the latest version, in bytes.
	pub fn len(&self) -> usize {
		self.len
	}

	pub fn is_empty(&self) -> bool {
		self.len == 0
	}

	/// The frame for the latest version.
	pub fn bytes(&self) -> &[u8] {
		// `encode` made this frame, so it is always available.
		self.inner.latest().unwrap_or_default()
	}

	/// The shared frame, which gives the frame for each client version.
	pub fn broadcast(&self) -> &BroadcastFrame {
		&self.inner
	}

	/// Read the packet again (a clientbound PLAY packet). For tests.
	pub fn decode(&self) -> Result<Packet, NetworkError> {
		decode_frame(self.bytes(), self.compression, usize::MAX, PacketState::PLAY, ConnectionRole::CLIENT)
	}
}

impl Debug for Frame {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Frame")
			.field("packet_id", &self.packet_id)
			.field("len", &self.len)
			.field("compression", &self.compression)
			.finish()
	}
}

/// A message from the game loop to a connection task.
#[derive(Debug)]
pub enum Outbound {
	Packet(Packet),
	/// A packet that is encoded already. Its compression threshold is the threshold of the
	/// connection (see `ConnectionHandle::compression`).
	Frame(Frame),
	/// Close the connection.
	Disconnect,
}

impl Outbound {
	/// The packet of a `Packet` or a `Frame` message. For tests.
	pub fn into_packet(self) -> Option<Packet> {
		match self {
			Outbound::Packet(p) => Some(p),
			Outbound::Frame(f) => Some(f.decode().expect("a frame that the server encoded decodes")),
			Outbound::Disconnect => None,
		}
	}
}

/// A message from a connection task to the game loop.
#[derive(Debug)]
pub enum Inbound {
	/// A client finished login and is now in the PLAY state.
	Joined { handle: ConnectionHandle, profile: GameProfile },
	/// A client sent a packet in the PLAY state.
	Packet { id: ConnectionId, packet: Packet },
	/// The connection closed.
	Left { id: ConnectionId },
	/// A line from the console (stdin). The game loop runs it as a command.
	Console(String),
	/// A command from an RCON client. The game loop runs it as `CommandSender::Remote` and
	/// sends back the messages to that sender.
	#[cfg(feature = "rcon")]
	Remote { command: String, reply: tokio::sync::oneshot::Sender<Vec<String>> },
	/// A function to run on the game loop, from a task that is not on the game loop (for
	/// example, the timings web server).
	Call(GameCall),
}

/// A function that runs once on the game loop. See `Inbound::Call`.
pub struct GameCall(pub(crate) Box<dyn FnOnce(&mut crate::GameContext) + Send>);

impl GameCall {
	pub fn new(f: impl FnOnce(&mut crate::GameContext) + Send + 'static) -> Self {
		Self(Box::new(f))
	}
}

impl Debug for GameCall {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		f.write_str("GameCall")
	}
}

/// The game loop uses this to send packets to one client.
#[derive(Debug, Clone)]
pub struct ConnectionHandle {
	pub id: ConnectionId,
	tx: mpsc::UnboundedSender<Outbound>,
	address: Option<SocketAddr>,
	transferred: bool,
	local: bool,
	compression: Option<u32>,
	version: ProtocolVerison,
	stats: Arc<stats::ConnectionStats>,
	#[cfg(feature = "recording")]
	recorder: Arc<recording::Recorder>,
}

impl ConnectionHandle {
	pub fn new(id: ConnectionId, tx: mpsc::UnboundedSender<Outbound>) -> Self {
		Self {
			id,
			tx,
			address: None,
			transferred: false,
			local: false,
			compression: None,
			version: ProtocolVerison::latest(),
			stats: Arc::default(),
			#[cfg(feature = "recording")]
			recorder: Arc::default(),
		}
	}

	/// The recorder, for the connection task.
	#[cfg(feature = "recording")]
	pub(crate) fn shared_recorder(&self) -> Arc<recording::Recorder> {
		self.recorder.clone()
	}

	/// Record the PLAY packets of the connection (both directions) to a file at `path` (see
	/// `recording`). The connection task records the packets and a writer thread writes them, so
	/// the game loop does no work for it. A test connection (with no connection task) writes a
	/// recording with no packets.
	///
	/// # Errors
	/// If the connection records already, or the writer thread cannot start.
	#[cfg(feature = "recording")]
	pub fn start_recording(&self, path: impl Into<std::path::PathBuf>, info: recording::RecordingInfo) -> Result<(), recording::RecordingError> {
		self.recorder.start(path.into(), info, None)
	}

	/// Like `start_recording`, but the file gets only the chunks and the block changes in
	/// `areas` (the instances of the areas are not checked). The other packets are all recorded.
	///
	/// # Errors
	/// If the connection records already, or the writer thread cannot start.
	#[cfg(feature = "recording")]
	pub fn start_recording_in(&self, path: impl Into<std::path::PathBuf>, info: recording::RecordingInfo, areas: Vec<recording::ChunkArea>) -> Result<(), recording::RecordingError> {
		self.recorder.start(path.into(), info, Some(areas))
	}

	/// Stop the recording. `None` if the connection does not record. The file is complete when
	/// `StoppedRecording::finished` returns. A recording also stops when the connection closes.
	#[cfg(feature = "recording")]
	pub fn stop_recording(&self) -> Option<recording::StoppedRecording> {
		self.recorder.stop()
	}

	/// True while the connection records its packets.
	#[cfg(feature = "recording")]
	pub fn is_recording(&self) -> bool {
		self.recorder.is_active()
	}

	/// The packet and byte counters of the connection. The connection task writes them.
	pub fn stats(&self) -> &stats::ConnectionStats {
		&self.stats
	}

	/// The counters, for the connection task.
	pub(crate) fn shared_stats(&self) -> Arc<stats::ConnectionStats> {
		self.stats.clone()
	}

	/// Set the compression threshold of the connection. Frames for this connection use it. A test
	/// connection has no compression.
	pub fn with_compression(mut self, compression: Option<u32>) -> Self {
		self.compression = compression;
		self
	}

	/// The compression threshold of the connection.
	pub fn compression(&self) -> Option<u32> {
		self.compression
	}

	/// Set the version of the client. The connection task translates the packets for a client
	/// of an older version.
	pub fn with_version(mut self, version: ProtocolVerison) -> Self {
		self.version = version;
		self
	}

	/// The version of the client. It is the latest version, except for a client of an older
	/// version with the `multiversion` feature. The server sends and receives the packets of the
	/// latest version in each case: the connection task translates them.
	pub fn version(&self) -> ProtocolVerison {
		self.version
	}

	pub fn with_address(mut self, address: SocketAddr) -> Self {
		self.address = Some(address);
		self
	}

	/// Mark the connection as one that a Transfer packet of another server made.
	pub fn with_transferred(mut self, transferred: bool) -> Self {
		self.transferred = transferred;
		self
	}

	/// Mark the connection as an in-process connection (see `local`).
	pub(crate) fn with_local(mut self, local: bool) -> Self {
		self.local = local;
		self
	}

	/// True for an in-process client with no socket, such as a bot (see `local`).
	pub fn is_local(&self) -> bool {
		self.local
	}

	/// The address of the client. Behind a proxy with forwarding, this is the forwarded address of
	/// the player. `None` for a test connection.
	pub fn address(&self) -> Option<SocketAddr> {
		self.address
	}

	/// True if a Transfer packet of another server sent the client here (see
	/// `ServerConfig::accepts_transfers`).
	pub fn transferred(&self) -> bool {
		self.transferred
	}

	/// Queue a packet or a packet body. Returns false if the connection is closed.
	pub fn send(&self, packet: impl Into<Packet>) -> bool {
		self.tx.send(Outbound::Packet(packet.into())).is_ok()
	}

	/// Queue a frame. The frame must use the compression threshold of this connection. Returns
	/// false if the connection is closed.
	pub fn send_frame(&self, frame: Frame) -> bool {
		debug_assert_eq!(frame.compression, self.compression, "the frame is for another compression threshold");
		self.tx.send(Outbound::Frame(frame)).is_ok()
	}

	pub fn disconnect(&self) {
		let _ = self.tx.send(Outbound::Disconnect);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use sandstone::protocol::packets::SystemChatMessagePacket;
	use sandstone::protocol_types::datatypes::chat::TextComponent;

	fn chat(len: usize) -> Packet {
		SystemChatMessagePacket::new(TextComponent::new("a".repeat(len)), false).into()
	}

	#[test]
	fn frames_match_sandstone_and_decode() {
		for packet in [chat(10), chat(5000)] {
			for threshold in [None, Some(256)] {
				let frame = Frame::encode(&packet, threshold).unwrap();
				assert_eq!(frame.bytes(), sandstone::network::encode_frame(&packet, threshold).unwrap());
				assert_eq!(frame.len(), frame.bytes().len());
				assert_eq!(format!("{:?}", frame.decode().unwrap()), format!("{packet:?}"));
			}
		}
	}
}
