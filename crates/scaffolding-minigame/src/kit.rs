//! Kits: the items that a player gets at the start of a match. The players select a kit in a
//! menu while they wait (the kit selector item, or `open_kit_menu`).

use scaffolding_core::inventory::slot;
use scaffolding_core::{ItemStack, PlayerInventory, TextColor, TextComponent};

/// The items of a kit, and the icon and the name in the kit menu.
#[derive(Debug, Clone, PartialEq)]
pub struct Kit {
	/// A short ID, for example `archer`.
	pub id: String,
	/// The name that the players see.
	pub name: String,
	/// The item in the kit menu.
	pub icon: ItemStack,
	/// The lines under the name in the kit menu.
	pub description: Vec<String>,
	/// The items and their slots in the player inventory (see `inventory::slot`).
	pub items: Vec<(usize, ItemStack)>,
}

impl Kit {
	pub fn new(id: impl Into<String>, name: impl Into<String>, icon: ItemStack) -> Self {
		Self {
			id: id.into(),
			name: name.into(),
			icon,
			description: Vec::new(),
			items: Vec::new(),
		}
	}

	pub fn description<T: Into<String>>(mut self, lines: impl IntoIterator<Item = T>) -> Self {
		self.description = lines.into_iter().map(Into::into).collect();
		self
	}

	/// Put an item in a slot of the player inventory (see `inventory::slot`).
	pub fn item(mut self, slot: usize, item: ItemStack) -> Self {
		self.items.retain(|(s, _)| *s != slot);
		self.items.push((slot, item));
		self
	}

	/// Put an item in a hotbar slot (0 to 8).
	pub fn hotbar(self, index: u8, item: ItemStack) -> Self {
		self.item(slot::hotbar(index.min(8)), item)
	}

	pub fn helmet(self, item: ItemStack) -> Self {
		self.item(slot::HEAD, item)
	}

	pub fn chestplate(self, item: ItemStack) -> Self {
		self.item(slot::CHEST, item)
	}

	pub fn leggings(self, item: ItemStack) -> Self {
		self.item(slot::LEGS, item)
	}

	pub fn boots(self, item: ItemStack) -> Self {
		self.item(slot::FEET, item)
	}

	pub fn off_hand(self, item: ItemStack) -> Self {
		self.item(slot::OFF_HAND, item)
	}

	/// Clear an inventory and put the items of the kit in it.
	pub fn apply(&self, inventory: &mut PlayerInventory) {
		inventory.clear();
		for (slot, item) in &self.items {
			inventory.set(*slot, item.clone());
		}
	}

	/// The item of the kit in the kit menu.
	pub(crate) fn menu_item(&self, selected: bool) -> ItemStack {
		let mut lore: Vec<TextComponent> = self.description.iter().map(|d| TextComponent::new(d.as_str()).color(TextColor::Gray).italic(false)).collect();
		lore.push(if selected {
			TextComponent::new("Selected").color(TextColor::Green).italic(false)
		} else {
			TextComponent::new("Click to select").color(TextColor::Yellow).italic(false)
		});
		self.icon.clone().with_name(TextComponent::new(self.name.as_str()).color(TextColor::Aqua).italic(false)).with_lore(lore).with_glint(selected)
	}
}
