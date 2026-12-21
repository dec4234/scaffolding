//! Containers: chests, trapped chests, barrels, shulker boxes, dispensers, droppers and hoppers
//! keep their items in their block entity, in the vanilla `Items` tag. A player opens one with
//! the use key, and the items go back into the block entity when the menu closes. Thus the
//! items are saved with the chunk, and a vanilla server reads them.
//!
//! - Two chests side by side are one large chest (6 rows). The `right` half has the top rows,
//!   the same as vanilla.
//! - An ender chest shows the ender items of the player (`EnderChestItems`). They are saved in
//!   the player data (the vanilla `EnderItems` tag).
//! - A broken container drops its items. A broken shulker box drops one shulker box item that
//!   has the items (the `container` component), and a placed shulker box item gets them back.
//! - Like vanilla, many players can open one container at the same time. They share the items
//!   (`MenuShare`), and each player sees the changes of the others. The open sound plays when
//!   the first player opens the container, and the close sound when the last player closes it.
//! - When a menu closes, its items go back into the block entity, but only if no other change
//!   (for example `GameContext::reset_instance`) replaced the block entity while the menu was
//!   open.
//!
//! Dispensers, droppers and hoppers keep items, but do not move them.

use crate::blocks::play_block_sound;
use crate::blocks::redstone::block_sound;
use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::{BlockBreak, BlockBreakByUpdate, BlockPlace, PlayerInteractBlock};
use scaffolding_core::instance::block::{BlockPos, block_name, property};
use scaffolding_core::instance::chunk::BlockEntity;
use scaffolding_core::inventory::{Menu, MenuKind, MenuShare};
use scaffolding_core::player::Hand;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::player::store::SavedAttachment;
use scaffolding_core::sandstone::protocol::game::player::inventory::components::StructuredComponent;
use scaffolding_core::sandstone::protocol::serialization::serializer_types::PrefixedArray;
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtTag};
use scaffolding_core::{Cancellable, GameContext, InstanceId, ItemStack, PlayerId, Priority, TextComponent, Vec3};
use std::collections::HashMap;

/// The number of slots of an ender chest.
pub const ENDER_CHEST_SLOTS: usize = 27;

/// The key of the saved ender items in the player data.
pub use crate::storage::player_data::ENDER_ITEMS_KEY;

/// The component ID of `minecraft:container`.
const CONTAINER_COMPONENT: i32 = 77;

/// The items in the ender chest of a player (an attachment). The player store saves it.
#[derive(Debug, Clone, PartialEq)]
pub struct EnderChestItems(pub Vec<Option<ItemStack>>);

impl Default for EnderChestItems {
	fn default() -> Self {
		Self(vec![None; ENDER_CHEST_SLOTS])
	}
}

impl SavedAttachment for EnderChestItems {
	const KEY: &'static str = ENDER_ITEMS_KEY;

	/// The vanilla `EnderItems` form: a list of items with a `Slot` byte.
	fn to_nbt(&self) -> NbtTag {
		items_to_nbt(&self.0)
	}

	fn from_nbt(tag: &NbtTag) -> anyhow::Result<Self> {
		if !matches!(tag, NbtTag::List(_)) {
			anyhow::bail!("the ender items are not a list");
		}
		Ok(Self(items_from_nbt(tag, ENDER_CHEST_SLOTS)))
	}
}

/// The vanilla item list of a container: `[{Slot: 0b, id: ..., count: ...}]`, with no entries for
/// the empty slots.
pub fn items_to_nbt(items: &[Option<ItemStack>]) -> NbtTag {
	let list: Vec<NbtTag> = items
		.iter()
		.enumerate()
		.filter_map(|(slot, item)| {
			let item = item.as_ref()?;
			let slot = i8::try_from(slot).ok()?;
			let mut nbt = item.to_nbt();
			nbt.add("Slot", slot);
			Some(NbtTag::Compound(nbt))
		})
		.collect();
	NbtTag::from(list)
}

/// Read a vanilla item list into `size` slots. Entries with a slot outside the size or an unknown
/// item are ignored.
pub fn items_from_nbt(tag: &NbtTag, size: usize) -> Vec<Option<ItemStack>> {
	let mut items = vec![None; size];
	let NbtTag::List(list) = tag else { return items };
	for entry in &list.list {
		let NbtTag::Compound(entry) = entry else { continue };
		let Some(NbtTag::Byte(slot)) = entry.get("Slot") else { continue };
		let Some(slot) = usize::try_from(*slot).ok().filter(|s| *s < size) else { continue };
		items[slot] = ItemStack::from_nbt(entry);
	}
	items
}

/// The kind of a container block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
	Chest,
	Barrel,
	ShulkerBox,
	Dispenser,
	Dropper,
	Hopper,
	EnderChest,
}

impl Kind {
	fn of(state: i32) -> Option<Self> {
		let name = block_name(state)?.trim_start_matches("minecraft:");
		Some(match name {
			"chest" | "trapped_chest" => Kind::Chest,
			"barrel" => Kind::Barrel,
			"dispenser" => Kind::Dispenser,
			"dropper" => Kind::Dropper,
			"hopper" => Kind::Hopper,
			"ender_chest" => Kind::EnderChest,
			_ if name.ends_with("shulker_box") => Kind::ShulkerBox,
			_ => return None,
		})
	}

	fn slots(self) -> usize {
		match self {
			Kind::Dispenser | Kind::Dropper => 9,
			Kind::Hopper => 5,
			_ => 27,
		}
	}

	fn menu_kind(self) -> MenuKind {
		match self {
			Kind::Dispenser | Kind::Dropper => MenuKind::Dispenser,
			Kind::Hopper => MenuKind::Hopper,
			_ => MenuKind::Chest(3),
		}
	}

	/// The vanilla title (a translation key).
	fn title(self) -> &'static str {
		match self {
			Kind::Chest => "container.chest",
			Kind::Barrel => "container.barrel",
			Kind::ShulkerBox => "container.shulkerBox",
			Kind::Dispenser => "container.dispenser",
			Kind::Dropper => "container.dropper",
			Kind::Hopper => "container.hopper",
			Kind::EnderChest => "container.enderchest",
		}
	}

	fn sound(self) -> Option<&'static str> {
		match self {
			Kind::Chest => Some("chest"),
			Kind::Barrel => Some("barrel"),
			Kind::ShulkerBox => Some("shulker_box"),
			Kind::EnderChest => Some("ender_chest"),
			_ => None,
		}
	}
}

/// The block entity type of a container block (the block name, and `shulker_box` for all
/// shulker boxes).
fn block_entity_type(state: i32) -> Option<&'static str> {
	let name = block_name(state)?.trim_start_matches("minecraft:");
	if name.ends_with("shulker_box") {
		return Some("shulker_box");
	}
	Some(name)
}

/// The other half of a large chest, from the `type` and `facing` properties (vanilla
/// `ChestBlock.getConnectedDirection`: a `left` half connects clockwise from its facing).
fn other_half(state: i32, pos: BlockPos) -> Option<BlockPos> {
	let clockwise = match property(state, "type")? {
		"left" => true,
		"right" => false,
		_ => return None,
	};
	// North, east, south, west: each is clockwise from the one before it.
	const ORDER: [(&str, i32, i32); 4] = [("north", 0, -1), ("east", 1, 0), ("south", 0, 1), ("west", -1, 0)];
	let facing = ORDER.iter().position(|(name, _, _)| Some(*name) == property(state, "facing"))?;
	let (_, dx, dz) = ORDER[if clockwise {
		(facing + 1) % 4
	} else {
		(facing + 3) % 4
	}];
	Some(pos.offset(dx, 0, dz))
}

/// One block of an open container: its position and the slots of the menu that it has.
#[derive(Debug, Clone, Copy)]
struct Part {
	pos: BlockPos,
	first_slot: usize,
}

/// A container block that players have open.
#[derive(Debug)]
struct OpenBlock {
	/// The share key of the menus of the viewers.
	share: MenuShare,
	/// The blocks of the menu (two for a large chest).
	blocks: Vec<BlockPos>,
	/// The block entity data when the first menu opened, or when a menu last put its items
	/// back. The items go back only if the block entity did not change in another way.
	data: Option<NbtCompound>,
}

/// The container blocks that players have open, by block.
#[derive(Default)]
struct OpenContainers(HashMap<(InstanceId, BlockPos), OpenBlock>);

/// The players that have the container at `pos` open now.
fn viewers(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> Vec<PlayerId> {
	let Some(open) = ctx.resources.get::<OpenContainers>().and_then(|o| o.0.get(&(instance, pos))) else {
		return Vec::new();
	};
	ctx.players
		.iter()
		.filter(|(_, p)| p.menu().is_some_and(|m| m.share() == Some(open.share)))
		.map(|(id, _)| id)
		.collect()
}

/// Register the container listeners, and the saved ender items. `BlocksPlugin` calls this.
pub(crate) fn register_events(ctx: &mut GameContext) {
	ctx.saved_attachments.register::<EnderChestItems>();
	ctx.resources.insert(OpenContainers::default());

	ctx.events.listen::<PlayerInteractBlock>().priority(Priority::NORMAL).handle(|ctx, e| {
		let Some(kind) = Kind::of(e.block) else { return };
		let Some(player) = ctx.players.get(e.player) else { return };
		// Like vanilla: a sneaking player with an item uses the item.
		if player.is_sneaking() && (player.item_in_hand(Hand::Main).is_some() || player.item_in_hand(Hand::Off).is_some()) {
			return;
		}
		if player.game_mode == GameMode::Spectator {
			return;
		}
		e.cancel();
		if e.hand == Hand::Main {
			open(ctx, e.player, e.instance, e.position, e.block, kind);
		}
	});

	ctx.events.listen::<BlockBreak>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| {
		let creative = ctx.players.get(e.player).is_some_and(|p| p.game_mode == GameMode::Creative);
		break_container(ctx, e.instance, e.position, e.block, creative);
	});
	ctx.events.listen::<BlockBreakByUpdate>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| {
		break_container(ctx, e.instance, e.position, e.block, false);
	});

	// A shulker box item with items places a shulker box with the items. The block is placed
	// after the event, so the block entity is set in the next tick.
	ctx.events.listen::<BlockPlace>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| {
		if Kind::of(e.block) != Some(Kind::ShulkerBox) {
			return;
		}
		let Some(StructuredComponent::Container(slots)) = e.item.component(CONTAINER_COMPONENT) else { return };
		let items: Vec<Option<ItemStack>> = slots.slice().iter().map(ItemStack::from_slot).collect();
		let name = e.item.custom_name().cloned();
		let (instance, pos, block) = (e.instance, e.position, e.block);
		ctx.scheduler.run_later(1, move |ctx| {
			let Some(world) = ctx.instances.get_mut(instance) else { return };
			if world.get_block(pos) != Some(block) {
				return;
			}
			let Some(mut entity) = world.block_entity(pos).cloned().or_else(|| BlockEntity::empty("shulker_box")) else { return };
			entity.data.add("Items", items_to_nbt(&items));
			if let Some(name) = name {
				entity.data.add("CustomName", NbtTag::from(name));
			}
			world.set_block_entity(pos, entity);
		});
	});
}

/// The items of the container block at `pos`, from its block entity.
pub fn container_items(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> Option<Vec<Option<ItemStack>>> {
	let world = ctx.instances.get(instance)?;
	let kind = Kind::of(world.get_block(pos)?).filter(|k| *k != Kind::EnderChest)?;
	let tag = world.block_entity(pos).and_then(|e| e.data.get("Items"));
	Some(tag.map_or_else(|| vec![None; kind.slots()], |t| items_from_nbt(t, kind.slots())))
}

/// Set the items of the container block at `pos`. Returns false if the block is not a container
/// with a block entity type, or `items` has more slots than the container.
pub fn set_container_items(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, items: &[Option<ItemStack>]) -> bool {
	let Some(world) = ctx.instances.get_mut(instance) else { return false };
	let Some(state) = world.get_block(pos) else { return false };
	let Some(kind) = Kind::of(state).filter(|k| *k != Kind::EnderChest) else { return false };
	if items.len() > kind.slots() {
		return false;
	}
	let Some(mut entity) = world.block_entity(pos).cloned().or_else(|| block_entity_type(state).and_then(BlockEntity::empty)) else {
		return false;
	};
	entity.data.add("Items", items_to_nbt(items));
	world.set_block_entity(pos, entity)
}

/// Open the container at `pos` for a player.
fn open(ctx: &mut GameContext, player: PlayerId, instance: InstanceId, pos: BlockPos, state: i32, kind: Kind) {
	if kind == Kind::EnderChest {
		open_ender_chest(ctx, player, instance, pos);
		return;
	}
	let Some(world) = ctx.instances.get(instance) else { return };
	// The block entity of a large chest: the `right` half has the top rows.
	let mut blocks = vec![pos];
	if kind == Kind::Chest
		&& let Some(other) = other_half(state, pos)
		&& world.get_block(other).is_some_and(|s| Kind::of(s) == Some(Kind::Chest) && block_name(s) == block_name(state))
	{
		if property(state, "type") == Some("right") {
			blocks.push(other);
		} else {
			blocks.insert(0, other);
		}
	}
	// A viewer of a chest that is now one half of a large chest (or of a large chest that is now
	// a single chest) has a menu with the old slots. Its menu closes, so its items go back
	// before the new menu reads them.
	let old: Vec<PlayerId> = blocks
		.iter()
		.filter(|b| ctx.resources.get::<OpenContainers>().and_then(|o| o.0.get(&(instance, **b))).is_some_and(|o| o.blocks != blocks))
		.flat_map(|b| viewers(ctx, instance, *b))
		.collect();
	for viewer in old {
		ctx.close_menu(viewer);
	}
	// The viewers that are already there share their items with the new viewer.
	let share = blocks.iter().find_map(|b| {
		let open = ctx.resources.get::<OpenContainers>()?.0.get(&(instance, *b))?;
		(open.blocks == blocks && !viewers(ctx, instance, *b).is_empty()).then_some(open.share)
	});
	let first = share.is_none();
	let share = share.unwrap_or_else(MenuShare::new);
	let Some(world) = ctx.instances.get(instance) else { return };
	let mut parts = Vec::new();
	let mut items = Vec::new();
	let mut data = Vec::new();
	for block in &blocks {
		let entity = world.block_entity(*block);
		parts.push(Part {
			pos: *block,
			first_slot: items.len(),
		});
		data.push(entity.map(|e| e.data.clone()));
		let tag = entity.and_then(|e| e.data.get("Items"));
		items.extend(tag.map_or_else(|| vec![None; kind.slots()], |t| items_from_nbt(t, kind.slots())));
	}
	let custom_name = data
		.iter()
		.find_map(|d| d.as_ref()?.get("CustomName").cloned())
		.and_then(|tag| TextComponent::try_from(tag).ok());
	let (menu_kind, title) = if blocks.len() == 2 {
		(MenuKind::Chest(6), "container.chestDouble")
	} else {
		(kind.menu_kind(), kind.title())
	};
	let title = custom_name.unwrap_or_else(|| TextComponent::translatable(title));
	// A new viewer gets the items of the menus that are open (`Menu::shared`).
	let mut menu = Menu::new(menu_kind, title).shared(share);
	for (slot, item) in items.into_iter().enumerate() {
		menu.set(slot, item);
	}
	let size = kind.slots();
	let menu = menu.on_close(move |ctx, _, menu| {
		let items: Vec<Option<ItemStack>> = (0..menu.size()).map(|slot| menu.get(slot).cloned()).collect();
		for part in &parts {
			close_part(ctx, instance, share, part.pos, &items[part.first_slot..part.first_slot + size]);
		}
		// Like vanilla, the close sound plays when the last viewer closes the container.
		let others = viewers(ctx, instance, pos).len();
		if others == 0 {
			if let Some(open) = ctx.resources.get_mut::<OpenContainers>() {
				for part in &parts {
					if open.0.get(&(instance, part.pos)).is_some_and(|o| o.share == share) {
						open.0.remove(&(instance, part.pos));
					}
				}
			}
			if let Some(sound) = kind.sound() {
				play_block_sound(ctx, instance, pos, &block_sound(format!("minecraft:block.{sound}.close"), 0.5, pitch()), None);
			}
		}
	});
	if first && let Some(open) = ctx.resources.get_mut::<OpenContainers>() {
		for (block, data) in blocks.iter().zip(data) {
			open.0.insert(
				(instance, *block),
				OpenBlock {
					share,
					blocks: blocks.clone(),
					data,
				},
			);
		}
	}
	ctx.open_menu(player, menu);
	// Like vanilla, the open sound plays when the first viewer opens the container.
	if first && let Some(sound) = kind.sound() {
		play_block_sound(ctx, instance, pos, &block_sound(format!("minecraft:block.{sound}.open"), 0.5, pitch()), None);
	}
}

/// Put the items of one block of a closed menu back into its block entity, if the block entity
/// did not change in another way while the menu was open.
fn close_part(ctx: &mut GameContext, instance: InstanceId, share: MenuShare, pos: BlockPos, items: &[Option<ItemStack>]) {
	let Some(expected) = ctx
		.resources
		.get::<OpenContainers>()
		.and_then(|o| o.0.get(&(instance, pos)))
		.filter(|o| o.share == share)
		.map(|o| o.data.clone())
	else {
		return;
	};
	let Some(world) = ctx.instances.get_mut(instance) else { return };
	let Some(state) = world.get_block(pos) else { return };
	if Kind::of(state).is_none_or(|k| k == Kind::EnderChest) {
		return;
	}
	let current = world.block_entity(pos).map(|e| &e.data);
	if current != expected.as_ref() {
		log::debug!("The container at {pos:?} changed while it was open, so the items of the menu are not kept");
		return;
	}
	let Some(mut entity) = world.block_entity(pos).cloned().or_else(|| block_entity_type(state).and_then(BlockEntity::empty)) else {
		return;
	};
	entity.data.add("Items", items_to_nbt(items));
	let data = entity.data.clone();
	if world.set_block_entity(pos, entity)
		&& let Some(open) = ctx.resources.get_mut::<OpenContainers>().and_then(|o| o.0.get_mut(&(instance, pos)))
	{
		open.data = Some(data);
	}
}

fn open_ender_chest(ctx: &mut GameContext, player: PlayerId, instance: InstanceId, pos: BlockPos) {
	let Some(p) = ctx.players.get_mut(player) else { return };
	let items = p.attachments_mut().get_or_insert_with(EnderChestItems::default).0.clone();
	let mut menu = Menu::new(MenuKind::Chest(3), TextComponent::translatable("container.enderchest"));
	for (slot, item) in items.into_iter().enumerate().take(ENDER_CHEST_SLOTS) {
		menu.set(slot, item);
	}
	let menu = menu.on_close(move |ctx, player, menu| {
		let items = (0..ENDER_CHEST_SLOTS).map(|slot| menu.get(slot).cloned()).collect();
		if let Some(p) = ctx.players.get_mut(player) {
			p.attachments_mut().insert(EnderChestItems(items));
		}
		play_block_sound(ctx, instance, pos, &block_sound("minecraft:block.ender_chest.close".into(), 0.5, pitch()), None);
	});
	ctx.open_menu(player, menu);
	play_block_sound(ctx, instance, pos, &block_sound("minecraft:block.ender_chest.open".into(), 0.5, pitch()), None);
}

/// The vanilla open and close pitch: 0.9 to 1.0.
fn pitch() -> f32 {
	Random::from_counter().float() as f32 * 0.1 + 0.9
}

/// A container breaks: its viewers close their menus (the items go back into the block entity),
/// then its items drop. A shulker box drops itself with its items, except in creative mode
/// when it is empty.
fn break_container(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, state: i32, creative: bool) {
	let Some(kind) = Kind::of(state).filter(|k| *k != Kind::EnderChest) else { return };
	let mut blocks = vec![pos];
	if let Some(other) = other_half(state, pos) {
		blocks.push(other);
	}
	for block in blocks {
		for player in viewers(ctx, instance, block) {
			ctx.close_menu(player);
		}
	}
	let Some(world) = ctx.instances.get(instance) else { return };
	let entity = world.block_entity(pos);
	let items: Vec<ItemStack> = entity
		.and_then(|e| e.data.get("Items"))
		.map(|t| items_from_nbt(t, kind.slots()))
		.unwrap_or_default()
		.into_iter()
		.flatten()
		.collect();
	let center = Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
	let mut random = Random::from_counter();
	if kind == Kind::ShulkerBox {
		if creative && items.is_empty() {
			return;
		}
		let Some(item) = block_name(state).and_then(ItemStack::of) else { return };
		let mut item = item;
		if !items.is_empty() {
			let slots = entity.and_then(|e| e.data.get("Items")).map(|t| items_from_nbt(t, kind.slots())).unwrap_or_default();
			let slots = slots.iter().map(|s| ItemStack::slot_data(s.as_ref())).collect();
			item = item.with_component(StructuredComponent::Container(PrefixedArray::new(slots)));
		}
		if let Some(name) = entity.and_then(|e| e.data.get("CustomName")).cloned().and_then(|t| TextComponent::try_from(t).ok()) {
			item = item.with_name(name);
		}
		let velocity = Vec3::new(random.float() * 0.2 - 0.1, 0.2, random.float() * 0.2 - 0.1);
		crate::death::spawn_item(ctx, instance, center, item, velocity);
		return;
	}
	// Vanilla `Containers.dropContents`: each stack at a random point in the block, with a small
	// random push.
	for item in items {
		let at = Vec3::new(center.x + random.float() * 0.75 - 0.375, center.y + random.float() * 0.75 - 0.375, center.z + random.float() * 0.75 - 0.375);
		let velocity = Vec3::new(random.float() * 0.1 - 0.05, 0.2, random.float() * 0.1 - 0.05);
		crate::death::spawn_item(ctx, instance, at, item, velocity);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::instance::block::default_state;

	#[test]
	fn item_lists_round_trip_with_their_slots() {
		let items = vec![Some(ItemStack::of("stone").unwrap().with_count(5)), None, Some(ItemStack::of("diamond_sword").unwrap().with_name("Blade"))];
		let tag = items_to_nbt(&items);
		let NbtTag::List(list) = &tag else { panic!("not a list") };
		assert_eq!(list.list.len(), 2, "no entry for the empty slot");
		assert_eq!(items_from_nbt(&tag, 3), items);
		assert_eq!(items_from_nbt(&tag, 1), vec![items[0].clone()], "slots outside the size are ignored");
	}

	#[test]
	fn the_halves_of_a_large_chest_find_each_other() {
		let chest = default_state("chest").unwrap();
		let with = |facing: &str, kind: &str| {
			let s = scaffolding_core::instance::block::with_property(chest, "facing", facing).unwrap();
			scaffolding_core::instance::block::with_property(s, "type", kind).unwrap()
		};
		let pos = BlockPos::new(0, 64, 0);
		// Facing north, the left half has its other half to the east.
		assert_eq!(other_half(with("north", "left"), pos), Some(BlockPos::new(1, 64, 0)));
		assert_eq!(other_half(with("north", "right"), pos), Some(BlockPos::new(-1, 64, 0)));
		assert_eq!(other_half(with("east", "left"), pos), Some(BlockPos::new(0, 64, 1)));
		assert_eq!(other_half(with("west", "right"), pos), Some(BlockPos::new(0, 64, 1)));
		assert_eq!(other_half(with("north", "single"), pos), None);
		assert_eq!(Kind::of(default_state("red_shulker_box").unwrap()), Some(Kind::ShulkerBox));
		assert_eq!(block_entity_type(default_state("red_shulker_box").unwrap()), Some("shulker_box"));
		assert_eq!(Kind::of(default_state("stone").unwrap()), None);
	}
}
