use super::*;
use crate::events::ServerStatusUpdate;
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::instance::generator::VoidGenerator;
use scaffolding_core::sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::sandstone::protocol::packets::packet_parts::player::PlayerActionStatus;
use scaffolding_core::sandstone::protocol::packets::{Packet, PlayerActionPacket};
use scaffolding_core::sandstone::protocol_types::datatypes::game_types::Position;
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::{EntityId, Instance, PlayerNpc, testing};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SPAWN: Vec3 = Vec3 {
	x: 0.5,
	y: 64.0,
	z: 0.5,
};

fn online(players: i32) -> ServerState {
	ServerState::Online(Box::new(ServerStatus {
		online: players,
		max: 20,
		motd: TextComponent::new("A server"),
		version: "26.3".to_string(),
		latency: Duration::from_millis(5),
	}))
}

fn setup() -> (GameContext, InstanceId, InstanceId, PlayerId) {
	let mut ctx = testing::context();
	LobbyPlugin::new()
		.refresh_period(0)
		.server(BackendServer::new("a", "Server A", "localhost", 25566))
		.server(BackendServer::new("b", "Server B", "localhost", 25567))
		.on_enable(&mut ctx);
	let lobby = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, VoidGenerator));
	let game = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, VoidGenerator));
	add_lobby(&mut ctx, lobby, Lobby::new().spawn(SPAWN, 90.0, 0.0).hotbar(HotbarItem::server_menu(0)).hotbar(HotbarItem::spawn(8)));
	let (alice, _) = testing::add_player(&mut ctx, "Alice", lobby, SPAWN, GameMode::Survival);
	(ctx, lobby, game, alice)
}

fn hotbar_action(ctx: &GameContext, player: PlayerId, slot: u8) -> Option<HotbarAction> {
	ctx.players.get(player)?.inventory().get(slot::hotbar(slot)).and_then(item_action)
}

#[test]
fn entering_gives_items_and_leaving_takes_them() {
	let (mut ctx, lobby, game, alice) = setup();
	let sword = ItemStack::of("diamond_sword").unwrap();
	ctx.players.get_mut(alice).unwrap().inventory_mut().set(slot::hotbar(3), sword.clone());
	testing::tick(&mut ctx);
	assert_eq!(lobby_of(&ctx, alice), Some(lobby));
	assert_eq!(hotbar_action(&ctx, alice, 0), Some(HotbarAction::ServerMenu));
	assert_eq!(hotbar_action(&ctx, alice, 8), Some(HotbarAction::Spawn));
	let p = ctx.players.get(alice).unwrap();
	assert!(p.inventory().get(slot::hotbar(3)).is_none(), "the lobby clears the inventory");
	assert_eq!(p.game_mode, GameMode::Adventure);

	ctx.transfer(alice, game, Vec3::new(0.0, 64.0, 0.0));
	testing::tick(&mut ctx);
	testing::tick(&mut ctx);
	assert_eq!(lobby_of(&ctx, alice), None);
	assert!(ctx.players.get(alice).unwrap().inventory().iter().all(|(_, item)| !is_hotbar_item(item)));

	assert!(send_to_lobby(&mut ctx, alice, lobby));
	testing::tick(&mut ctx);
	testing::tick(&mut ctx);
	assert_eq!(hotbar_action(&ctx, alice, 0), Some(HotbarAction::ServerMenu));
	assert_eq!(ctx.players.get(alice).unwrap().position, SPAWN);
}

#[test]
fn falling_below_the_void_level_returns_to_spawn() {
	let (mut ctx, _, _, alice) = setup();
	testing::tick(&mut ctx);
	ctx.players.get_mut(alice).unwrap().position = Vec3::new(40.0, -10.0, 40.0);
	testing::tick(&mut ctx);
	assert_eq!(ctx.players.get(alice).unwrap().position, SPAWN);
}

#[test]
fn hotbar_items_cannot_be_dropped_or_moved() {
	let (mut ctx, _, _, alice) = setup();
	testing::tick(&mut ctx);
	let compass = ctx.players.get(alice).unwrap().inventory().get(slot::hotbar(0)).cloned().unwrap();
	assert!(is_hotbar_item(&compass));
	for status in [PlayerActionStatus::DropItemStack, PlayerActionStatus::SwapItemInHand] {
		let packet = Packet::PlayerAction(PlayerActionPacket::new(status, Position::new(0, 0, 0), BlockFace::Bottom, VarInt(0)));
		testing::receive(&mut ctx, alice, packet);
		testing::tick(&mut ctx);
	}
	let p = ctx.players.get(alice).unwrap();
	assert_eq!(p.inventory().get(slot::hotbar(0)), Some(&compass));
	assert!(p.inventory().get(slot::OFF_HAND).is_none());
}

#[test]
fn connect_fires_the_event_and_skips_offline_servers() {
	let (mut ctx, _, _, alice) = setup();
	let connects = Arc::new(Mutex::new(Vec::new()));
	let seen = connects.clone();
	ctx.events.on(move |_, e: &mut ServerConnect| seen.lock().unwrap().push((e.server.clone(), e.port)));
	set_server_state(&mut ctx, "a", ServerState::Offline);
	assert!(!connect(&mut ctx, alice, "a"));
	assert!(!connect(&mut ctx, alice, "missing"));
	set_server_state(&mut ctx, "b", online(3));
	assert!(connect(&mut ctx, alice, "b"));
	assert_eq!(*connects.lock().unwrap(), vec![("b".to_string(), 25567)]);
}

#[test]
fn status_updates_change_menus_and_holograms() {
	let (mut ctx, lobby, _, _) = setup();
	let updates = Arc::new(Mutex::new(0));
	let seen = updates.clone();
	ctx.events.on(move |_, _: &mut ServerStatusUpdate| *seen.lock().unwrap() += 1);
	let hologram = spawn_server_hologram(&mut ctx, lobby, Vec3::new(0.0, 66.0, 5.0), "a").unwrap();
	let npc: EntityId = spawn_server_npc(&mut ctx, lobby, PlayerNpc::new("server_b", Vec3::new(3.0, 64.0, 5.0)), "b").unwrap();
	assert!(format!("{:?}", live_text(&ctx, hologram).unwrap()).contains("Pinging"));

	set_server_state(&mut ctx, "a", online(7));
	set_server_state(&mut ctx, "a", online(7));
	set_server_state(&mut ctx, "b", ServerState::Offline);
	assert_eq!(*updates.lock().unwrap(), 2, "a state that did not change fires no event");
	assert!(format!("{:?}", live_text(&ctx, hologram).unwrap()).contains("7 playing"));
	assert!(format!("{:?}", live_text(&ctx, npc).unwrap()).contains("Offline"));
	assert_eq!(total_players(&ctx), 7);

	let menu = server_menu(&ctx);
	let item = menu.get(10).unwrap();
	assert_eq!(item.count(), 7);
	assert!(format!("{:?}", item.lore()).contains("7/20 players"));
	assert!(format!("{:?}", menu.get(11).unwrap().lore()).contains("Offline"));
}

#[test]
fn a_cancelled_fall_keeps_the_player_where_the_listener_puts_it() {
	let (mut ctx, _, _, alice) = setup();
	let checkpoint = Vec3::new(20.5, 64.0, 0.5);
	ctx.events.on(move |ctx, e: &mut LobbyFall| {
		e.cancel();
		if let Some(p) = ctx.players.get_mut(e.player) {
			p.teleport(checkpoint, 0.0, 0.0);
		}
	});
	testing::tick(&mut ctx);
	ctx.players.get_mut(alice).unwrap().position = Vec3::new(25.0, -5.0, 0.0);
	testing::tick(&mut ctx);
	assert_eq!(ctx.players.get(alice).unwrap().position, checkpoint);
}

#[test]
fn hotbar_keys_round_trip() {
	for action in [HotbarAction::ServerMenu, HotbarAction::Spawn, HotbarAction::Connect("x:y".into()), HotbarAction::Event("play".into())] {
		assert_eq!(HotbarAction::from_key(&action.key()), Some(action));
	}
	assert_eq!(HotbarAction::from_key("other"), None);
}

#[tokio::test]
async fn ping_of_a_closed_port_fails() {
	// Bind a port, then close it, so nothing listens there.
	let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
	let address = listener.local_addr().unwrap().to_string();
	drop(listener);
	assert!(servers::ping(address).await.is_err());
}
