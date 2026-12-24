//! Inventory packets from clients, menus, item use, item drops and the inventory sync pass.

use crate::entity::{DroppedItem, EquipmentSlot, ItemLifetime};
use crate::event::{Event, InventoryClick, ItemCraft, ItemUse, PlayerDropItem, PlayerSwapHands};
use crate::game::GameContext;
use crate::inventory::click::{ClickStep, DragState, MenuWindow, PlayerWindow, apply};
use crate::inventory::{CraftingLogic, Crafter};
use std::sync::Arc;
use crate::inventory::sync::{Remote, window_items};
use crate::inventory::{ClickType, Menu, MenuClick, shrink, slot};
use crate::item::ItemStack;
use crate::player::gamemode::GameMode;
use crate::player::{Hand, PlayerId};
use sandstone::protocol::game::player::inventory::slotdata::SlotData;
use sandstone::protocol::packets::packet_parts::player::UseItemHand;
use sandstone::protocol::packets::{ClickContainerPacket, CloseContainerPacket, OpenScreenPacket, Packet, SetContainerPropertyPacket};
use sandstone::protocol_types::datatypes::var_types::VarInt;

/// The equipment slots that other players see on a player.
const PLAYER_EQUIPMENT: [EquipmentSlot; 6] = [
	EquipmentSlot::MainHand,
	EquipmentSlot::OffHand,
	EquipmentSlot::Head,
	EquipmentSlot::Chest,
	EquipmentSlot::Legs,
	EquipmentSlot::Feet,
];

/// True if a click can change the items of a menu with `menu_size` slots.
fn touches_menu(click: &ClickType, slot: Option<usize>, menu_size: Option<usize>) -> bool {
	let Some(size) = menu_size else { return false };
	slot.is_some_and(|s| s < size)
		|| matches!(click, ClickType::ShiftLeft | ClickType::ShiftRight | ClickType::DoubleClick)
		|| matches!(click, ClickType::Drag(_, slots) if slots.iter().any(|s| *s < size))
}

/// Send the properties of a menu that the viewer does not have (Set Container Property).
fn send_properties(window_id: u8, connection: &crate::network::ConnectionHandle, menu: &mut Menu) {
	let values = menu.properties().to_vec();
	for (i, value) in values.into_iter().enumerate() {
		if menu.sent_properties.get(i).copied().flatten() == Some(value) {
			continue;
		}
		let Ok(index) = i16::try_from(i) else { continue };
		connection.send(Packet::SetContainerProperty(SetContainerPropertyPacket::new(VarInt(window_id as i32), index, value)));
		if let Some(sent) = menu.sent_properties.get_mut(i) {
			*sent = Some(value);
		}
	}
}

pub(crate) fn to_hand(hand: UseItemHand) -> Hand {
	match hand {
		UseItemHand::MainHand => Hand::Main,
		UseItemHand::OffHand => Hand::Off,
	}
}

impl GameContext {
	/// Set the recipes of the crafting grids: the 2x2 grid of the player inventory and the
	/// crafting tables of `Menu::crafting_table`. Without a crafter the result slots stay empty.
	pub fn set_crafter(&mut self, crafter: Arc<dyn Crafter>) {
		self.crafter = Some(crafter);
	}

	/// The recipes of the crafting grids, if a plugin set them.
	pub fn crafter(&self) -> Option<Arc<dyn Crafter>> {
		self.crafter.clone()
	}

	/// Open a menu for a player. A menu that the player has open closes first (its close
	/// handler runs). A shared menu (`Menu::shared`) gets the items of an open menu with the same
	/// share key.
	pub fn open_menu(&mut self, player: PlayerId, mut menu: Menu) {
		self.close_menu_inner(player, false);
		if let Some(share) = menu.share()
			&& let Some(items) = self
				.players
				.iter()
				.filter(|(id, _)| *id != player)
				.find_map(|(_, p)| p.menu.as_ref().filter(|m| m.share() == Some(share) && m.size() == menu.size()))
				.map(|m| m.items().to_vec())
		{
			*menu.items_mut() = items;
		}
		let Some(p) = self.players.get_mut(player) else { return };
		let window_id = p.window.next_menu_id();
		if let crate::inventory::MenuKind::Horse { columns, entity } = menu.kind() {
			let network_id = self.entities.get(entity).map_or(0, |e| e.network_id());
			let Some(p) = self.players.get_mut(player) else { return };
			p.connection.send(Packet::OpenHorseScreen(sandstone::protocol::packets::OpenHorseScreenPacket::new(
				VarInt(window_id as i32),
				VarInt(columns.min(5) as i32),
				network_id,
			)));
		} else {
			p.connection
				.send(OpenScreenPacket::new(VarInt(window_id as i32), VarInt(menu.kind().protocol_id()), menu.title().clone()));
		}
		let Some(p) = self.players.get_mut(player) else { return };
		p.window.switch(window_id, menu.size() + 36);
		p.window.send_full(&p.connection, &p.inventory, Some(&menu));
		menu.sent_properties.iter_mut().for_each(|s| *s = None);
		send_properties(p.window.window_id, &p.connection, &mut menu);
		p.inventory.changed = false;
		menu.changed = false;
		p.menu = Some(menu);
	}

	/// Close the menu of a player. Its close handler runs. The item on the cursor goes back into
	/// the inventory.
	pub fn close_menu(&mut self, player: PlayerId) {
		self.close_menu_inner(player, true);
	}

	fn close_menu_inner(&mut self, id: PlayerId, send: bool) {
		let Some(player) = self.players.get_mut(id) else { return };
		let Some(mut menu) = player.menu.take() else { return };
		if send {
			player.connection.send(Packet::CloseContainer(CloseContainerPacket::new(VarInt(player.window.window_id as i32))));
		}
		player.window.switch(0, slot::COUNT);
		self.return_cursor(id);
		if let Some(handler) = menu.on_close.take() {
			handler(self, id, &mut menu);
		}
	}

	/// Put the cursor item back into the inventory. Items that do not fit are dropped.
	fn return_cursor(&mut self, id: PlayerId) {
		let Some(player) = self.players.get_mut(id) else { return };
		let Some(cursor) = player.inventory.set_cursor(None) else { return };
		let rest = player.inventory.add_item(cursor);
		self.drop_or_keep_on_cursor(id, rest.into_iter().collect());
	}

	/// Fire `PlayerDropItem` for each item. The items of cancelled events go back onto the
	/// cursor (or into the inventory).
	fn drop_or_keep_on_cursor(&mut self, id: PlayerId, items: Vec<ItemStack>) {
		for item in self.fire_drops(id, items) {
			let Some(player) = self.players.get_mut(id) else { return };
			if player.inventory.cursor().is_none() {
				player.inventory.set_cursor(item);
			} else if let Some(rest) = player.inventory.add_item(item) {
				log::warn!("{} had no room for {rest:?}, so it is lost", player.name);
			}
		}
	}

	/// Fire `PlayerDropItem` for each item, and throw an item entity for each event that no
	/// listener cancels. Returns the items of the cancelled events.
	fn fire_drops(&mut self, id: PlayerId, items: Vec<ItemStack>) -> Vec<ItemStack> {
		let Some(instance) = self.players.get(id).map(|p| p.instance()) else { return items };
		let lifetime = self.instances.get(instance).map_or(ItemLifetime::VANILLA, |i| i.item_lifetime);
		let mut cancelled = Vec::new();
		for item in items {
			let mut event = PlayerDropItem::new(id, instance, item, lifetime);
			self.fire(&mut event);
			if event.is_cancelled() {
				cancelled.push(event.item);
			} else if event.item.count() > 0 {
				let dropped = DroppedItem::new(event.item).with_pickup_delay(event.pickup_delay).with_lifetime(event.lifetime);
				self.throw_from(id, dropped);
			}
		}
		cancelled
	}

	/// The client closed a window (the player inventory or a menu).
	pub(crate) fn handle_close_window(&mut self, id: PlayerId, window_id: i32) {
		let Some(player) = self.players.get_mut(id) else { return };
		if window_id != player.window.window_id as i32 {
			return;
		}
		player.window.drag = None;
		if player.menu.is_some() {
			self.close_menu_inner(id, false);
		} else {
			// Like vanilla, the items of the crafting grid go back into the inventory.
			let rest = player.inventory.return_items(slot::CRAFT_GRID);
			self.drop_or_keep_on_cursor(id, rest);
			self.return_cursor(id);
		}
	}

	/// Close the menu and put the cursor and crafting items back before a player leaves.
	pub(crate) fn inventory_before_leave(&mut self, id: PlayerId) {
		self.close_menu_inner(id, false);
		if let Some(player) = self.players.get_mut(id) {
			let rest = player.inventory.return_items(slot::CRAFT_GRID);
			self.drop_or_keep_on_cursor(id, rest);
			self.return_cursor(id);
		}
	}

	/// A Click Container packet.
	pub(crate) fn handle_click(&mut self, id: PlayerId, p: ClickContainerPacket) {
		let Some(player) = self.players.get_mut(id) else { return };
		let window_id = p.window_id.0;
		// A click in a window that is already closed (the packets crossed).
		if window_id != player.window.window_id as i32 {
			return;
		}
		if player.game_mode == GameMode::Spectator {
			player.resync_window();
			return;
		}
		let creative = player.game_mode == GameMode::Creative;
		let menu_size = player.menu.as_ref().map(Menu::size);
		let size = menu_size.map_or(slot::COUNT, |s| s + 36);
		let window = &mut player.window;
		let mut resync = false;
		let click = match ClickStep::parse(p.mode, p.button, p.slot, size) {
			None => {
				window.drag = None;
				resync = true;
				None
			}
			Some(ClickStep::DragStart(kind)) => {
				window.drag = Some(DragState {
					kind,
					slots: Vec::new(),
				});
				None
			}
			Some(ClickStep::DragAdd(kind, slot)) => {
				if let Some(drag) = window.drag.as_mut().filter(|d| d.kind == kind && !d.slots.contains(&slot)) {
					drag.slots.push(slot);
				}
				None
			}
			Some(ClickStep::DragEnd(kind)) => window.drag.take().filter(|d| d.kind == kind).map(|d| (ClickType::Drag(kind, d.slots), None)),
			Some(ClickStep::Click(click, slot)) => {
				window.drag = None;
				Some((click, slot))
			}
		};

		if let Some((click, slot)) = click
			&& self.do_click(id, window_id, click, slot, creative)
		{
			resync = true;
		}

		let Some(player) = self.players.get_mut(id) else { return };
		// A handler closed the window or opened another one. That window has its own sync.
		if window_id != player.window.window_id as i32 {
			return;
		}
		for changed in p.changed_slots.slice() {
			if let Some(remote) = usize::try_from(changed.slot).ok().and_then(|s| player.window.remote.get_mut(s)) {
				*remote = Remote::Hashed(changed.slot_data.clone());
			}
		}
		player.window.remote_cursor = Remote::Hashed(p.carried_item);
		self.spread_shared_items(id);
		let Some(player) = self.players.get_mut(id) else { return };
		if resync || p.state_id.0 != player.window.state_id {
			player.window.send_full(&player.connection, &player.inventory, player.menu.as_ref());
		} else {
			player.window.send_changes(&player.connection, &player.inventory, player.menu.as_ref());
		}
		player.inventory.changed = false;
		if let Some(menu) = player.menu.as_mut() {
			menu.changed = false;
		}
	}

	/// Fire the events of a click and do it. Returns true if the click was cancelled.
	fn do_click(&mut self, id: PlayerId, window_id: i32, click: ClickType, slot: Option<usize>, creative: bool) -> bool {
		let Some(player) = self.players.get(id) else { return true };
		let menu_size = player.menu.as_ref().map(Menu::size);
		let item = slot.and_then(|s| window_items(&player.inventory, player.menu.as_ref()).get(s).copied().flatten().cloned());
		let cursor = player.inventory.cursor().cloned();
		let mut event = InventoryClick::new(id, player.instance(), menu_size, slot, click.clone(), item.clone(), cursor.clone());
		self.fire(&mut event);
		if event.is_cancelled() {
			return true;
		}

		let mut cancelled = false;
		if let Some(menu_slot) = event.menu_slot() {
			let handler = self.players.get_mut(id).and_then(|p| p.menu.as_mut()).and_then(|m| m.on_click.take());
			if let Some(mut handler) = handler {
				let mut menu_click = MenuClick::new(id, menu_slot, click.clone(), item, cursor);
				handler(self, &mut menu_click);
				cancelled = menu_click.is_cancelled();
				if let Some(player) = self.players.get_mut(id)
					&& player.window.window_id as i32 == window_id
					&& let Some(menu) = player.menu.as_mut()
					&& menu.on_click.is_none()
				{
					menu.on_click = Some(handler);
				}
			}
		}

		let Some(player) = self.players.get_mut(id) else { return true };
		if player.window.window_id as i32 != window_id {
			return true;
		}
		if player.menu.as_ref().is_some_and(Menu::is_read_only) && touches_menu(&click, slot, menu_size) {
			cancelled = true;
		}
		if cancelled {
			return true;
		}

		let may_drop = matches!(
			click,
			ClickType::Drop | ClickType::DropAll | ClickType::LeftOutside | ClickType::RightOutside | ClickType::HotbarSwap(_) | ClickType::OffHandSwap
		);
		let snapshot = may_drop.then(|| (player.inventory.clone(), player.menu.as_ref().map(|m| m.items().to_vec())));
		let before = player.menu.as_ref().filter(|m| m.on_change.is_some()).map(|m| m.items().to_vec());
		let crafting = self.crafter.clone().map(|c| CraftingLogic::new(c, 2));
		let (dropped, crafted, taken) = match player.menu.as_mut() {
			Some(menu) => {
				let (items, logic) = menu.parts_mut();
				let mut w = MenuWindow::new(items, &mut player.inventory, logic);
				let dropped = apply(&mut w, &click, slot, creative);
				w.update();
				let out = (dropped, std::mem::take(&mut w.crafted), std::mem::take(&mut w.taken));
				menu.sync_logic_properties();
				out
			}
			None => {
				let mut w = PlayerWindow::new(&mut player.inventory, crafting);
				let dropped = apply(&mut w, &click, slot, creative);
				w.update_result();
				(dropped, std::mem::take(&mut w.crafted), Vec::new())
			}
		};
		if !dropped.is_empty() && !self.fire_drops(id, dropped).is_empty() {
			// A listener cancelled a drop: undo the whole click.
			if let Some(player) = self.players.get_mut(id)
				&& let Some((inventory, menu_items)) = snapshot
			{
				player.inventory = inventory;
				if let (Some(menu), Some(items)) = (player.menu.as_mut(), menu_items) {
					*menu.items_mut() = items;
				}
			}
			return true;
		}
		self.after_menu_change(id, window_id, crafted, taken, before);
		false
	}

	/// Fire the events and handlers of a click or a button: `ItemCraft` for each result that the
	/// player took, the take handler of the menu, and its change handler if the items changed.
	fn after_menu_change(&mut self, id: PlayerId, window_id: i32, crafted: Vec<ItemStack>, taken: Vec<(usize, ItemStack)>, before: Option<Vec<Option<ItemStack>>>) {
		let Some(player) = self.players.get(id) else { return };
		let instance = player.instance();
		let menu = player.menu.as_ref().map(Menu::kind);
		for item in crafted {
			self.fire(&mut ItemCraft {
				player: id,
				instance,
				menu,
				item,
			});
		}
		let still_open = |ctx: &GameContext| ctx.players.get(id).is_some_and(|p| p.window.window_id as i32 == window_id && p.menu.is_some());
		if !taken.is_empty()
			&& still_open(self)
			&& let Some(mut handler) = self.players.get_mut(id).and_then(|p| p.menu.as_mut()).and_then(|m| m.on_take.take())
		{
			for (slot, item) in taken {
				handler(self, id, slot, item);
			}
			if still_open(self)
				&& let Some(menu) = self.players.get_mut(id).and_then(|p| p.menu.as_mut())
				&& menu.on_take.is_none()
			{
				menu.on_take = Some(handler);
			}
		}
		let Some(before) = before else { return };
		if !still_open(self) {
			return;
		}
		let Some(menu) = self.players.get_mut(id).and_then(|p| p.menu.as_mut()) else { return };
		if menu.items() == before.as_slice() {
			return;
		}
		let Some(mut handler) = menu.on_change.take() else { return };
		// The handler gets the menu out of the player, and the menu goes back after it.
		let Some(mut menu) = self.players.get_mut(id).and_then(|p| p.menu.take()) else { return };
		handler(self, id, &mut menu);
		if menu.on_change.is_none() {
			menu.on_change = Some(handler);
		}
		if let Some(p) = self.players.get_mut(id)
			&& p.menu.is_none()
			&& p.window.window_id as i32 == window_id
		{
			p.menu = Some(menu);
		}
	}

	/// The window ID of the menu that a player has open, for packets of the menu (for example
	/// Merchant Offers), or `None` if no menu is open.
	pub fn menu_window_id(&self, player: PlayerId) -> Option<i32> {
		let p = self.players.get(player)?;
		p.menu.as_ref().map(|_| p.window.window_id as i32)
	}

	/// Select Trade: a click on an offer of a merchant window goes to the menu logic as a button.
	pub(crate) fn handle_select_trade(&mut self, id: PlayerId, offer: i32) {
		let Some(window_id) = self.menu_window_id(id) else { return };
		if self.players.get(id).and_then(|p| p.menu.as_ref()).is_some_and(|m| m.kind() == crate::inventory::MenuKind::Merchant) {
			self.handle_click_button(id, window_id, offer);
		}
	}

	/// A Click Container Button packet (a stonecutter recipe, an enchantment): the button of the
	/// logic of the open menu, then the button handler of the menu (`Menu::on_button`).
	pub(crate) fn handle_click_button(&mut self, id: PlayerId, window_id: i32, button: i32) {
		let Some(player) = self.players.get_mut(id) else { return };
		if window_id != player.window.window_id as i32 || player.game_mode == GameMode::Spectator {
			return;
		}
		let Ok(button) = u32::try_from(button) else { return };
		let Some(menu) = player.menu.as_mut() else { return };
		let before = menu.on_change.is_some().then(|| menu.items().to_vec());
		let (items, logic) = menu.parts_mut();
		let Some(logic) = logic else { return };
		if !logic.button(items, button) {
			return;
		}
		logic.update(items);
		menu.sync_logic_properties();
		if menu.on_button.is_some()
			&& let Some(mut menu) = self.players.get_mut(id).and_then(|p| p.menu.take())
		{
			// The handler gets the menu out of the player, and the menu goes back after it.
			if let Some(mut handler) = menu.on_button.take() {
				handler(self, id, button, &mut menu);
				if menu.on_button.is_none() {
					menu.on_button = Some(handler);
				}
			}
			menu.update_logic();
			match self.players.get_mut(id) {
				Some(p) if p.menu.is_none() && p.window.window_id as i32 == window_id => p.menu = Some(menu),
				_ => return,
			}
		}
		self.after_menu_change(id, window_id, Vec::new(), Vec::new(), before);
	}

	/// A creative mode client set a slot of its inventory (slot -1 drops the item).
	pub(crate) fn handle_creative_slot(&mut self, id: PlayerId, slot: i16, data: &SlotData) {
		let Some(player) = self.players.get_mut(id) else { return };
		// Like vanilla, only a creative mode client can set the items of its inventory.
		if player.game_mode != GameMode::Creative {
			return;
		}
		let item = ItemStack::from_slot(data);
		if slot == -1 {
			if let Some(item) = item {
				self.fire_drops(id, vec![item]);
			}
			return;
		}
		let Some(slot) = usize::try_from(slot).ok().filter(|s| (1..slot::COUNT).contains(s)) else {
			return;
		};
		if item.as_ref().is_some_and(|i| i.count() > i.max_stack_size()) {
			player.resync_slot(slot);
			return;
		}
		player.inventory.set(slot, item.clone());
		if crate::inventory::slot::CRAFT_GRID.contains(&slot)
			&& let Some(crafter) = self.crafter.clone()
		{
			PlayerWindow::new(&mut player.inventory, Some(CraftingLogic::new(crafter, 2))).update_result();
		}
		// The client has the item already.
		let window_slot = match player.menu.as_ref() {
			Some(menu) => crate::inventory::click::menu_window_slot(menu.size(), slot),
			None => Some(slot),
		};
		if let Some(remote) = window_slot.and_then(|s| player.window.remote.get_mut(s)) {
			*remote = Remote::Known(item);
		}
	}

	/// A Use Item packet: a right click on the air, or on a block that did not use the click.
	///
	/// Like vanilla `handleUseItem`, the player takes the rotation in the packet first, so an
	/// item that looks along the view of the player (a bucket, a projectile) uses the rotation
	/// that the client had at the click. This fires no `PlayerMove`.
	pub(crate) fn handle_use_item(&mut self, id: PlayerId, hand: UseItemHand, sequence: i32, yaw: f32, pitch: f32) {
		let Some(player) = self.players.get_mut(id) else { return };
		player.ack_block_change(sequence);
		if player.game_mode == GameMode::Spectator {
			return;
		}
		if yaw.is_finite() && pitch.is_finite() && player.pending_teleport.is_none() {
			player.yaw = yaw % 360.0;
			player.pitch = pitch.clamp(-90.0, 90.0);
		}
		let hand = to_hand(hand);
		let Some(item) = player.item_in_hand(hand).cloned() else { return };
		let mut event = ItemUse::new(id, player.instance(), hand, item);
		self.fire(&mut event);
		if event.is_cancelled()
			&& let Some(player) = self.players.get_mut(id)
		{
			let slot = player.hand_slot(hand);
			player.resync_slot(slot);
		}
	}

	/// Start an item use with the item in `hand` (eat, drink, draw a bow, block with a shield).
	/// The core only keeps the state (`Player::active_hand`, `Player::item_use_start`) and shows
	/// it to the viewers (the hand state metadata). A plugin decides what the use does and when it
	/// ends. Returns false if the player is dead, is a spectator, or has no item in the hand.
	///
	/// The use stops when the player releases the use key (`PlayerReleaseItem`), changes the held
	/// slot, swaps the hands or dies, or when a plugin calls `stop_using_item`.
	pub fn start_using_item(&mut self, player: PlayerId, hand: Hand) -> bool {
		let tick = self.tick;
		let Some(p) = self.players.get_mut(player) else { return false };
		if p.is_dead() || p.game_mode == GameMode::Spectator || p.item_in_hand(hand).is_none() {
			return false;
		}
		p.set_using_item(Some((hand, tick)));
		true
	}

	/// Stop the item use of a player. Fires no event.
	pub fn stop_using_item(&mut self, player: PlayerId) {
		if let Some(p) = self.players.get_mut(player).filter(|p| p.is_using_item()) {
			p.set_using_item(None);
		}
	}

	/// The player released the use key: fire `PlayerReleaseItem` and stop the use.
	pub(crate) fn release_item(&mut self, id: PlayerId) {
		let Some(p) = self.players.get(id) else { return };
		let Some((hand, start)) = p.using_item else { return };
		let mut event = crate::event::PlayerReleaseItem {
			player: id,
			instance: p.instance(),
			hand,
			item: p.item_in_hand(hand).cloned(),
			ticks_used: self.tick.saturating_sub(start),
		};
		self.fire(&mut event);
		self.stop_using_item(id);
	}

	/// The drop key outside a window: drop one item or the whole stack of the held slot.
	pub(crate) fn handle_drop_key(&mut self, id: PlayerId, all: bool) {
		let Some(player) = self.players.get_mut(id) else { return };
		if player.game_mode == GameMode::Spectator {
			return;
		}
		let slot = player.hand_slot(Hand::Main);
		let Some(stack) = player.inventory.get(slot).cloned() else { return };
		let n = if all {
			stack.count()
		} else {
			1
		};
		player.inventory.set(slot, shrink(stack.clone(), n));
		if !self.fire_drops(id, vec![stack.copy_with_count(n)]).is_empty()
			&& let Some(player) = self.players.get_mut(id)
		{
			player.inventory.set(slot, stack);
			player.resync_slot(slot);
		}
	}

	/// The swap-hands key: fire `PlayerSwapHands`, then swap the held item and the off hand item.
	pub(crate) fn handle_swap_hands(&mut self, id: PlayerId) {
		let Some(player) = self.players.get(id) else { return };
		if player.game_mode == GameMode::Spectator {
			return;
		}
		let main = player.hand_slot(Hand::Main);
		let mut event = PlayerSwapHands::new(id, player.instance(), player.inventory.off_hand().cloned(), player.inventory.get(main).cloned());
		self.fire(&mut event);
		let Some(player) = self.players.get_mut(id) else { return };
		// A listener can change the held slot, so read it again.
		let main = player.hand_slot(Hand::Main);
		if event.is_cancelled() {
			player.resync_slot(main);
			player.resync_slot(slot::OFF_HAND);
			return;
		}
		player.set_using_item(None);
		player.inventory.set(main, event.main_hand);
		player.inventory.set(slot::OFF_HAND, event.off_hand);
	}

	/// Remove one item from the hand after a block place, except in creative mode.
	pub(crate) fn use_one_item(&mut self, id: PlayerId, hand: Hand) {
		let Some(player) = self.players.get_mut(id) else { return };
		if player.game_mode == GameMode::Creative {
			return;
		}
		let slot = player.hand_slot(hand);
		if let Some(stack) = player.inventory.take(slot) {
			player.inventory.set(slot, shrink(stack, 1));
		}
	}

	/// Give the items of the menu of a player to the other open menus with the same share key,
	/// if the items changed since the last sync.
	fn spread_shared_items(&mut self, from: PlayerId) {
		let Some(menu) = self.players.get(from).and_then(|p| p.menu.as_ref()) else { return };
		let Some(share) = menu.share().filter(|_| menu.changed) else { return };
		let items = menu.items().to_vec();
		for (id, player) in self.players.iter_mut() {
			if id != from
				&& let Some(other) = player.menu.as_mut()
				&& other.share() == Some(share)
				&& other.size() == items.len()
				&& other.items() != items.as_slice()
			{
				other.items_mut().clone_from(&items);
			}
		}
	}

	/// The end-of-tick pass: the shared menus, the equipment that other players see, and the
	/// changed slots.
	pub(crate) fn sync_inventories(&mut self) {
		let changed: Vec<PlayerId> = self
			.players
			.iter()
			.filter(|(_, p)| p.menu.as_ref().is_some_and(|m| m.changed && m.share().is_some()))
			.map(|(id, _)| id)
			.collect();
		for id in changed {
			self.spread_shared_items(id);
		}
		for (_, player) in self.players.iter_mut() {
			if player.inventory.equipment_changed {
				player.inventory.equipment_changed = false;
				for slot in PLAYER_EQUIPMENT {
					let item = player.inventory.equipment(slot).cloned();
					player.tracked.equipment.set(slot, item);
				}
			}
			let menu_changed = player.menu.as_ref().is_some_and(|m| m.changed);
			if player.window.needs_full {
				player.window.send_full(&player.connection, &player.inventory, player.menu.as_ref());
			} else if player.inventory.changed || menu_changed {
				player.window.send_changes(&player.connection, &player.inventory, player.menu.as_ref());
			}
			player.inventory.changed = false;
			if let Some(menu) = player.menu.as_mut() {
				menu.changed = false;
				send_properties(player.window.window_id, &player.connection, menu);
			}
		}
	}
}

#[cfg(test)]
mod tests;
