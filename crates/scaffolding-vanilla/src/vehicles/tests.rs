//! Tests of the boats, the minecarts and the saddled pigs (milestone 27).

use super::boat::{self, Boat};
use super::minecart::{self, Minecart, RailShape, rail, rail_height};
use super::*;
use crate::mobs::{MobKind, MobsPlugin, riding};
use crate::survival::SurvivalPlugin;
use scaffolding_core::entity::EquipmentSlot;
use scaffolding_core::entity::damage::{DamageSource, DamageType};
use scaffolding_core::instance::block::{default_state, with_property};
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::game::world::block_states::{BEDROCK, DIRT, GRASS_BLOCK, STONE, WATER};
use scaffolding_core::sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::sandstone::protocol::packets::packet_parts::player::UseItemHand;
use scaffolding_core::sandstone::protocol::packets::packet_parts::{InteractHand, PlayerInputFlags};
use scaffolding_core::sandstone::protocol::packets::{AttackPacket, InteractPacket, MoveVehicleServerPacket, Packet, PaddleBoatPacket, PlayerInputPacket, UseItemOnPacket, UseItemPacket};
use scaffolding_core::sandstone::protocol_types::datatypes::game_types::Position;
use scaffolding_core::sandstone::protocol_types::datatypes::internal_types::LpVec3;
use scaffolding_core::testing::{self, TestClient};
use scaffolding_core::{BlockPos, ChunkPos, EntityRef, EntityType, Hand, Instance, InstanceId, Lighting, PlayerId};

/// The top of the floor (4 layers from y -64).
const FLOOR: f64 = -60.0;

struct World {
	ctx: GameContext,
	instance: InstanceId,
	player: PlayerId,
	_client: TestClient,
	sequence: i32,
}

impl World {
	/// A grass world with 9 x 9 loaded chunks, a survival player at the center, and
	/// `VehiclesPlugin`, `MobsPlugin` (no natural spawning) and `SurvivalPlugin`.
	fn new() -> Self {
		let mut ctx = testing::context();
		let ty = DimensionType::OVERWORLD;
		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(STONE, 1), FlatLayer::new(DIRT, 1), FlatLayer::new(GRASS_BLOCK, 1)];
		let mut instance = Instance::new(ty, FlatGenerator::new(&ty, &layers, "minecraft:plains")).with_lighting(Lighting::FullBright);
		for x in -4..=4 {
			for z in -4..=4 {
				instance.load_chunk(ChunkPos::new(x, z));
			}
		}
		let instance = ctx.instances.add(instance);
		let (player, client) = testing::add_player(&mut ctx, "Steve", instance, Vec3::new(0.5, FLOOR, 0.5), GameMode::Survival);
		testing::confirm_teleport(&mut ctx, player);
		SurvivalPlugin::new().on_enable(&mut ctx);
		MobsPlugin::new().natural_spawning(false).on_enable(&mut ctx);
		VehiclesPlugin.on_enable(&mut ctx);
		let mut w = Self {
			ctx,
			instance,
			player,
			_client: client,
			sequence: 1,
		};
		w.ticks(1);
		w
	}

	fn ticks(&mut self, n: u32) {
		for _ in 0..n {
			testing::tick(&mut self.ctx);
		}
	}

	fn set(&mut self, pos: BlockPos, state: i32) {
		self.ctx.instances.get_mut(self.instance).unwrap().set_block(pos, state);
	}

	fn hold(&mut self, item: &str) {
		self.ctx.players.get_mut(self.player).unwrap().inventory_mut().set(36, ItemStack::of(item));
	}

	fn held(&self) -> Option<ItemStack> {
		self.ctx.players.get(self.player).unwrap().inventory().get(36).cloned()
	}

	/// Move the player and turn it, and confirm the teleport.
	fn stand(&mut self, at: Vec3, yaw: f32, pitch: f32) {
		self.ctx.players.get_mut(self.player).unwrap().teleport(at, yaw, pitch);
		testing::confirm_teleport(&mut self.ctx, self.player);
	}

	fn use_item(&mut self) {
		let (yaw, pitch) = self.ctx.players.get(self.player).map(|p| (p.yaw, p.pitch)).unwrap();
		self.sequence += 1;
		testing::receive(
			&mut self.ctx,
			self.player,
			Packet::UseItem(UseItemPacket::new(UseItemHand::MainHand, VarInt(self.sequence), yaw, pitch)),
		);
	}

	fn use_on(&mut self, pos: BlockPos, face: BlockFace) {
		self.sequence += 1;
		let packet = UseItemOnPacket::new(
			UseItemHand::MainHand,
			Position::new(pos.x as i64, pos.y as i64, pos.z as i64),
			face,
			0.5,
			1.0,
			0.5,
			false,
			false,
			VarInt(self.sequence),
		);
		testing::receive(&mut self.ctx, self.player, Packet::UseItemOn(packet));
	}

	/// The server takes clicks only on the entities that the player sees, so a new entity needs
	/// a tick first.
	fn see(&mut self, _entity: EntityId) {
		self.ticks(1);
	}

	fn interact(&mut self, entity: EntityId) {
		self.see(entity);
		let id = self.ctx.entities.get(entity).unwrap().network_id();
		let packet = InteractPacket::new(
			VarInt(id),
			InteractHand::Main,
			LpVec3 {
				x: 0.0,
				y: 0.5,
				z: 0.0,
			},
			false,
		);
		testing::receive(&mut self.ctx, self.player, Packet::Interact(packet));
	}

	fn attack(&mut self, entity: EntityId) {
		self.see(entity);
		let id = self.ctx.entities.get(entity).unwrap().network_id();
		testing::receive(&mut self.ctx, self.player, Packet::Attack(AttackPacket::new(VarInt(id))));
	}

	fn input(&mut self, forward: bool, sneak: bool) {
		let mut flags = PlayerInputFlags::default();
		flags.set_forward(forward);
		flags.set_sneaking(sneak);
		testing::receive(&mut self.ctx, self.player, Packet::PlayerInput(PlayerInputPacket::new(flags)));
	}

	fn entities_of(&self, name: &str) -> Vec<EntityId> {
		let ty = EntityType::from_name(name).unwrap();
		self.ctx.entities.iter().filter(|(_, e)| e.entity_type() == ty).map(|(id, _)| id).collect()
	}

	fn items(&self) -> Vec<String> {
		let item = EntityType::from_name("item").unwrap();
		self.ctx
			.entities
			.iter()
			.filter(|(_, e)| e.entity_type() == item)
			.filter_map(|(_, e)| match e.metadata().get(8) {
				Some(MetadataValue::Slot(slot)) => ItemStack::from_slot(slot).map(|i| i.name().to_string()),
				_ => None,
			})
			.collect()
	}

	fn position(&self, entity: EntityId) -> Vec3 {
		self.ctx.entities.get(entity).unwrap().position()
	}

	/// A pool of water sources from x 4 to 12 and z -4 to 4, 3 blocks deep, with its surface
	/// in the block at y -61.
	fn pool(&mut self) {
		for x in 4..=12 {
			for z in -4..=4 {
				for y in -63..=-61 {
					self.set(BlockPos::new(x, y, z), WATER);
				}
			}
		}
	}

	/// A rail of `shape` at `pos` (`powered` for a powered rail).
	fn rail(&mut self, pos: BlockPos, shape: &str, powered: Option<bool>) {
		let state = match powered {
			None => with_property(default_state("rail").unwrap(), "shape", shape).unwrap(),
			Some(on) => with_property(
				with_property(default_state("powered_rail").unwrap(), "shape", shape).unwrap(),
				"powered",
				if on {
					"true"
				} else {
					"false"
				},
			)
			.unwrap(),
		};
		self.set(pos, state);
	}
}

fn meta(w: &World, entity: EntityId, index: u8) -> Option<MetadataValue> {
	w.ctx.entities.get(entity).unwrap().metadata().get(index).cloned()
}

// ---------------------------------------------------------------------------------------------
// Boats
// ---------------------------------------------------------------------------------------------

#[test]
fn a_boat_floats_on_water_and_falls_on_land() {
	let mut w = World::new();
	w.pool();
	let ty = EntityType::from_name("oak_boat").unwrap();
	let floating = boat::spawn_boat(&mut w.ctx, w.instance, ty, Vec3::new(8.5, -62.5, 0.5), 0.0).unwrap();
	let falling = boat::spawn_boat(&mut w.ctx, w.instance, ty, Vec3::new(-3.5, -55.0, 0.5), 0.0).unwrap();
	w.ticks(200);
	let y = w.position(floating).y;
	// The surface is at -61 + 8/9. Vanilla buoyancy holds the bottom about 0.37 below it.
	assert!((-60.6..=-60.3).contains(&y), "the boat floats at the surface: {y}");
	assert!(w.ctx.entities.get(floating).unwrap().velocity().y.abs() < 0.01, "and stays there");
	assert_eq!(w.position(falling).y, FLOOR, "a boat on land lies on the ground");
}

#[test]
fn a_player_places_a_boat_rides_it_and_drives_it() {
	let mut w = World::new();
	w.pool();
	// Look down at the water in front of the player.
	w.stand(Vec3::new(4.5, FLOOR, 0.5), -90.0, 60.0);
	w.hold("oak_boat");
	w.use_item();
	let boats = w.entities_of("oak_boat");
	assert_eq!(boats.len(), 1, "the boat is on the water");
	let boat = boats[0];
	assert!(w.held().is_none(), "a survival player uses the boat item");
	assert!(w.position(boat).x > 5.0);

	w.interact(boat);
	assert_eq!(w.ctx.players.get(w.player).unwrap().vehicle(), Some(EntityRef::Entity(boat)));
	assert_eq!(w.ctx.entities.get(boat).unwrap().passengers(), &[EntityRef::Player(w.player)]);

	// The client drives: the server follows Move Vehicle and shows the paddles.
	let start = w.position(boat);
	testing::receive(&mut w.ctx, w.player, Packet::PaddleBoat(PaddleBoatPacket::new(true, true)));
	for i in 1..=5 {
		let to = Vec3::new(start.x + i as f64 * 0.3, start.y, start.z);
		testing::receive(&mut w.ctx, w.player, Packet::MoveVehicleServer(MoveVehicleServerPacket::new(to.x, to.y, to.z, -90.0, 0.0, false)));
		w.ticks(1);
		assert_eq!(w.position(boat), to, "the server keeps the position of the driver (no float step)");
	}
	assert_eq!(meta(&w, boat, index::BOAT_LEFT_PADDLE), Some(MetadataValue::Boolean(true)));
	assert_eq!(meta(&w, boat, index::BOAT_RIGHT_PADDLE), Some(MetadataValue::Boolean(true)));
	assert_eq!(w.ctx.players.get(w.player).unwrap().position, w.position(boat), "the rider goes with the boat");

	// The driver stops sending moves: the paddles stop and the boat floats again.
	w.ticks(5);
	assert_eq!(meta(&w, boat, index::BOAT_LEFT_PADDLE), Some(MetadataValue::Boolean(false)));

	// Sneak: the player gets off.
	w.input(false, true);
	assert!(w.ctx.players.get(w.player).unwrap().vehicle().is_none());
	assert!(w.ctx.entities.get(boat).unwrap().passengers().is_empty());
}

#[test]
fn a_boat_has_two_seats_and_a_chest_boat_one() {
	let mut w = World::new();
	let ty = EntityType::from_name("birch_boat").unwrap();
	let chest = EntityType::from_name("birch_chest_boat").unwrap();
	assert_eq!(boat::seats(ty), 2);
	assert_eq!(boat::seats(chest), 1);
	let b = boat::spawn_boat(&mut w.ctx, w.instance, chest, Vec3::new(1.5, FLOOR, 0.5), 0.0).unwrap();
	let pig = crate::mobs::spawn(&mut w.ctx, w.instance, MobKind::Pig, Vec3::new(1.5, FLOOR, 0.5)).unwrap();
	assert!(w.ctx.mount(b, pig));
	w.interact(b);
	assert!(w.ctx.players.get(w.player).unwrap().vehicle().is_none(), "the only seat is taken");
	// A sneaking player does not get on.
	w.ctx.dismount(pig);
	w.input(false, true);
	w.interact(b);
	assert!(w.ctx.players.get(w.player).unwrap().vehicle().is_none());
}

#[test]
fn hits_break_a_boat_and_drop_it() {
	let mut w = World::new();
	let ty = EntityType::from_name("spruce_boat").unwrap();
	let b = boat::spawn_boat(&mut w.ctx, w.instance, ty, Vec3::new(1.5, FLOOR, 0.5), 0.0).unwrap();
	assert!(w.ctx.mount(b, w.player));
	for _ in 0..4 {
		w.attack(b);
	}
	assert!(w.ctx.entities.contains(b), "four hits with a hand: 40 damage");
	assert_eq!(meta(&w, b, index::HURT_TIME), Some(MetadataValue::VarInt(VarInt(10))));
	assert!(w.ctx.entities.get(b).unwrap().behavior::<Boat>().unwrap().damage().damage > 30.0);
	w.attack(b);
	assert!(!w.ctx.entities.contains(b), "the fifth hit breaks it");
	assert!(w.ctx.players.get(w.player).unwrap().vehicle().is_none(), "the rider gets off");
	assert_eq!(w.items(), vec!["minecraft:spruce_boat".to_string()]);

	// The damage goes away with time.
	let b = boat::spawn_boat(&mut w.ctx, w.instance, ty, Vec3::new(1.5, FLOOR, 2.5), 0.0).unwrap();
	w.attack(b);
	w.ticks(20);
	assert_eq!(w.ctx.entities.get(b).unwrap().behavior::<Boat>().unwrap().damage().damage, 0.0);

	// A creative player breaks it at once, with no drop.
	w.ctx.players.get_mut(w.player).unwrap().set_game_mode(GameMode::Creative);
	let before = w.items().len();
	w.attack(b);
	assert!(!w.ctx.entities.contains(b));
	assert_eq!(w.items().len(), before);
}

#[test]
fn a_boat_is_saved_with_its_behavior() {
	let mut w = World::new();
	let ty = EntityType::from_name("oak_boat").unwrap();
	let b = boat::spawn_boat(&mut w.ctx, w.instance, ty, Vec3::new(1.5, FLOOR, 0.5), 0.0).unwrap();
	w.attack(b);
	let saved = boat::save_boat(w.ctx.entities.get(b).unwrap()).unwrap();
	let mut copy = scaffolding_core::Entity::new(ty, Vec3::new(1.5, FLOOR, 0.5));
	boat::load_boat(&mut copy, &saved).unwrap();
	assert!(copy.behavior::<Boat>().is_some());
	assert!(copy.physics().is_some());
	assert_eq!(copy.behavior::<Boat>().unwrap().damage().damage, 10.0);
}

// ---------------------------------------------------------------------------------------------
// Minecarts
// ---------------------------------------------------------------------------------------------

#[test]
fn rail_shapes_and_heights() {
	let mut w = World::new();
	w.rail(BlockPos::new(0, -60, 3), "east_west", None);
	w.rail(BlockPos::new(1, -60, 3), "ascending_east", None);
	let world = w.ctx.instances.get(w.instance).unwrap();
	assert_eq!(rail(world.get_block(BlockPos::new(1, -60, 3)).unwrap()).unwrap().shape, RailShape::AscendingEast);
	let flat = rail_height(world, Vec3::new(0.5, -60.0, 3.5)).unwrap();
	assert!((flat - -59.9375).abs() < 1e-9, "{flat}");
	let up = rail_height(world, Vec3::new(1.75, -59.5, 3.5)).unwrap();
	assert!((up - (-59.9375 + 0.75)).abs() < 1e-9, "three quarters up the slope: {up}");
	assert!(rail_height(world, Vec3::new(5.5, -60.0, 3.5)).is_none());
}

#[test]
fn a_player_places_a_minecart_on_a_rail_and_breaks_it() {
	let mut w = World::new();
	let pos = BlockPos::new(2, -60, 0);
	w.rail(pos, "north_south", None);
	w.hold("minecart");
	w.use_on(pos, BlockFace::Top);
	let carts = w.entities_of("minecart");
	assert_eq!(carts.len(), 1);
	assert!(w.held().is_none());
	let cart = carts[0];
	let at = w.position(cart);
	assert!((at.x - 2.5).abs() < 1e-9 && (at.y - -59.9375).abs() < 1e-9, "on the rail: {at:?}");
	// A minecart item on a block with no rail does nothing.
	w.hold("minecart");
	w.use_on(BlockPos::new(3, -61, 0), BlockFace::Top);
	assert_eq!(w.entities_of("minecart").len(), 1);

	w.hold("diamond_sword");
	w.attack(cart);
	assert!(!w.ctx.entities.contains(cart), "a sword (7 damage) breaks it at once");
	assert_eq!(w.items(), vec!["minecraft:minecart".to_string()]);
}

/// A straight east-west line of rails from x `from` to `to` at z 0.
fn line(w: &mut World, from: i32, to: i32, powered: Option<bool>) {
	for x in from..=to {
		w.rail(BlockPos::new(x, -60, 0), "east_west", powered);
	}
}

fn cart(w: &mut World, x: f64, z: f64) -> EntityId {
	let ty = EntityType::from_name("minecart").unwrap();
	minecart::spawn_minecart(&mut w.ctx, w.instance, ty, Vec3::new(x, -59.9375, z), 0.0).unwrap()
}

fn set_motion(w: &mut World, cart: EntityId, motion: Vec3) {
	w.ctx.entities.get_mut(cart).unwrap().behavior_mut::<Minecart>().unwrap().set_motion(motion);
	w.ctx.entities.get_mut(cart).unwrap().set_velocity_silent(motion);
}

#[test]
fn a_minecart_rolls_along_the_rails_and_slows_down() {
	let mut w = World::new();
	line(&mut w, -30, 30, None);
	let c = cart(&mut w, 0.5, 0.5);
	set_motion(&mut w, c, Vec3::new(0.3, 0.0, 0.0));
	w.ticks(1);
	set_motion(&mut w, c, Vec3::new(0.3, 0.0, 0.0));
	w.ticks(20);
	let at = w.position(c);
	assert!(at.x > 3.0, "it rolls east: {at:?}");
	assert!((at.z - 0.5).abs() < 1e-9 && (at.y - -59.9375).abs() < 1e-9, "on the rail line: {at:?}");
	let speed = w.ctx.entities.get(c).unwrap().behavior::<Minecart>().unwrap().motion().x;
	assert!(speed > 0.0 && speed < 0.3, "it slows down: {speed}");
	w.ticks(200);
	let stopped = w.position(c).x;
	w.ticks(10);
	assert!((w.position(c).x - stopped).abs() < 1e-3, "and stops");
}

#[test]
fn a_minecart_follows_a_curve() {
	let mut w = World::new();
	line(&mut w, -4, 1, None);
	// East, then a curve to the south, then south.
	w.rail(BlockPos::new(2, -60, 0), "south_west", None);
	for z in 1..=12 {
		w.rail(BlockPos::new(2, -60, z), "north_south", None);
	}
	let c = cart(&mut w, -2.5, 0.5);
	w.ticks(1);
	set_motion(&mut w, c, Vec3::new(0.3, 0.0, 0.0));
	w.ticks(40);
	let at = w.position(c);
	assert!((at.x - 2.5).abs() < 1e-6 && at.z > 1.0, "the minecart went round the curve to the south: {at:?}");
}

#[test]
fn powered_rails_push_and_stop_a_minecart() {
	let mut w = World::new();
	line(&mut w, -10, 40, None);
	line(&mut w, 0, 3, Some(true));
	let c = cart(&mut w, -0.5, 0.5);
	w.ticks(1);
	set_motion(&mut w, c, Vec3::new(0.1, 0.0, 0.0));
	let mut fastest: f64 = 0.0;
	for _ in 0..30 {
		w.ticks(1);
		fastest = fastest.max(w.ctx.entities.get(c).unwrap().behavior::<Minecart>().unwrap().motion().x);
	}
	assert!(fastest > 0.2, "the powered rails pushed it: {fastest}");

	// A powered rail that is off stops a minecart.
	let mut w = World::new();
	line(&mut w, -10, 40, None);
	w.rail(BlockPos::new(4, -60, 0), "east_west", Some(false));
	let c = cart(&mut w, 0.5, 0.5);
	w.ticks(1);
	// With no stop, it would roll about 7 blocks.
	set_motion(&mut w, c, Vec3::new(0.3, 0.0, 0.0));
	w.ticks(60);
	let x = w.position(c).x;
	assert!((4.0..5.0).contains(&x), "it stops on the rail that is off: {x}");

	// A minecart that stands on a powered rail goes away from a solid block.
	let mut w = World::new();
	w.set(BlockPos::new(-1, -60, 0), STONE);
	line(&mut w, 1, 20, None);
	w.rail(BlockPos::new(0, -60, 0), "east_west", Some(true));
	let c = cart(&mut w, 0.5, 0.5);
	w.ticks(30);
	assert!(w.position(c).x > 2.0, "{:?}", w.position(c));
}

#[test]
fn a_slope_pulls_a_minecart_down() {
	let mut w = World::new();
	// A rail up to the east: x 0 is the slope, x 1 and on are one block higher.
	line(&mut w, -12, -1, None);
	w.rail(BlockPos::new(0, -60, 0), "ascending_east", None);
	for x in 1..=3 {
		w.set(BlockPos::new(x, -60, 0), STONE);
		w.rail(BlockPos::new(x, -59, 0), "east_west", None);
	}
	let ty = EntityType::from_name("minecart").unwrap();
	let c = minecart::spawn_minecart(&mut w.ctx, w.instance, ty, Vec3::new(2.5, -58.9375, 0.5), 0.0).unwrap();
	w.ticks(1);
	set_motion(&mut w, c, Vec3::new(-0.1, 0.0, 0.0));
	w.ticks(60);
	let at = w.position(c);
	assert!(at.x < -2.0, "it went down the slope to the west: {at:?}");
	assert!((at.y - -59.9375).abs() < 1e-6, "at the bottom: {at:?}");
}

#[test]
fn a_rider_pushes_a_minecart_with_the_movement_keys() {
	let mut w = World::new();
	line(&mut w, -20, 20, None);
	let c = cart(&mut w, 0.5, 0.5);
	w.ticks(1);
	w.interact(c);
	assert_eq!(w.ctx.players.get(w.player).unwrap().vehicle(), Some(EntityRef::Entity(c)));
	// Yaw -90 looks to +x.
	w.ctx.players.get_mut(w.player).unwrap().yaw = -90.0;
	w.input(true, false);
	w.ticks(20);
	let at = w.position(c);
	assert!(at.x > 1.5, "the rider pushed it east: {at:?}");
	assert_eq!(w.ctx.players.get(w.player).unwrap().position, at, "the rider goes with the minecart");
	// A chest minecart has no seat.
	let ty = EntityType::from_name("chest_minecart").unwrap();
	let chest = minecart::spawn_minecart(&mut w.ctx, w.instance, ty, Vec3::new(-10.5, -59.9375, 0.5), 0.0).unwrap();
	w.input(false, true);
	w.input(false, false);
	w.interact(chest);
	assert!(w.ctx.players.get(w.player).unwrap().vehicle().is_none());
}

#[test]
fn a_minecart_off_the_rails_falls_and_gets_back_on_them() {
	let mut w = World::new();
	line(&mut w, -5, 5, None);
	let c = cart(&mut w, 0.5, 0.5);
	w.ctx.entities.get_mut(c).unwrap().set_position(Vec3::new(0.5, -55.0, 0.5));
	w.ticks(60);
	let at = w.position(c);
	assert!((at.y - -59.9375).abs() < 1e-6, "it fell onto the rail: {at:?}");
	assert!(w.ctx.entities.get(c).unwrap().behavior::<Minecart>().unwrap().is_on_rail());
}

// ---------------------------------------------------------------------------------------------
// Saddled pigs and striders
// ---------------------------------------------------------------------------------------------

#[test]
fn a_saddled_pig_takes_a_rider_that_steers_and_boosts_it() {
	let mut w = World::new();
	let pig = crate::mobs::spawn(&mut w.ctx, w.instance, MobKind::Pig, Vec3::new(1.5, FLOOR, 0.5)).unwrap();
	// No saddle: no ride.
	w.interact(pig);
	assert!(w.ctx.players.get(w.player).unwrap().vehicle().is_none());
	w.hold("saddle");
	w.interact(pig);
	assert!(riding::is_saddled(w.ctx.entities.get(pig).unwrap()));
	assert!(w.held().is_none(), "the saddle is on the pig");
	w.interact(pig);
	assert_eq!(w.ctx.players.get(w.player).unwrap().vehicle(), Some(EntityRef::Entity(pig)));
	assert_eq!(riding::steering_rider(&w.ctx, pig), None, "no carrot on a stick");

	w.hold("carrot_on_a_stick");
	assert_eq!(riding::steering_rider(&w.ctx, pig), Some(w.player));
	// The client moves the pig; its AI waits.
	let to = Vec3::new(3.5, FLOOR, 0.5);
	testing::receive(&mut w.ctx, w.player, Packet::MoveVehicleServer(MoveVehicleServerPacket::new(to.x, to.y, to.z, -90.0, 0.0, true)));
	w.ticks(1);
	assert_eq!(w.position(pig), to);

	w.use_item();
	let Some(MetadataValue::VarInt(boost)) = meta(&w, pig, riding::BOOST_TIME) else {
		panic!("no boost time")
	};
	assert!((140..=980).contains(&boost.0), "{}", boost.0);
	let stick = w.held().unwrap();
	assert_eq!(crate::durability::damage(&stick), 7, "a boost costs 7 damage");

	// The saddle drops when the pig dies.
	w.ctx.damage(pig, 100.0, DamageSource::new(DamageType::GENERIC));
	w.ticks(30);
	// The player stands where the pig was, so it may pick the saddle up.
	let picked = (0..46).any(|slot| w.ctx.players.get(w.player).unwrap().inventory().get(slot).is_some_and(|i| i.name() == "minecraft:saddle"));
	assert!(picked || w.items().contains(&"minecraft:saddle".to_string()), "{:?}", w.items());
	assert!(w.ctx.players.get(w.player).unwrap().vehicle().is_none());
}

#[test]
fn a_strider_takes_a_saddle_and_a_warped_fungus_on_a_stick() {
	let mut w = World::new();
	let strider = crate::mobs::spawn(&mut w.ctx, w.instance, MobKind::Strider, Vec3::new(1.5, FLOOR, 0.5)).unwrap();
	w.hold("saddle");
	w.interact(strider);
	w.interact(strider);
	assert_eq!(w.ctx.players.get(w.player).unwrap().vehicle(), Some(EntityRef::Entity(strider)));
	w.hold("carrot_on_a_stick");
	assert_eq!(riding::steering_rider(&w.ctx, strider), None, "a strider wants warped fungus");
	w.hold("warped_fungus_on_a_stick");
	assert_eq!(riding::steering_rider(&w.ctx, strider), Some(w.player));
	w.use_item();
	assert_eq!(crate::durability::damage(&w.held().unwrap()), 1);
	assert!(w.ctx.entities.get(strider).unwrap().equipment().get(EquipmentSlot::Saddle).is_some());
}

#[test]
fn a_baby_pig_takes_no_saddle() {
	let mut w = World::new();
	let baby = w.ctx.spawn_entity(w.instance, crate::mobs::create_baby(MobKind::Pig, Vec3::new(1.5, FLOOR, 0.5))).unwrap();
	w.hold("saddle");
	assert!(!riding::interact(&mut w.ctx, baby, w.player, Hand::Main));
	assert!(!riding::is_saddled(w.ctx.entities.get(baby).unwrap()));
}
