//! Lobbies: the hub of a server network.
//!
//! A lobby is an instance where players select a game. This crate gives a lobby:
//!
//! - **A server menu** with the backend servers and their live player counts. A click sends the
//!   player to the server with the Transfer packet (`ServerConnect` fires first).
//! - **NPCs** that send the player to a server on a click, with the name and the live player
//!   count of the server above the head (`spawn_server_npc`).
//! - **Holograms** with live text, for example the player count of a server
//!   (`spawn_server_hologram`, `spawn_hologram`).
//! - **Protected hotbar items**: the players cannot drop, move or swap them. A use opens the
//!   server menu, sends the player to a server, teleports to the spawn, or fires
//!   `LobbyItemUse`.
//! - **Protection**: no block changes, no damage, no hunger, and players that fall below the
//!   void level go back to the spawn (`LobbyFall` fires first).
//!
//! The plugin has no gameplay of its own. Add games to a lobby (for example parkour) with the
//! typed events (`LobbyEnter`, `LobbyExit`, `LobbyFall`, `LobbyItemUse`) and your own attachments.
//!
//! The plugin pings each backend server with the server list ping, each
//! `LobbyPlugin::refresh_period` ticks (5 seconds by default), on the tokio runtime.
//!
//! ```ignore
//! let plugin = LobbyPlugin::new()
//!     .server(BackendServer::new("brawl", "Team Brawl", "localhost", 25566).icon("iron_sword"))
//!     .server(BackendServer::new("survival", "Survival", "localhost", 25567).icon("grass_block"));
//! Server::builder(config).plugin(plugin).plugin(MyLobby).build().run().await
//!
//! // In `MyLobby::on_enable`:
//! let lobby = ctx.instances.add(instance);
//! scaffolding::lobby::add_lobby(ctx, lobby, Lobby::new().spawn(Vec3::new(0.5, 65.0, 0.5), 0.0, 0.0).hotbar(HotbarItem::server_menu(0)));
//! scaffolding::lobby::spawn_server_npc(ctx, lobby, PlayerNpc::new("brawl", Vec3::new(4.5, 65.0, 8.5)), "brawl");
//! ```
//!
//! The `scaffolding` crate has it as `scaffolding::lobby` with the `lobby` feature.

pub mod display;
pub mod events;
pub mod servers;
#[cfg(test)]
mod tests;

pub use display::{live_text, remove_live_text, server_text, set_live_name, spawn_hologram, spawn_server_hologram, spawn_server_npc};
pub use servers::{BackendServer, ServerEntry, ServerState, ServerStatus, Servers, add_server, remove_server, server, server_state, servers, set_server_state, total_players};

use crate::events::{LobbyEnter, LobbyExit, LobbyFall, LobbyItemUse, ServerConnect};
use scaffolding_core::entity::EntityRef;
use scaffolding_core::event::{
	BlockBreak, BlockPlace, BlockUse, EntityDamage, InventoryClick, ItemUse, PlayerDropItem, PlayerInteractBlock, PlayerLeave, PlayerPickBlock, PlayerPreJoin, PlayerSwapHands, Priority, ServerTick,
};
use scaffolding_core::inventory::slot;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::NbtTag;
use scaffolding_core::{Cancellable, Event, GameContext, Hand, InstanceId, ItemStack, Menu, PlayerId, Plugin, TextColor, TextComponent, Vec3};
use std::collections::HashMap;

/// The key in the custom data of a hotbar item that holds its action.
pub const ITEM_KEY: &str = "scaffolding:lobby";
/// The default ticks between two pings of the backend servers.
pub const DEFAULT_REFRESH_PERIOD: u64 = 100;
/// The ticks between two uses of hotbar items. A right click on a block can send two packets.
const USE_COOLDOWN: u64 = 4;
/// The ticks between two resets of the food.
const FOOD_PERIOD: u64 = 20;

/// What a hotbar item does when a player uses it (a right click).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotbarAction {
	/// Open the server menu.
	ServerMenu,
	/// Send the player to a backend server.
	Connect(String),
	/// Teleport the player to the spawn of the lobby.
	Spawn,
	/// Fire `LobbyItemUse` with the ID.
	Event(String),
}

impl HotbarAction {
	fn key(&self) -> String {
		match self {
			HotbarAction::ServerMenu => "menu".to_string(),
			HotbarAction::Connect(id) => format!("connect:{id}"),
			HotbarAction::Spawn => "spawn".to_string(),
			HotbarAction::Event(id) => format!("event:{id}"),
		}
	}

	fn from_key(key: &str) -> Option<Self> {
		match key {
			"menu" => Some(HotbarAction::ServerMenu),
			"spawn" => Some(HotbarAction::Spawn),
			_ => {
				if let Some(id) = key.strip_prefix("connect:") {
					Some(HotbarAction::Connect(id.to_string()))
				} else {
					key.strip_prefix("event:").map(|id| HotbarAction::Event(id.to_string()))
				}
			}
		}
	}
}

/// An item that a lobby puts in the hotbar. The players cannot drop, move or swap it.
#[derive(Debug, Clone, PartialEq)]
pub struct HotbarItem {
	/// The hotbar slot, 0 to 8.
	pub slot: u8,
	pub item: ItemStack,
	pub action: HotbarAction,
}

impl HotbarItem {
	/// An item in hotbar slot `slot` (0 to 8). The plugin adds the action to the custom data of
	/// the item.
	pub fn new(slot: u8, item: ItemStack, action: HotbarAction) -> Self {
		Self {
			slot: slot.min(8),
			item: item.with_custom_tag(ITEM_KEY, action.key().as_str()),
			action,
		}
	}

	/// A compass named "Server Selector" that opens the server menu, or `None` if the registry
	/// has no compass.
	pub fn server_menu(slot: u8) -> Option<Self> {
		Some(Self::new(
			slot,
			named_item("compass", "Server Selector", TextColor::Green, "Right-click to select a server")?,
			HotbarAction::ServerMenu,
		))
	}

	/// A red bed named "Back to Spawn" that teleports to the spawn of the lobby.
	pub fn spawn(slot: u8) -> Option<Self> {
		Some(Self::new(
			slot,
			named_item("red_bed", "Back to Spawn", TextColor::Yellow, "Right-click to go to the spawn")?,
			HotbarAction::Spawn,
		))
	}
}

/// A vanilla item with a name and one line of lore, or `None` if `item` is not an item.
fn named_item(item: &str, name: &str, color: TextColor, lore: &str) -> Option<ItemStack> {
	ItemStack::of(item).map(|i| {
		i.with_name(TextComponent::new(name).color(color).italic(false))
			.with_lore([TextComponent::new(lore).color(TextColor::Gray).italic(false)])
	})
}

/// The settings of a lobby instance. Add it with `add_lobby`.
#[derive(Debug, Clone, PartialEq)]
pub struct Lobby {
	/// The position and look direction (yaw, pitch) of the spawn. `None` uses the spawn point of
	/// the instance.
	pub spawn: Option<(Vec3, f32, f32)>,
	/// Players below this Y go back to the spawn (`LobbyFall` fires first). `None` turns it off.
	/// The default is 0.
	pub void_level: Option<f64>,
	/// Cancel block breaks, block placements and block uses. The default is true.
	pub protect_blocks: bool,
	/// Cancel all damage to players. The default is true.
	pub no_damage: bool,
	/// Keep the food full. The default is true.
	pub no_hunger: bool,
	/// Cancel the clicks in the player inventory and the drops, so players keep the hotbar items
	/// where they are. The default is true.
	pub lock_inventory: bool,
	/// Clear the inventory of a player that comes into the lobby. The default is true.
	pub clear_inventory: bool,
	/// The game mode of a player that comes into the lobby. `None` keeps its game mode. The
	/// default is adventure.
	pub game_mode: Option<GameMode>,
	pub hotbar: Vec<HotbarItem>,
}

impl Default for Lobby {
	fn default() -> Self {
		Self {
			spawn: None,
			void_level: Some(0.0),
			protect_blocks: true,
			no_damage: true,
			no_hunger: true,
			lock_inventory: true,
			clear_inventory: true,
			game_mode: Some(GameMode::Adventure),
			hotbar: Vec::new(),
		}
	}
}

impl Lobby {
	/// A lobby with the default settings and no hotbar items.
	pub fn new() -> Self {
		Self::default()
	}

	pub fn spawn(mut self, position: Vec3, yaw: f32, pitch: f32) -> Self {
		self.spawn = Some((position, yaw, pitch));
		self
	}

	pub fn void_level(mut self, y: Option<f64>) -> Self {
		self.void_level = y;
		self
	}

	/// Add a hotbar item. An item in the same slot as another item replaces it. `None` (from
	/// `HotbarItem::server_menu`, for example) adds nothing.
	pub fn hotbar(mut self, item: impl Into<Option<HotbarItem>>) -> Self {
		if let Some(item) = item.into() {
			self.hotbar.retain(|h| h.slot != item.slot);
			self.hotbar.push(item);
		}
		self
	}

	pub fn protect_blocks(mut self, protect: bool) -> Self {
		self.protect_blocks = protect;
		self
	}

	pub fn no_damage(mut self, no_damage: bool) -> Self {
		self.no_damage = no_damage;
		self
	}

	pub fn no_hunger(mut self, no_hunger: bool) -> Self {
		self.no_hunger = no_hunger;
		self
	}

	pub fn lock_inventory(mut self, lock: bool) -> Self {
		self.lock_inventory = lock;
		self
	}

	pub fn clear_inventory(mut self, clear: bool) -> Self {
		self.clear_inventory = clear;
		self
	}

	pub fn game_mode(mut self, mode: Option<GameMode>) -> Self {
		self.game_mode = mode;
		self
	}
}

/// The resource with the lobby instances.
#[derive(Debug, Default)]
pub(crate) struct Lobbies(pub(crate) HashMap<InstanceId, Lobby>);

/// The attachment of a player in a lobby.
#[derive(Debug, Clone)]
pub(crate) struct LobbyPlayer {
	pub(crate) instance: InstanceId,
	pub(crate) last_use: u64,
}

/// Make an instance a lobby, or change its settings. The players in it get the hotbar items at
/// the next tick.
pub fn add_lobby(ctx: &mut GameContext, instance: InstanceId, lobby: Lobby) {
	if ctx.resources.get::<Lobbies>().is_none() {
		ctx.resources.insert(Lobbies::default());
	}
	if let Some(lobbies) = ctx.resources.get_mut::<Lobbies>() {
		lobbies.0.insert(instance, lobby);
	}
	// The players in the instance come in again with the new settings.
	for p in ctx.players.iter_mut().map(|(_, p)| p).filter(|p| p.instance() == instance) {
		p.detach::<LobbyPlayer>();
	}
}

/// Make an instance a normal instance again. Returns false if it was not a lobby.
pub fn remove_lobby(ctx: &mut GameContext, instance: InstanceId) -> bool {
	ctx.resources.get_mut::<Lobbies>().is_some_and(|l| l.0.remove(&instance).is_some())
}

/// The settings of a lobby.
pub fn lobby(ctx: &GameContext, instance: InstanceId) -> Option<&Lobby> {
	ctx.resources.get::<Lobbies>()?.0.get(&instance)
}

/// True if the instance is a lobby.
pub fn is_lobby(ctx: &GameContext, instance: InstanceId) -> bool {
	lobby(ctx, instance).is_some()
}

/// The lobby that a player is in, if it is in one.
pub fn lobby_of(ctx: &GameContext, player: PlayerId) -> Option<InstanceId> {
	let instance = ctx.players.get(player)?.instance();
	is_lobby(ctx, instance).then_some(instance)
}

/// The players in a lobby.
pub fn lobby_players(ctx: &GameContext, instance: InstanceId) -> usize {
	ctx.players.in_instance(instance).count()
}

/// The spawn of a lobby: its `Lobby::spawn`, or the spawn point of the instance.
pub fn lobby_spawn(ctx: &GameContext, instance: InstanceId) -> Option<(Vec3, f32, f32)> {
	if let Some(spawn) = lobby(ctx, instance)?.spawn {
		return Some(spawn);
	}
	let spawn = &ctx.instances.get(instance)?.spawn;
	Some((spawn.position(), spawn.yaw, 0.0))
}

/// Send a player to a lobby, at its spawn. Returns false if the instance is not a lobby.
pub fn send_to_lobby(ctx: &mut GameContext, player: PlayerId, instance: InstanceId) -> bool {
	let Some((position, yaw, pitch)) = lobby_spawn(ctx, instance) else { return false };
	if !ctx.players.contains(player) {
		return false;
	}
	if ctx.players.get(player).is_some_and(|p| p.instance() == instance) {
		teleport_to_spawn(ctx, player);
	} else {
		ctx.transfer_with_rotation(player, instance, position, yaw, pitch);
	}
	true
}

/// Teleport a player in a lobby to the spawn. Returns false if it is not in a lobby.
pub fn teleport_to_spawn(ctx: &mut GameContext, player: PlayerId) -> bool {
	let Some(lobby) = lobby_of(ctx, player) else { return false };
	let Some((position, yaw, pitch)) = lobby_spawn(ctx, lobby) else { return false };
	let Some(p) = ctx.players.get_mut(player) else { return false };
	p.set_velocity(Vec3::new(0.0, 0.0, 0.0));
	p.set_fall_distance(0.0);
	p.teleport(position, yaw, pitch);
	true
}

/// Send a player to a backend server. Fires `ServerConnect`, then sends the Transfer packet if
/// no listener cancelled it. A player gets a message, and no transfer, if the server is offline
/// or unknown. Returns true if the plugin sent the player.
pub fn connect(ctx: &mut GameContext, player: PlayerId, server: &str) -> bool {
	let Some(entry) = servers::server(ctx, server).cloned() else {
		if let Some(p) = ctx.players.get(player) {
			p.send_message(TextComponent::new(format!("There is no server {server}.")).color(TextColor::Red));
		}
		return false;
	};
	if entry.state == ServerState::Offline {
		if let Some(p) = ctx.players.get(player) {
			p.send_message(TextComponent::new(format!("{} is offline. Try again later.", entry.server.name)).color(TextColor::Red));
		}
		return false;
	}
	let mut event = ServerConnect::new(player, entry.server.id.clone(), entry.server.host.clone(), entry.server.port);
	ctx.fire(&mut event);
	if event.is_cancelled() {
		return false;
	}
	ctx.close_menu(player);
	let Some(p) = ctx.players.get(player) else { return false };
	p.send_message(TextComponent::new(format!("Sending you to {}...", entry.server.name)).color(TextColor::Green));
	p.send_to_server(event.host, event.port);
	true
}

/// The item of a server in the server menu: its icon with the name, the description and the
/// live count. The stack size is the player count (at least 1, at most 64).
fn server_menu_item(entry: &ServerEntry) -> Option<ItemStack> {
	let icon = entry.server.icon_item()?;
	let mut lore: Vec<TextComponent> = entry.server.description.iter().map(|d| TextComponent::new(d.as_str()).color(TextColor::Gray).italic(false)).collect();
	let (status, color) = match &entry.state {
		ServerState::Online(_) => (entry.state.summary(), TextColor::Yellow),
		ServerState::Offline => ("Offline".to_string(), TextColor::Red),
		ServerState::Unknown => ("Pinging...".to_string(), TextColor::Gray),
	};
	if !lore.is_empty() {
		lore.push(TextComponent::new(""));
	}
	lore.push(TextComponent::new(status).color(color).italic(false));
	if entry.state != ServerState::Offline {
		lore.push(TextComponent::new("Click to join").color(TextColor::Green).italic(false));
	}
	let count = entry.state.players().unwrap_or(1).clamp(1, 64);
	Some(
		icon.with_name(TextComponent::new(entry.server.name.as_str()).color(TextColor::Aqua).italic(false))
			.with_lore(lore)
			.with_count(count),
	)
}

/// The server menu: one item for each backend server. A click sends the player there.
pub fn server_menu(ctx: &GameContext) -> Menu {
	let entries = servers(ctx);
	let rows = entries.len().div_ceil(7).clamp(1, 4) as u8 + 2;
	let mut menu = Menu::chest(rows, "Select a Server").read_only();
	let mut ids = HashMap::new();
	// The servers in the middle 7 columns, from the second row.
	for (i, entry) in entries.iter().enumerate().take(7 * 4) {
		let slot = 9 * (1 + i / 7) + 1 + i % 7;
		menu.set(slot, server_menu_item(entry));
		ids.insert(slot, entry.server.id.clone());
	}
	menu.on_click(move |ctx, click| {
		if let Some(id) = ids.get(&click.slot) {
			let id = id.clone();
			connect(ctx, click.player, &id);
		}
	})
}

/// Open the server menu for a player. The counts in it are the counts of the last ping.
pub fn open_server_menu(ctx: &mut GameContext, player: PlayerId) {
	let menu = server_menu(ctx);
	ctx.open_menu(player, menu);
}

/// The lobby plugin. See the crate documentation.
#[derive(Debug, Clone)]
pub struct LobbyPlugin {
	servers: Vec<BackendServer>,
	refresh_period: u64,
}

impl Default for LobbyPlugin {
	fn default() -> Self {
		Self {
			servers: Vec::new(),
			refresh_period: DEFAULT_REFRESH_PERIOD,
		}
	}
}

impl LobbyPlugin {
	pub fn new() -> Self {
		Self::default()
	}

	/// Add a backend server. Add more later with `add_server`.
	pub fn server(mut self, server: BackendServer) -> Self {
		self.servers.retain(|s| s.id != server.id);
		self.servers.push(server);
		self
	}

	/// The ticks between two pings of the backend servers. 0 turns the pings off (for tests, or
	/// for a plugin that sets the states with `set_server_state`).
	pub fn refresh_period(mut self, ticks: u64) -> Self {
		self.refresh_period = ticks;
		self
	}
}

impl Plugin for LobbyPlugin {
	fn name(&self) -> &str {
		"lobby"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		if ctx.resources.get::<Lobbies>().is_none() {
			ctx.resources.insert(Lobbies::default());
		}
		for server in &self.servers {
			add_server(ctx, server.clone());
		}
		listen(ctx);
		let period = self.refresh_period;
		ctx.events.listen::<ServerTick>().priority(Priority::HIGH).handle(move |ctx, _| {
			if period > 0 && (ctx.tick == 1 || ctx.tick.is_multiple_of(period)) {
				servers::refresh(ctx);
			}
			tick(ctx);
			if ctx.tick.is_multiple_of(display::TEXT_PERIOD) {
				display::refresh_all(ctx);
			}
		});
	}
}

/// The action of a lobby hotbar item.
fn item_action(item: &ItemStack) -> Option<HotbarAction> {
	match item.custom_tag(ITEM_KEY) {
		Some(NbtTag::String(key)) => HotbarAction::from_key(key),
		_ => None,
	}
}

/// True if the item is a lobby hotbar item.
pub fn is_hotbar_item(item: &ItemStack) -> bool {
	item_action(item).is_some()
}

/// Run the action of a hotbar item that a player used.
fn use_item(ctx: &mut GameContext, player: PlayerId, item: Option<&ItemStack>) -> bool {
	let Some(action) = item.and_then(item_action) else { return false };
	let tick = ctx.tick;
	let Some(state) = ctx.players.get_mut(player).and_then(|p| p.get_mut::<LobbyPlayer>()) else {
		return false;
	};
	if state.last_use != 0 && tick.saturating_sub(state.last_use) < USE_COOLDOWN {
		return true;
	}
	state.last_use = tick.max(1);
	match action {
		HotbarAction::ServerMenu => open_server_menu(ctx, player),
		HotbarAction::Connect(id) => {
			connect(ctx, player, &id);
		}
		HotbarAction::Spawn => {
			teleport_to_spawn(ctx, player);
		}
		HotbarAction::Event(id) => ctx.fire(&mut LobbyItemUse {
			player,
			id,
		}),
	}
	true
}

/// The settings of the lobby that a player is in, if it is in one.
fn settings_of(ctx: &GameContext, player: PlayerId) -> Option<&Lobby> {
	let instance = ctx.players.get(player)?.instance();
	lobby(ctx, instance)
}

fn listen(ctx: &mut GameContext) {
	// HIGHEST: after the plugin that selects the instance. Put a new player at the lobby spawn.
	ctx.events.listen::<PlayerPreJoin>().priority(Priority::HIGHEST).handle(|ctx, e| {
		if let Some(instance) = e.instance
			&& e.position.is_none()
			&& let Some(spawn) = lobby(ctx, instance).and_then(|l| l.spawn)
		{
			e.position = Some(spawn.0);
			e.rotation = Some((spawn.1, spawn.2));
		}
	});

	// LOWEST: the cancel comes before the listeners of other plugins.
	macro_rules! protect_blocks {
		($($event:ty),* $(,)?) => {
			$(ctx.events.listen::<$event>().priority(Priority::LOWEST).handle(|ctx, e| {
				if settings_of(ctx, e.player).is_some_and(|l| l.protect_blocks) {
					e.cancel();
				}
			});)*
		};
	}
	protect_blocks!(BlockBreak, BlockPlace, PlayerPickBlock);

	ctx.events.listen::<BlockUse>().priority(Priority::LOWEST).handle(|ctx, e| {
		if settings_of(ctx, e.player).is_some_and(|l| l.protect_blocks) {
			e.cancel();
		}
	});
	ctx.events.listen::<ItemUse>().priority(Priority::LOWEST).handle(|ctx, e| {
		if e.hand == Hand::Main && settings_of(ctx, e.player).is_some() {
			let item = e.item.clone();
			if use_item(ctx, e.player, Some(&item)) {
				e.cancel();
			}
		}
	});
	ctx.events.listen::<PlayerInteractBlock>().priority(Priority::LOWEST).handle(|ctx, e| {
		let Some(lobby) = settings_of(ctx, e.player) else { return };
		let protect = lobby.protect_blocks;
		let item = e.item.clone();
		if (e.hand == Hand::Main && use_item(ctx, e.player, item.as_ref())) || protect {
			e.cancel();
		}
	});
	ctx.events.listen::<InventoryClick>().priority(Priority::LOWEST).handle(|ctx, e| {
		let Some(lobby) = settings_of(ctx, e.player) else { return };
		// The menus of the lobby are read-only, so their clicks go through.
		if e.menu_slot().is_some() {
			return;
		}
		let protected = e.item.as_ref().is_some_and(is_hotbar_item) || e.cursor.as_ref().is_some_and(is_hotbar_item);
		if lobby.lock_inventory || protected {
			e.cancel();
		}
	});
	ctx.events.listen::<PlayerDropItem>().priority(Priority::LOWEST).handle(|ctx, e| {
		if settings_of(ctx, e.player).is_some_and(|l| l.lock_inventory) || is_hotbar_item(&e.item) {
			e.cancel();
		}
	});
	ctx.events.listen::<PlayerSwapHands>().priority(Priority::LOWEST).handle(|ctx, e| {
		let protected = e.main_hand.as_ref().is_some_and(is_hotbar_item) || e.off_hand.as_ref().is_some_and(is_hotbar_item);
		if protected || settings_of(ctx, e.player).is_some_and(|l| l.lock_inventory) {
			e.cancel();
		}
	});
	ctx.events.listen::<EntityDamage>().priority(Priority::LOWEST).handle(|ctx, e| {
		if let EntityRef::Player(player) = e.target
			&& settings_of(ctx, player).is_some_and(|l| l.no_damage)
		{
			e.cancel();
		}
	});
	ctx.events.listen::<PlayerLeave>().priority(Priority::LOWEST).handle(|_, e| {
		e.player.detach::<LobbyPlayer>();
	});
}

/// Find the players that came into or left a lobby, keep the food full, and return the players
/// that fall.
fn tick(ctx: &mut GameContext) {
	let Some(lobbies) = ctx.resources.get::<Lobbies>() else { return };
	if lobbies.0.is_empty() && ctx.players.values().all(|p| p.get::<LobbyPlayer>().is_none()) {
		return;
	}
	let mut exits = Vec::new();
	let mut enters = Vec::new();
	let mut falls = Vec::new();
	let mut by_lobby: HashMap<InstanceId, Vec<PlayerId>> = HashMap::new();
	for p in ctx.players.values() {
		let instance = p.instance();
		let state = p.get::<LobbyPlayer>().map(|s| s.instance);
		let current = lobbies.0.get(&instance);
		if let Some(old) = state
			&& (old != instance || current.is_none())
		{
			exits.push((p.id, old));
		}
		let Some(lobby) = current else { continue };
		if state != Some(instance) {
			enters.push((p.id, instance));
		}
		if lobby.void_level.is_some_and(|y| p.position.y < y) && !p.is_dead() {
			falls.push((p.id, instance));
		}
		by_lobby.entry(instance).or_default().push(p.id);
	}
	for (player, instance) in exits {
		exit(ctx, player, instance);
	}
	for (player, instance) in enters {
		enter(ctx, player, instance);
	}
	for (player, instance) in falls {
		let mut event = LobbyFall::new(player, instance);
		ctx.fire(&mut event);
		if !event.is_cancelled() {
			teleport_to_spawn(ctx, player);
		}
	}
	let feed = ctx.tick.is_multiple_of(FOOD_PERIOD);
	for (instance, players) in by_lobby {
		if feed && lobby(ctx, instance).is_some_and(|l| l.no_hunger) {
			for &player in &players {
				if let Some(p) = ctx.players.get_mut(player) {
					if p.food() < 20 {
						p.set_food(20);
					}
					if p.saturation() < 5.0 {
						p.set_saturation(5.0);
					}
				}
			}
		}
	}
}

/// Give a player that came into a lobby the hotbar items and the lobby state.
fn enter(ctx: &mut GameContext, player: PlayerId, instance: InstanceId) {
	let Some(lobby) = lobby(ctx, instance).cloned() else { return };
	let Some(p) = ctx.players.get_mut(player) else { return };
	let inventory = p.inventory_mut();
	if lobby.clear_inventory {
		inventory.clear();
		inventory.set_cursor(None);
	}
	for item in &lobby.hotbar {
		inventory.set(slot::hotbar(item.slot), item.item.clone());
	}
	if let Some(mode) = lobby.game_mode
		&& p.game_mode != mode
	{
		p.set_game_mode(mode);
	}
	if lobby.no_hunger {
		p.set_food(20);
		p.set_saturation(5.0);
	}
	p.set_fall_distance(0.0);
	p.attach(LobbyPlayer {
		instance,
		last_use: 0,
	});
	ctx.fire(&mut LobbyEnter {
		player,
		instance,
	});
}

/// Take the hotbar items away from a player that left a lobby.
fn exit(ctx: &mut GameContext, player: PlayerId, instance: InstanceId) {
	let Some(p) = ctx.players.get_mut(player) else { return };
	p.detach::<LobbyPlayer>();
	let inventory = p.inventory_mut();
	let slots: Vec<usize> = inventory.iter().filter(|(_, item)| is_hotbar_item(item)).map(|(slot, _)| slot).collect();
	for slot in slots {
		inventory.set(slot, None);
	}
	if inventory.cursor().is_some_and(is_hotbar_item) {
		inventory.set_cursor(None);
	}
	ctx.fire(&mut LobbyExit {
		player,
		instance,
	});
}
