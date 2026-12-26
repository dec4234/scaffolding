//! Minigame spectators, like the spectators of skywars and bedwars servers.
//!
//! A spectator is not in the vanilla spectator mode. It is an adventure mode player that can
//! fly, that the other players do not see, and that cannot change the world. The hotbar has
//! control items:
//!
//! | Slot | Item | Action |
//! |---|---|---|
//! | 1 | Teleporter (compass) | A menu with the targets. A click teleports to the target. |
//! | 5 | Spectator Settings (comparator) | The flight speed, auto follow, and the other spectators. |
//! | 9 | Return to Lobby (red bed) | Fires `SpectatorLeave`. |
//!
//! Add more control items with `SpectatorPlugin::control` (for example "Play Again"). A use of
//! one fires `SpectatorItemUse`.
//!
//! ```ignore
//! Server::builder(config).plugin(SpectatorPlugin::new().control(SpectatorControl::new(7, play_again, "play_again")))
//!
//! // In a game, when a player dies:
//! scaffolding::spectator::start(ctx, player)?;
//! // When the game ends:
//! scaffolding::spectator::stop(ctx, player)?;
//! ```
//!
//! While a player spectates:
//! - The players that do not spectate do not see it. Spectators see each other, unless they
//!   select "Hide spectators" in the settings.
//! - It takes no damage, mobs do not target it, and it cannot break, place or use blocks,
//!   attack or use entities, drop, pick up or move items, or swap hands.
//! - Its items, game mode, flight, food and player list name are saved. `stop` (and a leave)
//!   gives them back.
//!
//! The targets of the teleporter are the players in the same instance that do not spectate.
//! A game can select other targets with `set_target_provider`, for example only the players
//! that are alive, or entities that only the client knows (the actor of a replay).
//!
//! The `scaffolding` crate has it as `scaffolding::spectator` with the `spectator` feature.

use scaffolding_core::entity::EntityRef;
use scaffolding_core::event::{
	BlockBreak, BlockPlace, BlockUse, EntityDamage, InventoryClick, ItemUse, MobTargetChange, PlayerAttackEntity, PlayerDropItem, PlayerInteractBlock, PlayerInteractEntity, PlayerLeave, PlayerPickBlock, PlayerPickupItem,
	PlayerSwapHands, Priority, ServerTick, TargetReason,
};
use scaffolding_core::inventory::slot;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::NbtTag;
use scaffolding_core::{Cancellable, Event, GameContext, Hand, ItemStack, Menu, Player, PlayerId, Plugin, TextColor, TextComponent, Vec3};
use std::collections::HashSet;
use std::fmt::{Display, Formatter};

/// The key in the custom data of a control item that holds its ID.
pub const CONTROL_KEY: &str = "scaffolding:spectator";
/// The ID of the teleporter control item.
pub const TELEPORTER: &str = "teleporter";
/// The ID of the settings control item.
pub const SETTINGS: &str = "settings";
/// The ID of the "Return to Lobby" control item.
pub const LEAVE: &str = "leave";

/// The names of the flight speeds in the settings, for `SpectatorConfig::flight_speeds`.
const SPEED_NAMES: [&str; 5] = ["No Speed", "Speed I", "Speed II", "Speed III", "Speed IV"];
/// The items of the flight speeds in the settings.
const SPEED_ITEMS: [&str; 5] = ["leather_boots", "chainmail_boots", "iron_boots", "golden_boots", "diamond_boots"];
/// The ticks between two uses of control items. A right click on a block can send two packets.
const USE_COOLDOWN: u64 = 4;
/// The ticks between two updates of the action bar and of auto follow.
const FOLLOW_PERIOD: u64 = 10;

/// Why `start` or `stop` did nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpectatorError {
	/// The player is not online.
	NotOnline,
	/// The player spectates already (`start`).
	AlreadySpectating,
	/// The player does not spectate (`stop`).
	NotSpectating,
}

impl Display for SpectatorError {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		f.write_str(match self {
			SpectatorError::NotOnline => "the player is not online",
			SpectatorError::AlreadySpectating => "the player spectates already",
			SpectatorError::NotSpectating => "the player does not spectate",
		})
	}
}

impl std::error::Error for SpectatorError {}

impl From<SpectatorError> for scaffolding_core::CommandError {
	fn from(e: SpectatorError) -> Self {
		e.to_string().into()
	}
}

/// A control item of the plugin: a hotbar slot, an item and an ID. A use of it fires
/// `SpectatorItemUse` with the ID.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectatorControl {
	/// The hotbar slot, 0 to 8.
	pub slot: u8,
	pub id: String,
	pub item: ItemStack,
}

impl SpectatorControl {
	/// A control item in hotbar slot `slot` (0 to 8). The plugin adds the ID to the custom data
	/// of the item.
	pub fn new(slot: u8, item: ItemStack, id: impl Into<String>) -> Self {
		let id = id.into();
		Self {
			slot: slot.min(8),
			item: item.with_custom_tag(CONTROL_KEY, id.as_str()),
			id,
		}
	}
}

/// The settings of the plugin. It is also a resource, so other plugins can change it while the
/// server runs. A change has effect on the next `start`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectatorConfig {
	/// The flight speed multipliers that the settings show, slowest first. At most 5. The first
	/// one is the speed at the start. The default is 1, 1.5, 2, 2.5 and 3.
	pub flight_speeds: Vec<f32>,
	/// Auto follow teleports the spectator to its target when the target is farther than this, in
	/// blocks. The default is 12.
	pub follow_distance: f64,
	/// Auto follow is on at the start. The default is false.
	pub follow_by_default: bool,
	/// The control items, with the teleporter, the settings and "Return to Lobby".
	pub controls: Vec<SpectatorControl>,
}

impl Default for SpectatorConfig {
	fn default() -> Self {
		let controls = [
			(0, "compass", "Teleporter", TextColor::Green, "Right-click to spectate players", TELEPORTER),
			(4, "comparator", "Spectator Settings", TextColor::Aqua, "Right-click to change your settings", SETTINGS),
			(8, "red_bed", "Return to Lobby", TextColor::Red, "Right-click to leave", LEAVE),
		];
		Self {
			flight_speeds: vec![1.0, 1.5, 2.0, 2.5, 3.0],
			follow_distance: 12.0,
			follow_by_default: false,
			controls: controls.into_iter().filter_map(|(slot, item, name, color, lore, id)| Some(SpectatorControl::new(slot, named_item(item, name, color, lore)?, id))).collect(),
		}
	}
}

/// A vanilla item with a name and one line of lore, or `None` if `item` is not an item.
fn named_item(item: &str, name: &str, color: TextColor, lore: &str) -> Option<ItemStack> {
	ItemStack::of(item).map(|i| i.with_name(TextComponent::new(name).color(color).italic(false)).with_lore([TextComponent::new(lore).color(TextColor::Gray).italic(false)]))
}

impl SpectatorConfig {
	fn speed(&self, level: usize) -> f32 {
		self.flight_speeds.get(level).or(self.flight_speeds.first()).copied().unwrap_or(1.0)
	}
}

/// What a teleporter target is: a player, or a thing that the game names.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TargetKey {
	Player(PlayerId),
	/// A target of the game, for example an entity that only the client knows.
	Custom(String),
}

/// A target that the teleporter shows.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectatorTarget {
	pub key: TargetKey,
	pub name: String,
	/// The position of the feet, in the instance of the spectator.
	pub position: Vec3,
	pub yaw: f32,
	pub pitch: f32,
	/// Lines under the name in the teleporter, for example the health.
	pub details: Vec<String>,
	/// The item in the teleporter. `None` shows a player head.
	pub icon: Option<ItemStack>,
}

impl SpectatorTarget {
	pub fn new(key: TargetKey, name: impl Into<String>, position: Vec3) -> Self {
		Self {
			key,
			name: name.into(),
			position,
			yaw: 0.0,
			pitch: 0.0,
			details: Vec::new(),
			icon: None,
		}
	}

	/// A player target with its health.
	pub fn player(player: &Player) -> Self {
		let health = player.health();
		Self {
			yaw: player.yaw,
			pitch: player.pitch,
			details: vec![format!("Health: {:.0}/{:.0}", health.current(), health.max())],
			..Self::new(TargetKey::Player(player.id), player.name.clone(), player.position)
		}
	}

	pub fn with_rotation(mut self, yaw: f32, pitch: f32) -> Self {
		self.yaw = yaw;
		self.pitch = pitch;
		self
	}

	pub fn with_details<T: Into<String>>(mut self, details: impl IntoIterator<Item = T>) -> Self {
		self.details = details.into_iter().map(Into::into).collect();
		self
	}

	pub fn with_icon(mut self, icon: ItemStack) -> Self {
		self.icon = Some(icon);
		self
	}

	fn menu_item(&self) -> Option<ItemStack> {
		let icon = self.icon.clone().or_else(|| ItemStack::of("player_head"))?;
		let mut lore: Vec<TextComponent> = self.details.iter().map(|d| TextComponent::new(d.as_str()).color(TextColor::Gray).italic(false)).collect();
		lore.push(TextComponent::new("Click to spectate").color(TextColor::Yellow).italic(false));
		Some(icon.with_name(TextComponent::new(self.name.as_str()).color(TextColor::Green).italic(false)).with_lore(lore))
	}
}

/// The targets of the teleporter for a spectator. See `set_target_provider`.
pub type TargetProvider = Box<dyn Fn(&GameContext, PlayerId) -> Vec<SpectatorTarget> + Send>;

/// The resource that holds the target provider.
struct Targets(TargetProvider);

/// The state that a spectator had before `start`.
#[derive(Debug)]
struct Saved {
	game_mode: GameMode,
	previous_game_mode: Option<GameMode>,
	items: Vec<(usize, ItemStack)>,
	cursor: Option<ItemStack>,
	held_slot: u8,
	allow_flight: bool,
	flying: bool,
	flight_speed: f32,
	food: i32,
	saturation: f32,
	list_name: Option<TextComponent>,
}

impl Saved {
	fn of(p: &Player) -> Self {
		Self {
			game_mode: p.game_mode,
			previous_game_mode: p.previous_game_mode,
			items: p.inventory().iter().map(|(slot, item)| (slot, item.clone())).collect(),
			cursor: p.inventory().cursor().cloned(),
			held_slot: p.held_slot(),
			allow_flight: p.allows_flight(),
			flying: p.is_flying(),
			flight_speed: p.flight_speed_multiplier(),
			food: p.food(),
			saturation: p.saturation(),
			list_name: p.list_name().cloned(),
		}
	}

	fn restore(self, p: &mut Player) {
		let inventory = p.inventory_mut();
		inventory.clear();
		for (slot, item) in self.items {
			inventory.set(slot, item);
		}
		inventory.set_cursor(self.cursor);
		p.set_held_slot(self.held_slot);
		p.set_game_mode(self.game_mode);
		p.previous_game_mode = self.previous_game_mode;
		p.set_allow_flight(self.allow_flight);
		// The speed was valid when it was saved.
		let _ = p.set_flight_speed_multiplier(self.flight_speed);
		p.set_flying(self.flying);
		p.set_food(self.food);
		p.set_saturation(self.saturation);
		p.set_list_name(self.list_name);
	}
}

/// The attachment of a player that spectates. Read it with `spectator`.
#[derive(Debug)]
pub struct Spectator {
	saved: Option<Saved>,
	/// The index in `SpectatorConfig::flight_speeds`.
	speed: usize,
	follow: bool,
	show_spectators: bool,
	target: Option<TargetKey>,
	last_use: u64,
}

impl Spectator {
	/// The index of the flight speed in `SpectatorConfig::flight_speeds`.
	pub fn speed_level(&self) -> usize {
		self.speed
	}

	/// True if auto follow is on.
	pub fn follows(&self) -> bool {
		self.follow
	}

	/// True if the spectator sees the other spectators.
	pub fn shows_spectators(&self) -> bool {
		self.show_spectators
	}

	/// The last target of the teleporter, if it is still there.
	pub fn target(&self) -> Option<&TargetKey> {
		self.target.as_ref()
	}
}

/// A player started to spectate (`start`). The hotbar has the control items.
#[derive(Debug, Clone, Copy)]
pub struct SpectatorStart {
	pub player: PlayerId,
}

impl Event for SpectatorStart {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}
}

/// A player stopped spectating (`stop`). It has its items, game mode and flight again.
#[derive(Debug, Clone, Copy)]
pub struct SpectatorStop {
	pub player: PlayerId,
}

impl Event for SpectatorStop {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}
}

/// A spectator used "Return to Lobby". If no listener cancels the event, the plugin calls
/// `stop`. A game that moves the player cancels it and calls `stop` itself.
#[derive(Debug, Clone, Copy)]
pub struct SpectatorLeave {
	pub player: PlayerId,
	cancelled: bool,
}

impl Event for SpectatorLeave {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}

	fn is_cancelled(&self) -> bool {
		self.cancelled
	}
}

impl Cancellable for SpectatorLeave {
	fn set_cancelled(&mut self, cancelled: bool) {
		self.cancelled = cancelled;
	}
}

/// A spectator used a control item of `SpectatorPlugin::control`.
#[derive(Debug, Clone)]
pub struct SpectatorItemUse {
	pub player: PlayerId,
	/// The ID of the control item.
	pub id: String,
}

impl Event for SpectatorItemUse {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}
}

/// The pairs (viewer, spectator) that the plugin hid, so that it shows only those again.
#[derive(Default)]
struct Hidden(HashSet<(PlayerId, PlayerId)>);

/// Spectators with hotbar control items. See the crate documentation.
#[derive(Debug, Clone, Default)]
pub struct SpectatorPlugin {
	pub config: SpectatorConfig,
}

impl SpectatorPlugin {
	/// The plugin with the default settings: the teleporter, the settings and "Return to Lobby".
	pub fn new() -> Self {
		Self::default()
	}

	pub fn with_config(config: SpectatorConfig) -> Self {
		Self {
			config,
		}
	}

	/// Add a control item. An item in the same slot as another control item replaces it.
	pub fn control(mut self, control: SpectatorControl) -> Self {
		self.config.controls.retain(|c| c.slot != control.slot);
		self.config.controls.push(control);
		self
	}

	/// The flight speed multipliers of the settings (at most 5, slowest first).
	pub fn flight_speeds(mut self, speeds: impl IntoIterator<Item = f32>) -> Self {
		self.config.flight_speeds = speeds.into_iter().filter(|s| s.is_finite() && *s >= 0.0).take(SPEED_NAMES.len()).collect();
		self
	}

	/// Auto follow is on at the start.
	pub fn follow_by_default(mut self, follow: bool) -> Self {
		self.config.follow_by_default = follow;
		self
	}
}

impl Plugin for SpectatorPlugin {
	fn name(&self) -> &str {
		"spectator"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		ctx.resources.insert(self.config.clone());
		ctx.resources.insert(Hidden::default());
		if ctx.resources.get::<Targets>().is_none() {
			ctx.resources.insert(Targets(Box::new(player_targets)));
		}
		listen(ctx);
		ctx.events.listen::<ServerTick>().priority(Priority::HIGH).handle(|ctx, _| {
			sync_visibility(ctx);
			if ctx.tick.is_multiple_of(FOLLOW_PERIOD) {
				follow(ctx);
			}
		});
	}
}

/// True if the player spectates.
pub fn is_spectating(ctx: &GameContext, player: PlayerId) -> bool {
	ctx.players.get(player).is_some_and(|p| p.get::<Spectator>().is_some())
}

/// The spectator state of a player, if it spectates.
pub fn spectator(ctx: &GameContext, player: PlayerId) -> Option<&Spectator> {
	ctx.players.get(player)?.get::<Spectator>()
}

/// All players that spectate.
pub fn spectators(ctx: &GameContext) -> Vec<PlayerId> {
	ctx.players.values().filter(|p| p.get::<Spectator>().is_some()).map(|p| p.id).collect()
}

/// Make a player a spectator: save its state, give it the control items, and let it fly.
pub fn start(ctx: &mut GameContext, player: PlayerId) -> Result<(), SpectatorError> {
	if is_spectating(ctx, player) {
		return Err(SpectatorError::AlreadySpectating);
	}
	if !ctx.players.contains(player) {
		return Err(SpectatorError::NotOnline);
	}
	ctx.close_menu(player);
	let config = ctx.resources.get::<SpectatorConfig>().cloned().unwrap_or_default();
	let p = ctx.players.get_mut(player).ok_or(SpectatorError::NotOnline)?;
	let saved = Saved::of(p);
	let inventory = p.inventory_mut();
	inventory.clear();
	for control in &config.controls {
		inventory.set(slot::hotbar(control.slot), control.item.clone());
	}
	p.set_held_slot(0);
	p.set_game_mode(GameMode::Adventure);
	p.set_allow_flight(true);
	p.set_flying(true);
	let _ = p.set_flight_speed_multiplier(config.speed(0));
	p.set_food(20);
	p.set_list_name(Some(TextComponent::new(p.name.as_str()).color(TextColor::Gray).italic(true)));
	p.attach(Spectator {
		saved: Some(saved),
		speed: 0,
		follow: config.follow_by_default,
		show_spectators: true,
		target: None,
		last_use: 0,
	});
	p.send_message(TextComponent::new("You are now a spectator.").color(TextColor::Gray));
	ctx.fire(&mut SpectatorStart {
		player,
	});
	Ok(())
}

/// Stop spectating: the player gets its items, game mode, flight and player list name again.
/// The other players see it again at the next tick.
pub fn stop(ctx: &mut GameContext, player: PlayerId) -> Result<(), SpectatorError> {
	if !is_spectating(ctx, player) {
		return Err(SpectatorError::NotSpectating);
	}
	ctx.close_menu(player);
	let p = ctx.players.get_mut(player).ok_or(SpectatorError::NotOnline)?;
	if let Some(saved) = p.detach::<Spectator>().and_then(|s| s.saved) {
		saved.restore(p);
	}
	ctx.fire(&mut SpectatorStop {
		player,
	});
	Ok(())
}

/// Select the targets of the teleporter. The provider gets the spectator. The default provider
/// is `player_targets`.
pub fn set_target_provider(ctx: &mut GameContext, provider: impl Fn(&GameContext, PlayerId) -> Vec<SpectatorTarget> + Send + 'static) {
	ctx.resources.insert(Targets(Box::new(provider)));
}

/// The players in the instance of the spectator that do not spectate and are alive.
pub fn player_targets(ctx: &GameContext, viewer: PlayerId) -> Vec<SpectatorTarget> {
	let Some(instance) = ctx.players.get(viewer).map(Player::instance) else { return Vec::new() };
	ctx.players.in_instance(instance).filter(|p| p.id != viewer && p.get::<Spectator>().is_none() && !p.is_dead()).map(SpectatorTarget::player).collect()
}

/// The targets of the teleporter for a spectator.
pub fn targets(ctx: &GameContext, viewer: PlayerId) -> Vec<SpectatorTarget> {
	match ctx.resources.get::<Targets>() {
		Some(targets) => (targets.0)(ctx, viewer),
		None => player_targets(ctx, viewer),
	}
}

/// Teleport a spectator to a target of the teleporter, and make it the target of the action bar
/// and of auto follow. Returns false if the target is not there.
pub fn teleport_to(ctx: &mut GameContext, viewer: PlayerId, key: &TargetKey) -> bool {
	let Some(target) = targets(ctx, viewer).into_iter().find(|t| t.key == *key) else { return false };
	let Some(p) = ctx.players.get_mut(viewer) else { return false };
	let Some(spectator) = p.get_mut::<Spectator>() else { return false };
	spectator.target = Some(target.key);
	p.teleport(target.position, target.yaw, target.pitch);
	p.send_message(TextComponent::new(format!("Teleported to {}", target.name)).color(TextColor::Gray));
	true
}

/// Open the teleporter menu of a spectator.
pub fn open_teleporter(ctx: &mut GameContext, viewer: PlayerId) {
	let targets = targets(ctx, viewer);
	if targets.is_empty() {
		if let Some(p) = ctx.players.get(viewer) {
			p.send_message(TextComponent::new("There is no one to spectate.").color(TextColor::Red));
		}
		return;
	}
	let rows = targets.len().div_ceil(9).clamp(1, 6) as u8;
	let mut menu = Menu::chest(rows, "Teleporter").read_only();
	let mut keys = Vec::new();
	for (i, target) in targets.iter().take(menu.size()).enumerate() {
		menu.set(i, target.menu_item());
		keys.push(target.key.clone());
	}
	let menu = menu.on_click(move |ctx, click| {
		let Some(key) = keys.get(click.slot) else { return };
		ctx.close_menu(click.player);
		if !teleport_to(ctx, click.player, key)
			&& let Some(p) = ctx.players.get(click.player)
		{
			p.send_message(TextComponent::new("That target is gone.").color(TextColor::Red));
		}
	});
	ctx.open_menu(viewer, menu);
}

/// The slots of the settings menu.
const SPEED_SLOTS: usize = 11;
const FOLLOW_SLOT: usize = 29;
const SHOW_SLOT: usize = 33;

/// Open the settings menu of a spectator.
pub fn open_settings(ctx: &mut GameContext, viewer: PlayerId) {
	let speeds = ctx.resources.get::<SpectatorConfig>().map(|c| c.flight_speeds.len()).unwrap_or(1).min(SPEED_NAMES.len());
	let Some(spectator) = spectator(ctx, viewer) else { return };
	let (speed, follow, show) = (spectator.speed, spectator.follow, spectator.show_spectators);
	let mut menu = Menu::chest(4, "Spectator Settings").read_only();
	let named = named_item;
	for level in 0..speeds {
		let selected = level == speed;
		let lore = if selected {
			"Selected"
		} else {
			"Click to select"
		};
		let item = named(SPEED_ITEMS[level], SPEED_NAMES[level], TextColor::Aqua, lore).map(|i| i.with_glint(selected));
		menu.set(SPEED_SLOTS + level, item);
	}
	let (item, name, lore) = if follow {
		("lead", "Auto Follow: On", "Teleport to your target when it goes far")
	} else {
		("string", "Auto Follow: Off", "Teleport to your target when it goes far")
	};
	menu.set(FOLLOW_SLOT, named(item, name, if follow { TextColor::Green } else { TextColor::Red }, lore));
	let (item, name) = if show {
		("ender_eye", "Spectators: Shown")
	} else {
		("ender_pearl", "Spectators: Hidden")
	};
	menu.set(SHOW_SLOT, named(item, name, if show { TextColor::Green } else { TextColor::Red }, "Click to change"));
	let menu = menu.on_click(move |ctx, click| {
		let player = click.player;
		let slot = click.slot;
		let speed_count = ctx.resources.get::<SpectatorConfig>().map(|c| c.flight_speeds.len().min(SPEED_NAMES.len())).unwrap_or(1);
		let multiplier = |level: usize, ctx: &GameContext| ctx.resources.get::<SpectatorConfig>().map_or(1.0, |c| c.speed(level));
		let changed = if (SPEED_SLOTS..SPEED_SLOTS + speed_count).contains(&slot) {
			let level = slot - SPEED_SLOTS;
			let speed = multiplier(level, ctx);
			change(ctx, player, |p, s| {
				s.speed = level;
				let _ = p.set_flight_speed_multiplier(speed);
			})
		} else if slot == FOLLOW_SLOT {
			change(ctx, player, |_, s| s.follow = !s.follow)
		} else if slot == SHOW_SLOT {
			change(ctx, player, |_, s| s.show_spectators = !s.show_spectators)
		} else {
			false
		};
		if changed {
			// Open the menu again after this click, with the new values.
			ctx.scheduler.run_later(1, move |ctx| {
				if is_spectating(ctx, player) {
					open_settings(ctx, player);
				}
			});
		}
	});
	ctx.open_menu(viewer, menu);
}

/// Change the spectator state of a player. Returns false if it does not spectate.
fn change(ctx: &mut GameContext, player: PlayerId, f: impl FnOnce(&mut Player, &mut Spectator)) -> bool {
	let Some(p) = ctx.players.get_mut(player) else { return false };
	let Some(mut spectator) = p.detach::<Spectator>() else { return false };
	f(p, &mut spectator);
	p.attach(spectator);
	true
}

/// The ID of the control item in a stack.
fn control_id(item: &ItemStack) -> Option<&str> {
	match item.custom_tag(CONTROL_KEY) {
		Some(NbtTag::String(id)) => Some(id.as_str()),
		_ => None,
	}
}

/// Run the action of a control item that a spectator used.
fn use_control(ctx: &mut GameContext, player: PlayerId, item: Option<&ItemStack>) {
	let Some(id) = item.and_then(control_id).map(str::to_string) else { return };
	let tick = ctx.tick;
	let Some(spectator) = ctx.players.get_mut(player).and_then(|p| p.get_mut::<Spectator>()) else { return };
	if spectator.last_use != 0 && tick.saturating_sub(spectator.last_use) < USE_COOLDOWN {
		return;
	}
	spectator.last_use = tick.max(1);
	match id.as_str() {
		TELEPORTER => open_teleporter(ctx, player),
		SETTINGS => open_settings(ctx, player),
		LEAVE => {
			let mut leave = SpectatorLeave {
				player,
				cancelled: false,
			};
			ctx.fire(&mut leave);
			if !leave.cancelled {
				let _ = stop(ctx, player);
			}
		}
		_ => ctx.fire(&mut SpectatorItemUse {
			player,
			id,
		}),
	}
}

/// True if the event is of a player that spectates.
fn spectates(ctx: &GameContext, player: PlayerId) -> bool {
	is_spectating(ctx, player)
}

/// Cancel the events of spectators that change the world, and use the control items.
fn listen(ctx: &mut GameContext) {
	// LOWEST: the cancel comes before the listeners of other plugins.
	macro_rules! deny {
		($($event:ty),* $(,)?) => {
			$(ctx.events.listen::<$event>().priority(Priority::LOWEST).handle(|ctx, e| {
				if spectates(ctx, e.player) {
					e.cancel();
				}
			});)*
		};
	}
	deny!(BlockBreak, BlockPlace, BlockUse, PlayerAttackEntity, PlayerDropItem, PlayerSwapHands, PlayerPickupItem, PlayerPickBlock);

	ctx.events.listen::<ItemUse>().priority(Priority::LOWEST).handle(|ctx, e| {
		if spectates(ctx, e.player) {
			e.cancel();
			if e.hand == Hand::Main {
				let item = e.item.clone();
				use_control(ctx, e.player, Some(&item));
			}
		}
	});
	ctx.events.listen::<PlayerInteractBlock>().priority(Priority::LOWEST).handle(|ctx, e| {
		if spectates(ctx, e.player) {
			e.cancel();
			if e.hand == Hand::Main {
				let item = e.item.clone();
				use_control(ctx, e.player, item.as_ref());
			}
		}
	});
	ctx.events.listen::<PlayerInteractEntity>().priority(Priority::LOWEST).handle(|ctx, e| {
		if spectates(ctx, e.player) {
			e.cancel();
			if e.hand == Hand::Main {
				let item = ctx.players.get(e.player).and_then(|p| p.item_in_hand(Hand::Main)).cloned();
				use_control(ctx, e.player, item.as_ref());
			}
		}
	});
	// The clicks on the slots of the menus of the plugin go through: the menus are read-only.
	ctx.events.listen::<InventoryClick>().priority(Priority::LOWEST).handle(|ctx, e| {
		if spectates(ctx, e.player) && e.menu_slot().is_none() {
			e.cancel();
		}
	});
	ctx.events.listen::<EntityDamage>().priority(Priority::LOWEST).handle(|ctx, e| {
		if let EntityRef::Player(player) = e.target
			&& spectates(ctx, player)
		{
			e.cancel();
		}
	});
	ctx.events.listen::<MobTargetChange>().priority(Priority::LOWEST).handle(|ctx, e| {
		if e.reason != TargetReason::TargetLost
			&& let Some(EntityRef::Player(player)) = e.target
			&& spectates(ctx, player)
		{
			e.cancel();
		}
	});
	// LOWEST: give the state back before other plugins save the player.
	ctx.events.listen::<PlayerLeave>().priority(Priority::LOWEST).handle(|ctx, e| {
		if let Some(saved) = e.player.detach::<Spectator>().and_then(|s| s.saved) {
			saved.restore(&mut e.player);
		}
		let id = e.player.id;
		if let Some(hidden) = ctx.resources.get_mut::<Hidden>() {
			hidden.0.retain(|(viewer, target)| *viewer != id && *target != id);
		}
	});
}

/// Hide each spectator from the players that do not spectate, and from the spectators that hide
/// spectators. Show the players that the plugin hid and that must be seen now.
fn sync_visibility(ctx: &mut GameContext) {
	let spectators: Vec<(PlayerId, bool)> = ctx.players.values().filter_map(|p| p.get::<Spectator>().map(|s| (p.id, s.show_spectators))).collect();
	let Some(mut hidden) = ctx.resources.remove::<Hidden>() else { return };
	if spectators.is_empty() && hidden.0.is_empty() {
		ctx.resources.insert(hidden);
		return;
	}
	let mut wanted = HashSet::new();
	for viewer in ctx.players.values() {
		let sees_spectators = spectators.iter().find(|(id, _)| *id == viewer.id).is_some_and(|(_, show)| *show);
		if sees_spectators {
			continue;
		}
		for (target, _) in &spectators {
			if *target != viewer.id {
				wanted.insert((viewer.id, *target));
			}
		}
	}
	for &(viewer, target) in wanted.difference(&hidden.0) {
		if let Some(p) = ctx.players.get_mut(viewer) {
			p.hide(EntityRef::Player(target));
		}
	}
	for &(viewer, target) in hidden.0.difference(&wanted) {
		if let Some(p) = ctx.players.get_mut(viewer) {
			p.show(EntityRef::Player(target));
		}
	}
	hidden.0 = wanted;
	ctx.resources.insert(hidden);
}

/// Show the target in the action bar, and teleport the spectators with auto follow to their
/// targets.
fn follow(ctx: &mut GameContext) {
	let follow_distance = ctx.resources.get::<SpectatorConfig>().map_or(12.0, |c| c.follow_distance);
	let watching: Vec<(PlayerId, TargetKey, bool)> = ctx.players.values().filter_map(|p| p.get::<Spectator>().and_then(|s| s.target.clone().map(|t| (p.id, t, s.follow)))).collect();
	for (viewer, key, follows) in watching {
		let target = targets(ctx, viewer).into_iter().find(|t| t.key == key);
		let Some(p) = ctx.players.get_mut(viewer) else { continue };
		let Some(target) = target else {
			if let Some(s) = p.get_mut::<Spectator>() {
				s.target = None;
			}
			p.send_action_bar(TextComponent::new("Your target is gone").color(TextColor::Red));
			continue;
		};
		let away = distance(target.position, p.position);
		if follows && away > follow_distance {
			let (position, yaw, pitch) = behind(&target);
			p.teleport(position, yaw, pitch);
		}
		p.send_action_bar(TextComponent::new(format!("Target: {} ({away:.1} m)", target.name)).color(TextColor::Green));
	}
}

fn distance(a: Vec3, b: Vec3) -> f64 {
	((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

/// A place 4 blocks behind and 2 blocks above a target, that looks at it.
fn behind(target: &SpectatorTarget) -> (Vec3, f32, f32) {
	let yaw = target.yaw.to_radians() as f64;
	// The yaw 0 looks to +Z, and 90 looks to -X.
	let forward = Vec3::new(-yaw.sin(), 0.0, yaw.cos());
	let position = Vec3::new(target.position.x - forward.x * 4.0, target.position.y + 2.0, target.position.z - forward.z * 4.0);
	(position, target.yaw, 20.0)
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::Instance;
	use scaffolding_core::instance::dimension::DimensionType;
	use scaffolding_core::instance::generator::VoidGenerator;
	use scaffolding_core::testing;

	fn setup() -> (GameContext, PlayerId, PlayerId) {
		let mut ctx = testing::context();
		SpectatorPlugin::new().on_enable(&mut ctx);
		let instance = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, VoidGenerator));
		let (alice, _) = testing::add_player(&mut ctx, "Alice", instance, Vec3::new(0.0, 64.0, 0.0), GameMode::Survival);
		let (bob, _) = testing::add_player(&mut ctx, "Bob", instance, Vec3::new(20.0, 64.0, 0.0), GameMode::Survival);
		(ctx, alice, bob)
	}

	#[test]
	fn start_gives_controls_and_flight() {
		let (mut ctx, alice, _) = setup();
		let sword = ItemStack::of("diamond_sword").unwrap();
		ctx.players.get_mut(alice).unwrap().inventory_mut().set(slot::hotbar(2), sword.clone());
		start(&mut ctx, alice).unwrap();
		assert_eq!(start(&mut ctx, alice), Err(SpectatorError::AlreadySpectating));
		let p = ctx.players.get(alice).unwrap();
		assert_eq!(p.game_mode, GameMode::Adventure);
		assert!(p.can_fly() && p.is_flying());
		assert_eq!(p.inventory().get(slot::hotbar(0)).and_then(control_id), Some(TELEPORTER));
		assert_eq!(p.inventory().get(slot::hotbar(8)).and_then(control_id), Some(LEAVE));
		assert!(p.inventory().get(slot::hotbar(2)).is_none());

		stop(&mut ctx, alice).unwrap();
		let p = ctx.players.get(alice).unwrap();
		assert_eq!(p.game_mode, GameMode::Survival);
		assert!(!p.can_fly() && !p.is_flying());
		assert_eq!(p.inventory().get(slot::hotbar(2)), Some(&sword));
		assert!(p.inventory().get(slot::hotbar(0)).is_none());
		assert_eq!(stop(&mut ctx, alice), Err(SpectatorError::NotSpectating));
	}

	#[test]
	fn spectators_are_hidden_from_players() {
		let (mut ctx, alice, bob) = setup();
		start(&mut ctx, alice).unwrap();
		testing::tick(&mut ctx);
		assert!(ctx.players.get(bob).unwrap().is_hidden(EntityRef::Player(alice)));
		assert!(!ctx.players.get(alice).unwrap().is_hidden(EntityRef::Player(bob)));
		stop(&mut ctx, alice).unwrap();
		testing::tick(&mut ctx);
		assert!(!ctx.players.get(bob).unwrap().is_hidden(EntityRef::Player(alice)));
	}

	#[test]
	fn teleporter_targets_players_that_play() {
		let (mut ctx, alice, bob) = setup();
		start(&mut ctx, alice).unwrap();
		let keys: Vec<_> = targets(&ctx, alice).into_iter().map(|t| t.key).collect();
		assert_eq!(keys, vec![TargetKey::Player(bob)]);
		assert!(targets(&ctx, bob).is_empty(), "spectators are not targets");
		assert!(teleport_to(&mut ctx, alice, &TargetKey::Player(bob)));
		let p = ctx.players.get(alice).unwrap();
		assert_eq!(p.position, Vec3::new(20.0, 64.0, 0.0));
		assert_eq!(p.get::<Spectator>().unwrap().target(), Some(&TargetKey::Player(bob)));
	}

	#[test]
	fn custom_targets() {
		let (mut ctx, alice, _) = setup();
		set_target_provider(&mut ctx, |_, _| vec![SpectatorTarget::new(TargetKey::Custom("actor".into()), "Actor", Vec3::new(5.0, 70.0, 5.0))]);
		start(&mut ctx, alice).unwrap();
		assert!(teleport_to(&mut ctx, alice, &TargetKey::Custom("actor".into())));
		assert!(!teleport_to(&mut ctx, alice, &TargetKey::Custom("other".into())));
		assert_eq!(ctx.players.get(alice).unwrap().position, Vec3::new(5.0, 70.0, 5.0));
	}

	#[test]
	fn leave_item_stops_spectating() {
		let (mut ctx, alice, _) = setup();
		start(&mut ctx, alice).unwrap();
		ctx.tick = 100;
		let bed = ctx.players.get(alice).unwrap().inventory().get(slot::hotbar(8)).cloned();
		use_control(&mut ctx, alice, bed.as_ref());
		assert!(!is_spectating(&ctx, alice));
	}

	#[test]
	fn behind_looks_at_target() {
		let target = SpectatorTarget::new(TargetKey::Custom("a".into()), "A", Vec3::new(0.0, 0.0, 0.0));
		let (position, _, _) = behind(&target);
		assert!((position.z + 4.0).abs() < 1e-9 && position.x.abs() < 1e-9 && position.y == 2.0);
	}
}
