//! Custom items: an item type of the server, made from a vanilla item with an item model, a name
//! and other components, and a custom data ID that finds the item again.
//!
//! ```ignore
//! let ruby = CustomItem::new("myplugin:ruby", "emerald")?.with_name(TextComponent::new("Ruby").color(TextColor::Red));
//! ctx.custom_items.register(ruby)?;
//! ctx.on_custom_item_use("myplugin:ruby", |ctx, event| {
//!     if let Some(player) = ctx.players.get(event.player) {
//!         player.send_message("You used a ruby");
//!     }
//! });
//! let stack = ctx.custom_items.create("myplugin:ruby").unwrap();
//! ```
//!
//! The item model of a custom item is its ID (`myplugin:ruby` uses
//! `assets/myplugin/items/ruby.json` of a resource pack), unless `with_model` sets another
//! model. Without the pack, the client shows a missing model.

use crate::event::{ItemUse, ListenerId};
use crate::game::GameContext;
use crate::item::ItemStack;
use crate::text::TextComponent;
use sandstone::protocol::game::player::inventory::components::StructuredComponent;
use sandstone::protocol::serialization::serializer_types::PrefixedArray;
use sandstone::protocol_types::datatypes::internal_types::Identifier;
use sandstone::protocol_types::datatypes::nbt::NbtTag;
use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};

/// The key in the custom data of an item stack that holds the custom item ID.
pub const CUSTOM_ITEM_KEY: &str = "scaffolding:item";

/// Why a custom item was not made or added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CustomItemError {
	/// The ID is not a valid identifier with a namespace (`namespace:path`).
	InvalidId(String),
	/// The base item is not a vanilla item.
	UnknownItem(String),
	/// A custom item with this ID exists.
	Duplicate(String),
}

impl Display for CustomItemError {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		match self {
			CustomItemError::InvalidId(id) => write!(f, "{id} is not a valid custom item ID (use namespace:path)"),
			CustomItemError::UnknownItem(item) => write!(f, "{item} is not an item"),
			CustomItemError::Duplicate(id) => write!(f, "the custom item {id} exists"),
		}
	}
}

impl std::error::Error for CustomItemError {}

/// A custom item type: an ID and the stack that `create` copies.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomItem {
	id: String,
	template: ItemStack,
}

impl CustomItem {
	/// A custom item with the ID `id` (for example `myplugin:ruby`) from the vanilla item `base`
	/// (for example `emerald`). The base gives the behavior that the client knows (stack size,
	/// food, tool), and the item model is `id`.
	pub fn new(id: impl Into<String>, base: &str) -> Result<Self, CustomItemError> {
		let id = id.into();
		if !id.contains(':') || id.parse::<Identifier>().is_err() {
			return Err(CustomItemError::InvalidId(id));
		}
		let template = ItemStack::of(base)
			.ok_or_else(|| CustomItemError::UnknownItem(base.to_string()))?
			.with_item_model(&id)
			.with_custom_tag(CUSTOM_ITEM_KEY, id.as_str());
		Ok(Self {
			id,
			template,
		})
	}

	/// The ID, for example `myplugin:ruby`.
	pub fn id(&self) -> &str {
		&self.id
	}

	/// Use another item model, for example a vanilla model (`minecraft:diamond`) or a model of
	/// another custom item.
	pub fn with_model(mut self, model: &str) -> Self {
		self.template = self.template.with_item_model(model);
		self
	}

	/// Use the model of the base item.
	pub fn with_base_model(mut self) -> Self {
		self.template.reset_component(crate::item::component_id::ITEM_MODEL);
		self
	}

	/// The name. The client does not show it in italics (it is the item name, not an anvil
	/// name). Without a name, the client shows the name of the base item.
	pub fn with_name(mut self, name: impl Into<TextComponent>) -> Self {
		self.template = self.template.with_item_name(name);
		self
	}

	pub fn with_lore<T: Into<TextComponent>>(mut self, lines: impl IntoIterator<Item = T>) -> Self {
		self.template = self.template.with_lore(lines);
		self
	}

	pub fn with_max_stack_size(mut self, size: i32) -> Self {
		self.template = self.template.with_max_stack_size(size);
		self
	}

	pub fn with_glint(mut self, glint: bool) -> Self {
		self.template = self.template.with_glint(glint);
		self
	}

	/// Add any component. The custom data keeps the ID: a `CustomData` component gets the ID tag
	/// added.
	pub fn with_component(mut self, component: StructuredComponent) -> Self {
		self.template = match component {
			StructuredComponent::CustomData(mut data) => {
				data.add(CUSTOM_ITEM_KEY, self.id.as_str());
				self.template.with_custom_data(data)
			}
			component => self.template.with_component(component),
		};
		self
	}

	/// The lines of the lore, as a component, for `with_component`.
	pub fn lore_component<T: Into<TextComponent>>(lines: impl IntoIterator<Item = T>) -> StructuredComponent {
		StructuredComponent::Lore(PrefixedArray::new(lines.into_iter().map(Into::into).collect()))
	}

	/// One item.
	pub fn create(&self) -> ItemStack {
		self.template.clone()
	}

	/// A stack of `count` items (clamped to 1..=99).
	pub fn create_count(&self, count: i32) -> ItemStack {
		self.template.copy_with_count(count)
	}

	/// True if `stack` is this custom item (it has the ID in its custom data).
	pub fn matches(&self, stack: &ItemStack) -> bool {
		stack.custom_item_id() == Some(self.id.as_str())
	}
}

impl ItemStack {
	/// The ID of the custom item of this stack (see `CustomItem`), or `None` for a normal item.
	pub fn custom_item_id(&self) -> Option<&str> {
		match self.custom_tag(CUSTOM_ITEM_KEY) {
			Some(NbtTag::String(id)) => Some(id),
			_ => None,
		}
	}
}

/// The custom items of the server (`ctx.custom_items`).
#[derive(Debug, Clone, Default)]
pub struct CustomItems {
	items: BTreeMap<String, CustomItem>,
}

impl CustomItems {
	/// Add a custom item.
	pub fn register(&mut self, item: CustomItem) -> Result<(), CustomItemError> {
		if self.items.contains_key(&item.id) {
			return Err(CustomItemError::Duplicate(item.id));
		}
		self.items.insert(item.id.clone(), item);
		Ok(())
	}

	pub fn get(&self, id: &str) -> Option<&CustomItem> {
		self.items.get(id)
	}

	/// One item of the custom item `id`.
	pub fn create(&self, id: &str) -> Option<ItemStack> {
		self.get(id).map(CustomItem::create)
	}

	/// The custom item of a stack, if it is a registered custom item.
	pub fn of(&self, stack: &ItemStack) -> Option<&CustomItem> {
		stack.custom_item_id().and_then(|id| self.get(id))
	}

	/// The custom items, sorted by ID.
	pub fn iter(&self) -> impl Iterator<Item = &CustomItem> {
		self.items.values()
	}

	pub fn len(&self) -> usize {
		self.items.len()
	}

	pub fn is_empty(&self) -> bool {
		self.items.is_empty()
	}
}

impl ItemUse {
	/// The ID of the custom item that the player used, or `None` for a normal item.
	pub fn custom_item_id(&self) -> Option<&str> {
		self.item.custom_item_id()
	}
}

impl GameContext {
	/// Run `handler` when a player uses (right clicks) the custom item `id`. It is an `ItemUse`
	/// listener with the normal priority, so a handler can cancel the event.
	pub fn on_custom_item_use(&mut self, id: impl Into<String>, mut handler: impl FnMut(&mut GameContext, &mut ItemUse) + Send + 'static) -> ListenerId {
		let id = id.into();
		self.events.on::<ItemUse>(move |ctx, event| {
			if event.custom_item_id() == Some(id.as_str()) {
				handler(ctx, event);
			}
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::item::component_id;

	#[test]
	fn custom_items_have_their_id_and_model() {
		let ruby = CustomItem::new("test:ruby", "emerald").unwrap().with_name("Ruby").with_max_stack_size(16);
		let stack = ruby.create();
		assert_eq!(stack.name(), "minecraft:emerald");
		assert_eq!(stack.custom_item_id(), Some("test:ruby"));
		assert!(matches!(stack.component(component_id::ITEM_MODEL), Some(StructuredComponent::ItemModel(m)) if *m == "test:ruby"));
		assert!(ruby.matches(&stack));
		assert!(!ruby.matches(&ItemStack::of("emerald").unwrap()));
		assert_eq!(ruby.create_count(5).count(), 5);
		// The ID survives a save and a load.
		assert_eq!(ItemStack::from_nbt(&stack.to_nbt()).unwrap().custom_item_id(), Some("test:ruby"));

		let base = CustomItem::new("test:plain", "stone").unwrap().with_base_model().create();
		assert!(base.component(component_id::ITEM_MODEL).is_none());

		let mut data = sandstone::protocol_types::datatypes::nbt::NbtCompound::new_no_name();
		data.add("level", 3);
		let tagged = CustomItem::new("test:tagged", "stone").unwrap().with_component(StructuredComponent::CustomData(data)).create();
		assert_eq!(tagged.custom_item_id(), Some("test:tagged"));
		assert_eq!(tagged.custom_tag("level"), Some(&NbtTag::Int(3)));
	}

	#[test]
	fn registry_refuses_bad_ids_and_duplicates() {
		assert_eq!(CustomItem::new("ruby", "emerald"), Err(CustomItemError::InvalidId("ruby".into())));
		assert_eq!(CustomItem::new("test:ruby", "nothing"), Err(CustomItemError::UnknownItem("nothing".into())));
		let mut items = CustomItems::default();
		items.register(CustomItem::new("test:ruby", "emerald").unwrap()).unwrap();
		assert_eq!(items.register(CustomItem::new("test:ruby", "diamond").unwrap()), Err(CustomItemError::Duplicate("test:ruby".into())));
		let stack = items.create("test:ruby").unwrap();
		assert_eq!(items.of(&stack).map(CustomItem::id), Some("test:ruby"));
		assert!(items.create("test:none").is_none());
	}
}
