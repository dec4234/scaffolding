//! Tests of the crafting table, the furnaces and the stonecutter with a test player.

use super::*;
use crate::blocks::BlocksPlugin;
use scaffolding_core::instance::block::{default_state, property};
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding_core::sandstone::protocol::game::player::inventory::slots::{HashedSlot, InventoryOperationMode};
use scaffolding_core::sandstone::protocol::game::world::block_states::STONE;
use scaffolding_core::sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::sandstone::protocol::packets::packet_parts::player::UseItemHand;
use scaffolding_core::sandstone::protocol::packets::{ClickContainerButtonPacket, ClickContainerPacket, CloseContainerServerPacket, UseItemOnPacket};
use scaffolding_core::sandstone::protocol_types::datatypes::game_types::Position;
use scaffolding_core::testing::{self, TestClient};
use scaffolding_core::{ChunkPos, Instance};

const Y: i32 = -60;

struct World {
	ctx: GameContext,
	instance: InstanceId,
	player: PlayerId,
	_client: TestClient,
	sequence: i32,
}

impl World {
	fn new() -> Self {
		let mut ctx = testing::context();
		let ty = DimensionType::OVERWORLD;
		let mut instance = Instance::new(ty, FlatGenerator::new(&ty, &[FlatLayer::new(STONE, 4)], "minecraft:plains"));
		for x in -1..=1 {
			for z in -1..=1 {
				instance.load_chunk(ChunkPos::new(x, z));
			}
		}
		let instance = ctx.instances.add(instance);
		let (player, client) = testing::add_player(&mut ctx, "Steve", instance, Vec3::new(0.5, Y as f64, 0.5), GameMode::Survival);
		testing::confirm_teleport(&mut ctx, player);
		BlocksPlugin.on_enable(&mut ctx);
		CraftingPlugin.on_enable(&mut ctx);
		let mut w = Self {
			ctx,
			instance,
			player,
			_client: client,
			sequence: 0,
		};
		w.ticks(1);
		w
	}

	fn ticks(&mut self, n: u32) {
		for _ in 0..n {
			testing::tick(&mut self.ctx);
		}
	}

	fn place(&mut self, name: &str, pos: BlockPos) {
		let state = default_state(name).unwrap();
		assert!(self.ctx.instances.get_mut(self.instance).unwrap().set_block(pos, state));
	}

	fn block(&self, pos: BlockPos) -> i32 {
		self.ctx.instances.get(self.instance).unwrap().get_block(pos).unwrap()
	}

	/// Use a block with an empty hand.
	fn open(&mut self, pos: BlockPos) {
		self.sequence += 1;
		let packet = UseItemOnPacket::new(UseItemHand::MainHand, Position::new(pos.x as i64, pos.y as i64, pos.z as i64), BlockFace::Top, 0.5, 1.0, 0.5, false, false, VarInt(self.sequence));
		testing::receive(&mut self.ctx, self.player, Packet::UseItemOn(packet));
	}

	fn menu(&self) -> &Menu {
		self.ctx.players.get(self.player).unwrap().menu().expect("a menu is open")
	}

	fn set_cursor(&mut self, item: Option<ItemStack>) {
		self.ctx.players.get_mut(self.player).unwrap().inventory_mut().set_cursor(item);
	}

	fn cursor(&self) -> Option<ItemStack> {
		self.ctx.players.get(self.player).unwrap().inventory().cursor().cloned()
	}

	/// A click with no prediction (the server sends the slots again).
	fn click(&mut self, slot: i16, button: i8, mode: InventoryOperationMode) {
		let empty = HashedSlot {
			has_item: false,
			item_id: None,
			item_count: None,
			components: None,
			components_to_remove: None,
		};
		let packet = ClickContainerPacket::new(VarInt(window_id(self)), VarInt(0), slot, button, mode, PrefixedArray::new(vec![]), empty);
		testing::receive(&mut self.ctx, self.player, Packet::ClickContainer(packet));
	}

	fn count(&self, name: &str) -> i32 {
		self.ctx.players.get(self.player).unwrap().inventory().count_items(|s| s.name() == name)
	}
}

/// The window ID of the open menu of the player (0 for none).
fn window_id(w: &World) -> i32 {
	let _ = w.sequence;
	w.ctx.players.get(w.player).map_or(0, |p| p.window_id() as i32)
}

#[test]
fn a_crafting_table_crafts_and_gives_the_grid_back() {
	if !crate::data::is_available() {
		return;
	}
	let mut w = World::new();
	let table = BlockPos::new(2, Y, 0);
	w.place("crafting_table", table);
	w.open(table);
	assert_eq!(w.menu().kind(), MenuKind::Crafting);
	// Two logs into the grid: the result is 4 planks.
	w.set_cursor(ItemStack::of("oak_log").map(|s| s.with_count(2)));
	w.click(5, 0, InventoryOperationMode::Pickup);
	assert_eq!(w.menu().get(0).map(|s| (s.name(), s.count())), Some(("minecraft:oak_planks", 4)));
	// A shift click crafts both logs.
	w.click(0, 0, InventoryOperationMode::ShiftClick);
	assert_eq!(w.count("minecraft:oak_planks"), 8);
	assert_eq!(w.menu().get(5), None);
	// A plank left in the grid goes back to the player when the menu closes.
	w.set_cursor(ItemStack::of("stick"));
	w.click(1, 0, InventoryOperationMode::Pickup);
	let id = window_id(&w);
	testing::receive(&mut w.ctx, w.player, Packet::CloseContainerServer(CloseContainerServerPacket::new(VarInt(id))));
	assert!(w.ctx.players.get(w.player).unwrap().menu().is_none());
	assert_eq!(w.count("minecraft:stick"), 1);
}

#[test]
fn a_furnace_smelts_in_block_ticks_and_gives_experience() {
	if !crate::data::is_available() {
		return;
	}
	let mut w = World::new();
	let pos = BlockPos::new(2, Y, 0);
	w.place("furnace", pos);
	w.open(pos);
	assert_eq!(w.menu().kind(), MenuKind::Furnace);
	w.set_cursor(ItemStack::of("raw_iron").map(|s| s.with_count(2)));
	w.click(0, 0, InventoryOperationMode::Pickup);
	w.set_cursor(ItemStack::of("coal"));
	w.click(1, 0, InventoryOperationMode::Pickup);
	// Stone is no fuel.
	w.set_cursor(ItemStack::of("stone"));
	w.click(1, 0, InventoryOperationMode::Pickup);
	assert_eq!(w.cursor().map(|s| s.name()), Some("minecraft:stone"));
	w.set_cursor(None);
	let state = furnace_state(&w.ctx, w.instance, pos).unwrap();
	assert_eq!(state.items[0].as_ref().map(ItemStack::count), Some(2), "the click wrote the block entity");

	w.ticks(5);
	assert_eq!(property(w.block(pos), "lit"), Some("true"));
	assert!(w.menu().property(0) > 0, "the viewer sees the fuel");
	assert!(w.menu().property(2) > 0, "the viewer sees the progress");
	// The furnace goes on with no viewer.
	let id = window_id(&w);
	testing::receive(&mut w.ctx, w.player, Packet::CloseContainerServer(CloseContainerServerPacket::new(VarInt(id))));
	w.ticks(400);
	let state = furnace_state(&w.ctx, w.instance, pos).unwrap();
	assert_eq!(state.items[2].as_ref().map(|s| (s.name(), s.count())), Some(("minecraft:iron_ingot", 2)));
	assert_eq!(state.recipes_used.values().sum::<i32>(), 2);

	// The output goes to the player with 1 or 2 experience (2 * 0.7).
	w.open(pos);
	assert_eq!(w.menu().get(2).map(ItemStack::count), Some(2));
	w.click(2, 0, InventoryOperationMode::ShiftClick);
	assert_eq!(w.count("minecraft:iron_ingot"), 2);
	assert!(furnace_state(&w.ctx, w.instance, pos).unwrap().recipes_used.is_empty());
	let orbs = w.ctx.entities.iter().filter(|(_, e)| e.entity_type() == scaffolding_core::EntityType::from_name("experience_orb").unwrap()).count();
	assert!(orbs >= 1);

	// The fuel is gone, so the furnace goes out.
	w.ticks(1600);
	assert_eq!(property(w.block(pos), "lit"), Some("false"));
}

#[test]
fn a_broken_furnace_drops_its_items() {
	let mut w = World::new();
	let pos = BlockPos::new(2, Y, 0);
	w.place("furnace", pos);
	let mut state = furnace_state(&w.ctx, w.instance, pos).unwrap();
	state.items[0] = ItemStack::of("raw_gold");
	state.items[1] = ItemStack::of("coal").map(|s| s.with_count(3));
	furnace::write_state(&mut w.ctx, w.instance, pos, &state);
	break_furnace(&mut w.ctx, w.instance, pos);
	let mut dropped: Vec<(String, i32)> = w.ctx.entities.iter().filter_map(|(_, e)| e.dropped_item()).map(|d| (d.stack().name().to_string(), d.stack().count())).collect();
	dropped.sort();
	assert_eq!(dropped, [("minecraft:coal".to_string(), 3), ("minecraft:raw_gold".to_string(), 1)]);
}

#[test]
fn the_stonecutter_button_selects_a_recipe() {
	if !crate::data::is_available() {
		return;
	}
	let mut w = World::new();
	let pos = BlockPos::new(2, Y, 0);
	w.place("stonecutter", pos);
	w.open(pos);
	assert_eq!(w.menu().kind(), MenuKind::Stonecutter);
	w.set_cursor(ItemStack::of("stone").map(|s| s.with_count(3)));
	w.click(0, 0, InventoryOperationMode::Pickup);
	assert_eq!(w.menu().property(0), -1);
	let stone = ItemStack::of("stone").unwrap();
	let slab = recipes().stonecutting_for(&stone).position(|r| r.result.name() == "minecraft:stone_slab").unwrap();
	let id = window_id(&w);
	testing::receive(&mut w.ctx, w.player, Packet::ClickContainerButton(ClickContainerButtonPacket::new(VarInt(id), VarInt(slab as i32))));
	assert_eq!(w.menu().property(0), slab as i16);
	assert_eq!(w.menu().get(1).map(|s| (s.name(), s.count())), Some(("minecraft:stone_slab", 2)));
	w.click(1, 0, InventoryOperationMode::ShiftClick);
	assert_eq!(w.count("minecraft:stone_slab"), 6, "three cuts of two slabs");
	assert_eq!(w.menu().get(0), None);
}

#[test]
fn a_menu_closes_when_the_player_walks_away() {
	let mut w = World::new();
	let table = BlockPos::new(2, Y, 0);
	w.place("crafting_table", table);
	w.open(table);
	assert!(w.ctx.players.get(w.player).unwrap().menu().is_some());
	w.ctx.players.get_mut(w.player).unwrap().position = Vec3::new(30.5, Y as f64, 0.5);
	w.ticks(5);
	assert!(w.ctx.players.get(w.player).unwrap().menu().is_none());
}

#[test]
fn the_recipe_packet_has_the_stonecutter_list_and_the_item_sets() {
	if !crate::data::is_available() {
		return;
	}
	let packet = recipes_packet();
	assert_eq!(packet.stonecutter_recipes.slice().len(), recipes().stonecutting.len());
	let names: Vec<String> = packet.property_sets.slice().iter().map(|s| s.identifier.to_string()).collect();
	assert!(names.contains(&"minecraft:furnace_input".to_string()));
	let furnace = packet.property_sets.slice().iter().find(|s| s.identifier.to_string() == "minecraft:furnace_input").unwrap();
	let raw_iron = ItemStack::of("raw_iron").unwrap().item();
	assert!(furnace.items.slice().iter().any(|v| v.0 == raw_iron));
}
