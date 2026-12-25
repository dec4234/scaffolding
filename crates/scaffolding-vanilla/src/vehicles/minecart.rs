//! Minecarts on rails: vanilla `AbstractMinecart`, `OldMinecartBehavior` and `MinecartItem`.
//!
//! - A right click with a minecart item on a rail puts a minecart on the rail. A survival player
//!   uses the item.
//! - A right click on a rideable minecart (not sneaking) gets in. Other minecarts have no seat.
//! - The server moves each minecart along the rails: straight rails, curves and slopes (a slope
//!   pulls the minecart down), at most 0.4 blocks for each tick (0.2 in water). A powered rail
//!   that is on pushes the minecart forward (or away from a solid block when it stands still),
//!   and one that is off stops it. A minecart slows down a little each tick, less with a rider.
//! - A rider that holds a movement key pushes a slow minecart in that direction
//!   (`GameContext::rider_intent`).
//! - Off the rails, the minecart falls and slides, with the physics of the core.
//! - A hit damages the minecart (see `VehicleDamage`). A broken minecart drops its item.

use super::{HitResult, VehicleDamage, break_vehicle, hit, use_one};
use crate::blocks::fluid::{FluidState, Kind};
use scaffolding_core::entity::physics::Physics;
use scaffolding_core::event::{Cancellable, PlayerInteractBlock, PlayerInteractEntity};
use scaffolding_core::instance::Instance;
use scaffolding_core::instance::block::{block_name, property};
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::game::world::block_physics::collision_shape;
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtTag};
use scaffolding_core::{BlockPos, Entity, EntityBehavior, EntityId, EntityRef, EntityType, GameContext, Hand, InstanceId, ItemStack, PlayerId, Priority, Vec3};

/// The minecart entity types. The first five have an item of the same name.
pub const MINECART_TYPES: [&str; 7] = [
	"minecart",
	"chest_minecart",
	"furnace_minecart",
	"hopper_minecart",
	"tnt_minecart",
	"command_block_minecart",
	"spawner_minecart",
];

/// The highest speed on rails, in blocks for each tick (vanilla 8 blocks for each second).
pub const MAX_SPEED: f64 = 0.4;
/// The pull of a slope, in blocks for each tick for each tick.
const SLOPE_SPEED: f64 = 0.007_812_5;
/// The push of a powered rail that is on.
const POWERED_PUSH: f64 = 0.06;
/// The height of a rail above the bottom of its block.
const RAIL_HEIGHT: f64 = 0.0625;

/// True if the entity type (or item) name is a minecart.
pub fn is_minecart(name: &str) -> bool {
	MINECART_TYPES.contains(&name.trim_start_matches("minecraft:"))
}

/// True if a player can ride a minecart of this type.
pub fn is_rideable(entity_type: EntityType) -> bool {
	entity_type.name().trim_start_matches("minecraft:") == "minecart"
}

/// The shape of a rail (the vanilla `RailShape`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailShape {
	NorthSouth,
	EastWest,
	AscendingEast,
	AscendingWest,
	AscendingNorth,
	AscendingSouth,
	SouthEast,
	SouthWest,
	NorthWest,
	NorthEast,
}

impl RailShape {
	pub fn from_name(name: &str) -> Option<Self> {
		Some(match name {
			"north_south" => Self::NorthSouth,
			"east_west" => Self::EastWest,
			"ascending_east" => Self::AscendingEast,
			"ascending_west" => Self::AscendingWest,
			"ascending_north" => Self::AscendingNorth,
			"ascending_south" => Self::AscendingSouth,
			"south_east" => Self::SouthEast,
			"south_west" => Self::SouthWest,
			"north_west" => Self::NorthWest,
			"north_east" => Self::NorthEast,
			_ => return None,
		})
	}

	pub fn is_ascending(self) -> bool {
		matches!(self, Self::AscendingEast | Self::AscendingWest | Self::AscendingNorth | Self::AscendingSouth)
	}

	/// The two ends of the rail, relative to its block (vanilla `AbstractMinecart.exits`).
	pub fn exits(self) -> [(i32, i32, i32); 2] {
		match self {
			Self::NorthSouth => [(0, 0, -1), (0, 0, 1)],
			Self::EastWest => [(-1, 0, 0), (1, 0, 0)],
			Self::AscendingEast => [(-1, -1, 0), (1, 0, 0)],
			Self::AscendingWest => [(-1, 0, 0), (1, -1, 0)],
			Self::AscendingNorth => [(0, 0, -1), (0, -1, 1)],
			Self::AscendingSouth => [(0, -1, -1), (0, 0, 1)],
			Self::SouthEast => [(0, 0, 1), (1, 0, 0)],
			Self::SouthWest => [(0, 0, 1), (-1, 0, 0)],
			Self::NorthWest => [(0, 0, -1), (-1, 0, 0)],
			Self::NorthEast => [(0, 0, -1), (1, 0, 0)],
		}
	}
}

/// A rail block: its shape, and for a powered rail, whether it is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rail {
	pub shape: RailShape,
	/// `Some(on)` for a powered rail.
	pub powered: Option<bool>,
}

/// The rail of a block state, or `None` if the block is not a rail.
pub fn rail(state: i32) -> Option<Rail> {
	let name = block_name(state)?;
	if !matches!(name, "minecraft:rail" | "minecraft:powered_rail" | "minecraft:detector_rail" | "minecraft:activator_rail") {
		return None;
	}
	let shape = RailShape::from_name(property(state, "shape")?)?;
	let powered = (name == "minecraft:powered_rail").then(|| property(state, "powered") == Some("true"));
	Some(Rail {
		shape,
		powered,
	})
}

fn rail_at(world: &Instance, pos: BlockPos) -> Option<Rail> {
	rail(world.get_block(pos)?)
}

/// The rail block of a minecart at `position`: the block at the position, or the block below.
fn find_rail(world: &Instance, position: Vec3) -> Option<(BlockPos, Rail)> {
	let pos = BlockPos::containing(position.x, position.y, position.z);
	let below = pos.offset(0, -1, 0);
	if let Some(r) = rail_at(world, below) {
		return Some((below, r));
	}
	rail_at(world, pos).map(|r| (pos, r))
}

/// The ends of a rail in the world, from its block and shape.
fn ends(pos: BlockPos, shape: RailShape) -> ((f64, f64, f64), (f64, f64, f64)) {
	let [a, b] = shape.exits();
	let end = |e: (i32, i32, i32)| {
		(
			pos.x as f64 + 0.5 + e.0 as f64 * 0.5,
			pos.y as f64 + RAIL_HEIGHT + e.1 as f64 * 0.5,
			pos.z as f64 + 0.5 + e.2 as f64 * 0.5,
		)
	};
	(end(a), end(b))
}

/// Where on the rail line from `a` to `b` a point is (vanilla: 0 at `a`, 1 at `b`).
fn along(pos: BlockPos, a: (f64, f64, f64), b: (f64, f64, f64), x: f64, z: f64) -> f64 {
	let (dx, dz) = (b.0 - a.0, b.2 - a.2);
	if dx == 0.0 {
		z - pos.z as f64
	} else if dz == 0.0 {
		x - pos.x as f64
	} else {
		((x - a.0) * dx + (z - a.2) * dz) * 2.0
	}
}

/// The height of the rail under a point (vanilla `AbstractMinecart.getPos`), or `None` if there
/// is no rail.
pub fn rail_height(world: &Instance, position: Vec3) -> Option<f64> {
	let (pos, rail) = find_rail(world, position)?;
	let (a, b) = ends(pos, rail.shape);
	let t = along(pos, a, b, position.x, position.z);
	let dy = (b.1 - a.1) * 2.0;
	let mut y = a.1 + dy * t;
	if dy < 0.0 {
		y += 1.0;
	} else if dy > 0.0 {
		y += 0.5;
	}
	Some(y)
}

/// True if the block is a full solid cube.
fn is_solid(world: &Instance, pos: BlockPos) -> bool {
	world
		.get_block(pos)
		.and_then(collision_shape)
		.is_some_and(|boxes| boxes.len() == 1 && boxes[0] == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
}

fn in_water(world: &Instance, position: Vec3) -> bool {
	let pos = BlockPos::containing(position.x, position.y, position.z);
	world.get_block(pos).is_some_and(|s| FluidState::of(s).kind == Kind::Water)
}

/// The physics of a minecart off the rails.
pub fn minecart_physics(entity_type: EntityType) -> Physics {
	let mut physics = Physics::for_type(entity_type);
	physics.pushable = false;
	physics.can_climb = false;
	physics
}

/// One tick of a minecart on a rail (vanilla `OldMinecartBehavior.moveAlongTrack`). Returns the
/// new position and the new motion. `push` is the move intent of a rider (or zero), and `loaded`
/// is true if the minecart has a passenger.
pub fn move_along_track(world: &Instance, position: Vec3, motion: Vec3, rail_pos: BlockPos, rail: Rail, push: Vec3, loaded: bool) -> (Vec3, Vec3) {
	let old_height = rail_height(world, position);
	let mut motion = Vec3::new(motion.x, 0.0, motion.z);
	let mut y = rail_pos.y as f64;
	let shape = rail.shape;
	match shape {
		RailShape::AscendingEast => motion.x -= SLOPE_SPEED,
		RailShape::AscendingWest => motion.x += SLOPE_SPEED,
		RailShape::AscendingNorth => motion.z += SLOPE_SPEED,
		RailShape::AscendingSouth => motion.z -= SLOPE_SPEED,
		_ => {}
	}
	if shape.is_ascending() {
		y += 1.0;
	}
	let [e0, e1] = shape.exits();
	let (mut dx, mut dz) = ((e1.0 - e0.0) as f64, (e1.2 - e0.2) as f64);
	let length = (dx * dx + dz * dz).sqrt();
	if motion.x * dx + motion.z * dz < 0.0 {
		dx = -dx;
		dz = -dz;
	}
	let speed = motion.x.hypot(motion.z).min(2.0);
	motion = Vec3::new(speed * dx / length, 0.0, speed * dz / length);

	let mut halt = rail.powered == Some(false);
	if push.x * push.x + push.z * push.z > 1.0e-4 && motion.x * motion.x + motion.z * motion.z < 0.01 {
		motion.x += push.x * 0.1;
		motion.z += push.z * 0.1;
		halt = false;
	}
	if halt {
		if motion.x.hypot(motion.z) < 0.03 {
			motion = Vec3::default();
		} else {
			motion.x *= 0.5;
			motion.z *= 0.5;
		}
	}

	// Put the minecart on the rail line.
	let (a, b) = ends(rail_pos, shape);
	let t = along(rail_pos, a, b, position.x, position.z);
	let mut x = a.0 + (b.0 - a.0) * t;
	let mut z = a.2 + (b.2 - a.2) * t;

	let water = in_water(world, position);
	let max = if water {
		MAX_SPEED / 2.0
	} else {
		MAX_SPEED
	};
	let scale = if loaded {
		0.75
	} else {
		1.0
	};
	let step_x = (scale * motion.x).clamp(-max, max);
	let step_z = (scale * motion.z).clamp(-max, max);
	// A solid block on the rail line stops the minecart (vanilla moves with collision).
	let next = BlockPos::containing(x + step_x + step_x.signum() * 0.49, y + 0.1, z + step_z + step_z.signum() * 0.49);
	if (step_x != 0.0 || step_z != 0.0) && next != BlockPos::containing(x, y + 0.1, z) && is_solid(world, next) && rail_at(world, next).is_none() {
		motion = Vec3::default();
	} else {
		x += step_x;
		z += step_z;
	}

	// Go down at the low end of a slope.
	let (bx, bz) = (x.floor() as i32 - rail_pos.x, z.floor() as i32 - rail_pos.z);
	if e0.1 != 0 && bx == e0.0 && bz == e0.2 {
		y += e0.1 as f64;
	} else if e1.1 != 0 && bx == e1.0 && bz == e1.2 {
		y += e1.1 as f64;
	}

	// Vanilla `applyNaturalSlowdown`.
	let friction = if loaded {
		0.997
	} else {
		0.96
	} * if water {
		0.95
	} else {
		1.0
	};
	motion.x *= friction;
	motion.z *= friction;

	// Height on the rail, and the speed that a slope gives or takes.
	if let Some(height) = rail_height(world, Vec3::new(x, y, z)) {
		if let Some(old) = old_height {
			let v = (old - height) * 0.05;
			let h = motion.x.hypot(motion.z);
			if h > 0.0 {
				motion.x *= (h + v) / h;
				motion.z *= (h + v) / h;
			}
		}
		y = height;
	}

	// A new block: keep the speed in the direction of the move.
	let (nx, nz) = (x.floor() as i32, z.floor() as i32);
	if nx != rail_pos.x || nz != rail_pos.z {
		let h = motion.x.hypot(motion.z);
		motion = Vec3::new(h * (nx - rail_pos.x) as f64, 0.0, h * (nz - rail_pos.z) as f64);
	}

	if rail.powered == Some(true) {
		let h = motion.x.hypot(motion.z);
		if h > 0.01 {
			motion.x += motion.x / h * POWERED_PUSH;
			motion.z += motion.z / h * POWERED_PUSH;
		} else if shape == RailShape::EastWest {
			if is_solid(world, rail_pos.offset(-1, 0, 0)) {
				motion.x = 0.02;
			} else if is_solid(world, rail_pos.offset(1, 0, 0)) {
				motion.x = -0.02;
			}
		} else if shape == RailShape::NorthSouth {
			if is_solid(world, rail_pos.offset(0, 0, -1)) {
				motion.z = 0.02;
			} else if is_solid(world, rail_pos.offset(0, 0, 1)) {
				motion.z = -0.02;
			}
		}
	}
	(Vec3::new(x, y, z), motion)
}

/// A minecart: the behavior of the minecart entity.
#[derive(Debug, Clone, Default)]
pub struct Minecart {
	damage: VehicleDamage,
	/// The motion on the rails. Off the rails, the velocity of the entity is the motion.
	motion: Vec3,
	on_rail: bool,
	/// `set_motion` gave a new motion that the next tick uses.
	pushed: bool,
}

impl Minecart {
	pub fn new() -> Self {
		Self::default()
	}

	/// The damage of the minecart.
	pub fn damage(&self) -> VehicleDamage {
		self.damage
	}

	/// The motion in blocks for each tick.
	pub fn motion(&self) -> Vec3 {
		self.motion
	}

	/// Set the motion (for example to push the minecart from a plugin). The next tick uses it.
	pub fn set_motion(&mut self, motion: Vec3) {
		if motion.is_finite() {
			self.motion = motion;
			self.pushed = true;
		}
	}

	/// True if the minecart was on a rail in the last tick.
	pub fn is_on_rail(&self) -> bool {
		self.on_rail
	}
}

impl EntityBehavior for Minecart {
	fn tick(&mut self, ctx: &mut GameContext, entity: EntityId) {
		let Some(e) = ctx.entities.get(entity) else { return };
		let (instance, position) = (e.instance(), e.position());
		let rider = match e.passengers().first() {
			Some(EntityRef::Player(p)) => Some(*p),
			_ => None,
		};
		let loaded = !e.passengers().is_empty();
		let push = rider.map_or(Vec3::default(), |p| ctx.rider_intent(p));
		let Some(world) = ctx.instances.get(instance) else { return };
		let track = find_rail(world, position).map(|(pos, rail)| {
			let motion = if self.on_rail || self.pushed {
				self.motion
			} else {
				e.velocity()
			};
			move_along_track(world, position, motion, pos, rail, push, loaded)
		});
		let water = in_water(world, position);
		let Some(e) = ctx.entities.get_mut(entity) else { return };
		self.damage.tick(e);
		self.pushed = false;
		match track {
			Some((to, motion)) => {
				if !self.on_rail {
					self.on_rail = true;
					e.set_physics(None);
					e.set_velocity_silent(Vec3::default());
				}
				self.motion = motion;
				let (dx, dz) = (position.x - to.x, position.z - to.z);
				if dx * dx + dz * dz > 0.001 {
					e.set_rotation((dz.atan2(dx).to_degrees()) as f32, 0.0);
				}
				if to != position {
					e.set_position(to);
				}
			}
			None => {
				if self.on_rail || self.pushed {
					if self.on_rail {
						self.on_rail = false;
						let entity_type = e.entity_type();
						e.set_physics(Some(minecart_physics(entity_type)));
					}
					e.set_velocity_silent(self.motion);
				}
				// Vanilla `comeOffTrack`: the highest speed off the rails.
				let max = if water {
					MAX_SPEED / 2.0
				} else {
					MAX_SPEED
				};
				let v = e.velocity();
				e.set_velocity_silent(Vec3::new(v.x.clamp(-max, max), v.y, v.z.clamp(-max, max)));
				self.motion = e.velocity();
			}
		}
	}

	fn interact(&mut self, ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand) {
		let Some(p) = ctx.players.get(player).filter(|p| !p.is_dead() && p.game_mode != GameMode::Spectator) else {
			return;
		};
		if p.is_sneaking() {
			return;
		}
		let Some(e) = ctx.entities.get(entity) else { return };
		if !is_rideable(e.entity_type()) || !e.passengers().is_empty() {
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

/// Put a minecart of `entity_type` at `position` in `instance`. Returns `None` if the type is not
/// a minecart or the instance does not exist.
pub fn spawn_minecart(ctx: &mut GameContext, instance: InstanceId, entity_type: EntityType, position: Vec3, yaw: f32) -> Option<EntityId> {
	if !is_minecart(entity_type.name()) {
		return None;
	}
	let entity = Entity::new(entity_type, position)
		.with_rotation(yaw, 0.0)
		.with_physics(minecart_physics(entity_type))
		.with_behavior(Minecart::new());
	ctx.spawn_entity(instance, entity)
}

pub(super) fn register(ctx: &mut GameContext) {
	ctx.entity_persistence.register("scaffolding:minecart", save_minecart, load_minecart);
	ctx.events.listen::<PlayerInteractBlock>().priority(Priority::HIGH).ignore_cancelled().handle(place_minecart);
	ctx.events.listen::<PlayerInteractEntity>().priority(Priority::LOW).ignore_cancelled().handle(adopt_minecart);
}

fn save_minecart(entity: &Entity) -> Option<NbtCompound> {
	let cart = entity.behavior::<Minecart>()?;
	let mut nbt = NbtCompound::new_no_name();
	nbt.add("damage", cart.damage.damage);
	nbt.add("motion_x", cart.motion.x);
	nbt.add("motion_z", cart.motion.z);
	Some(nbt)
}

fn load_minecart(entity: &mut Entity, nbt: &NbtCompound) -> anyhow::Result<()> {
	let mut cart = Minecart::new();
	if let Some(NbtTag::Float(damage)) = nbt.get("damage") {
		cart.damage.damage = damage.max(0.0);
	}
	let double = |name: &str| match nbt.get(name) {
		Some(NbtTag::Double(v)) if v.is_finite() => *v,
		_ => 0.0,
	};
	entity.set_velocity_silent(Vec3::new(double("motion_x"), 0.0, double("motion_z")));
	cart.damage.apply(entity);
	entity.set_physics(Some(minecart_physics(entity.entity_type())));
	entity.set_behavior(cart);
	Ok(())
}

fn adopt_minecart(ctx: &mut GameContext, e: &mut PlayerInteractEntity) {
	let EntityRef::Entity(id) = e.target else { return };
	let Some(entity) = ctx.entities.get_mut(id) else { return };
	if !is_rideable(entity.entity_type()) || entity.behavior::<Minecart>().is_some() {
		return;
	}
	let physics = minecart_physics(entity.entity_type());
	entity.set_physics(Some(physics));
	entity.set_behavior(Minecart::new());
}

/// A right click with a minecart item on a rail: vanilla `MinecartItem.useOn`.
fn place_minecart(ctx: &mut GameContext, e: &mut PlayerInteractBlock) {
	let Some(item) = e.item.as_ref().filter(|i| is_minecart(i.name())) else { return };
	let Some(entity_type) = EntityType::from_name(item.name()) else { return };
	let Some(rail) = rail(e.block) else { return };
	let Some(p) = ctx.players.get(e.player).filter(|p| !p.is_dead() && !matches!(p.game_mode, GameMode::Spectator | GameMode::Adventure)) else {
		return;
	};
	let yaw = p.yaw;
	let lift = if rail.shape.is_ascending() {
		0.5
	} else {
		0.0
	};
	let position = Vec3::new(e.position.x as f64 + 0.5, e.position.y as f64 + RAIL_HEIGHT + lift, e.position.z as f64 + 0.5);
	// The click is used: the core does not place a block.
	e.cancel();
	if spawn_minecart(ctx, e.instance, entity_type, position, yaw).is_some() {
		use_one(ctx, e.player, e.hand);
		if let Some(p) = ctx.players.get_mut(e.player) {
			p.swing(e.hand);
		}
	}
}
