//! Resource packs: send packs to players, require a pack, and read the result.
//!
//! - `ResourcePack`: a pack at a URL, with its SHA-1 hash, `required` and a prompt text.
//! - `ctx.resource_packs` (`ResourcePacks`): the packs of the server. Each player gets them in
//!   the configuration state of the login, before the world loads, and the login waits until the
//!   client loaded them (at most `resource_packs.timeout_secs` of the config). A player who
//!   declines a required pack, or cannot load it, cannot join. The packs of `[resource_packs]` in
//!   the config are in the list at the start.
//! - `Player::send_resource_pack`: send a pack to one player while it plays.
//! - The `ResourcePackStatus` event: the client accepted, declined, downloaded, loaded or could
//!   not load a pack. For a required pack sent while the player plays, the core kicks the player
//!   after a decline or a failure, unless a listener sets `kick` to false.
//!
//! With the `pack-server` feature of the crate, `ResourcePacks::host_folder` zips a folder and
//! serves it on the pack web server (`[resource_packs] port` of the config).

use crate::config::{ResourcePackConfig, ServerConfig};
use crate::player::Player;
use crate::text::TextComponent;
use sandstone::protocol::packets::packet_parts::AddResourcePackSpec;
use sandstone::protocol::packets::{AddResourcePackPlayPacket, RemoveResourcePackPlayPacket};
use std::collections::HashMap;
use std::fmt::{Display, Formatter};
use std::sync::{Arc, RwLock};
use uuid::Uuid;

/// A resource pack at a URL.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourcePack {
	/// The ID of the pack. A client keeps one pack for each ID, so a new pack with the ID of a
	/// loaded pack replaces it.
	pub id: Uuid,
	pub url: String,
	/// The SHA-1 hash of the zip file as 40 lowercase hex characters, or empty. With a hash, the
	/// client checks the download and keeps the pack in its cache.
	pub hash: String,
	/// If true, the player cannot play without the pack: the prompt has no "Proceed without"
	/// button, and the server disconnects a player who declines it or cannot load it.
	pub required: bool,
	/// The text on the prompt screen. `None` shows the vanilla text.
	pub prompt: Option<TextComponent>,
}

impl ResourcePack {
	/// A pack that is not required. The ID comes from the URL (as for the vanilla server pack), so
	/// the same URL always has the same ID.
	pub fn new(url: impl Into<String>, hash: impl Into<String>) -> Self {
		let url = url.into();
		Self {
			id: Uuid::new_v3(&Uuid::NAMESPACE_URL, url.as_bytes()),
			url,
			hash: hash.into().to_ascii_lowercase(),
			required: false,
			prompt: None,
		}
	}

	pub fn with_id(mut self, id: Uuid) -> Self {
		self.id = id;
		self
	}

	/// If true, the player cannot play without the pack: the prompt has no "Proceed without" button, and the server disconnects a player who declines it or cannot load it.
	pub fn required(mut self, required: bool) -> Self {
		self.required = required;
		self
	}

	/// The text on the prompt screen. `None` shows the vanilla text.
	pub fn with_prompt(mut self, prompt: impl Into<TextComponent>) -> Self {
		self.prompt = Some(prompt.into());
		self
	}

	/// The body of Add Resource Pack.
	pub(crate) fn spec(&self) -> AddResourcePackSpec {
		AddResourcePackSpec::new(self.id, self.url.clone(), self.hash.clone(), self.required, self.prompt.clone())
	}

	fn from_config(config: &crate::config::ServerPackConfig) -> Self {
		let pack = Self::new(config.url.clone(), config.sha1.trim()).required(config.required);
		match config.prompt.trim() {
			"" => pack,
			prompt => pack.with_prompt(prompt),
		}
	}
}

/// The state of a pack on a client, from its Resource Pack Response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PackStatus {
	/// The client loaded the pack. This is the last status of a good pack.
	Loaded,
	/// The player declined the pack.
	Declined,
	/// The download failed.
	FailedDownload,
	/// The player accepted the pack. The download starts.
	Accepted,
	/// The download is done. The client loads the pack next.
	Downloaded,
	/// The URL is not valid.
	InvalidUrl,
	/// The client could not load the pack (for example, a bad zip file).
	FailedReload,
	/// The client removed the pack (for example, a new pack with the same ID).
	Discarded,
}

impl PackStatus {
	/// The status of a protocol result value.
	pub fn from_id(id: i32) -> Option<Self> {
		Some(match id {
			0 => PackStatus::Loaded,
			1 => PackStatus::Declined,
			2 => PackStatus::FailedDownload,
			3 => PackStatus::Accepted,
			4 => PackStatus::Downloaded,
			5 => PackStatus::InvalidUrl,
			6 => PackStatus::FailedReload,
			7 => PackStatus::Discarded,
			_ => return None,
		})
	}

	/// True if no more status comes for this pack.
	pub fn is_final(self) -> bool {
		!matches!(self, PackStatus::Accepted | PackStatus::Downloaded)
	}

	/// True if the player does not have the pack because it declined it or it failed.
	pub fn is_failure(self) -> bool {
		matches!(self, PackStatus::Declined | PackStatus::FailedDownload | PackStatus::InvalidUrl | PackStatus::FailedReload)
	}

}

/// The vanilla disconnect text for a player without a required pack.
pub(crate) fn required_pack_kick_message() -> TextComponent {
	TextComponent::translatable("multiplayer.requiredTexturePrompt.disconnect")
}

/// A pack that a player got.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlayerPack {
	pub required: bool,
	pub status: Option<PackStatus>,
}

impl Player {
	/// Send a pack to the player. The client shows the prompt (or loads the pack at once if the
	/// player accepted the packs of this server before), and the `ResourcePackStatus` event fires
	/// with each answer.
	pub fn send_resource_pack(&mut self, pack: &ResourcePack) {
		self.connection.send(AddResourcePackPlayPacket::new(pack.spec()));
		self.resource_packs.insert(
			pack.id,
			PlayerPack {
				required: pack.required,
				status: None,
			},
		);
	}

	/// Remove a pack from the client.
	pub fn remove_resource_pack(&mut self, id: Uuid) {
		self.connection.send(RemoveResourcePackPlayPacket::new(Some(id).into()));
		self.resource_packs.remove(&id);
	}

	/// Remove all packs of the server from the client.
	pub fn remove_resource_packs(&mut self) {
		self.connection.send(RemoveResourcePackPlayPacket::new(None.into()));
		self.resource_packs.clear();
	}

	/// The last status of a pack on this player's client: `None` if the player did not get the pack
	/// or did not answer yet.
	pub fn resource_pack_status(&self, id: Uuid) -> Option<PackStatus> {
		self.resource_packs.get(&id).and_then(|p| p.status)
	}

	/// True if the client loaded the pack.
	pub fn has_resource_pack(&self, id: Uuid) -> bool {
		self.resource_pack_status(id) == Some(PackStatus::Loaded)
	}
}

impl crate::game::GameContext {
	/// A Resource Pack Response: keep the status, fire `ResourcePackStatus`, and kick the player
	/// if a required pack failed.
	pub(crate) fn handle_resource_pack_response(&mut self, id: crate::player::PlayerId, instance: crate::instance::InstanceId, pack: Uuid, result: i32) {
		let Some(status) = PackStatus::from_id(result) else { return };
		let Some(player) = self.players.get_mut(id) else { return };
		let entry = player.resource_packs.entry(pack).or_insert(PlayerPack {
			required: false,
			status: None,
		});
		entry.status = Some(status);
		let required = entry.required;
		let mut event = crate::event::ResourcePackStatus {
			player: id,
			instance,
			pack,
			status,
			required,
			kick: required && status.is_failure(),
		};
		self.fire(&mut event);
		if event.kick
			&& let Some(player) = self.players.get(id)
		{
			log::info!("{} has no required resource pack ({status:?})", player.name);
			player.kick(required_pack_kick_message());
		}
	}
}

/// Why a pack cannot be hosted.
#[derive(Debug)]
pub enum ResourcePackError {
	/// The config has no pack web server (`[resource_packs] port`).
	NoWebServer,
	/// The folder has no `pack.mcmeta`, so the client cannot load it.
	NotAPack(String),
	Io(std::io::Error),
	/// The zip file could not be made.
	Zip(String),
}

impl Display for ResourcePackError {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		match self {
			ResourcePackError::NoWebServer => write!(f, "the config has no pack web server: set [resource_packs] port"),
			ResourcePackError::NotAPack(path) => write!(f, "{path} has no pack.mcmeta"),
			ResourcePackError::Io(e) => write!(f, "cannot read the pack: {e}"),
			ResourcePackError::Zip(e) => write!(f, "cannot make the zip file: {e}"),
		}
	}
}

impl std::error::Error for ResourcePackError {}

impl From<std::io::Error> for ResourcePackError {
	fn from(e: std::io::Error) -> Self {
		ResourcePackError::Io(e)
	}
}

#[derive(Debug, Default)]
struct Inner {
	packs: Vec<ResourcePack>,
	/// The zip files of the pack web server, by path (`/<sha1>.zip`).
	hosted: HashMap<String, Arc<[u8]>>,
	config: ResourcePackConfig,
}

/// The packs of the server (`ctx.resource_packs`): each player gets them in the login. The game
/// loop and the connection tasks share one copy, so a change applies to the next login.
#[derive(Debug, Clone, Default)]
pub struct ResourcePacks {
	inner: Arc<RwLock<Inner>>,
}

impl ResourcePacks {
	/// The packs of the config.
	pub(crate) fn new(config: &ServerConfig) -> Self {
		let packs = config.resource_packs.packs.iter().filter(|p| !p.url.trim().is_empty()).map(ResourcePack::from_config).collect();
		Self {
			inner: Arc::new(RwLock::new(Inner {
				packs,
				hosted: HashMap::new(),
				config: config.resource_packs.clone(),
			})),
		}
	}

	fn read(&self) -> std::sync::RwLockReadGuard<'_, Inner> {
		self.inner.read().unwrap_or_else(|e| e.into_inner())
	}

	fn write(&self) -> std::sync::RwLockWriteGuard<'_, Inner> {
		self.inner.write().unwrap_or_else(|e| e.into_inner())
	}

	/// Add a pack for the next logins, or replace the pack with the same ID. The players that are
	/// online do not get it: use `Player::send_resource_pack` for them.
	pub fn add(&self, pack: ResourcePack) {
		let mut inner = self.write();
		match inner.packs.iter_mut().find(|p| p.id == pack.id) {
			Some(old) => *old = pack,
			None => inner.packs.push(pack),
		}
	}

	/// Remove a pack from the next logins. Returns false if there was no pack with this ID.
	pub fn remove(&self, id: Uuid) -> bool {
		let mut inner = self.write();
		let before = inner.packs.len();
		inner.packs.retain(|p| p.id != id);
		inner.packs.len() != before
	}

	/// The packs that the next logins get, in order.
	pub fn list(&self) -> Vec<ResourcePack> {
		self.read().packs.clone()
	}

	/// The time for a client to load the packs in the login.
	pub(crate) fn timeout(&self) -> std::time::Duration {
		std::time::Duration::from_secs(self.read().config.timeout_secs.max(1))
	}

	/// A zip file of the pack web server.
	#[cfg_attr(not(feature = "pack-server"), allow(dead_code))]
	pub(crate) fn hosted(&self, path: &str) -> Option<Arc<[u8]>> {
		self.read().hosted.get(path).cloned()
	}

	/// Zip a pack folder (it has `pack.mcmeta` and `assets/`), serve the zip file on the pack web
	/// server, and give the pack with its URL and hash. Add the pack with `add` to give it to each
	/// player, or send it with `Player::send_resource_pack`.
	///
	/// The URL has the hash, so a client downloads the pack again only when the files change.
	#[cfg(feature = "pack-server")]
	pub fn host_folder(&self, folder: impl AsRef<std::path::Path>) -> Result<ResourcePack, ResourcePackError> {
		let folder = folder.as_ref();
		if !folder.join("pack.mcmeta").is_file() {
			return Err(ResourcePackError::NotAPack(folder.display().to_string()));
		}
		self.host_zip(zip_folder(folder)?)
	}

	/// Serve a zip file on the pack web server, and give the pack with its URL and hash.
	#[cfg(feature = "pack-server")]
	pub fn host_zip(&self, zip: Vec<u8>) -> Result<ResourcePack, ResourcePackError> {
		use sha1::Digest;
		let hash: String = sha1::Sha1::digest(&zip).iter().map(|b| format!("{b:02x}")).collect();
		let path = format!("/{hash}.zip");
		let mut inner = self.write();
		let url = inner.config.url(&path).ok_or(ResourcePackError::NoWebServer)?;
		inner.hosted.insert(path, Arc::from(zip));
		Ok(ResourcePack::new(url, hash))
	}
}

/// The files of a folder as a zip file, with sorted paths and no file times, so the same files
/// give the same bytes (and the same hash).
#[cfg(feature = "pack-server")]
fn zip_folder(folder: &std::path::Path) -> Result<Vec<u8>, ResourcePackError> {
	use std::io::Write;
	let mut files = Vec::new();
	let mut folders = vec![folder.to_path_buf()];
	while let Some(dir) = folders.pop() {
		for entry in std::fs::read_dir(&dir)? {
			let entry = entry?;
			let path = entry.path();
			let kind = entry.file_type()?;
			if kind.is_dir() {
				folders.push(path);
			} else if kind.is_file() {
				let relative = path.strip_prefix(folder).map_err(|e| ResourcePackError::Zip(e.to_string()))?;
				let name = relative.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
				files.push((name, path));
			}
		}
	}
	files.sort();
	let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
	let options = zip::write::SimpleFileOptions::default()
		.compression_method(zip::CompressionMethod::Deflated)
		.last_modified_time(zip::DateTime::default());
	for (name, path) in files {
		writer.start_file(name, options).map_err(|e| ResourcePackError::Zip(e.to_string()))?;
		writer.write_all(&std::fs::read(path)?)?;
	}
	let cursor = writer.finish().map_err(|e| ResourcePackError::Zip(e.to_string()))?;
	Ok(cursor.into_inner())
}

/// Start the pack web server if the config has a port. It serves the zip files of
/// `ResourcePacks::host_folder` and `host_zip`. Dropping the server stops it.
#[cfg(feature = "pack-server")]
pub(crate) async fn start_web_server(packs: &ResourcePacks, config: &ResourcePackConfig) -> anyhow::Result<Option<crate::http::HttpServer>> {
	use crate::http::{Response, serve};
	let Some(port) = config.web_port()? else { return Ok(None) };
	let host = match config.bind_host.trim() {
		"" => "0.0.0.0",
		host => host,
	};
	let address = if host.contains(':') && !host.starts_with('[') {
		format!("[{host}]:{port}")
	} else {
		format!("{host}:{port}")
	};
	let listener = tokio::net::TcpListener::bind(&address).await.map_err(|e| anyhow::anyhow!("cannot start the pack web server on {address}: {e}"))?;
	log::info!("Pack web server on http://{address}");
	let packs = packs.clone();
	let handler = Arc::new(move |request: &crate::http::Request| {
		if request.method != "GET" && request.method != "HEAD" {
			return Response::text("405 Method Not Allowed", "Only GET\n");
		}
		match packs.hosted(&request.path) {
			Some(zip) => Response::new("200 OK", "application/zip", zip.to_vec()),
			None => Response::text("404 Not Found", "No pack\n"),
		}
	});
	Ok(Some(serve(listener, "pack web server", 64, handler)))
}

/// The pack web server needs the `pack-server` feature.
#[cfg(not(feature = "pack-server"))]
pub(crate) fn warn_no_web_server(config: &ResourcePackConfig) {
	if !config.port.trim().is_empty() {
		log::warn!("The resource pack port is set in the config, but Scaffolding was built without the `pack-server` feature");
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn statuses() {
		assert_eq!(PackStatus::from_id(0), Some(PackStatus::Loaded));
		assert_eq!(PackStatus::from_id(8), None);
		assert!(PackStatus::Loaded.is_final() && !PackStatus::Loaded.is_failure());
		assert!(!PackStatus::Accepted.is_final());
		assert!(PackStatus::Declined.is_final() && PackStatus::Declined.is_failure());
		assert!(PackStatus::Discarded.is_final() && !PackStatus::Discarded.is_failure());
	}

	#[test]
	fn same_url_same_id_and_config_packs() {
		let a = ResourcePack::new("https://example.com/a.zip", "ABC");
		assert_eq!(a.id, ResourcePack::new("https://example.com/a.zip", "").id);
		assert_ne!(a.id, ResourcePack::new("https://example.com/b.zip", "").id);
		assert_eq!(a.hash, "abc");

		let mut config = ServerConfig::default();
		config.resource_packs.packs.push(crate::config::ServerPackConfig {
			url: "https://example.com/a.zip".into(),
			sha1: String::new(),
			required: true,
			prompt: "Please".into(),
		});
		let packs = ResourcePacks::new(&config);
		let list = packs.list();
		assert_eq!(list.len(), 1);
		assert!(list[0].required);
		assert_eq!(list[0].prompt, Some(TextComponent::new("Please")));
		packs.add(ResourcePack::new("https://example.com/a.zip", "").required(false));
		assert_eq!(packs.list().len(), 1, "the same ID replaces the pack");
		assert!(!packs.list()[0].required);
		assert!(packs.remove(a.id));
		assert!(packs.list().is_empty());
	}

	#[test]
	fn status_event_and_kick_for_a_required_pack() {
		use crate::event::ResourcePackStatus;
		use crate::game::tests::{packets, setup};
		use sandstone::protocol::packets::{Packet, ResourcePackResponsePacket};
		use sandstone::protocol_types::datatypes::var_types::VarInt;

		let (mut ctx, player, _, mut rx) = setup(1);
		packets(&mut rx);
		let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
		let log = seen.clone();
		ctx.events.on::<ResourcePackStatus>(move |_, e| log.lock().unwrap().push((e.status, e.required, e.kick)));

		let optional = ResourcePack::new("https://example.com/a.zip", "");
		let required = ResourcePack::new("https://example.com/b.zip", "").required(true).with_prompt("Please");
		let p = ctx.players.get_mut(player).unwrap();
		p.send_resource_pack(&optional);
		p.send_resource_pack(&required);
		let sent = packets(&mut rx);
		assert!(matches!(&sent[1], Packet::AddResourcePackPlay(a) if a.spec.forced && a.spec.prompt_message == Some(TextComponent::new("Please"))));

		let answer = |ctx: &mut crate::game::GameContext, pack: Uuid, status: i32| ctx.handle_packet(player, Packet::ResourcePackResponse(ResourcePackResponsePacket::new(pack, VarInt(status))));
		answer(&mut ctx, optional.id, 1);
		answer(&mut ctx, required.id, 3);
		answer(&mut ctx, required.id, 0);
		let p = ctx.players.get(player).unwrap();
		assert_eq!(p.resource_pack_status(optional.id), Some(PackStatus::Declined));
		assert!(p.has_resource_pack(required.id));
		assert!(packets(&mut rx).is_empty(), "a declined optional pack does not kick");

		answer(&mut ctx, required.id, 2);
		let sent: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
		assert!(matches!(&sent[..], [crate::network::Outbound::Packet(Packet::DisconnectPlay(_)), crate::network::Outbound::Disconnect]));
		assert_eq!(
			*seen.lock().unwrap(),
			vec![
				(PackStatus::Declined, false, false),
				(PackStatus::Accepted, true, false),
				(PackStatus::Loaded, true, false),
				(PackStatus::FailedDownload, true, true)
			]
		);
	}

	#[cfg(feature = "pack-server")]
	#[test]
	fn hosted_folder_has_a_stable_hash() {
		let dir = std::env::temp_dir().join(format!("scaffolding-pack-{}", Uuid::new_v4()));
		std::fs::create_dir_all(dir.join("assets/test/items")).unwrap();
		std::fs::write(dir.join("pack.mcmeta"), "{}").unwrap();
		std::fs::write(dir.join("assets/test/items/a.json"), "{}").unwrap();
		let mut config = ServerConfig::default();
		config.resource_packs.port = "8081".into();
		let packs = ResourcePacks::new(&config);
		let pack = packs.host_folder(&dir).unwrap();
		assert_eq!(pack.hash.len(), 40);
		assert_eq!(pack.url, format!("http://localhost:8081/{}.zip", pack.hash));
		assert_eq!(packs.host_folder(&dir).unwrap().hash, pack.hash, "the same files give the same zip");
		let zip = packs.hosted(&format!("/{}.zip", pack.hash)).unwrap();
		let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip.to_vec())).unwrap();
		assert!(archive.by_name("assets/test/items/a.json").is_ok());
		assert!(matches!(packs.host_folder(dir.join("assets")), Err(ResourcePackError::NotAPack(_))));
		assert!(matches!(ResourcePacks::new(&ServerConfig::default()).host_folder(&dir), Err(ResourcePackError::NoWebServer)));
		let _ = std::fs::remove_dir_all(dir);
	}
}
