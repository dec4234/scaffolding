use super::*;
use crate::event::{BlockPlace, Cancellable};
use crate::game::tests::{count, packets, ready, setup};
use crate::instance::block::BlockPos;
use crate::inventory::MenuKind;
use crate::network::Outbound;
use crate::player::Vec3;
use sandstone::protocol::game::player::inventory::slots::{ChangedSlot, ComponentHashed, HashedSlot, InventoryOperationMode};
use sandstone::protocol::packets::packet_parts::block::BlockFace;
use sandstone::protocol::packets::packet_parts::player::PlayerActionStatus;
use sandstone::protocol::packets::{CloseContainerServerPacket, PlayerActionPacket, SetCreativeModeSlotPacket, UseItemOnPacket, UseItemPacket};
use sandstone::protocol::serialization::serializer_types::PrefixedArray;
use tokio::sync::mpsc::UnboundedReceiver;

fn stone(n: i32) -> ItemStack {
	ItemStack::of("stone").unwrap().with_count(n)
}

/// The hashed form that a client sends for an item.
fn hashed(item: Option<&ItemStack>) -> HashedSlot {
	match item {
		None => HashedSlot {
			has_item: false,
			item_id: None,
			item_count: None,
			components: None,
			components_to_remove: None,
		},
		Some(item) => HashedSlot {
			has_item: true,
			item_id: Some(VarInt(item.item())),
			item_count: Some(VarInt(item.count())),
			components: Some(PrefixedArray::new(
				item.components()
					.iter()
					.map(|c| ComponentHashed {
						component_type: VarInt(c.variant_id()),
						data_hash: 0,
					})
					.collect(),
			)),
			components_to_remove: Some(PrefixedArray::new(vec![])),
		},
	}
}

/// Send a click with the prediction of a client: the changed slots and the cursor.
#[allow(clippy::too_many_arguments)]
fn click(ctx: &mut GameContext, player: PlayerId, window: u8, slot: i16, button: i8, mode: InventoryOperationMode, changed: Vec<(i16, Option<ItemStack>)>, cursor: Option<ItemStack>) {
	let state_id = ctx.players.get(player).unwrap().window.state_id;
	let changed = changed
		.iter()
		.map(|(s, item)| ChangedSlot {
			slot: *s,
			slot_data: hashed(item.as_ref()),
		})
		.collect();
	ctx.handle_packet(
		player,
		Packet::ClickContainer(ClickContainerPacket::new(
			VarInt(window as i32),
			VarInt(state_id),
			slot,
			button,
			mode,
			PrefixedArray::new(changed),
			hashed(cursor.as_ref()),
		)),
	);
}

/// A player in survival mode whose client has its inventory.
fn survival() -> (GameContext, PlayerId, [crate::instance::InstanceId; 3], UnboundedReceiver<Outbound>) {
	let (mut ctx, player, instances, mut rx) = setup(1);
	ready(&mut ctx, player, &mut rx);
	ctx.players.get_mut(player).unwrap().game_mode = GameMode::Survival;
	ctx.sync_inventories();
	packets(&mut rx);
	(ctx, player, instances, rx)
}

#[test]
fn first_sync_sends_the_whole_inventory_and_the_held_slot() {
	let (mut ctx, player, _, mut rx) = setup(1);
	packets(&mut rx);
	ctx.players.get_mut(player).unwrap().inventory_mut().set(slot::hotbar(0), stone(3));
	ctx.sync_inventories();
	let sent = packets(&mut rx);
	let content = sent.iter().find_map(|p| match p {
		Packet::SetContainerContent(p) => Some(p),
		_ => None,
	});
	let content = content.expect("a Set Container Content packet");
	assert_eq!(content.window_id.0, 0);
	assert_eq!(content.slot_data.slice().len(), slot::COUNT);
	assert_eq!(content.slot_data.slice()[slot::hotbar(0)].item_count.0, 3);
	assert_eq!(count(&sent, |p| matches!(p, Packet::SetHeldItem(_))), 1);
	ctx.sync_inventories();
	assert!(packets(&mut rx).is_empty());
}

#[test]
fn a_correct_prediction_sends_nothing_and_a_wrong_one_is_fixed() {
	let (mut ctx, player, _, mut rx) = survival();
	ctx.players.get_mut(player).unwrap().inventory_mut().set(9, stone(10));
	ctx.sync_inventories();
	packets(&mut rx);

	click(&mut ctx, player, 0, 9, 1, InventoryOperationMode::Pickup, vec![(9, Some(stone(5)))], Some(stone(5)));
	assert!(packets(&mut rx).is_empty(), "the client predicted the same result");
	assert_eq!(ctx.players.get(player).unwrap().inventory().cursor(), Some(&stone(5)));

	// The client says that the left click put all 5 items in slot 10, but it puts them in
	// slot 11 by mistake. The server sends both slots.
	click(&mut ctx, player, 0, 10, 0, InventoryOperationMode::Pickup, vec![(11, Some(stone(5)))], None);
	let sent = packets(&mut rx);
	let mut slots: Vec<(i16, i32)> = sent
		.iter()
		.filter_map(|p| match p {
			Packet::SetContainerSlot(p) => Some((p.slot, p.slot_data.item_count.0)),
			_ => None,
		})
		.collect();
	slots.sort();
	assert_eq!(slots, vec![(10, 5), (11, 0)]);
}

#[test]
fn an_old_state_id_gets_all_slots() {
	let (mut ctx, player, _, mut rx) = survival();
	ctx.players.get_mut(player).unwrap().window.state_id += 1;
	ctx.handle_packet(
		player,
		Packet::ClickContainer(ClickContainerPacket::new(
			VarInt(0),
			VarInt(0),
			9,
			0,
			InventoryOperationMode::Pickup,
			PrefixedArray::new(vec![]),
			hashed(None),
		)),
	);
	assert_eq!(count(&packets(&mut rx), |p| matches!(p, Packet::SetContainerContent(_))), 1);
}

#[test]
fn a_cancelled_click_changes_nothing_and_resyncs() {
	let (mut ctx, player, _, mut rx) = survival();
	ctx.players.get_mut(player).unwrap().inventory_mut().set(9, stone(10));
	ctx.sync_inventories();
	packets(&mut rx);
	ctx.events.on(|_, e: &mut InventoryClick| {
		assert_eq!(e.player_slot(), Some(9));
		assert_eq!(e.item, Some(stone(10)));
		e.cancel();
	});

	click(&mut ctx, player, 0, 9, 0, InventoryOperationMode::Pickup, vec![(9, None)], Some(stone(10)));
	let p = ctx.players.get(player).unwrap();
	assert_eq!(p.inventory().get(9), Some(&stone(10)));
	assert_eq!(p.inventory().cursor(), None);
	assert_eq!(
		count(
			&packets(&mut rx),
			|p| matches!(p, Packet::SetContainerContent(c) if c.window_id.0 == 0 && c.carried_item.item_count.0 == 0)
		),
		1
	);
}

#[test]
fn spectators_cannot_click() {
	let (mut ctx, player, _, mut rx) = survival();
	ctx.players.get_mut(player).unwrap().game_mode = GameMode::Spectator;
	ctx.players.get_mut(player).unwrap().inventory_mut().set(9, stone(1));
	click(&mut ctx, player, 0, 9, 0, InventoryOperationMode::Pickup, vec![(9, None)], Some(stone(1)));
	assert_eq!(ctx.players.get(player).unwrap().inventory().get(9), Some(&stone(1)));
	ctx.sync_inventories();
	assert_eq!(count(&packets(&mut rx), |p| matches!(p, Packet::SetContainerContent(_))), 1);
}

#[test]
fn drag_over_three_slots() {
	let (mut ctx, player, _, mut rx) = survival();
	ctx.players.get_mut(player).unwrap().inventory_mut().set_cursor(stone(9));
	ctx.sync_inventories();
	packets(&mut rx);
	click(&mut ctx, player, 0, -999, 0, InventoryOperationMode::Drag, vec![], Some(stone(9)));
	for s in [9, 10, 11] {
		click(&mut ctx, player, 0, s, 1, InventoryOperationMode::Drag, vec![], Some(stone(9)));
	}
	click(
		&mut ctx,
		player,
		0,
		-999,
		2,
		InventoryOperationMode::Drag,
		vec![(9, Some(stone(3))), (10, Some(stone(3))), (11, Some(stone(3)))],
		None,
	);
	let inv = ctx.players.get(player).unwrap().inventory();
	assert_eq!((inv.get(9), inv.get(10), inv.get(11), inv.cursor()), (Some(&stone(3)), Some(&stone(3)), Some(&stone(3)), None));
	assert!(packets(&mut rx).is_empty());
}

#[test]
fn read_only_selector_moves_the_player_with_no_desync() {
	let (mut ctx, player, [_, b, _], mut rx) = survival();
	let compass = ItemStack::of("compass").unwrap().with_name("Games");
	ctx.players.get_mut(player).unwrap().inventory_mut().set(slot::hotbar(0), compass.clone());
	ctx.sync_inventories();

	let target = ItemStack::of("grass_block").unwrap().with_name("Game B").with_glint(true);
	let menu = Menu::chest(1, "Select a game").read_only().with_item(4, target.clone()).on_click(move |ctx, click| {
		assert_eq!(click.slot, 4);
		ctx.close_menu(click.player);
		ctx.transfer(click.player, b, Vec3::new(0.5, -60.0, 0.5));
	});
	ctx.open_menu(player, menu);
	let sent = packets(&mut rx);
	let open = sent.iter().position(|p| matches!(p, Packet::OpenScreen(o) if o.window_type.0 == 0)).expect("Open Screen");
	let content = sent
		.iter()
		.position(|p| matches!(p, Packet::SetContainerContent(c) if c.window_id.0 == 1 && c.slot_data.slice().len() == 9 + 36));
	assert!(open < content.expect("the menu items"));

	// The client predicts that the left click takes the item onto the cursor.
	click(&mut ctx, player, 1, 4, 0, InventoryOperationMode::Pickup, vec![(4, None)], Some(target.clone()));
	ctx.apply_commands();
	let p = ctx.players.get(player).unwrap();
	assert_eq!(p.instance(), b);
	assert!(p.menu().is_none());
	assert_eq!(p.inventory().cursor(), None);
	assert_eq!(p.inventory().get(slot::hotbar(0)), Some(&compass));

	ctx.sync_inventories();
	let sent = packets(&mut rx);
	assert_eq!(count(&sent, |p| matches!(p, Packet::CloseContainer(c) if c.window_id.0 == 1)), 1);
	// No packet for the closed menu window after the close.
	let close = sent.iter().position(|p| matches!(p, Packet::CloseContainer(_))).unwrap();
	assert!(
		!sent[close..]
			.iter()
			.any(|p| matches!(p, Packet::SetContainerSlot(s) if s.window_id.0 == 1) || matches!(p, Packet::SetContainerContent(c) if c.window_id.0 == 1))
	);
	// The player inventory window is sent again, with the compass and an empty cursor.
	let content = sent
		.iter()
		.find_map(|p| match p {
			Packet::SetContainerContent(c) if c.window_id.0 == 0 => Some(c),
			_ => None,
		})
		.expect("the player inventory");
	assert_eq!(content.slot_data.slice()[slot::hotbar(0)], compass.to_slot());
	assert_eq!(content.carried_item.item_count.0, 0);
}

#[test]
fn read_only_menu_blocks_shift_click_from_the_inventory() {
	let (mut ctx, player, _, mut rx) = survival();
	ctx.players.get_mut(player).unwrap().inventory_mut().set(slot::hotbar(0), stone(5));
	ctx.open_menu(player, Menu::chest(1, "Shop").read_only());
	packets(&mut rx);
	// Window slot 9 + 27 is hotbar slot 0.
	click(&mut ctx, player, 1, 36, 0, InventoryOperationMode::ShiftClick, vec![(36, None), (0, Some(stone(5)))], None);
	let p = ctx.players.get(player).unwrap();
	assert_eq!(p.inventory().get(slot::hotbar(0)), Some(&stone(5)));
	assert!(p.menu().unwrap().get(0).is_none());
	assert_eq!(count(&packets(&mut rx), |p| matches!(p, Packet::SetContainerContent(c) if c.window_id.0 == 1)), 1);
}

#[test]
fn editable_menu_moves_items_and_closes_with_the_handler() {
	let (mut ctx, player, _, mut rx) = survival();
	ctx.players.get_mut(player).unwrap().inventory_mut().set(slot::hotbar(0), stone(5));
	let menu = Menu::new(MenuKind::Hopper, "Box").on_close(|ctx, player, menu| {
		ctx.players.get(player).unwrap().send_message(format!("closed with {:?}", menu.get(0).map(ItemStack::count)));
	});
	ctx.open_menu(player, menu);
	packets(&mut rx);
	// Window slot 5 + 27 is hotbar slot 0. Shift-click moves it into the menu.
	click(&mut ctx, player, 1, 32, 0, InventoryOperationMode::ShiftClick, vec![(32, None), (0, Some(stone(5)))], None);
	assert!(packets(&mut rx).is_empty());
	assert_eq!(ctx.players.get(player).unwrap().menu().unwrap().get(0), Some(&stone(5)));

	ctx.handle_packet(player, Packet::CloseContainerServer(CloseContainerServerPacket::new(VarInt(1))));
	assert!(ctx.players.get(player).unwrap().menu().is_none());
	let sent = packets(&mut rx);
	assert_eq!(count(&sent, |p| matches!(p, Packet::SystemChatMessage(_))), 1, "the close handler ran");
	assert_eq!(count(&sent, |p| matches!(p, Packet::CloseContainer(_))), 0, "the client closed it, so no close packet");
	ctx.sync_inventories();
	assert_eq!(count(&packets(&mut rx), |p| matches!(p, Packet::SetContainerContent(c) if c.window_id.0 == 0)), 1);
}

#[test]
fn closing_the_inventory_returns_the_crafting_grid_and_cursor() {
	let (mut ctx, player, _, _rx) = survival();
	let inv = ctx.players.get_mut(player).unwrap().inventory_mut();
	inv.set(2, stone(4));
	inv.set_cursor(stone(6));
	ctx.handle_packet(player, Packet::CloseContainerServer(CloseContainerServerPacket::new(VarInt(0))));
	let inv = ctx.players.get(player).unwrap().inventory();
	assert_eq!(inv.get(2), None);
	assert_eq!(inv.cursor(), None);
	assert_eq!(inv.get(slot::hotbar(0)), Some(&stone(10)));
}

#[test]
fn creative_slot_sets_the_item_with_no_echo() {
	let (mut ctx, player, _, mut rx) = setup(1);
	ctx.sync_inventories();
	packets(&mut rx);
	ctx.handle_packet(player, Packet::SetCreativeModeSlot(SetCreativeModeSlotPacket::new(slot::hotbar(1) as i16, stone(64).to_slot().into())));
	assert_eq!(ctx.players.get(player).unwrap().inventory().get(slot::hotbar(1)), Some(&stone(64)));
	ctx.sync_inventories();
	assert!(packets(&mut rx).is_empty());

	// Too many items for the stack size: the server keeps its item and sends it.
	ctx.handle_packet(player, Packet::SetCreativeModeSlot(SetCreativeModeSlotPacket::new(slot::hotbar(1) as i16, stone(65).to_slot().into())));
	ctx.sync_inventories();
	assert_eq!(count(&packets(&mut rx), |p| matches!(p, Packet::SetContainerSlot(s) if s.slot_data.item_count.0 == 64)), 1);

	// Survival clients cannot do it.
	ctx.players.get_mut(player).unwrap().game_mode = GameMode::Survival;
	ctx.handle_packet(player, Packet::SetCreativeModeSlot(SetCreativeModeSlotPacket::new(slot::hotbar(2) as i16, stone(1).to_slot().into())));
	assert_eq!(ctx.players.get(player).unwrap().inventory().get(slot::hotbar(2)), None);
}

#[test]
fn item_use_event_and_cancel_resync() {
	let (mut ctx, player, _, mut rx) = survival();
	let compass = ItemStack::of("compass").unwrap();
	ctx.players.get_mut(player).unwrap().inventory_mut().set(slot::hotbar(0), compass.clone());
	ctx.sync_inventories();
	packets(&mut rx);
	ctx.events.on(move |_, e: &mut ItemUse| {
		assert_eq!(e.hand, Hand::Main);
		assert_eq!(e.item.name(), "minecraft:compass");
		e.cancel();
	});
	ctx.handle_packet(player, Packet::UseItem(UseItemPacket::new(UseItemHand::MainHand, VarInt(7), 0.0, 0.0)));
	ctx.sync_inventories();
	let sent = packets(&mut rx);
	assert_eq!(count(&sent, |p| matches!(p, Packet::SetContainerSlot(s) if s.slot == slot::hotbar(0) as i16)), 1);
}

#[test]
fn drop_key_fires_the_event_and_a_cancel_gives_the_item_back() {
	let (mut ctx, player, _, mut rx) = survival();
	ctx.players.get_mut(player).unwrap().inventory_mut().set(slot::hotbar(0), stone(5));
	ctx.sync_inventories();
	packets(&mut rx);
	ctx.events.on(|_, e: &mut PlayerDropItem| {
		if e.item.count() > 1 {
			e.cancel();
		}
	});
	let drop = |ctx: &mut GameContext, status| {
		ctx.handle_packet(
			player,
			Packet::PlayerAction(PlayerActionPacket::new(status, BlockPos::new(0, 0, 0).to_position(), BlockFace::Bottom, VarInt(0))),
		)
	};
	drop(&mut ctx, PlayerActionStatus::DropItem);
	assert_eq!(ctx.players.get(player).unwrap().inventory().get(slot::hotbar(0)), Some(&stone(4)));
	drop(&mut ctx, PlayerActionStatus::DropItemStack);
	assert_eq!(
		ctx.players.get(player).unwrap().inventory().get(slot::hotbar(0)),
		Some(&stone(4)),
		"the cancelled drop gave the stack back"
	);
	ctx.sync_inventories();
	assert_eq!(count(&packets(&mut rx), |p| matches!(p, Packet::SetContainerSlot(s) if s.slot_data.item_count.0 == 4)), 1);
}

#[test]
fn swap_hands_and_equipment() {
	let (mut ctx, player, _, _rx) = survival();
	let sword = ItemStack::of("iron_sword").unwrap();
	ctx.players.get_mut(player).unwrap().inventory_mut().set(slot::hotbar(0), sword.clone());
	ctx.handle_packet(
		player,
		Packet::PlayerAction(PlayerActionPacket::new(
			PlayerActionStatus::SwapItemInHand,
			BlockPos::new(0, 0, 0).to_position(),
			BlockFace::Bottom,
			VarInt(0),
		)),
	);
	ctx.sync_inventories();
	let p = ctx.players.get(player).unwrap();
	assert_eq!(p.item_in_hand(Hand::Off), Some(&sword));
	assert_eq!(p.item_in_hand(Hand::Main), None);
	assert_eq!(p.equipment().get(EquipmentSlot::OffHand), Some(&sword));
	assert_eq!(p.equipment().get(EquipmentSlot::MainHand), None);
}

fn swap_key(ctx: &mut GameContext, player: PlayerId) {
	let packet = PlayerActionPacket::new(PlayerActionStatus::SwapItemInHand, BlockPos::new(0, 0, 0).to_position(), BlockFace::Bottom, VarInt(0));
	ctx.handle_packet(player, Packet::PlayerAction(packet));
}

#[test]
fn swap_hands_fires_an_event_that_can_change_or_cancel_it() {
	let (mut ctx, player, _, mut rx) = survival();
	let sword = ItemStack::of("iron_sword").unwrap();
	let shield = ItemStack::of("shield").unwrap();
	let inventory = ctx.players.get_mut(player).unwrap().inventory_mut();
	inventory.set(slot::hotbar(0), sword.clone());
	inventory.set(slot::OFF_HAND, shield.clone());
	ctx.sync_inventories();
	packets(&mut rx);

	let mode = std::sync::Arc::new(std::sync::Mutex::new(0));
	let mode_in = mode.clone();
	let (sword_in, shield_in) = (sword.clone(), shield.clone());
	ctx.events.on(move |_, e: &mut crate::event::PlayerSwapHands| {
		assert_eq!(e.main_hand.as_ref(), Some(&shield_in));
		assert_eq!(e.off_hand.as_ref(), Some(&sword_in));
		match *mode_in.lock().unwrap() {
			1 => e.cancel(),
			2 => e.off_hand = None,
			_ => {}
		}
	});

	*mode.lock().unwrap() = 1;
	swap_key(&mut ctx, player);
	let p = ctx.players.get(player).unwrap();
	assert_eq!(
		(p.item_in_hand(Hand::Main), p.item_in_hand(Hand::Off)),
		(Some(&sword), Some(&shield)),
		"a cancelled swap changes nothing"
	);
	ctx.sync_inventories();
	assert_eq!(
		count(&packets(&mut rx), |p| matches!(p, Packet::SetPlayerInventorySlot(_) | Packet::SetContainerSlot(_))),
		2,
		"the two slots go to the client again"
	);

	*mode.lock().unwrap() = 2;
	swap_key(&mut ctx, player);
	let p = ctx.players.get(player).unwrap();
	assert_eq!((p.item_in_hand(Hand::Main), p.item_in_hand(Hand::Off)), (Some(&shield), None), "the listener changed the off hand item");
}

#[test]
fn survival_block_place_uses_one_item() {
	let (mut ctx, player, _, _rx) = survival();
	ctx.players.get_mut(player).unwrap().inventory_mut().set(slot::hotbar(0), stone(2));
	ctx.events.on(|_, e: &mut BlockPlace| assert_eq!(e.item, stone(2)));
	let place = |ctx: &mut GameContext, x: i32| {
		ctx.handle_packet(
			player,
			Packet::UseItemOn(UseItemOnPacket::new(
				UseItemHand::MainHand,
				BlockPos::new(x, -61, 2).to_position(),
				BlockFace::Top,
				0.5,
				1.0,
				0.5,
				false,
				false,
				VarInt(1),
			)),
		)
	};
	place(&mut ctx, 2);
	assert_eq!(ctx.players.get(player).unwrap().inventory().get(slot::hotbar(0)), Some(&stone(1)));
}

#[test]
fn drop_key_after_a_held_slot_change() {
	use sandstone::protocol::packets::SetHeldItemServerPacket;
	let (mut ctx, player, _, mut rx) = survival();
	ctx.players.get_mut(player).unwrap().game_mode = GameMode::Adventure;
	ctx.players.get_mut(player).unwrap().inventory_mut().set(slot::hotbar(4), stone(32));
	ctx.sync_inventories();
	packets(&mut rx);
	ctx.handle_packet(player, Packet::SetHeldItemServer(SetHeldItemServerPacket::new(4)));
	ctx.handle_packet(
		player,
		Packet::PlayerAction(PlayerActionPacket::new(
			PlayerActionStatus::DropItem,
			BlockPos::new(0, 0, 0).to_position(),
			BlockFace::Bottom,
			VarInt(0),
		)),
	);
	assert_eq!(ctx.players.get(player).unwrap().inventory().get(slot::hotbar(4)), Some(&stone(31)));
}

#[test]
fn item_use_state_release_and_slot_change() {
	use crate::entity::meta::{MetadataValue, index};
	use crate::event::PlayerReleaseItem;
	use sandstone::protocol::packets::SetHeldItemServerPacket;
	use std::sync::{Arc, Mutex};
	let (mut ctx, player, _, _rx) = survival();
	assert!(!ctx.start_using_item(player, Hand::Main), "an empty hand");
	ctx.players.get_mut(player).unwrap().inventory_mut().set(slot::OFF_HAND, ItemStack::of("bow").unwrap());
	ctx.tick = 5;
	assert!(ctx.start_using_item(player, Hand::Off));
	let p = ctx.players.get(player).unwrap();
	assert_eq!((p.active_hand(), p.item_use_start()), (Some(Hand::Off), Some(5)));
	assert_eq!(p.metadata().get(index::LIVING_FLAGS), Some(&MetadataValue::Byte(0x03)));

	let released = Arc::new(Mutex::new(None));
	let r = released.clone();
	ctx.events
		.on(move |_, e: &mut PlayerReleaseItem| *r.lock().unwrap() = Some((e.hand, e.ticks_used, e.item.clone().map(|i| i.name()))));
	ctx.tick = 25;
	let release = PlayerActionPacket::new(PlayerActionStatus::ShootArrowOrFinishEating, BlockPos::new(0, 0, 0).to_position(), BlockFace::Bottom, VarInt(0));
	ctx.handle_packet(player, Packet::PlayerAction(release.clone()));
	assert_eq!(*released.lock().unwrap(), Some((Hand::Off, 20, Some("minecraft:bow"))));
	let p = ctx.players.get(player).unwrap();
	assert!(!p.is_using_item());
	assert_eq!(p.metadata().get(index::LIVING_FLAGS), Some(&MetadataValue::Byte(0)));

	*released.lock().unwrap() = None;
	ctx.handle_packet(player, Packet::PlayerAction(release));
	assert_eq!(*released.lock().unwrap(), None, "no use, no event");

	ctx.start_using_item(player, Hand::Off);
	ctx.handle_packet(player, Packet::SetHeldItemServer(SetHeldItemServerPacket::new(3)));
	assert!(!ctx.players.get(player).unwrap().is_using_item(), "a new held slot stops the use");
	assert_eq!(*released.lock().unwrap(), None);
}

#[test]
fn shared_menus_show_the_changes_of_each_viewer() {
	let (mut ctx, _, [a, _, _], _rx) = setup(1);
	let (alice, mut alice_client) = crate::testing::add_player(&mut ctx, "Alice", a, Vec3::new(0.5, -60.0, 0.5), GameMode::Survival);
	let (bob, mut bob_client) = crate::testing::add_player(&mut ctx, "Bob", a, Vec3::new(0.5, -60.0, 0.5), GameMode::Survival);
	let share = crate::inventory::MenuShare::new();
	ctx.open_menu(alice, Menu::chest(1, "Chest").shared(share).with_item(0, stone(5)));
	// Bob opens the chest with no items: he gets the items of the menu of Alice.
	ctx.open_menu(bob, Menu::chest(1, "Chest").shared(share));
	assert_eq!(ctx.players.get(bob).unwrap().menu().unwrap().get(0), Some(&stone(5)));
	ctx.sync_inventories();
	alice_client.packets();
	bob_client.packets();

	// Alice takes the stone. Bob sees the empty slot at the end of the tick.
	click(&mut ctx, alice, 1, 0, 0, InventoryOperationMode::Pickup, vec![(0, None)], Some(stone(5)));
	assert_eq!(ctx.players.get(alice).unwrap().inventory().cursor(), Some(&stone(5)));
	assert_eq!(ctx.players.get(bob).unwrap().menu().unwrap().get(0), None);
	// Bob clicks the same slot in the same tick: the stone is not there for him to take, and his
	// client gets its cursor back.
	click(&mut ctx, bob, 1, 0, 0, InventoryOperationMode::Pickup, vec![(0, None)], Some(stone(5)));
	assert_eq!(ctx.players.get(bob).unwrap().inventory().cursor(), None);
	assert!(bob_client.packets().iter().any(|p| matches!(p, Packet::SetCursorItem(c) if c.item.item_count.0 == 0)));

	// Alice puts the stone back. Bob, who did not click, gets the slot at the end of the tick.
	click(&mut ctx, alice, 1, 0, 0, InventoryOperationMode::Pickup, vec![(0, Some(stone(5)))], None);
	assert!(bob_client.packets().is_empty());
	ctx.sync_inventories();
	let sent = bob_client.packets();
	assert!(sent.iter().any(|p| matches!(p, Packet::SetContainerSlot(s) if s.window_id.0 == 1 && s.slot == 0 && s.slot_data.item_count.0 == 5)));

	// A plugin change to one menu goes to the other menu at the end of the tick.
	ctx.players.get_mut(bob).unwrap().menu_mut().unwrap().set(3, stone(2));
	ctx.sync_inventories();
	assert_eq!(ctx.players.get(alice).unwrap().menu().unwrap().get(3), Some(&stone(2)));

	// A menu with another share key has its own items.
	ctx.close_menu(bob);
	ctx.open_menu(bob, Menu::chest(1, "Chest").shared(crate::inventory::MenuShare::new()));
	assert_eq!(ctx.players.get(bob).unwrap().menu().unwrap().get(3), None);
}

/// Two planks in a column make four sticks.
struct Sticks;

impl crate::inventory::Crafter for Sticks {
	fn craft(&self, grid: &[Option<ItemStack>], width: usize) -> Option<crate::inventory::Craft> {
		let filled: Vec<usize> = (0..grid.len()).filter(|i| grid[*i].is_some()).collect();
		let planks = filled.iter().all(|i| grid[*i].as_ref().is_some_and(|s| s.name() == "minecraft:oak_planks"));
		(planks && filled.len() == 2 && filled[1] == filled[0] + width).then(|| crate::inventory::Craft {
			result: ItemStack::of("stick").unwrap().with_count(4),
			remainders: Vec::new(),
		})
	}
}

#[test]
fn the_inventory_grid_crafts_with_the_crafter() {
	let (mut ctx, player, _, mut rx) = survival();
	ctx.set_crafter(Arc::new(Sticks));
	let crafted = Arc::new(std::sync::atomic::AtomicI32::new(0));
	let counter = crafted.clone();
	ctx.events.on(move |_: &mut GameContext, e: &mut ItemCraft| {
		assert_eq!(e.menu, None);
		counter.fetch_add(e.item.count(), std::sync::atomic::Ordering::Relaxed);
	});
	let planks = ItemStack::of("oak_planks").unwrap().with_count(3);
	let p = ctx.players.get_mut(player).unwrap();
	p.inventory.set(slot::hotbar(0), planks.clone());
	// Put 3 planks in grid slot 1 and 3 planks in grid slot 3 (one column of the 2x2 grid).
	p.inventory.set(slot::MAIN.start, planks.clone());
	click(&mut ctx, player, 0, slot::hotbar(0) as i16, 0, InventoryOperationMode::Pickup, vec![], Some(planks.clone()));
	click(&mut ctx, player, 0, 1, 0, InventoryOperationMode::Pickup, vec![], None);
	click(&mut ctx, player, 0, slot::MAIN.start as i16, 0, InventoryOperationMode::Pickup, vec![], Some(planks.clone()));
	click(&mut ctx, player, 0, 3, 0, InventoryOperationMode::Pickup, vec![], None);
	let inv = &ctx.players.get(player).unwrap().inventory;
	assert_eq!(inv.get(slot::CRAFT_RESULT).map(|s| (s.name(), s.count())), Some(("minecraft:stick", 4)));

	// A left click takes one craft onto the cursor.
	click(&mut ctx, player, 0, 0, 0, InventoryOperationMode::Pickup, vec![], None);
	let inv = &ctx.players.get(player).unwrap().inventory;
	assert_eq!(inv.cursor().map(ItemStack::count), Some(4));
	assert_eq!(inv.get(1).map(ItemStack::count), Some(2));
	assert_eq!(inv.get(3).map(ItemStack::count), Some(2));
	// A shift click crafts the rest into the inventory.
	ctx.players.get_mut(player).unwrap().inventory.set_cursor(None);
	click(&mut ctx, player, 0, 0, 0, InventoryOperationMode::ShiftClick, vec![], None);
	let inv = &ctx.players.get(player).unwrap().inventory;
	assert_eq!(inv.get(1), None);
	assert_eq!(inv.get(3), None);
	assert_eq!(inv.get(slot::CRAFT_RESULT), None);
	assert_eq!(inv.count_items(|s| s.name() == "minecraft:stick"), 8);
	assert_eq!(crafted.load(std::sync::atomic::Ordering::Relaxed), 12);
	// A result slot takes no items.
	ctx.players.get_mut(player).unwrap().inventory.set_cursor(stone(1));
	click(&mut ctx, player, 0, 0, 0, InventoryOperationMode::Pickup, vec![], None);
	assert_eq!(ctx.players.get(player).unwrap().inventory.get(slot::CRAFT_RESULT), None);
	packets(&mut rx);
}

/// A logic with an input slot for stone only, an output slot and a button that doubles the input.
struct Doubler;

impl crate::inventory::MenuLogic for Doubler {
	fn may_place(&self, slot: usize, item: &ItemStack) -> bool {
		slot == 0 && item.name() == "minecraft:stone"
	}

	fn reports_takes(&self, slot: usize) -> bool {
		slot == 1
	}

	fn button(&mut self, items: &mut [Option<ItemStack>], button: u32) -> bool {
		if button != 0 {
			return false;
		}
		let Some(input) = items[0].take() else { return false };
		items[1] = Some(input.copy_with_count(input.count() * 2));
		true
	}
}

#[test]
fn a_menu_logic_filters_slots_and_runs_buttons_and_handlers() {
	let (mut ctx, player, _, mut rx) = survival();
	let taken = Arc::new(std::sync::Mutex::new(Vec::new()));
	let changes = Arc::new(std::sync::atomic::AtomicI32::new(0));
	let (t, c) = (taken.clone(), changes.clone());
	let menu = Menu::new(MenuKind::Furnace, "Doubler")
		.with_logic(Doubler)
		.on_take(move |_, _, slot, item| t.lock().unwrap().push((slot, item.count())))
		.on_change(move |_, _, _| {
			c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
		});
	ctx.open_menu(player, menu);
	let window = ctx.players.get(player).unwrap().window.window_id;
	ctx.players.get_mut(player).unwrap().inventory.set(slot::MAIN.start, stone(5));
	ctx.players.get_mut(player).unwrap().inventory.set(slot::MAIN.start + 1, ItemStack::of("dirt").unwrap());
	// Shift clicks: stone goes into slot 0, dirt finds no target and moves to the hotbar.
	click(&mut ctx, player, window, 3, 0, InventoryOperationMode::ShiftClick, vec![], None);
	click(&mut ctx, player, window, 4, 0, InventoryOperationMode::ShiftClick, vec![], None);
	let p = ctx.players.get(player).unwrap();
	assert_eq!(p.menu().unwrap().get(0), Some(&stone(5)));
	assert_eq!(p.inventory.get(slot::hotbar(0)).map(ItemStack::name), Some("minecraft:dirt"));
	assert_eq!(changes.load(std::sync::atomic::Ordering::Relaxed), 1, "the dirt did not change the menu");

	ctx.handle_packet(player, Packet::ClickContainerButton(sandstone::protocol::packets::ClickContainerButtonPacket::new(VarInt(window as i32), VarInt(0))));
	assert_eq!(ctx.players.get(player).unwrap().menu().unwrap().get(1), Some(&stone(10)));
	assert_eq!(changes.load(std::sync::atomic::Ordering::Relaxed), 2);

	// The output takes no items, and a right click takes half of it.
	ctx.players.get_mut(player).unwrap().inventory.set_cursor(ItemStack::of("dirt"));
	click(&mut ctx, player, window, 1, 0, InventoryOperationMode::Pickup, vec![], None);
	assert_eq!(ctx.players.get(player).unwrap().menu().unwrap().get(1), Some(&stone(10)));
	assert_eq!(ctx.players.get(player).unwrap().inventory.cursor().map(ItemStack::name), Some("minecraft:dirt"));
	ctx.players.get_mut(player).unwrap().inventory.set_cursor(None);
	click(&mut ctx, player, window, 1, 1, InventoryOperationMode::Pickup, vec![], None);
	assert_eq!(ctx.players.get(player).unwrap().menu().unwrap().get(1), Some(&stone(5)));
	assert_eq!(*taken.lock().unwrap(), vec![(1, 5)]);

	// Properties go to the viewer at the end of the tick.
	packets(&mut rx);
	ctx.players.get_mut(player).unwrap().menu_mut().unwrap().set_property(2, 77);
	ctx.sync_inventories();
	let sent = packets(&mut rx);
	assert_eq!(count(&sent, |p| matches!(p, Packet::SetContainerProperty(p) if p.property == 2 && p.value == 77)), 1);
	ctx.sync_inventories();
	assert_eq!(count(&packets(&mut rx), |p| matches!(p, Packet::SetContainerProperty(_))), 0);
}

/// A logic that takes buttons 0 to 2.
struct ThreeButtons;

impl crate::inventory::MenuLogic for ThreeButtons {
	fn button(&mut self, _items: &mut [Option<ItemStack>], button: u32) -> bool {
		button < 3
	}

	fn update(&mut self, items: &mut [Option<ItemStack>]) {
		// The result: a copy of the input.
		items[2] = items[0].clone();
	}
}

#[test]
fn a_button_handler_moves_items_from_the_inventory() {
	let (mut ctx, player, _, _rx) = survival();
	let pressed = Arc::new(std::sync::Mutex::new(Vec::new()));
	let seen = pressed.clone();
	let menu = Menu::new(MenuKind::Furnace, "Buttons").with_logic(ThreeButtons).on_button(move |ctx, player, button, menu| {
		seen.lock().unwrap().push(button);
		let item = ctx.players.get_mut(player).unwrap().inventory_mut().take(slot::MAIN.start);
		menu.set(0, item);
	});
	ctx.open_menu(player, menu);
	let window = ctx.players.get(player).unwrap().window.window_id;
	ctx.players.get_mut(player).unwrap().inventory.set(slot::MAIN.start, stone(5));
	ctx.handle_packet(player, Packet::ClickContainerButton(sandstone::protocol::packets::ClickContainerButtonPacket::new(VarInt(window as i32), VarInt(7))));
	assert!(pressed.lock().unwrap().is_empty(), "the logic refused the button");
	ctx.handle_packet(player, Packet::ClickContainerButton(sandstone::protocol::packets::ClickContainerButtonPacket::new(VarInt(window as i32), VarInt(1))));
	assert_eq!(*pressed.lock().unwrap(), vec![1]);
	let p = ctx.players.get(player).unwrap();
	assert_eq!(p.menu().unwrap().get(0), Some(&stone(5)));
	assert_eq!(p.menu().unwrap().get(2), Some(&stone(5)), "the logic sets the result after the handler");
	assert!(p.inventory.get(slot::MAIN.start).is_none());
	// The handler stays for the next button.
	ctx.handle_packet(player, Packet::ClickContainerButton(sandstone::protocol::packets::ClickContainerButtonPacket::new(VarInt(window as i32), VarInt(2))));
	assert_eq!(*pressed.lock().unwrap(), vec![1, 2]);
}
