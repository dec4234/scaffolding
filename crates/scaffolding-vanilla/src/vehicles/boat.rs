//! Boats and rafts: vanilla `AbstractBoat`, `ChestBoat` and `BoatItem`.
//!
//! - A right click with a boat item puts a boat where the player looks, on a water source or on
//!   a block, in the block interaction range, if the boat has space there. The boat looks the
//!   same way as the player. A survival player uses the item.
//! - A right click on a boat (not sneaking) gets on it, if a seat is free: two seats, one in a
//!   chest boat. The first passenger drives: its client moves the boat and sends Move Vehicle,
//!   and the server shows the paddles of the driver to the other clients.
//! - A boat with no driver floats up to the water surface, drifts with drag (vanilla
//!   `floatBoat`), slides on land with the friction of the block below, and falls in the air.
//!   Under water it goes up.
//! - A hit damages the boat (see `VehicleDamage`). A broken boat drops its item.

use super::{HitResult, VehicleDamage, break_vehicle, hit, index, use_one};
use crate::blocks::bucket::{look_direction, ray_hit};
use crate::blocks::fluid::{FluidState, Kind};
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::entity::physics::{Aabb, Physics};
use scaffolding_core::event::{ItemUse, PlayerInteractEntity};
use scaffolding_core::instance::Instance;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::game::world::block_physics::collision_shape;
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtTag};
use scaffolding_core::{BlockPos, Entity, EntityBehavior, EntityId, EntityRef, EntityType, GameContext, Hand, InstanceId, ItemStack, PlayerId, Priority, Vec3};

/// The entity types of the boats and the rafts (the item of each one has the same name).
pub const BOAT_TYPES: [&str; 20] = [
	"oak_boat",
	"spruce_boat",
	"birch_boat",
	"jungle_boat",
	"acacia_boat",
	"cherry_boat",
	"dark_oak_boat",
	"pale_oak_boat",
	"mangrove_boat",
	"bamboo_raft",
	"oak_chest_boat",
	"spruce_chest_boat",
	"birch_chest_boat",
	"jungle_chest_boat",
	"acacia_chest_boat",
	"cherry_chest_boat",
	"dark_oak_chest_boat",
	"pale_oak_chest_boat",
	"mangrove_chest_boat",
	"bamboo_chest_raft",
];

/// The block interaction range of a survival player.
const SURVIVAL_RANGE: f64 = 4.5;
/// The block interaction range of a creative player.
const CREATIVE_RANGE: f64 = 5.0;
/// Vanilla `AbstractBoat`: the push up for each block of depth.
const BUOYANCY: f64 = 0.061_538_46;
const GRAVITY: f64 = 0.04;

/// True if the entity type (or item) name is a boat or a raft.
pub fn is_boat(name: &str) -> bool {
	let name = name.trim_start_matches("minecraft:");
	BOAT_TYPES.contains(&name)
}

/// True if the boat has a chest (one seat).
pub fn is_chest_boat(name: &str) -> bool {
	name.contains("chest_")
}

/// The number of seats of a boat type: one in a chest boat, two in the others.
pub fn seats(entity_type: EntityType) -> usize {
	if is_chest_boat(entity_type.name()) {
		1
	} else {
		2
	}
}

/// The physics of a boat. The behavior adds the gravity, the drag and the buoyancy itself, so
/// the physics step only moves the boat and stops it at blocks (with the friction of the block
/// below on land).
pub fn boat_physics(entity_type: EntityType) -> Physics {
	let (width, height) = entity_type.size();
	let mut physics = Physics::new(width, height);
	physics.gravity = 0.0;
	physics.vertical_drag = 1.0;
	physics.horizontal_drag = 1.0;
	physics.step_height = 0.0;
	physics.pushable = false;
	physics.fluid_physics = false;
	physics.can_climb = false;
	physics.gravity_after_move = false;
	physics
}

/// A boat or a raft: the behavior of the boat entity.
#[derive(Debug, Clone, Default)]
pub struct Boat {
	damage: VehicleDamage,
	paddles: (bool, bool),
}

impl Boat {
	pub fn new() -> Self {
		Self::default()
	}

	/// The damage of the boat.
	pub fn damage(&self) -> VehicleDamage {
		self.damage
	}

	/// The paddles that turn (left, right), as the other clients see them.
	pub fn paddles(&self) -> (bool, bool) {
		self.paddles
	}
}

/// The state of a boat for the float physics (vanilla `AbstractBoat.Status`).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Status {
	/// On water, with the surface at this height.
	InWater(f64),
	UnderWater,
	OnLand,
	InAir,
}

impl EntityBehavior for Boat {
	fn tick(&mut self, ctx: &mut GameContext, entity: EntityId) {
		let driven = ctx.is_driven(entity);
		let paddles = match ctx.entities.get(entity).and_then(|e| e.passengers().first().copied()) {
			Some(EntityRef::Player(p)) if driven => ctx.players.get(p).map_or((false, false), |p| (p.input().left_paddle, p.input().right_paddle)),
			_ => (false, false),
		};
		let Some(e) = ctx.entities.get_mut(entity) else { return };
		self.damage.tick(e);
		if paddles != self.paddles {
			self.paddles = paddles;
			let m = e.metadata_mut();
			m.set(index::BOAT_LEFT_PADDLE, MetadataValue::Boolean(paddles.0));
			m.set(index::BOAT_RIGHT_PADDLE, MetadataValue::Boolean(paddles.1));
		}
		if !driven {
			float(ctx, entity);
		}
	}

	fn interact(&mut self, ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand) {
		let Some(p) = ctx.players.get(player).filter(|p| !p.is_dead() && p.game_mode != GameMode::Spectator) else {
			return;
		};
		// Vanilla: a sneaking player does not get on (it opens the chest of a chest boat).
		if p.is_sneaking() || p.vehicle() == Some(EntityRef::Entity(entity)) {
			return;
		}
		let Some(e) = ctx.entities.get(entity) else { return };
		if e.passengers().len() >= seats(e.entity_type()) {
			return;
		}
		if ctx.mount(entity, player)
			&& let Some(p) = ctx.players.get_mut(player)
		{
			p.swing(hand);
		}
	}

	fn attack(&mut self, ctx: &mut GameContext, entity: EntityId, player: PlayerId) {
		match hit(ctx, entity, player, &mut self.damage) {
			HitResult::None | HitResult::Damaged => {}
			HitResult::Broken {
				drop,
			} => {
				let item = ctx.entities.get(entity).and_then(|e| ItemStack::of(e.entity_type().name()));
				break_vehicle(
					ctx,
					entity,
					if drop {
						item.into_iter().collect()
					} else {
						Vec::new()
					},
				);
			}
		}
	}

	fn as_any(&self) -> Option<&dyn std::any::Any> {
		Some(self)
	}

	fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
		Some(self)
	}
}

/// The height of the water surface in a block (vanilla `FluidState.getHeight`), or `None` if the
/// block holds no water.
fn water_height(world: &Instance, pos: BlockPos) -> Option<f64> {
	let fluid = FluidState::of(world.get_block(pos)?);
	if fluid.kind != Kind::Water {
		return None;
	}
	let above = world.get_block(pos.offset(0, 1, 0)).map(FluidState::of);
	if above.is_some_and(|a| a.kind == Kind::Water) {
		Some(pos.y as f64 + 1.0)
	} else {
		Some(pos.y as f64 + fluid.amount as f64 / 9.0)
	}
}

/// The highest water surface in a layer of blocks under a box.
fn water_surface(world: &Instance, aabb: &Aabb, y: i32) -> Option<f64> {
	let mut level: Option<f64> = None;
	for x in aabb.min.x.floor() as i32..=(aabb.max.x - 1e-7).floor() as i32 {
		for z in aabb.min.z.floor() as i32..=(aabb.max.z - 1e-7).floor() as i32 {
			if let Some(h) = water_height(world, BlockPos::new(x, y, z)) {
				level = Some(level.map_or(h, |l| l.max(h)));
			}
		}
	}
	level
}

/// Vanilla `AbstractBoat.getStatus`: under water if the water covers the top of the box, on
/// water if the water surface is above the bottom of the box, else on land or in the air.
fn status(world: &Instance, aabb: &Aabb, on_ground: bool) -> Status {
	let top = aabb.max.y.floor() as i32;
	if water_surface(world, aabb, top).is_some_and(|h| h > aabb.max.y + 0.001) {
		return Status::UnderWater;
	}
	let mut level: Option<f64> = None;
	for y in aabb.min.y.floor() as i32..=(aabb.min.y + 0.001).ceil() as i32 {
		if let Some(h) = water_surface(world, aabb, y).filter(|h| *h > aabb.min.y) {
			level = Some(level.map_or(h, |l| l.max(h)));
		}
	}
	match level {
		Some(level) => Status::InWater(level),
		None if on_ground => Status::OnLand,
		None => Status::InAir,
	}
}

/// The movement of a boat with no driver (vanilla `floatBoat`): set the velocity for the
/// physics step of this tick.
fn float(ctx: &mut GameContext, entity: EntityId) {
	let Some(e) = ctx.entities.get(entity) else { return };
	let Some(world) = ctx.instances.get(e.instance()) else { return };
	let aabb = e.bounding_box();
	let height = aabb.max.y - aabb.min.y;
	let mut v = e.velocity();
	match status(world, &aabb, e.on_ground()) {
		Status::InWater(level) => {
			v.x *= 0.9;
			v.z *= 0.9;
			v.y -= GRAVITY;
			let depth = (level - aabb.min.y) / height;
			if depth > 0.0 {
				v.y = (v.y + depth * BUOYANCY) * 0.75;
			}
		}
		Status::UnderWater => {
			v.x *= 0.45;
			v.z *= 0.45;
			v.y = (v.y + 0.06) * 0.75;
		}
		// The physics step multiplies by the friction of the block below.
		Status::OnLand => v.y -= GRAVITY,
		Status::InAir => {
			v.x *= 0.9;
			v.z *= 0.9;
			v.y -= GRAVITY;
		}
	}
	if let Some(e) = ctx.entities.get_mut(entity) {
		e.set_velocity_silent(v);
	}
}

/// True if no block collides with the box.
pub(crate) fn box_is_free(world: &Instance, aabb: &Aabb) -> bool {
	for x in aabb.min.x.floor() as i32..=(aabb.max.x - 1e-7).floor() as i32 {
		for y in aabb.min.y.floor() as i32..=(aabb.max.y - 1e-7).floor() as i32 {
			for z in aabb.min.z.floor() as i32..=(aabb.max.z - 1e-7).floor() as i32 {
				let Some(state) = world.get_block(BlockPos::new(x, y, z)) else { return false };
				let Some(boxes) = collision_shape(state) else { return false };
				let hits = boxes.iter().any(|b| {
					let (x, y, z) = (x as f64, y as f64, z as f64);
					b[0] + x < aabb.max.x && b[3] + x > aabb.min.x && b[1] + y < aabb.max.y && b[4] + y > aabb.min.y && b[2] + z < aabb.max.z && b[5] + z > aabb.min.z
				});
				if hits {
					return false;
				}
			}
		}
	}
	true
}

/// Put a boat of `entity_type` at `position` (the bottom center) in `instance`, looking to
/// `yaw`. Returns `None` if the type is not a boat or the instance does not exist.
pub fn spawn_boat(ctx: &mut GameContext, instance: InstanceId, entity_type: EntityType, position: Vec3, yaw: f32) -> Option<EntityId> {
	if !is_boat(entity_type.name()) {
		return None;
	}
	let entity = Entity::new(entity_type, position)
		.with_rotation(yaw, 0.0)
		.with_physics(boat_physics(entity_type))
		.with_behavior(Boat::new());
	ctx.spawn_entity(instance, entity)
}

pub(super) fn register(ctx: &mut GameContext) {
	ctx.entity_persistence.register("scaffolding:boat", save_boat, load_boat);
	ctx.events.listen::<ItemUse>().priority(Priority::MONITOR).ignore_cancelled().handle(place_boat);
	// A boat entity of a world without the plugin behavior (for example loaded with no saved
	// data) gets it when a player clicks it.
	ctx.events.listen::<PlayerInteractEntity>().priority(Priority::LOW).ignore_cancelled().handle(adopt_boat);
}

pub(super) fn save_boat(entity: &Entity) -> Option<NbtCompound> {
	let boat = entity.behavior::<Boat>()?;
	let mut nbt = NbtCompound::new_no_name();
	nbt.add("damage", boat.damage.damage);
	Some(nbt)
}

pub(super) fn load_boat(entity: &mut Entity, nbt: &NbtCompound) -> anyhow::Result<()> {
	let mut boat = Boat::new();
	if let Some(NbtTag::Float(damage)) = nbt.get("damage") {
		boat.damage.damage = damage.max(0.0);
	}
	boat.damage.apply(entity);
	entity.set_physics(Some(boat_physics(entity.entity_type())));
	entity.set_behavior(boat);
	Ok(())
}

fn adopt_boat(ctx: &mut GameContext, e: &mut PlayerInteractEntity) {
	let EntityRef::Entity(id) = e.target else { return };
	let Some(entity) = ctx.entities.get_mut(id) else { return };
	if !is_boat(entity.entity_type().name()) || entity.behavior::<Boat>().is_some() {
		return;
	}
	let physics = boat_physics(entity.entity_type());
	entity.set_physics(Some(physics));
	entity.set_behavior(Boat::new());
}

/// A right click with a boat item: vanilla `BoatItem.use`.
fn place_boat(ctx: &mut GameContext, e: &mut ItemUse) {
	if !is_boat(e.item.name()) {
		return;
	}
	let Some(entity_type) = EntityType::from_name(e.item.name()) else { return };
	let Some(p) = ctx.players.get(e.player).filter(|p| !p.is_dead() && !matches!(p.game_mode, GameMode::Spectator | GameMode::Adventure)) else {
		return;
	};
	let range = if p.game_mode == GameMode::Creative {
		CREATIVE_RANGE
	} else {
		SURVIVAL_RANGE
	};
	let (eye, yaw) = (p.eye_position(), p.yaw);
	let direction = look_direction(p.yaw, p.pitch);
	let Some(world) = ctx.instances.get(e.instance) else { return };
	let block = |pos: (i32, i32, i32)| world.get_block(BlockPos::new(pos.0, pos.1, pos.2));
	let Some((_, _, distance)) = ray_hit(&block, eye, direction, range, true) else { return };
	let at = Vec3::new(eye.x + direction.x * distance, eye.y + direction.y * distance, eye.z + direction.z * distance);
	let (width, height) = entity_type.size();
	// Lift the box off the face a little, so the block under it does not count.
	if !box_is_free(world, &Aabb::of_entity(Vec3::new(at.x, at.y + 1e-3, at.z), width, height)) {
		return;
	}
	if spawn_boat(ctx, e.instance, entity_type, at, yaw).is_some() {
		use_one(ctx, e.player, e.hand);
		if let Some(p) = ctx.players.get_mut(e.player) {
			p.swing(e.hand);
		}
	}
}
