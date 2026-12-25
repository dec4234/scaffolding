//! Vanilla vehicles (milestone 27): boats, rafts and minecarts.
//!
//! `VehiclesPlugin` adds:
//!
//! - Boats and rafts (`boat`): a right click with a boat item on water or on a block puts the
//!   boat there. A right click on the boat gets on it (two seats; one in a chest boat). The
//!   client of the driver moves the boat (Move Vehicle), and the other clients see the paddles
//!   move. A boat with no driver floats on water, drifts and falls.
//! - Minecarts (`minecart`): a right click with a minecart item on a rail puts the minecart on
//!   the rail. A right click on a rideable minecart gets in. The server moves each minecart
//!   along the rails (slopes, curves, powered rails), and a rider pushes it with the movement
//!   keys. Off the rails, a minecart falls and slides.
//! - A hit damages a boat or a minecart (vanilla `VehicleEntity`): it shakes, and it breaks
//!   after about 40 damage and drops its item. A creative player breaks it at once, with no
//!   drop.
//!
//! The sneak key takes a rider off (the core `PlayerDismount`). A vehicle that breaks or goes
//! away takes its passengers off. Use `GameContext::transfer_vehicle` to move a vehicle with its
//! passengers to another instance.
//!
//! Saddled pigs and striders are in `mobs::riding`; horses are in `mobs::horses`.
//!
//! The boats and the minecarts are saved with the chunks.
//!
//! Not done: the chest of a chest boat and the contents of storage minecarts, furnace and TNT
//! minecarts (they roll as plain minecarts), detector and activator rail signals, mobs that get
//! into a boat or a minecart that they touch, and the vanilla rail placement shapes (a placed
//! rail keeps its default shape).

pub mod boat;
pub mod minecart;

pub use boat::{Boat, spawn_boat};
pub use minecart::{Minecart, spawn_minecart};

use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::{Entity, EntityId, GameContext, ItemStack, PlayerId, Plugin, Vec3};

/// The metadata indexes of the vehicles.
pub mod index {
	/// VarInt (`VehicleEntity`): the ticks of the shake after a hit.
	pub const HURT_TIME: u8 = 8;
	/// VarInt (`VehicleEntity`): the direction of the shake, 1 or -1.
	pub const HURT_DIR: u8 = 9;
	/// Float (`VehicleEntity`): the damage. The vehicle breaks above 40.
	pub const DAMAGE: u8 = 10;
	/// Boolean (`AbstractBoat`): the left paddle turns.
	pub const BOAT_LEFT_PADDLE: u8 = 11;
	/// Boolean (`AbstractBoat`): the right paddle turns.
	pub const BOAT_RIGHT_PADDLE: u8 = 12;
	/// VarInt (`AbstractBoat`): the ticks of the bubble column shake.
	pub const BOAT_BUBBLE_TIME: u8 = 13;
}

/// The damage above which a boat or a minecart breaks (vanilla `VehicleEntity`).
pub const BREAK_DAMAGE: f32 = 40.0;
/// The ticks that a vehicle shakes after a hit.
const HURT_TICKS: i32 = 10;

/// Boats, rafts and minecarts (see the module documentation).
#[derive(Debug, Default)]
pub struct VehiclesPlugin;

impl Plugin for VehiclesPlugin {
	fn name(&self) -> &str {
		"vanilla-vehicles"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		boat::register(ctx);
		minecart::register(ctx);
	}
}

/// The damage of a boat or a minecart (vanilla `VehicleEntity`): it goes down by 1 each tick,
/// and a hit adds 10 times the attack damage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleDamage {
	pub damage: f32,
	pub hurt_time: i32,
	pub hurt_dir: i32,
}

impl Default for VehicleDamage {
	fn default() -> Self {
		Self {
			damage: 0.0,
			hurt_time: 0,
			hurt_dir: 1,
		}
	}
}

impl VehicleDamage {
	/// One tick: the shake and the damage go down.
	pub fn tick(&mut self, entity: &mut Entity) {
		let mut changed = false;
		if self.hurt_time > 0 {
			self.hurt_time -= 1;
			changed = true;
		}
		if self.damage > 0.0 {
			self.damage = (self.damage - 1.0).max(0.0);
			changed = true;
		}
		if changed {
			self.apply(entity);
		}
	}

	/// A hit with `amount` attack damage: the vehicle shakes. Returns true if it breaks.
	pub fn hit(&mut self, entity: &mut Entity, amount: f32) -> bool {
		self.hurt_dir = -self.hurt_dir;
		self.hurt_time = HURT_TICKS;
		self.damage += amount * 10.0;
		self.apply(entity);
		self.damage > BREAK_DAMAGE
	}

	/// Put the values in the metadata of the entity.
	pub fn apply(&self, entity: &mut Entity) {
		let m = entity.metadata_mut();
		m.set(index::HURT_TIME, MetadataValue::VarInt(VarInt(self.hurt_time)));
		m.set(index::HURT_DIR, MetadataValue::VarInt(VarInt(self.hurt_dir)));
		m.set(index::DAMAGE, MetadataValue::Float(self.damage));
	}
}

/// What a hit on a vehicle does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HitResult {
	/// No effect (a spectator, an invulnerable vehicle).
	None,
	/// The vehicle shakes.
	Damaged,
	/// The vehicle breaks. With `drop`, it drops its item.
	Broken { drop: bool },
}

/// A player hits a vehicle: vanilla `VehicleEntity.hurt`.
pub(crate) fn hit(ctx: &mut GameContext, entity: EntityId, player: PlayerId, damage: &mut VehicleDamage) -> HitResult {
	let Some(p) = ctx.players.get(player).filter(|p| !p.is_dead() && p.game_mode != GameMode::Spectator) else {
		return HitResult::None;
	};
	let creative = p.game_mode == GameMode::Creative;
	let amount = crate::pvp::held_attack_damage(p.item_in_hand(scaffolding_core::Hand::Main));
	let Some(e) = ctx.entities.get_mut(entity).filter(|e| !e.is_invulnerable() && !e.is_dead()) else {
		return HitResult::None;
	};
	let broken = damage.hit(e, amount);
	if creative {
		HitResult::Broken {
			drop: false,
		}
	} else if broken {
		HitResult::Broken {
			drop: true,
		}
	} else {
		HitResult::Damaged
	}
}

/// Remove a vehicle (its passengers get off) and drop `items` where it was.
pub(crate) fn break_vehicle(ctx: &mut GameContext, entity: EntityId, items: Vec<ItemStack>) {
	let Some((instance, position)) = ctx.entities.get(entity).map(|e| (e.instance(), e.position())) else {
		return;
	};
	ctx.remove_entity(entity);
	for item in items {
		ctx.spawn_item(instance, Vec3::new(position.x, position.y + 0.2, position.z), item, Vec3::default());
	}
}

/// Take one item from the hand of a player that is not in creative mode.
pub(crate) fn use_one(ctx: &mut GameContext, player: PlayerId, hand: scaffolding_core::Hand) {
	let Some(p) = ctx.players.get_mut(player) else { return };
	if p.game_mode == GameMode::Creative {
		return;
	}
	let slot = p.hand_slot(hand);
	let rest = p.inventory().get(slot).filter(|i| i.count() > 1).map(|i| i.copy_with_count(i.count() - 1));
	p.inventory_mut().set(slot, rest);
}

#[cfg(test)]
mod tests;
