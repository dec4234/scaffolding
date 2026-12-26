//! The backend servers of a lobby and their live status.
//!
//! The plugin pings each server with the server list ping (the same request as the multiplayer
//! screen of the client) on the tokio runtime, and puts the result in the `Servers` resource on
//! the game loop. The menus, NPCs and holograms read the counts from there.

use crate::events::ServerStatusUpdate;
use scaffolding_core::sandstone::network::CraftConnection;
use scaffolding_core::sandstone::network::client::client_handlers::ClientStatusHandler;
use scaffolding_core::sandstone::network::client::client_status_handler::DefaultClientStatusHandler;
use scaffolding_core::{GameContext, ItemStack, TextComponent};
use std::time::{Duration, Instant};

/// The time that a ping can take before the server counts as offline.
pub const PING_TIMEOUT: Duration = Duration::from_secs(3);

/// A server that players can join from the lobby. The player goes there with the Transfer
/// packet, so the server must accept transfers (`accepts_transfers` on Scaffolding and vanilla).
#[derive(Debug, Clone, PartialEq)]
pub struct BackendServer {
	/// The ID that the menus, NPCs and holograms use.
	pub id: String,
	/// The name that players see.
	pub name: String,
	/// The host that the client connects to. It must work from the client, not only from the
	/// lobby.
	pub host: String,
	pub port: u16,
	/// The address that the lobby pings, if it is not `host:port` (for example an address in a
	/// private network).
	pub ping_address: Option<String>,
	/// The item in the server menu. The default is a grass block.
	pub icon: String,
	/// Lines under the name in the server menu.
	pub description: Vec<String>,
}

impl BackendServer {
	pub fn new(id: impl Into<String>, name: impl Into<String>, host: impl Into<String>, port: u16) -> Self {
		Self {
			id: id.into(),
			name: name.into(),
			host: host.into(),
			port,
			ping_address: None,
			icon: "grass_block".to_string(),
			description: Vec::new(),
		}
	}

	/// The item in the server menu, for example `"diamond_sword"`.
	pub fn icon(mut self, item: impl Into<String>) -> Self {
		self.icon = item.into();
		self
	}

	pub fn description<T: Into<String>>(mut self, lines: impl IntoIterator<Item = T>) -> Self {
		self.description = lines.into_iter().map(Into::into).collect();
		self
	}

	/// Ping this address, not `host:port`.
	pub fn ping_address(mut self, address: impl Into<String>) -> Self {
		self.ping_address = Some(address.into());
		self
	}

	/// The address that the lobby pings.
	pub fn address(&self) -> String {
		self.ping_address.clone().unwrap_or_else(|| format!("{}:{}", self.host, self.port))
	}

	pub(crate) fn icon_item(&self) -> Option<ItemStack> {
		ItemStack::of(&self.icon).or_else(|| ItemStack::of("grass_block"))
	}
}

/// The answer of a server to a ping.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerStatus {
	pub online: i32,
	pub max: i32,
	pub motd: TextComponent,
	/// The name of the version, for example "26.3".
	pub version: String,
	/// The time of the ping.
	pub latency: Duration,
}

/// What the lobby knows about a backend server.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ServerState {
	/// No ping is complete yet.
	#[default]
	Unknown,
	Online(Box<ServerStatus>),
	/// The last ping failed.
	Offline,
}

impl ServerState {
	/// The players on the server, if it is online.
	pub fn players(&self) -> Option<i32> {
		match self {
			ServerState::Online(s) => Some(s.online),
			_ => None,
		}
	}

	pub fn is_online(&self) -> bool {
		matches!(self, ServerState::Online(_))
	}

	/// A short text for menus and holograms: "3/20 players", "Offline" or "Pinging...".
	pub fn summary(&self) -> String {
		match self {
			ServerState::Online(s) => format!("{}/{} players", s.online, s.max),
			ServerState::Offline => "Offline".to_string(),
			ServerState::Unknown => "Pinging...".to_string(),
		}
	}
}

/// A backend server with its state.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerEntry {
	pub server: BackendServer,
	pub state: ServerState,
	pinging: bool,
}

/// The resource with the backend servers, in the order of the server menu.
#[derive(Debug, Clone, Default)]
pub struct Servers {
	entries: Vec<ServerEntry>,
}

impl Servers {
	pub fn iter(&self) -> impl Iterator<Item = &ServerEntry> {
		self.entries.iter()
	}

	pub fn get(&self, id: &str) -> Option<&ServerEntry> {
		self.entries.iter().find(|e| e.server.id == id)
	}

	pub fn len(&self) -> usize {
		self.entries.len()
	}

	pub fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	/// Add a server, or replace the server with the same ID (its state stays).
	pub(crate) fn add(&mut self, server: BackendServer) {
		match self.entries.iter_mut().find(|e| e.server.id == server.id) {
			Some(entry) => entry.server = server,
			None => self.entries.push(ServerEntry {
				server,
				state: ServerState::Unknown,
				pinging: false,
			}),
		}
	}
}

/// Add a backend server, or replace the server with the same ID.
pub fn add_server(ctx: &mut GameContext, server: BackendServer) {
	if ctx.resources.get::<Servers>().is_none() {
		ctx.resources.insert(Servers::default());
	}
	if let Some(servers) = ctx.resources.get_mut::<Servers>() {
		servers.add(server);
	}
}

/// Remove a backend server. Returns false if no server has the ID.
pub fn remove_server(ctx: &mut GameContext, id: &str) -> bool {
	let Some(servers) = ctx.resources.get_mut::<Servers>() else { return false };
	let before = servers.entries.len();
	servers.entries.retain(|e| e.server.id != id);
	servers.entries.len() != before
}

/// The backend servers. Empty if no server was added.
pub fn servers(ctx: &GameContext) -> Vec<ServerEntry> {
	ctx.resources.get::<Servers>().map(|s| s.entries.clone()).unwrap_or_default()
}

/// A backend server with its state.
pub fn server<'a>(ctx: &'a GameContext, id: &str) -> Option<&'a ServerEntry> {
	ctx.resources.get::<Servers>()?.get(id)
}

/// The state of a backend server. `Unknown` if no server has the ID.
pub fn server_state(ctx: &GameContext, id: &str) -> ServerState {
	server(ctx, id).map(|e| e.state.clone()).unwrap_or_default()
}

/// The players on all online backend servers.
pub fn total_players(ctx: &GameContext) -> i32 {
	ctx.resources.get::<Servers>().map_or(0, |s| s.entries.iter().filter_map(|e| e.state.players()).sum())
}

/// Set the state of a server, for example from a proxy or a message of the server. Fires
/// `ServerStatusUpdate` if the state changed. Returns false if no server has the ID.
pub fn set_server_state(ctx: &mut GameContext, id: &str, state: ServerState) -> bool {
	let Some(entry) = ctx.resources.get_mut::<Servers>().and_then(|s| s.entries.iter_mut().find(|e| e.server.id == id)) else {
		return false;
	};
	entry.pinging = false;
	if entry.state == state {
		return true;
	}
	let previous = std::mem::replace(&mut entry.state, state.clone());
	ctx.fire(&mut ServerStatusUpdate {
		server: id.to_string(),
		previous,
		state,
	});
	crate::display::refresh_all(ctx);
	true
}

/// Ping each backend server that has no ping in progress. The results come back on the game
/// loop. Needs the tokio runtime of the server.
pub fn refresh(ctx: &mut GameContext) {
	let Some(servers) = ctx.resources.get_mut::<Servers>() else { return };
	let mut pings = Vec::new();
	for entry in servers.entries.iter_mut().filter(|e| !e.pinging) {
		entry.pinging = true;
		pings.push((entry.server.id.clone(), entry.server.address()));
	}
	for (id, address) in pings {
		ctx.scheduler.spawn_async_then(ping(address), move |ctx, result| {
			let state = match result {
				Ok(status) => ServerState::Online(Box::new(status)),
				Err(e) => {
					log::debug!("The ping of the backend server {id} failed: {e}");
					ServerState::Offline
				}
			};
			set_server_state(ctx, &id, state);
		});
	}
}

/// Ping a server with the server list ping. Fails after `PING_TIMEOUT`.
pub async fn ping(address: String) -> Result<ServerStatus, String> {
	let start = Instant::now();
	let result = tokio::time::timeout(PING_TIMEOUT, async {
		let mut connection = CraftConnection::connect(&address).await.map_err(|e| e.to_string())?;
		DefaultClientStatusHandler::handle_status(&mut connection).await.map_err(|e| e.to_string())
	})
	.await;
	let spec = match result {
		Ok(Ok(spec)) => spec,
		Ok(Err(e)) => return Err(e),
		Err(_) => return Err(format!("no answer from {address} in {} s", PING_TIMEOUT.as_secs())),
	};
	Ok(ServerStatus {
		online: spec.players.online,
		max: spec.players.max,
		motd: spec.description,
		version: spec.version.name,
		latency: start.elapsed(),
	})
}
