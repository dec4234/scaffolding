//! Menus: custom inventory windows for kits, shops and selectors.

use crate::game::GameContext;
use crate::inventory::ClickType;
use crate::inventory::logic::{Crafter, CraftingLogic, MenuLogic};
use std::sync::Arc;
use crate::item::ItemStack;
use crate::player::PlayerId;
use crate::text::TextComponent;

/// The type of window that a menu shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKind {
	/// A chest window with 1 to 6 rows of 9 slots.
	Chest(u8),
	/// A 3x3 window (dispenser and dropper).
	Dispenser,
	/// A window with 5 slots in one row.
	Hopper,
	/// A crafting table: slot 0 is the result and slots 1 to 9 are the 3x3 grid.
	Crafting,
	/// A furnace: slot 0 is the input, 1 the fuel and 2 the output. The properties are the fuel
	/// time left, the fuel time of the last fuel, the cook progress and the cook time.
	Furnace,
	/// A blast furnace, with the slots and properties of a furnace.
	BlastFurnace,
	/// A smoker, with the slots and properties of a furnace.
	Smoker,
	/// A stonecutter: slot 0 is the input and slot 1 the result. A button selects a recipe, and
	/// property 0 is the selected recipe (-1 for none).
	Stonecutter,
	/// A smithing table: slot 0 is the template, 1 the base, 2 the addition and 3 the result.
	Smithing,
	/// A grindstone: slots 0 and 1 are the inputs and slot 2 the result.
	Grindstone,
	/// A villager trade window: slots 0 and 1 are the payment and slot 2 the result. The client
	/// shows the offers of Merchant Offers (send it with `GameContext::menu_window_id`), and a
	/// click on an offer (Select Trade) goes to `MenuLogic::button` with the offer index.
	Merchant,
	/// The inventory of a horse, donkey, mule, llama or camel (Open Horse Screen): slot 0 is the
	/// saddle, slot 1 the body armor (or the carpet of a llama), then `columns` columns of 3 chest
	/// slots. The client shows the entity in the window.
	Horse { columns: u8, entity: crate::entity::EntityId },
}

impl MenuKind {
	/// The number of slots of the menu (not the player inventory slots under it).
	pub fn size(self) -> usize {
		match self {
			MenuKind::Chest(rows) => rows.clamp(1, 6) as usize * 9,
			MenuKind::Dispenser => 9,
			MenuKind::Hopper => 5,
			MenuKind::Crafting => 10,
			MenuKind::Furnace | MenuKind::BlastFurnace | MenuKind::Smoker | MenuKind::Grindstone => 3,
			MenuKind::Stonecutter => 2,
			MenuKind::Smithing => 4,
			MenuKind::Merchant => 3,
			MenuKind::Horse { columns, .. } => 2 + columns.min(5) as usize * 3,
		}
	}

	/// The number of properties (Set Container Property) of the menu.
	pub fn property_count(self) -> usize {
		match self {
			MenuKind::Furnace | MenuKind::BlastFurnace | MenuKind::Smoker => 4,
			MenuKind::Stonecutter => 1,
			_ => 0,
		}
	}

	/// The ID in the `minecraft:menu` registry.
	pub(crate) fn protocol_id(self) -> i32 {
		match self {
			MenuKind::Chest(rows) => rows.clamp(1, 6) as i32 - 1,
			MenuKind::Dispenser => 6,
			MenuKind::BlastFurnace => 10,
			MenuKind::Crafting => 12,
			MenuKind::Furnace => 14,
			MenuKind::Grindstone => 15,
			MenuKind::Hopper => 16,
			MenuKind::Smithing => 21,
			MenuKind::Smoker => 22,
			MenuKind::Stonecutter => 24,
			MenuKind::Merchant => 19,
			// Open Horse Screen, not Open Screen.
			MenuKind::Horse { .. } => -1,
		}
	}
}

/// A key that makes open menus share their items, like the players that look into one vanilla
/// chest. When a click or a plugin changes the items of a menu with a share key, the other open
/// menus with the same key get the same items (the viewers get the changes at the end of the
/// tick), and a menu that opens with a key that an open menu has gets the items of that menu.
///
/// ```ignore
/// let share = MenuShare::new();
/// ctx.open_menu(alice, Menu::chest(3, "Team chest").shared(share));
/// ctx.open_menu(bob, Menu::chest(3, "Team chest").shared(share)); // Bob sees the items of Alice.
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MenuShare(u64);

impl MenuShare {
	/// A new key that no other menu has.
	#[allow(clippy::new_without_default)]
	pub fn new() -> Self {
		static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
		Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
	}
}

type ClickHandler = Box<dyn FnMut(&mut GameContext, &mut MenuClick) + Send>;
type CloseHandler = Box<dyn FnOnce(&mut GameContext, PlayerId, &mut Menu) + Send>;
type TakeHandler = Box<dyn FnMut(&mut GameContext, PlayerId, usize, ItemStack) + Send>;
type ChangeHandler = Box<dyn FnMut(&mut GameContext, PlayerId, &mut Menu) + Send>;
type ButtonHandler = Box<dyn FnMut(&mut GameContext, PlayerId, u32, &mut Menu) + Send>;

/// A custom inventory window. Open it with `GameContext::open_menu`.
///
/// The click handler runs for each click on a slot of the menu. A read-only menu cancels all
/// clicks that would change its items, after the handler runs, so the handler can use the click
/// (for example to move the player) and the items stay where they are.
///
/// ```ignore
/// let menu = Menu::new(MenuKind::Chest(1), "Select a game")
///     .read_only()
///     .with_item(0, ItemStack::of("grass_block").unwrap().with_name("Lobby"))
///     .on_click(|ctx, click| {
///         if click.slot == 0 {
///             ctx.close_menu(click.player);
///             ctx.transfer(click.player, lobby, spawn);
///         }
///     });
/// ctx.open_menu(player, menu);
/// ```
pub struct Menu {
	kind: MenuKind,
	title: TextComponent,
	items: Vec<Option<ItemStack>>,
	read_only: bool,
	share: Option<MenuShare>,
	pub(crate) on_click: Option<ClickHandler>,
	pub(crate) on_close: Option<CloseHandler>,
	pub(crate) on_take: Option<TakeHandler>,
	pub(crate) on_change: Option<ChangeHandler>,
	pub(crate) on_button: Option<ButtonHandler>,
	pub(crate) logic: Option<Box<dyn MenuLogic>>,
	properties: Vec<i16>,
	/// The properties that the viewer has (`None` for not sent).
	pub(crate) sent_properties: Vec<Option<i16>>,
	/// True if an item changed since the last sync.
	pub(crate) changed: bool,
}

impl std::fmt::Debug for Menu {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Menu")
			.field("kind", &self.kind)
			.field("title", &self.title)
			.field("read_only", &self.read_only)
			.finish_non_exhaustive()
	}
}

impl Menu {
	pub fn new(kind: MenuKind, title: impl Into<TextComponent>) -> Self {
		Self {
			kind,
			title: title.into(),
			items: vec![None; kind.size()],
			read_only: false,
			share: None,
			on_click: None,
			on_close: None,
			on_take: None,
			on_change: None,
			on_button: None,
			logic: None,
			properties: vec![0; kind.property_count()],
			sent_properties: vec![None; kind.property_count()],
			changed: false,
		}
	}

	/// A crafting table with the recipes of `crafter`.
	pub fn crafting_table(title: impl Into<TextComponent>, crafter: Arc<dyn Crafter>) -> Self {
		Self::new(MenuKind::Crafting, title).with_logic(CraftingLogic::new(crafter, 3))
	}

	/// Give the menu the rules of its slots (see `MenuLogic`). The result is set at once.
	pub fn with_logic(mut self, logic: impl MenuLogic + 'static) -> Self {
		let mut logic: Box<dyn MenuLogic> = Box::new(logic);
		logic.update(&mut self.items);
		self.logic = Some(logic);
		self.sync_logic_properties();
		self
	}

	/// Copy the properties that the logic keeps into the menu.
	pub(crate) fn sync_logic_properties(&mut self) {
		let Some(logic) = self.logic.as_ref() else { return };
		for (i, p) in self.properties.iter_mut().enumerate() {
			if let Some(v) = logic.property(i) {
				*p = v;
			}
		}
	}

	/// The value of a property (Set Container Property, for example the cook progress of a
	/// furnace), 0 if the menu does not have it.
	pub fn property(&self, index: usize) -> i16 {
		self.properties.get(index).copied().unwrap_or(0)
	}

	/// Set a property. The viewer gets the change at the end of the tick.
	pub fn set_property(&mut self, index: usize, value: i16) {
		if let Some(p) = self.properties.get_mut(index) {
			*p = value;
		}
	}

	pub(crate) fn properties(&self) -> &[i16] {
		&self.properties
	}

	/// Set the result of the logic again after a change of the items by a plugin.
	pub fn update_logic(&mut self) {
		if let Some(logic) = self.logic.as_mut() {
			logic.update(&mut self.items);
			self.changed = true;
		}
		self.sync_logic_properties();
	}

	/// The items and the logic at the same time.
	pub(crate) fn parts_mut(&mut self) -> (&mut Vec<Option<ItemStack>>, Option<&mut Box<dyn MenuLogic>>) {
		self.changed = true;
		(&mut self.items, self.logic.as_mut())
	}

	/// A chest window with 1 to 6 rows.
	pub fn chest(rows: u8, title: impl Into<TextComponent>) -> Self {
		Self::new(MenuKind::Chest(rows), title)
	}

	/// Players cannot take, put or move items in the menu. The click handler still runs.
	pub fn read_only(mut self) -> Self {
		self.read_only = true;
		self
	}

	pub fn is_read_only(&self) -> bool {
		self.read_only
	}

	/// Share the items with the other open menus that have this key (see `MenuShare`). The menus
	/// must have the same size.
	pub fn shared(mut self, share: MenuShare) -> Self {
		self.share = Some(share);
		self
	}

	/// The share key of the menu.
	pub fn share(&self) -> Option<MenuShare> {
		self.share
	}

	pub fn kind(&self) -> MenuKind {
		self.kind
	}

	pub fn title(&self) -> &TextComponent {
		&self.title
	}

	/// The number of slots of the menu.
	pub fn size(&self) -> usize {
		self.items.len()
	}

	pub fn get(&self, slot: usize) -> Option<&ItemStack> {
		self.items.get(slot).and_then(Option::as_ref)
	}

	/// Put an item in a slot and return the old item. While the menu is open, the viewer gets
	/// the change at the end of the tick.
	pub fn set(&mut self, slot: usize, item: impl Into<Option<ItemStack>>) -> Option<ItemStack> {
		let old = self.items.get_mut(slot)?;
		self.changed = true;
		std::mem::replace(old, item.into())
	}

	pub fn with_item(mut self, slot: usize, item: impl Into<Option<ItemStack>>) -> Self {
		self.set(slot, item);
		self
	}

	/// All items with their slots.
	pub fn iter(&self) -> impl Iterator<Item = (usize, &ItemStack)> {
		self.items.iter().enumerate().filter_map(|(i, s)| s.as_ref().map(|s| (i, s)))
	}

	/// Set the handler for clicks on the menu slots. It runs after the `InventoryClick` event,
	/// and only if no listener cancelled the event.
	pub fn on_click(mut self, handler: impl FnMut(&mut GameContext, &mut MenuClick) + Send + 'static) -> Self {
		self.on_click = Some(Box::new(handler));
		self
	}

	/// Set the handler that runs when the menu closes (the player closed it, the server closed
	/// it, another menu opened, or the player left).
	pub fn on_close(mut self, handler: impl FnOnce(&mut GameContext, PlayerId, &mut Menu) + Send + 'static) -> Self {
		self.on_close = Some(Box::new(handler));
		self
	}

	/// Set the handler for the items that a player takes from a slot that reports its takes (a
	/// result slot, or a slot that `MenuLogic::reports_takes` names, for example the output of a
	/// furnace). It gets the player, the menu slot and the items. It runs after the click.
	pub fn on_take(mut self, handler: impl FnMut(&mut GameContext, PlayerId, usize, ItemStack) + Send + 'static) -> Self {
		self.on_take = Some(Box::new(handler));
		self
	}

	/// Set the handler that runs after a click or a button changed the items of the menu (not
	/// after a change by a plugin). For example, a furnace writes the items into its block entity.
	pub fn on_change(mut self, handler: impl FnMut(&mut GameContext, PlayerId, &mut Menu) + Send + 'static) -> Self {
		self.on_change = Some(Box::new(handler));
		self
	}

	/// Set the handler that runs after the logic accepted a button (`MenuLogic::button`, or Select
	/// Trade in a merchant window). It gets the player, the button and the menu, so that it can
	/// move items between the player inventory and the menu (for example the payment of the
	/// selected trade). The result of the logic is set again after it.
	pub fn on_button(mut self, handler: impl FnMut(&mut GameContext, PlayerId, u32, &mut Menu) + Send + 'static) -> Self {
		self.on_button = Some(Box::new(handler));
		self
	}

	pub(crate) fn items_mut(&mut self) -> &mut Vec<Option<ItemStack>> {
		self.changed = true;
		&mut self.items
	}

	pub(crate) fn items(&self) -> &[Option<ItemStack>] {
		&self.items
	}
}

/// A click on a slot of a menu, for the click handler of the menu.
#[derive(Debug)]
pub struct MenuClick {
	pub player: PlayerId,
	/// The slot of the menu (0 is the top left slot).
	pub slot: usize,
	pub click: ClickType,
	/// The item in the slot before the click.
	pub item: Option<ItemStack>,
	/// The item on the cursor before the click.
	pub cursor: Option<ItemStack>,
	cancelled: bool,
}

impl MenuClick {
	pub(crate) fn new(player: PlayerId, slot: usize, click: ClickType, item: Option<ItemStack>, cursor: Option<ItemStack>) -> Self {
		Self {
			player,
			slot,
			click,
			item,
			cursor,
			cancelled: false,
		}
	}

	/// Do not do the click. The client gets the server state again.
	pub fn cancel(&mut self) {
		self.cancelled = true;
	}

	pub fn is_cancelled(&self) -> bool {
		self.cancelled
	}
}
