use super::*;
use scaffolding_core::instance::block::{default_state, parse_state, property};
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::instance::generator::VoidGenerator;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::{BlockPos, CommandSender, Instance, InstanceId, PlayerId, Vec3, testing};

struct World {
	ctx: GameContext,
	instance: InstanceId,
	player: PlayerId,
	_client: testing::TestClient,
}

fn world() -> World {
	let mut ctx = testing::context();
	let instance = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, VoidGenerator));
	let (player, client) = testing::add_player(&mut ctx, "Builder", instance, Vec3::new(0.5, 64.0, 0.5), GameMode::Creative);
	ctx.set_permission_level(player, 4);
	let dir = std::env::temp_dir().join(format!("scaffolding-worldedit-tests-{}-{:?}", std::process::id(), std::thread::current().id()));
	WorldEditPlugin::new().schematic_dir(dir).on_enable(&mut ctx);
	World {
		ctx,
		instance,
		player,
		_client: client,
	}
}

impl World {
	fn run(&mut self, command: &str) {
		self.ctx.execute_command(CommandSender::Player(self.player), command);
	}

	fn block(&self, x: i32, y: i32, z: i32) -> i32 {
		self.ctx.instances.get(self.instance).unwrap().get_block(BlockPos::new(x, y, z)).unwrap_or(-1)
	}

	fn set(&mut self, x: i32, y: i32, z: i32, state: i32) {
		self.ctx.instances.get_mut(self.instance).unwrap().set_block(BlockPos::new(x, y, z), state);
	}

	fn move_to(&mut self, x: f64, y: f64, z: f64) {
		self.ctx.players.get_mut(self.player).unwrap().position = Vec3::new(x, y, z);
	}

	fn region(&mut self) -> Option<Cuboid> {
		let instance = self.instance;
		self.session().region(instance)
	}

	fn session(&mut self) -> &mut LocalSession {
		session(&mut self.ctx, self.player).unwrap()
	}
}

fn stone() -> i32 {
	default_state("stone").unwrap()
}

#[test]
fn set_undo_and_redo() {
	let mut w = world();
	w.run("//pos1 0,64,0");
	w.run("//pos2 2,65,2");
	assert_eq!(w.region().unwrap().volume(), 18);
	w.run("//set stone");
	assert_eq!(w.block(0, 64, 0), stone());
	assert_eq!(w.block(2, 65, 2), stone());
	assert_eq!(w.block(3, 65, 2), 0);

	w.run("//undo");
	assert_eq!(w.block(1, 64, 1), 0);
	w.run("//redo");
	assert_eq!(w.block(1, 64, 1), stone());

	w.run("//replace stone dirt");
	assert_eq!(w.block(1, 65, 1), default_state("dirt").unwrap());
	w.run("//undo 2");
	assert_eq!(w.block(1, 65, 1), 0);
}

#[test]
fn limit_stops_an_operation_and_keeps_its_changes() {
	let mut w = world();
	w.run("//limit 5");
	w.run("//pos1 0,64,0");
	w.run("//pos2 9,64,0");
	w.run("//set stone");
	let set = (0..10).filter(|x| w.block(*x, 64, 0) == stone()).count();
	assert_eq!(set, 5);
	w.run("//undo");
	assert!((0..10).all(|x| w.block(x, 64, 0) == 0));
}

#[test]
fn selection_commands() {
	let mut w = world();
	w.run("//pos1 0,64,0");
	w.run("//pos2 0,64,0");
	w.run("//expand 4 up");
	assert_eq!(w.region().unwrap().max.y, 68);
	w.run("//contract 2 up");
	assert_eq!(w.region().unwrap().min.y, 66);
	w.run("//shift 10 east");
	assert_eq!(w.region().unwrap().min.x, 10);
	w.run("//outset 1");
	assert_eq!(w.region().unwrap().size(), (3, 5, 3));
	w.run("//expand vert");
	assert_eq!(w.region().unwrap().min.y, -64);
	w.run("//chunk");
	assert_eq!(w.region().unwrap().size().0, 16);
	w.run("//desel");
	assert!(w.region().is_none());
}

#[test]
fn walls_faces_and_center() {
	let mut w = world();
	w.run("//pos1 0,64,0");
	w.run("//pos2 4,68,4");
	w.run("//walls stone");
	assert_eq!(w.block(0, 66, 2), stone());
	assert_eq!(w.block(2, 64, 2), 0, "the floor is not a wall");
	w.run("//faces stone");
	assert_eq!(w.block(2, 64, 2), stone());
	assert_eq!(w.block(2, 66, 2), 0);
	w.run("//center gold_block");
	assert_eq!(w.block(2, 66, 2), default_state("gold_block").unwrap());
}

#[test]
fn copy_rotate_and_paste() {
	let mut w = world();
	let stairs = parse_state("oak_stairs[facing=north]").unwrap();
	w.set(1, 64, 0, stairs);
	w.run("//pos1 0,64,0");
	w.run("//pos2 1,64,0");
	w.move_to(0.5, 64.0, 0.5);
	w.run("//copy");
	w.run("//rotate 90");
	w.move_to(10.5, 64.0, 10.5);
	w.run("//paste");
	// (1, 0, 0) from the origin turns to (0, 0, 1).
	let pasted = w.block(10, 64, 11);
	assert_eq!(property(pasted, "facing"), Some("east"));

	w.run("//cut");
	assert_eq!(w.block(1, 64, 0), 0);
	w.run("//paste -o");
	assert_eq!(w.block(1, 64, 0), stairs);
}

#[test]
fn move_and_stack() {
	let mut w = world();
	w.set(0, 64, 0, stone());
	w.run("//pos1 0,64,0");
	w.run("//pos2 0,64,0");
	w.run("//stack 3 east");
	assert!((1..=3).all(|x| w.block(x, 64, 0) == stone()));
	w.run("//move 5 up -s");
	assert_eq!(w.block(0, 64, 0), 0);
	assert_eq!(w.block(0, 69, 0), stone());
	assert_eq!(w.region().unwrap().min.y, 69);
}

#[test]
fn generation() {
	let mut w = world();
	w.move_to(0.5, 100.0, 0.5);
	w.run("//sphere stone 3");
	assert_eq!(w.block(0, 100, 0), stone());
	assert_eq!(w.block(0, 103, 0), stone());
	assert_eq!(w.block(0, 105, 0), 0);
	w.run("//undo");
	w.run("//hsphere stone 3");
	assert_eq!(w.block(0, 100, 0), 0, "a hollow sphere is empty");
	assert_eq!(w.block(3, 100, 0), stone());
	w.run("//undo");
	w.run("//cyl stone 2 3");
	assert_eq!(w.block(2, 102, 0), stone());
	assert_eq!(w.block(0, 103, 0), 0);
	w.run("//undo");
	w.run("//pyramid stone 3");
	assert_eq!(w.block(2, 100, 2), stone());
	assert_eq!(w.block(0, 102, 0), stone());
	assert_eq!(w.block(1, 102, 0), 0);
}

#[test]
fn schematic_save_and_load() {
	let mut w = world();
	w.set(0, 64, 0, stone());
	w.run("//pos1 0,64,0");
	w.run("//pos2 1,65,1");
	w.run("//copy");
	w.run("//schem save house");
	w.run("/clearclipboard");
	assert!(w.session().clipboard.is_none());
	w.run("//schem load house");
	assert!(w.session().clipboard.is_some());
	w.move_to(20.5, 64.0, 0.5);
	w.run("//paste");
	assert_eq!(w.block(20, 64, 0), stone());
	w.run("//schem load ../escape");
	w.run("//schem delete house");
	let dir = config(&w.ctx).schematic_dir;
	assert!(!dir.join("house.schem").exists());
	let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn utility_commands() {
	let mut w = world();
	// A pit 3 blocks wide, 2 deep.
	for x in -2i32..=2 {
		for z in -2i32..=2 {
			for y in 60..=63 {
				let edge = x.abs() == 2 || z.abs() == 2 || y == 60;
				if edge {
					w.set(x, y, z, stone());
				}
			}
		}
	}
	w.move_to(0.5, 63.0, 0.5);
	w.run("//fillr water 5");
	assert_eq!(w.block(0, 61, 0), default_state("water").unwrap());
	w.run("//drain 5");
	assert_eq!(w.block(0, 61, 0), 0);
	w.run("/removenear stone 3");
	assert_eq!(w.block(2, 62, 0), 0);
	w.run("/up 5");
	let y = w.ctx.players.get(w.player).unwrap().position.y;
	assert_eq!(y, 68.0);
	assert_eq!(w.block(0, 67, 0), default_state("glass").unwrap());
}

#[test]
fn global_mask_limits_edits() {
	let mut w = world();
	w.set(0, 64, 0, stone());
	w.run("//gmask stone");
	w.run("//pos1 0,64,0");
	w.run("//pos2 1,64,0");
	w.run("//set gold_block");
	assert_eq!(w.block(0, 64, 0), default_state("gold_block").unwrap());
	assert_eq!(w.block(1, 64, 0), 0);
	w.run("//gmask");
	w.run("//set gold_block");
	assert_eq!(w.block(1, 64, 0), default_state("gold_block").unwrap());
}

#[test]
fn smooth_and_hollow() {
	let mut w = world();
	// A pillar on a floor: smoothing lowers it.
	for x in -3..=3 {
		for z in -3..=3 {
			w.set(x, 64, z, stone());
		}
	}
	for y in 65..=70 {
		w.set(0, y, 0, stone());
	}
	w.run("//pos1 -3,64,-3");
	w.run("//pos2 3,72,3");
	w.run("//smooth 2");
	assert_eq!(w.block(0, 70, 0), 0);

	// A solid box: hollow keeps the shell.
	w.run("//pos1 10,64,10");
	w.run("//pos2 14,68,14");
	w.run("//set stone");
	w.run("//hollow");
	assert_eq!(w.block(12, 66, 12), 0);
	assert_eq!(w.block(10, 66, 12), stone());
}

#[test]
fn sessions_expire_after_the_player_leaves() {
	let mut w = world();
	w.run("//pos1 0,64,0");
	assert_eq!(w.ctx.resources.get::<Sessions>().unwrap().len(), 1);
	testing::leave(&mut w.ctx, w.player);
	let timeout = config(&w.ctx).session_timeout_ticks;
	w.ctx.resources.get_mut::<Sessions>().unwrap().expire(w.ctx.tick + timeout + 1, timeout);
	assert!(w.ctx.resources.get::<Sessions>().unwrap().is_empty());
}

#[test]
fn calc_works_from_the_console() {
	let mut w = world();
	assert_eq!(w.ctx.execute_remote_command("//calc 2*(3+4)"), ["2*(3+4) = 14"]);
}

use crate::session::config;

#[test]
fn wand_clicks_set_the_positions() {
	use scaffolding_core::ItemStack;
	use scaffolding_core::inventory::slot;
	use scaffolding_core::sandstone::protocol::packets::packet_parts::block::BlockFace;
	use scaffolding_core::sandstone::protocol::packets::packet_parts::player::{PlayerActionStatus, UseItemHand};
	use scaffolding_core::sandstone::protocol::packets::{Packet, PlayerActionPacket, UseItemOnPacket};
	use scaffolding_core::sandstone::protocol_types::datatypes::game_types::Position;
	use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;

	let mut w = world();
	w.set(2, 64, 2, stone());
	w.set(4, 66, 4, stone());
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(slot::hotbar(0), ItemStack::of("wooden_axe"));
	// A creative player breaks a block with one click. The wand keeps the block.
	let dig = PlayerActionPacket::new(PlayerActionStatus::StartedDigging, Position::new(2, 64, 2), BlockFace::Top, VarInt(1));
	testing::receive(&mut w.ctx, w.player, Packet::PlayerAction(dig));
	assert_eq!(w.block(2, 64, 2), stone());
	let click = UseItemOnPacket::new(UseItemHand::MainHand, Position::new(4, 66, 4), BlockFace::Top, 0.5, 1.0, 0.5, false, false, VarInt(2));
	testing::receive(&mut w.ctx, w.player, Packet::UseItemOn(click));
	assert_eq!(w.block(4, 67, 4), 0, "the wand places nothing");
	let region = w.region().unwrap();
	assert_eq!((region.min, region.max), (BlockPos::new(2, 64, 2), BlockPos::new(4, 66, 4)));

	// After /toggleeditwand, the axe is a normal item.
	w.run("/toggleeditwand");
	let dig = PlayerActionPacket::new(PlayerActionStatus::StartedDigging, Position::new(2, 64, 2), BlockFace::Top, VarInt(3));
	testing::receive(&mut w.ctx, w.player, Packet::PlayerAction(dig));
	assert_eq!(w.block(2, 64, 2), 0);
}

#[test]
fn brush_edits_the_block_in_view() {
	use scaffolding_core::ItemStack;
	use scaffolding_core::inventory::slot;
	use scaffolding_core::sandstone::protocol::packets::packet_parts::player::UseItemHand;
	use scaffolding_core::sandstone::protocol::packets::{Packet, UseItemPacket};
	use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;

	let mut w = world();
	w.set(0, 60, 0, stone());
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(slot::hotbar(0), ItemStack::of("blaze_rod"));
	{
		let p = w.ctx.players.get_mut(w.player).unwrap();
		p.pitch = 90.0;
	}
	w.run("/brush sphere gold_block 1");
	let use_item = UseItemPacket::new(UseItemHand::MainHand, VarInt(1), 0.0, 90.0);
	testing::receive(&mut w.ctx, w.player, Packet::UseItem(use_item));
	let gold = default_state("gold_block").unwrap();
	assert_eq!(w.block(0, 60, 0), gold);
	assert_eq!(w.block(1, 60, 0), gold);
	w.run("/none");
	w.run("//undo");
	assert_eq!(w.block(0, 60, 0), stone());
}
