//! A headless test client (offline mode only) without the vanilla `minecraft:core` pack. It
//! answers the known packs of the server with no packs, so the server must send the data of each
//! registry entry. The client checks the registries and the tags, joins, and checks that the
//! biome IDs of the chunks are in the biome registry that it got. With a biome name, it also
//! checks that the chunks have that biome.
//!
//! Start the `custom_content` example (it adds `RegistryDataPlugin` and the custom biome
//! `example:pink_meadow`), then:
//!
//! `cargo run -p scaffolding-testbeds --bin registry_data_client -- 127.0.0.1:25565 example:pink_meadow`
//!
//! The client prints `PASS` or `FAIL` with the reason, and exits with code 1 after a failure. A
//! server without the vanilla registry data refuses the client with a message, and the client
//! prints that message.

use sandstone::network::CraftConnection;
use sandstone::protocol::game::info::registry::vanilla_registries::SYNCED_REGISTRIES;
use sandstone::protocol::packets::packet_definer::PacketState;
use sandstone::protocol::packets::packet_parts::player::{ChatMode, DisplayedSkinParts, MainHand, ParticleStatus};
use sandstone::protocol::packets::*;
use sandstone::protocol_types::datatypes::var_types::VarInt;
use sandstone::protocol_types::protocol_verison::ProtocolVerison;
use sandstone::util::encryption::aes::generate_shared_secret;
use sandstone::util::encryption::rsa::{decode_public_key, encrypt_with_public_key};
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;
use uuid::Uuid;

/// The biome cells in one chunk section.
const SECTION_BIOMES: usize = 64;
/// The most time to wait for the chunks after the join.
const CHUNK_WAIT: Duration = Duration::from_secs(20);
/// Check this many chunks.
const CHUNKS: usize = 9;

#[tokio::main]
async fn main() {
	simple_logger::SimpleLogger::new().with_level(log::LevelFilter::Info).init().expect("one logger");
	let address = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1:25565".to_string());
	let biome = std::env::args().nth(2);
	match run(&address, biome.as_deref()).await {
		Ok(report) => println!("PASS: {report}"),
		Err(e) => {
			println!("FAIL: {e:#}");
			std::process::exit(1);
		}
	}
}

async fn run(address: &str, expected_biome: Option<&str>) -> anyhow::Result<String> {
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
		username: "NoCorePack".to_string(),
		uuid: Uuid::nil(),
	}))
	.await?;
	loop {
		match conn.receive_packet().await? {
			Packet::SetCompression(p) => conn.enable_compression(Some(p.threshold.0 as u32)),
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
			Packet::LoginSuccess(_) => break,
			other => anyhow::bail!("the login failed: {other:?}"),
		}
	}
	conn.send_packet(Packet::LoginAcknowledged(LoginAcknowledgedPacket {})).await?;
	conn.change_state(PacketState::CONFIGURATION);
	conn.send_packet(Packet::ClientInformation(ClientInformationPacket {
		locale: "en_us".to_string(),
		view_distance: 2,
		chat_mode: ChatMode::Enabled,
		chat_colors: true,
		displayed_skin_parts: DisplayedSkinParts::new(true, true, true, true, true, true, true),
		main_hand: MainHand::Right,
		enable_text_filtering: false,
		allow_server_listing: true,
		particle_status: ParticleStatus::All,
	}))
	.await?;

	// Sandstone reads each entry with the type of its registry, so a packet with bad data fails
	// here.
	let mut registries: HashMap<String, Vec<(String, bool)>> = HashMap::new();
	let mut tag_count = 0;
	loop {
		match conn.receive_packet().await? {
			Packet::ClientboundKnownPacks(p) => {
				println!("The server offers {} known packs; the client has none", p.entries.slice().len());
				conn.send_packet(Packet::ServerboundKnownPacks(ServerboundKnownPacksPacket {
					entries: Vec::new().into(),
				}))
				.await?;
			}
			Packet::RegistryData(r) => {
				let entries = r.packet.entries.iter().map(|e| (e.id.to_string(), e.data.is_some())).collect();
				registries.insert(r.packet.registry_id.to_string(), entries);
			}
			Packet::UpdateTags(p) => tag_count = p.tags.slice().iter().map(|m| m.value.slice().len()).sum::<usize>(),
			Packet::ConfigDisconnect(p) => anyhow::bail!("the server refused the client: {p:?}"),
			Packet::AddResourcePack(p) => {
				// Accept the pack without a download: loaded (0).
				conn.send_packet(Packet::ConfigResourcePackResponse(ConfigResourcePackResponsePacket::new(p.spec.uuid, VarInt(0)))).await?;
			}
			Packet::FinishConfiguration(_) => break,
			Packet::KeepAlive(p) => {
				conn.send_packet(Packet::ServerboundKeepAliveConfig(ServerboundKeepAliveConfigPacket::new(p.keep_alive_id))).await?;
			}
			_ => {}
		}
	}
	let custom = check_registries(&registries)?;
	if tag_count == 0 {
		anyhow::bail!("the server sent no tags");
	}
	conn.send_packet(Packet::AcknowledgeFinishConfiguration(AcknowledgeFinishConfigurationPacket {})).await?;
	conn.change_state(PacketState::PLAY);

	let biomes: Vec<String> = registries.get("minecraft:worldgen/biome").map(|e| e.iter().map(|(name, _)| name.clone()).collect()).unwrap_or_default();
	let mut seen: BTreeSet<String> = BTreeSet::new();
	let mut chunks = 0;
	let deadline = tokio::time::Instant::now() + CHUNK_WAIT;
	while chunks < CHUNKS {
		let packet = tokio::time::timeout_at(deadline, conn.receive_packet()).await.map_err(|_| anyhow::anyhow!("only {chunks} chunks in {CHUNK_WAIT:?}"))??;
		match packet {
			Packet::SyncPlayerPosition(p) => {
				conn.send_packet(Packet::ConfirmTeleport(ConfirmTeleportPacket::new(p.teleport_id, p.x, p.y, p.z, p.yaw, p.pitch))).await?;
			}
			Packet::ClientboundKeepAlive(p) => {
				conn.send_packet(Packet::ServerboundKeepAlive(ServerboundKeepAlivePacket { keep_alive_id: p.keep_alive_id })).await?;
			}
			Packet::ChunkBatchFinished(_) => {
				conn.send_packet(Packet::ChunkBatchReceived(ChunkBatchReceivedPacket { rate: 25.0 })).await?;
			}
			Packet::ChunkDataUpdateLight(p) => {
				chunks += 1;
				for section in &p.data.data.data {
					for id in section.biomes.values(SECTION_BIOMES).map_err(|e| anyhow::anyhow!("chunk {}, {}: {e:?}", p.x, p.z))? {
						let name = usize::try_from(id).ok().and_then(|i| biomes.get(i)).ok_or_else(|| anyhow::anyhow!("chunk {}, {} has biome ID {id}, and the registry has {} biomes", p.x, p.z, biomes.len()))?;
						seen.insert(name.clone());
					}
				}
			}
			Packet::DisconnectPlay(p) => anyhow::bail!("the server disconnected the client: {p:?}"),
			_ => {}
		}
	}
	if let Some(expected) = expected_biome
		&& !seen.contains(expected)
	{
		anyhow::bail!("the chunks do not have the biome {expected}: {seen:?}");
	}
	Ok(format!(
		"{} registries with the data of each entry, custom entries {custom:?}, {tag_count} tags, {chunks} chunks with the biomes {seen:?}",
		registries.len()
	))
}

/// Check that each synced registry came with each vanilla entry, in the vanilla order, with its
/// data. Give the custom entries (after the vanilla entries).
fn check_registries(registries: &HashMap<String, Vec<(String, bool)>>) -> anyhow::Result<Vec<String>> {
	let mut custom = Vec::new();
	for (registry, vanilla) in SYNCED_REGISTRIES {
		let sent = registries.get(*registry).ok_or_else(|| anyhow::anyhow!("no Registry Data for {registry}"))?;
		if sent.len() < vanilla.len() {
			anyhow::bail!("{registry} has {} entries, not {} or more", sent.len(), vanilla.len());
		}
		for (i, (name, has_data)) in sent.iter().enumerate() {
			if let Some(expected) = vanilla.get(i)
				&& name != expected
			{
				anyhow::bail!("entry {i} of {registry} is {name}, not {expected}");
			}
			if !has_data {
				anyhow::bail!("{name} of {registry} has no data");
			}
		}
		custom.extend(sent[vanilla.len()..].iter().map(|(name, _)| name.clone()));
	}
	Ok(custom)
}
