//! A headless client that runs a recorded session again, for repeatable tests (offline mode
//! only). Make the recordings with the `recording` testbed (or any server with
//! `[recording] mode = "world"`).
//!
//! The client logs in with the name of the recorded player and sends the recorded serverbound
//! packets at their recorded times. It answers the packets that change in each session itself
//! (keep alive, teleport confirmations, chunk batches and pings), and does not send the recorded
//! answers. At the end, it compares the packets that the server sent with the recording:
//!
//! - the chat messages, in order,
//! - the block changes,
//! - the teleports of the player,
//! - the number of spawned entities of each type,
//! - the disconnect reason.
//!
//! It prints the packet counts of each type, then `PASS`, or the differences and an error.
//!
//! Usage:
//! - `cargo run -p scaffolding-testbeds --bin replay_client -- <recording> [address] [--speed <factor>]`
//!   (the address is `127.0.0.1:25565` by default).
//! - `cargo run -p scaffolding-testbeds --bin replay_client -- dump <recording> [--limit <count>]`
//!   prints the packets of a recording, for debugging.

use scaffolding::network::recording::{Direction, Recording};
use sandstone::network::CraftConnection;
use sandstone::network::network_error::NetworkError;
use sandstone::protocol::packets::packet_definer::PacketState;
use sandstone::protocol::packets::packet_parts::player::{ChatMode, DisplayedSkinParts, MainHand, ParticleStatus};
use sandstone::protocol::packets::*;
use sandstone::protocol_types::datatypes::var_types::VarInt;
use sandstone::protocol_types::protocol_verison::ProtocolVerison;
use sandstone::util::encryption::aes::generate_shared_secret;
use sandstone::util::encryption::rsa::{decode_public_key, encrypt_with_public_key};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The time after the last recorded packet that the client waits for the answers of the server.
const GRACE: Duration = Duration::from_secs(3);

enum Mode {
	Replay { path: String, address: String, speed: f64 },
	Dump { path: String, limit: usize },
}

fn parse_args() -> anyhow::Result<Mode> {
	let mut args: Vec<String> = std::env::args().skip(1).collect();
	let option = |args: &mut Vec<String>, name: &str| -> anyhow::Result<Option<String>> {
		let Some(index) = args.iter().position(|a| a == name) else { return Ok(None) };
		args.remove(index);
		if index >= args.len() {
			anyhow::bail!("{name} needs a value");
		}
		Ok(Some(args.remove(index)))
	};
	let speed = option(&mut args, "--speed")?.map(|s| s.parse::<f64>()).transpose()?.unwrap_or(1.0);
	let limit = option(&mut args, "--limit")?.map(|s| s.parse::<usize>()).transpose()?.unwrap_or(usize::MAX);
	if !(0.1..=10.0).contains(&speed) {
		anyhow::bail!("--speed must be from 0.1 to 10");
	}
	match args.as_slice() {
		[dump, path] if dump == "dump" => Ok(Mode::Dump {
			path: path.clone(),
			limit,
		}),
		[path] => Ok(Mode::Replay {
			path: path.clone(),
			address: "127.0.0.1:25565".to_string(),
			speed,
		}),
		[path, address] => Ok(Mode::Replay {
			path: path.clone(),
			address: address.clone(),
			speed,
		}),
		_ => anyhow::bail!("Usage: replay_client <recording> [address] [--speed <factor>] | replay_client dump <recording> [--limit <count>]"),
	}
}

/// The name of the packet type: the variant name of `Packet`.
fn variant(packet: &Packet) -> String {
	let text = format!("{packet:?}");
	text.split(['(', ' ', '{']).next().unwrap_or_default().to_string()
}

fn dump(path: &str, limit: usize) -> anyhow::Result<()> {
	let recording = Recording::read(path)?;
	let info = &recording.info;
	println!("Recording of {} ({}), protocol {}, started at {} ms (Unix)", info.player_name, info.player_uuid, info.protocol, info.started_unix_ms);
	println!("{} packets in {:.3} s{}", recording.records.len(), recording.duration().as_secs_f64(), if recording.complete { "" } else { " (the file is cut)" });
	for record in recording.records.iter().take(limit) {
		let arrow = match record.direction {
			Direction::Clientbound => "S->C",
			Direction::Serverbound => "C->S",
		};
		let text = match record.decode() {
			Ok(packet) => {
				let mut text = format!("{packet:?}");
				if text.len() > 200 {
					let end = text.char_indices().nth(200).map_or(text.len(), |(i, _)| i);
					text.truncate(end);
					text.push_str("...");
				}
				text
			}
			Err(e) => format!("packet 0x{:02X} that cannot be decoded: {e}", record.packet_id().unwrap_or(-1)),
		};
		println!("{:>10.3} {arrow} {:>6} B {text}", record.time.as_secs_f64(), record.data.len());
	}
	Ok(())
}

/// The clientbound packets that the comparison checks.
#[derive(Default, Debug)]
struct Observed {
	counts: BTreeMap<String, usize>,
	chat: Vec<String>,
	blocks: BTreeMap<String, usize>,
	teleports: Vec<String>,
	spawns: BTreeMap<i32, usize>,
	disconnect: Option<String>,
}

impl Observed {
	fn add(&mut self, packet: &Packet) {
		*self.counts.entry(variant(packet)).or_default() += 1;
		match packet {
			Packet::SystemChatMessage(p) if !p.overlay => self.chat.push(format!("{:?}", p.content)),
			Packet::BlockUpdate(p) => *self.blocks.entry(format!("{:?} = {}", p.location, p.block_id.0)).or_default() += 1,
			Packet::SectionBlocksUpdate(p) => *self.blocks.entry(format!("{p:?}")).or_default() += 1,
			Packet::SyncPlayerPosition(p) => self.teleports.push(format!("{:.2}, {:.2}, {:.2} {:?}", p.x, p.y, p.z, p.flags)),
			Packet::SpawnEntity(p) => *self.spawns.entry(p.typ.0).or_default() += 1,
			Packet::DisconnectPlay(p) => self.disconnect = Some(format!("{:?}", p.reason)),
			_ => {}
		}
	}
}

async fn login(address: &str, name: &str) -> anyhow::Result<CraftConnection> {
	let (host, port) = address.rsplit_once(':').unwrap_or((address, "25565"));
	let mut conn = CraftConnection::connect(address).await?;
	conn.send_packet(Packet::Handshaking(HandshakingPacket {
		protocol_version: VarInt(ProtocolVerison::latest().get_version_number() as i32),
		server_address: host.to_string(),
		port: port.parse()?,
		next_state: VarInt(2),
	}))
	.await?;
	conn.change_state(PacketState::LOGIN);
	conn.send_packet(Packet::LoginStart(LoginStartPacket {
		username: name.to_string(),
		uuid: Uuid::nil(),
	}))
	.await?;
	loop {
		match conn.receive_packet().await? {
			Packet::SetCompression(p) => conn.enable_compression(Some(p.threshold.0 as u32)),
			// An offline server can still ask for encryption (Scaffolding does). Answer it, and do
			// not ask Mojang.
			Packet::EncryptionRequest(p) => {
				let key = decode_public_key(p.public_key.slice())?;
				let secret = generate_shared_secret();
				conn.send_packet(Packet::EncryptionResponse(EncryptionResponsePacket::new(
					encrypt_with_public_key(&key, &secret)?.into(),
					encrypt_with_public_key(&key, p.verify_token.slice())?.into(),
				)))
				.await?;
				conn.set_shared_secret(&secret)?;
			}
			Packet::LoginSuccess(p) => {
				println!("Logged in as {} ({})", p.username, p.uuid);
				break;
			}
			other => anyhow::bail!("Login failed: {other:?}"),
		}
	}
	conn.send_packet(Packet::LoginAcknowledged(LoginAcknowledgedPacket {})).await?;
	conn.change_state(PacketState::CONFIGURATION);
	conn.send_packet(Packet::ClientInformation(ClientInformationPacket {
		locale: "en_us".to_string(),
		view_distance: 10,
		chat_mode: ChatMode::Enabled,
		chat_colors: true,
		displayed_skin_parts: DisplayedSkinParts::new(true, true, true, true, true, true, true),
		main_hand: MainHand::Right,
		enable_text_filtering: false,
		allow_server_listing: true,
		particle_status: ParticleStatus::All,
	}))
	.await?;
	loop {
		match conn.receive_packet().await? {
			Packet::ClientboundKnownPacks(p) => {
				conn.send_packet(Packet::ServerboundKnownPacks(ServerboundKnownPacksPacket {
					entries: p.entries,
				}))
				.await?;
			}
			Packet::FinishConfiguration(_) => break,
			_ => {}
		}
	}
	conn.send_packet(Packet::AcknowledgeFinishConfiguration(AcknowledgeFinishConfigurationPacket {})).await?;
	conn.change_state(PacketState::PLAY);
	Ok(conn)
}

/// True for the recorded packets that answer a packet of that session. The client answers the
/// packets of this session itself.
fn is_answer(packet: &Packet) -> bool {
	matches!(packet, Packet::ServerboundKeepAlive(_) | Packet::ConfirmTeleport(_) | Packet::ChunkBatchReceived(_) | Packet::PongPlay(_))
}

/// Answer the packets that change in each session. Returns false when the server closed the
/// session.
async fn answer(conn: &mut CraftConnection, packet: &Packet) -> anyhow::Result<bool> {
	match packet {
		Packet::SyncPlayerPosition(p) => {
			conn.send_packet(Packet::ConfirmTeleport(ConfirmTeleportPacket::new(p.teleport_id, p.x, p.y, p.z, p.yaw, p.pitch))).await?;
		}
		Packet::ClientboundKeepAlive(p) => {
			conn.send_packet(Packet::ServerboundKeepAlive(ServerboundKeepAlivePacket {
				keep_alive_id: p.keep_alive_id,
			}))
			.await?;
		}
		Packet::ChunkBatchFinished(_) => {
			conn.send_packet(Packet::ChunkBatchReceived(ChunkBatchReceivedPacket {
				rate: 25.0,
			}))
			.await?;
		}
		Packet::PingPlay(p) => conn.send_packet(Packet::PongPlay(PongPlayPacket::new(p.id))).await?,
		Packet::DisconnectPlay(_) => return Ok(false),
		_ => {}
	}
	Ok(true)
}

async fn replay(path: &str, address: &str, speed: f64) -> anyhow::Result<()> {
	let recording = Recording::read(path)?;
	if !recording.info.is_current_protocol() {
		anyhow::bail!("The recording is for protocol {}, and this client uses {}", recording.info.protocol, ProtocolVerison::latest().get_version_number());
	}
	if !recording.complete {
		println!("The file is cut: it has the packets before the cut only");
	}
	let mut expected = Observed::default();
	let mut outgoing = Vec::new();
	let mut bad = 0;
	for record in &recording.records {
		let Ok(packet) = record.decode() else {
			bad += 1;
			continue;
		};
		match record.direction {
			Direction::Clientbound => expected.add(&packet),
			Direction::Serverbound if !is_answer(&packet) => outgoing.push((record.time.div_f64(speed), packet)),
			Direction::Serverbound => {}
		}
	}
	if bad > 0 {
		println!("{bad} recorded packets cannot be decoded, and the client skips them");
	}
	println!(
		"Replaying {} serverbound packets of {} over {:.1} s at {speed}x",
		outgoing.len(),
		recording.info.player_name,
		recording.duration().as_secs_f64() / speed
	);

	let mut conn = login(address, &recording.info.player_name).await?;
	let started = Instant::now();
	let end = recording.duration().div_f64(speed) + GRACE;
	let mut actual = Observed::default();
	let mut next = 0;
	let mut interval = tokio::time::interval(Duration::from_millis(5));
	let mut open = true;
	while open && started.elapsed() < end {
		tokio::select! {
			ready = conn.tcp_stream.readable() => {
				ready?;
				loop {
					let packet = match conn.try_receive_packet() {
						Ok(p) => p,
						Err(NetworkError::IOError(e)) if e.kind() == std::io::ErrorKind::WouldBlock => break,
						Err(NetworkError::NoDataReceived) => {
							open = false;
							break;
						}
						Err(e) => anyhow::bail!("Connection error: {e}"),
					};
					actual.add(&packet);
					if !answer(&mut conn, &packet).await? {
						open = false;
						break;
					}
				}
			}
			_ = interval.tick() => {
				let now = started.elapsed();
				while let Some((time, packet)) = outgoing.get(next) {
					if *time > now {
						break;
					}
					conn.send_packet(packet.clone()).await?;
					next += 1;
				}
			}
		}
	}
	if next < outgoing.len() {
		println!("The server closed the connection before {} packets were sent", outgoing.len() - next);
	}
	report(&expected, &actual)
}

fn report(expected: &Observed, actual: &Observed) -> anyhow::Result<()> {
	println!("{:<36} {:>9} {:>9}", "Clientbound packet", "Recorded", "Replayed");
	let mut types: Vec<&String> = expected.counts.keys().chain(actual.counts.keys()).collect();
	types.sort();
	types.dedup();
	for name in types {
		let (a, b) = (expected.counts.get(name).copied().unwrap_or(0), actual.counts.get(name).copied().unwrap_or(0));
		println!("{name:<36} {a:>9} {b:>9}{}", if a == b { "" } else { "  (different)" });
	}

	let mut failures = Vec::new();
	if expected.chat != actual.chat {
		failures.push(format!("chat messages:\n  recorded: {:#?}\n  replayed: {:#?}", expected.chat, actual.chat));
	}
	if expected.blocks != actual.blocks {
		let missing: Vec<&String> = expected.blocks.keys().filter(|k| expected.blocks.get(*k) != actual.blocks.get(*k)).collect();
		let extra: Vec<&String> = actual.blocks.keys().filter(|k| !expected.blocks.contains_key(*k)).collect();
		failures.push(format!("block changes: different counts for {missing:#?}, not recorded: {extra:#?}"));
	}
	if expected.teleports != actual.teleports {
		failures.push(format!("teleports:\n  recorded: {:#?}\n  replayed: {:#?}", expected.teleports, actual.teleports));
	}
	if expected.spawns != actual.spawns {
		failures.push(format!("spawned entities by type ID: recorded {:?}, replayed {:?}", expected.spawns, actual.spawns));
	}
	if expected.disconnect != actual.disconnect {
		failures.push(format!("disconnect: recorded {:?}, replayed {:?}", expected.disconnect, actual.disconnect));
	}
	if failures.is_empty() {
		println!("PASS: the chat, block changes, teleports, spawns and the disconnect are the same as in the recording");
		return Ok(());
	}
	for failure in &failures {
		println!("Different {failure}");
	}
	anyhow::bail!("FAIL: {} checks are different from the recording", failures.len())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	simple_logger::SimpleLogger::new().with_level(log::LevelFilter::Warn).init()?;
	match parse_args()? {
		Mode::Dump {
			path,
			limit,
		} => dump(&path, limit),
		Mode::Replay {
			path,
			address,
			speed,
		} => replay(&path, &address, speed).await,
	}
}
