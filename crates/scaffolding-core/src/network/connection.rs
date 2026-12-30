//! The task for one client connection: handshake, status or login, then the PLAY packet loop.

use crate::config::ServerConfig;
use crate::entity::damage::DamageTypes;
use crate::network::auth::LoginHooks;
use crate::network::guard::{PacketGuard, Verdict};
use crate::network::login::{Configuration, Handshake, LoginResult, finish_configuration, login};
use crate::network::stats::{BatchTypes, ConnectionStats};
use crate::network::{ConnectionHandle, ConnectionId, Inbound, Outbound};
use log::{debug, error, info, warn};
use sandstone::network::CraftConnection;
use sandstone::network::network_error::NetworkError;
use sandstone::network::server::server_handler_impl::{DefaultServerPingHandler, DefaultServerStatusHandler};
use sandstone::network::server::server_handler_trait::ServerStatusHandler;
use sandstone::protocol::packets::packet_definer::PacketState;
use sandstone::protocol::packets::packet_parts::status::StatusResponseSpec;
use sandstone::protocol::packets::{ConfigDisconnectPacket, DisconnectPlayPacket, LoginDisconnectPacket, Packet, StatusResponsePacket};
use sandstone::protocol::serialization::serializer_error::SerializingErr;
use sandstone::protocol_types::datatypes::chat::TextComponent;
use sandstone::protocol_types::protocol_verison::ProtocolVerison;
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use uuid::Uuid;

/// Data that all connection tasks share.
pub struct SharedState {
	pub config: ServerConfig,
	/// The number of players in the PLAY state. The server list shows this number.
	pub online_players: AtomicUsize,
	/// The UUIDs of all players that passed the login checks and are still connected. The login
	/// uses it to refuse duplicate logins and to enforce `max_players`.
	pub sessions: Mutex<HashSet<Uuid>>,
	/// The login hooks of the plugins. The game loop has the same hooks in `ctx.login`.
	pub login: LoginHooks,
	/// The damage types. The configuration phase sends the custom types. The game loop has the
	/// same registry in `ctx.damage_types`.
	pub damage_types: DamageTypes,
	/// The custom registry entries. The configuration phase sends them. The game loop has the
	/// same registries in `ctx.registries`.
	pub registries: crate::registry::Registries,
	/// The resource packs of the server. The configuration phase sends them. The game loop has
	/// the same list in `ctx.resource_packs`.
	pub resource_packs: crate::resource_pack::ResourcePacks,
	/// The links in the pause menu. The game loop has the same list.
	pub(crate) server_links: crate::links::ServerLinks,
	/// The network counters and the numbers of the last tick. The game loop and the timings have
	/// the same counters.
	pub stats: Arc<crate::game::metrics::ServerStats>,
	/// The player and plugin names for the query server.
	#[cfg(feature = "rcon")]
	pub(crate) query: crate::rcon::QueryInfo,
}

impl SharedState {
	pub fn new(config: ServerConfig) -> Self {
		Self {
			registries: Default::default(),
			resource_packs: crate::resource_pack::ResourcePacks::new(&config),
			server_links: crate::links::ServerLinks::new(&config.server_links),
			config,
			online_players: AtomicUsize::new(0),
			sessions: Mutex::new(HashSet::new()),
			login: LoginHooks::default(),
			damage_types: DamageTypes::default(),
			stats: Default::default(),
			#[cfg(feature = "rcon")]
			query: Default::default(),
		}
	}
}

/// A logged-in client in the CONFIGURATION state.
struct Accepted {
	profile: crate::network::login::GameProfile,
	guard: crate::network::login::SessionGuard,
	configuration: Box<Configuration>,
	address: SocketAddr,
	transferred: bool,
}

/// The recorder of the connection (see `recording`). Without the `recording` feature it is empty.
#[cfg(feature = "recording")]
type RecorderRef = Arc<crate::network::recording::Recorder>;
#[cfg(not(feature = "recording"))]
type RecorderRef = NoRecorder;
#[cfg(not(feature = "recording"))]
struct NoRecorder;

pub async fn handle_connection(mut conn: CraftConnection, id: ConnectionId, shared: Arc<SharedState>, game_tx: mpsc::UnboundedSender<Inbound>) -> Result<(), NetworkError> {
	conn.set_max_packet_size(shared.config.limits.max_packet_size);

	// A client that does not finish the login in time uses no more resources.
	let timeout = Duration::from_secs(shared.config.limits.login_timeout_secs.max(1));
	let accepted = match tokio::time::timeout(timeout, before_play(&mut conn, id, &shared)).await {
		Ok(result) => result?,
		Err(_) => {
			debug!("Connection {id} ({}) did not finish the login in {timeout:?}", conn.socket_addr);
			conn.close().await;
			return Ok(());
		}
	};
	let Some(Accepted {
		profile,
		guard: _guard,
		configuration,
		address,
		transferred,
	}) = accepted
	else {
		return Ok(());
	};

	// The resource packs can take long to download, so they have their own time limit.
	let timeout = shared.resource_packs.timeout();
	let configured = match tokio::time::timeout(timeout, finish_configuration(&mut conn, id, configuration)).await {
		Ok(Ok(Some(configured))) => configured,
		Ok(Ok(None)) => {
			conn.close().await;
			return Ok(());
		}
		// The client closed the connection, for example after a decline of a required pack.
		Ok(Err(NetworkError::NoDataReceived)) => {
			debug!("Connection {id} ({address}) closed while it loaded the resource packs");
			return Ok(());
		}
		Ok(Err(NetworkError::IOError(e))) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
			debug!("Connection {id} ({address}) closed while it loaded the resource packs");
			return Ok(());
		}
		Ok(Err(e)) => return Err(e),
		Err(_) => {
			info!("Connection {id} ({address}) did not load the resource packs in {timeout:?}");
			let _ = conn.send_packet(ConfigDisconnectPacket::new(TextComponent::new("Timed out while loading the resource packs"))).await;
			conn.close().await;
			return Ok(());
		}
	};
	info!("Connection {id} ({address}) logged in as {} ({})", profile.name, profile.uuid);

	let (out_tx, out_rx) = mpsc::unbounded_channel();
	let version = conn.translator().map_or_else(ProtocolVerison::latest, |t| t.version());
	let handle = ConnectionHandle::new(id, out_tx)
		.with_version(version)
		.with_address(address)
		.with_transferred(transferred)
		// The same conversion as the login handler of sandstone.
		.with_compression(shared.config.compression_threshold.map(|t| t as u32));
	let stats = handle.shared_stats();
	// The game loop starts the automatic recordings (`[recording]`) in the join.
	#[cfg(feature = "recording")]
	let recorder = handle.shared_recorder();
	#[cfg(not(feature = "recording"))]
	let recorder = NoRecorder;
	shared.stats.count_connection();
	if game_tx
		.send(Inbound::Joined {
			handle,
			profile,
		})
		.is_err()
	{
		conn.close().await;
		return Ok(());
	}
	let packets = configured.client_information.map(|p| *p).into_iter().chain(configured.pack_responses);
	for packet in packets {
		stats.count_in();
		let _ = game_tx.send(Inbound::Packet {
			id,
			packet,
		});
	}

	// The guard keeps the player's session until this function returns.
	let result = play_loop(conn, id, &shared, &stats, &recorder, &game_tx, out_rx).await;
	#[cfg(feature = "recording")]
	if let Some(stopped) = recorder.stop() {
		info!("Stopped the packet recording {}", stopped.path().display());
	}
	let _ = game_tx.send(Inbound::Left {
		id,
	});
	result
}

/// The handshake, then the status or the login. `None` if the connection is done (a status
/// request, or a refused login).
async fn before_play(conn: &mut CraftConnection, id: ConnectionId, shared: &Arc<SharedState>) -> Result<Option<Accepted>, NetworkError> {
	let handshake = handshake(conn, &shared.config).await?;
	// A client of a version that the server cannot translate gets the latest version in the
	// status, so it shows the server as incompatible.
	let version = match conn.get_client_version() {
		Some(version) if version == ProtocolVerison::latest() || conn.translator().is_some() => version,
		_ => ProtocolVerison::latest(),
	};

	if conn.packet_state == PacketState::STATUS {
		let mut spec = StatusResponseSpec::new(version, shared.config.motd.clone());
		spec.set_player_info(shared.config.max_players, shared.online_players.load(Ordering::Relaxed) as i32, vec![]);
		return match DefaultServerStatusHandler::handle_status(conn, StatusResponsePacket::new(spec), DefaultServerPingHandler).await {
			// A client can close the connection after the status response and not send a ping.
			Err(NetworkError::NoDataReceived) => Ok(None),
			Err(NetworkError::IOError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
			result => result.map(|()| None),
		};
	}

	// The latest version, or an older version with a translator. A protocol number that sandstone
	// does not know gives no version.
	if conn.get_client_version() != Some(version) {
		let reason = unsupported_version_message(&shared.config);
		let protocol = conn.protocol_version.map(|v| v.0);
		info!("Refused connection {id} ({}): protocol version {protocol:?} is not supported", conn.socket_addr);
		conn.send_packet(LoginDisconnectPacket::new(TextComponent::new(reason).into())).await?;
		conn.close().await;
		return Ok(None);
	}

	match login(conn, id, shared, &handshake).await? {
		LoginResult::Accepted {
			profile,
			guard,
			configuration,
			address,
		} => Ok(Some(Accepted {
			profile,
			guard,
			configuration,
			address,
			transferred: handshake.transfer,
		})),
		LoginResult::Refused => {
			conn.close().await;
			Ok(None)
		}
	}
}

/// The message to a client of a version that the server does not support.
fn unsupported_version_message(config: &ServerConfig) -> String {
	let mut versions = vec![ProtocolVerison::latest().get_fancy_name()];
	if config.network.allow_older_versions {
		versions.extend(crate::network::supported_older_versions().iter().map(|v| v.get_fancy_name()));
	}
	format!("This server supports only Minecraft {}.", versions.join(", "))
}

/// Receive the handshake and change to the STATUS or the LOGIN state. A transfer (intent 3) uses
/// the LOGIN state. A client of an older version that sandstone can translate gets a translator
/// (with the `multiversion` feature and `[network] allow_older_versions`).
async fn handshake(conn: &mut CraftConnection, #[cfg_attr(not(feature = "multiversion"), allow(unused_variables))] config: &ServerConfig) -> Result<Handshake, NetworkError> {
	let packet = match conn.receive_packet().await? {
		Packet::Handshaking(packet) => packet,
		other => return Err(NetworkError::ExpectedDifferentPacket(format!("Expected handshake packet, got {other:?}"))),
	};
	let (state, transfer) = match packet.next_state.0 {
		1 => (PacketState::STATUS, false),
		2 => (PacketState::LOGIN, false),
		3 => (PacketState::LOGIN, true),
		n => return Err(NetworkError::InvalidNextState(format!("Invalid next state {n} in the handshake"))),
	};
	conn.protocol_version = Some(packet.protocol_version);
	#[cfg(feature = "multiversion")]
	if config.network.allow_older_versions
		&& let Some(version) = conn.get_client_version().filter(|v| crate::network::supported_older_versions().contains(v))
	{
		// Before the next packet, which is in the version of the client.
		conn.enable_translation(version)?;
		debug!("Translating the packets of {} for {}", conn.socket_addr, version.get_fancy_name());
	}
	conn.change_state(state);
	Ok(Handshake {
		server_address: packet.server_address,
		transfer,
	})
}

/// How the read side of the play loop ended.
enum End {
	/// The client or the game loop closed the connection.
	Closed,
	/// The client broke a limit. Send this reason, then close.
	Kick(String),
}

/// Move packets between the socket and the game loop until either side closes.
///
/// The connection is split, so a slow send does not stop the reads and a large receive does not
/// stop the sends. The read half is cancel safe, so the read loop can stop at any point.
///
/// Each received packet goes through the `PacketGuard` first. A packet that sandstone cannot read
/// is dropped (its frame was read in full, so the next packet is good). A client that sends too
/// many packets, too many bad packets or a packet that is too large is kicked.
async fn play_loop(
	conn: CraftConnection,
	id: ConnectionId,
	shared: &SharedState,
	stats: &ConnectionStats,
	#[cfg_attr(not(feature = "recording"), allow(unused_variables))] recorder: &RecorderRef,
	game_tx: &mpsc::UnboundedSender<Inbound>,
	mut out_rx: mpsc::UnboundedReceiver<Outbound>,
) -> Result<(), NetworkError> {
	let (mut reader, mut writer) = conn.into_split();
	let mut guard = PacketGuard::new(shared.config.limits.clone(), Instant::now());

	let read = async {
		loop {
			let received = reader.receive_packet().await;
			let now = Instant::now();
			match received {
				Ok(packet) => match guard.check(now, &packet) {
					Verdict::Accept => {
						shared.stats.count_received();
						stats.count_in();
						#[cfg(feature = "recording")]
						recorder.serverbound(&packet);
						if game_tx
							.send(Inbound::Packet {
								id,
								packet,
							})
							.is_err()
						{
							return Ok(End::Closed);
						}
					}
					Verdict::Drop(reason) => debug!("Dropped a packet from connection {id}: {reason}"),
					Verdict::Kick(reason) => return Ok(End::Kick(reason)),
				},
				// The length prefix was bad, so the next frame cannot be found.
				Err(NetworkError::SerializingErr(SerializingErr::VarTypeTooLong(_))) => return Ok(End::Kick("Bad packet length".to_string())),
				// The frame was read in full, so only this packet is lost.
				Err(NetworkError::SerializingErr(e)) => {
					debug!("Connection {id} sent a packet that the server cannot read: {e}");
					if let Err(reason) = guard.count_invalid(now) {
						return Ok(End::Kick(reason));
					}
				}
				Err(NetworkError::PacketTooLarge) => return Ok(End::Kick("Packet too large".to_string())),
				Err(NetworkError::BadCompression(e)) => {
					debug!("Connection {id} sent a bad compressed packet: {e}");
					return Ok(End::Kick("Badly compressed packet".to_string()));
				}
				Err(NetworkError::NoDataReceived) => {
					debug!("Connection {id} closed by client");
					return Ok(End::Closed);
				}
				Err(e) => return Err(e),
			}
		}
	};
	let network = &shared.config.network;
	let max_batch = if network.batch_packets {
		network.max_batch_bytes
	} else {
		0
	};
	let write = async {
		let mut types = BatchTypes::default();
		let mut closing = false;
		while !closing {
			// Wait for one message, then queue the messages that are ready, up to the batch limit.
			// The writer encrypts each frame in its queue and sends the queue in one write.
			let Some(mut message) = out_rx.recv().await else { break };
			let mut packets = 0;
			let mut encode = Duration::ZERO;
			loop {
				let before = writer.queued_bytes();
				let started = Instant::now();
				let (packet_id, queued) = match message {
					Outbound::Packet(packet) => {
						#[cfg(feature = "recording")]
						if recorder.is_active() {
							match crate::network::Frame::encode(&packet, writer.compression_threshold) {
								Ok(frame) => recorder.clientbound(&frame),
								Err(e) => warn!("Cannot record a clientbound packet: {e}"),
							}
						}
						let packet_id = crate::network::stats::note_outbound_type(&packet);
						// With a translator, the packet is translated for the version of the client.
						(packet_id, writer.queue_packet(packet))
					}
					Outbound::Frame(frame) => {
						if frame.compression() != writer.compression_threshold {
							// The stream would be broken after this frame.
							error!("Connection {id} got a frame for another compression threshold");
							closing = true;
							break;
						}
						#[cfg(feature = "recording")]
						recorder.clientbound(&frame);
						// The frame of each client version is made one time for all connections.
						(frame.packet_id(), writer.queue_broadcast(frame.broadcast()))
					}
					Outbound::Disconnect => {
						closing = true;
						break;
					}
				};
				encode += started.elapsed();
				match queued {
					Ok(()) => {}
					// The version of the client cannot show this packet. The other packets are good.
					Err(NetworkError::TranslationError(e)) => warn!("Connection {id}: a packet was not translated: {e}"),
					Err(e) => return Err(e),
				}
				// A translator can drop a packet that the version of the client does not have.
				let len = writer.queued_bytes().saturating_sub(before);
				if len > 0 {
					types.add(packet_id, len as u64);
					packets += 1;
				}
				if writer.queued_bytes() >= max_batch {
					break;
				}
				match out_rx.try_recv() {
					Ok(next) => message = next,
					Err(_) => break,
				}
			}
			let bytes = writer.queued_bytes() as u64;
			if bytes > 0 {
				let started = Instant::now();
				writer.flush().await?;
				shared.stats.count_times(encode, started.elapsed());
				shared.stats.count_write(packets, bytes);
				stats.count_write(packets, bytes);
				types.flush(shared.stats.sent_type_counters());
			}
		}
		// Outbound::Disconnect, or the game loop dropped the handle.
		Ok(End::Closed)
	};

	let result = tokio::select! {
		result = read => result,
		result = write => result,
	};
	if let Ok(End::Kick(reason)) = &result {
		info!("Kicked connection {id} ({}): {reason}", reader.socket_addr);
		let _ = writer.send_packet(DisconnectPlayPacket::new(TextComponent::new(reason.clone()))).await;
	}
	writer.close().await;
	result.map(|_| ())
}
