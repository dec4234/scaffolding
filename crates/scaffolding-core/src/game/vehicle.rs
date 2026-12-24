//! Vehicles: a player that rides an entity.
//!
//! - The client moves the entity that it controls (for example a saddled horse) and sends Move
//!   Vehicle. If the player is the first passenger, the server fires `VehicleMove` and moves the
//!   entity. A move of more than 10 blocks in one packet is refused (the client gets the old
//!   position back).
//! - The jump key on a vehicle fires `VehicleJump`, and the inventory key fires
//!   `VehicleInventoryOpen`.
//! - The sneak key fires `PlayerDismount`; if no listener cancels it, the player gets off and goes
//!   beside the vehicle.
//! - Each tick, the passengers go to the position of their vehicle, so that the chunks and the
//!   viewers of a player follow the vehicle.

use crate::entity::{EntityId, EntityRef};
use crate::event::{PlayerDismount, VehicleInventoryOpen, VehicleJump, VehicleMove};
use crate::game::GameContext;
use crate::instance::InstanceId;
use crate::player::{Location, PlayerId, Vec3};
use sandstone::protocol::packets::{MoveVehiclePacket, Packet};

/// The longest move of a vehicle in one packet, in blocks.
const MAX_VEHICLE_MOVE: f64 = 10.0;

impl GameContext {
	/// The entity that a player rides, if the player is its first passenger (the passenger that
	/// controls it).
	pub fn controlled_vehicle(&self, player: PlayerId) -> Option<EntityId> {
		let EntityRef::Entity(vehicle) = self.players.get(player)?.vehicle()? else { return None };
		let first = self.entities.get(vehicle)?.passengers().first().copied();
		(first == Some(EntityRef::Player(player))).then_some(vehicle)
	}

	pub(crate) fn handle_move_vehicle(&mut self, player: PlayerId, instance: InstanceId, to: Vec3, yaw: f32, pitch: f32, on_ground: bool) {
		let Some(vehicle) = self.controlled_vehicle(player) else { return };
		if !to.is_finite() || !yaw.is_finite() || !pitch.is_finite() {
			return;
		}
		let Some(entity) = self.entities.get(vehicle) else { return };
		let from = Location::new(entity.position(), entity.yaw(), entity.pitch());
		let d = Vec3::new(to.x - from.position.x, to.y - from.position.y, to.z - from.position.z);
		let to = Location::new(to, yaw % 360.0, pitch.clamp(-90.0, 90.0));
		let mut event = VehicleMove::new(player, instance, vehicle, from, to, on_ground);
		if d.x * d.x + d.y * d.y + d.z * d.z <= MAX_VEHICLE_MOVE * MAX_VEHICLE_MOVE {
			self.fire(&mut event);
		} else {
			crate::event::Cancellable::cancel(&mut event);
		}
		let Some(entity) = self.entities.get_mut(vehicle) else { return };
		if entity.position() != from.position {
			// A listener moved the vehicle.
			return;
		}
		if crate::event::Event::is_cancelled(&event) {
			if let Some(p) = self.players.get(player) {
				p.connection.send(Packet::MoveVehicle(MoveVehiclePacket::new(from.position.x, from.position.y, from.position.z, from.yaw, from.pitch)));
			}
			return;
		}
		let to = event.to;
		entity.set_position(to.position);
		entity.set_rotation(to.yaw, to.pitch);
		entity.set_head_yaw(to.yaw);
		entity.set_on_ground(on_ground);
		if let Some(p) = self.players.get_mut(player) {
			p.position = to.position;
		}
	}

	pub(crate) fn handle_vehicle_jump(&mut self, player: PlayerId, instance: InstanceId, power: i32) {
		let Some(EntityRef::Entity(vehicle)) = self.players.get(player).and_then(|p| p.vehicle()) else { return };
		self.fire(&mut VehicleJump {
			player,
			instance,
			vehicle,
			power: power.clamp(0, 100),
		});
	}

	pub(crate) fn handle_vehicle_inventory(&mut self, player: PlayerId, instance: InstanceId) {
		let Some(EntityRef::Entity(vehicle)) = self.players.get(player).and_then(|p| p.vehicle()) else { return };
		self.fire(&mut VehicleInventoryOpen {
			player,
			instance,
			vehicle,
		});
	}

	/// The sneak key on a vehicle: fire `PlayerDismount`, then take the player off. Returns true if
	/// the player got off.
	pub(crate) fn handle_sneak_dismount(&mut self, player: PlayerId, instance: InstanceId) -> bool {
		let Some(vehicle) = self.players.get(player).and_then(|p| p.vehicle()) else { return false };
		let mut event = PlayerDismount {
			player,
			instance,
			vehicle,
			cancelled: false,
		};
		self.fire(&mut event);
		if crate::event::Event::is_cancelled(&event) {
			return false;
		}
		self.dismount_beside(player)
	}

	/// Take a player off its vehicle and put it beside the vehicle (on the left side, or on top of
	/// the vehicle if the left side is not free). Returns false if the player rides nothing.
	pub fn dismount_beside(&mut self, player: PlayerId) -> bool {
		let Some(vehicle) = self.players.get(player).and_then(|p| p.vehicle()) else { return false };
		if !self.dismount(player) {
			return false;
		}
		let (position, yaw, width, height) = match vehicle {
			EntityRef::Entity(id) => match self.entities.get(id) {
				Some(e) => {
					let (w, h) = e.physics().map_or((0.6, 1.0), |p| (p.width, p.height));
					(e.position(), e.yaw(), w, h)
				}
				None => return true,
			},
			EntityRef::Player(id) => match self.players.get(id) {
				Some(p) => (p.position, p.yaw, 0.6, 1.8),
				None => return true,
			},
		};
		let Some(p) = self.players.get(player) else { return true };
		let instance = p.instance();
		let rad = (yaw as f64).to_radians();
		let side = (width / 2.0 + 0.5).max(1.0);
		// The left side of the vehicle (vanilla tries the sides first).
		let beside = Vec3::new(position.x + rad.cos() * side, position.y, position.z + rad.sin() * side);
		let free = |at: Vec3| {
			self.instances.get(instance).is_some_and(|w| {
				let feet = crate::instance::block::BlockPos::new(at.x.floor() as i32, at.y.floor() as i32, at.z.floor() as i32);
				[feet, feet.offset(0, 1, 0)].iter().all(|b| w.get_block(*b).is_some_and(|s| sandstone::protocol::game::world::block_physics::collision_shape(s).is_some_and(|c| c.is_empty())))
			})
		};
		let to = if free(beside) {
			beside
		} else {
			Vec3::new(position.x, position.y + height, position.z)
		};
		if let Some(p) = self.players.get_mut(player) {
			let (yaw, pitch) = (p.yaw, p.pitch);
			p.teleport(to, yaw, pitch);
		}
		true
	}

	/// Put the passengers on their vehicle: a player and an entity that is not living (a name tag
	/// display) at the position of the vehicle, for the chunks and the viewers, and a living
	/// entity on the top of the vehicle, so that the eyes of a mob rider are above its vehicle.
	/// The client draws each passenger on its seat.
	pub(crate) fn move_passengers(&mut self) {
		let mut moves: Vec<(EntityRef, Vec3, Vec3)> = Vec::new();
		for (_, e) in self.entities.iter() {
			if e.passengers().is_empty() {
				continue;
			}
			let feet = e.position();
			let seat = Vec3::new(feet.x, e.bounding_box().max.y, feet.z);
			for passenger in e.passengers() {
				moves.push((*passenger, feet, seat));
			}
		}
		for (passenger, feet, seat) in moves {
			match passenger {
				EntityRef::Player(id) => {
					if let Some(p) = self.players.get_mut(id)
						&& p.pending_teleport.is_none()
					{
						p.position = feet;
						p.fall_distance = 0.0;
					}
				}
				EntityRef::Entity(id) => {
					if let Some(e) = self.entities.get_mut(id) {
						let to = if e.entity_type().is_living() { seat } else { feet };
						if e.position() != to {
							e.set_position(to);
							e.set_velocity(Vec3::default());
						}
					}
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use crate::entity::{Entity, EntityType};
	use crate::event::{Cancellable, PlayerDismount, VehicleJump, VehicleMove};
	use crate::game::tests::{count, packets, setup};
	use crate::player::Vec3;
	use sandstone::protocol::packets::packet_parts::{PlayerCommandAction, PlayerInputFlags};
	use sandstone::protocol::packets::{MoveVehicleServerPacket, Packet, PlayerCommandPacket, PlayerInputPacket};
	use sandstone::protocol_types::datatypes::var_types::VarInt;
	use std::sync::Arc;
	use std::sync::atomic::{AtomicI32, Ordering};

	#[test]
	fn a_player_moves_its_vehicle_and_gets_off_with_sneak() {
		let (mut ctx, player, [a, _, _], mut rx) = setup(2);
		let horse = ctx.spawn_entity(a, Entity::new(EntityType::from_name("horse").unwrap(), Vec3::new(2.5, -60.0, 2.5))).unwrap();
		assert!(ctx.mount(horse, player));
		assert_eq!(ctx.controlled_vehicle(player), Some(horse));
		ctx.handle_packet(player, Packet::MoveVehicleServer(MoveVehicleServerPacket::new(4.5, -60.0, 2.5, 90.0, 0.0, true)));
		assert_eq!(ctx.entities.get(horse).unwrap().position(), Vec3::new(4.5, -60.0, 2.5));
		assert_eq!(ctx.entities.get(horse).unwrap().yaw(), 90.0);
		ctx.move_passengers();
		assert_eq!(ctx.players.get(player).unwrap().position.x, 4.5, "the rider goes with the horse");

		// Too far in one packet: the client gets the old position back.
		packets(&mut rx);
		ctx.handle_packet(player, Packet::MoveVehicleServer(MoveVehicleServerPacket::new(40.5, -60.0, 2.5, 90.0, 0.0, true)));
		assert_eq!(ctx.entities.get(horse).unwrap().position().x, 4.5);
		assert_eq!(count(&packets(&mut rx), |p| matches!(p, Packet::MoveVehicle(m) if m.x == 4.5)), 1);

		// A listener can refuse the move.
		ctx.events.on(|_, e: &mut VehicleMove| {
			if e.to.position.z > 5.0 {
				e.cancel();
			}
		});
		ctx.handle_packet(player, Packet::MoveVehicleServer(MoveVehicleServerPacket::new(4.5, -60.0, 6.0, 90.0, 0.0, true)));
		assert_eq!(ctx.entities.get(horse).unwrap().position().z, 2.5);

		let power = Arc::new(AtomicI32::new(-1));
		let seen = power.clone();
		ctx.events.on(move |_, e: &mut VehicleJump| seen.store(e.power, Ordering::SeqCst));
		ctx.handle_packet(player, Packet::PlayerCommand(PlayerCommandPacket::new(VarInt(0), PlayerCommandAction::StartJumpWithHorse, VarInt(77))));
		assert_eq!(power.load(Ordering::SeqCst), 77);

		let mut input = PlayerInputFlags::default();
		input.set_sneaking(true);
		ctx.handle_packet(player, Packet::PlayerInput(PlayerInputPacket::new(input)));
		assert!(ctx.players.get(player).unwrap().vehicle().is_none(), "sneak gets the player off");
		assert!(ctx.entities.get(horse).unwrap().passengers().is_empty());
		let p = ctx.players.get(player).unwrap().position;
		assert!((p.x - 4.5).abs() > 0.5 || (p.z - 2.5).abs() > 0.5, "beside the horse: {p:?}");
	}

	#[test]
	fn a_cancelled_dismount_keeps_the_player_on() {
		let (mut ctx, player, [a, _, _], _rx) = setup(2);
		let horse = ctx.spawn_entity(a, Entity::new(EntityType::from_name("horse").unwrap(), Vec3::new(2.5, -60.0, 2.5))).unwrap();
		assert!(ctx.mount(horse, player));
		ctx.events.on(|_, e: &mut PlayerDismount| e.cancel());
		let mut input = PlayerInputFlags::default();
		input.set_sneaking(true);
		ctx.handle_packet(player, Packet::PlayerInput(PlayerInputPacket::new(input)));
		assert!(ctx.players.get(player).unwrap().vehicle().is_some());
	}

	#[test]
	fn viewers_get_the_attributes_of_an_entity() {
		let (mut ctx, _player, [a, _, _], mut rx) = setup(2);
		let mut entity = Entity::new(EntityType::from_name("horse").unwrap(), Vec3::new(2.5, -60.0, 2.5));
		entity.set_attribute(crate::entity::attribute::MOVEMENT_SPEED, 0.3);
		let horse = ctx.spawn_entity(a, entity).unwrap();
		ctx.sync_entities();
		let sent = packets(&mut rx);
		assert_eq!(count(&sent, |p| matches!(p, Packet::UpdateAttributes(u) if u.modifiers.slice().iter().any(|m| m.value == 0.3))), 1);
		ctx.entities.get_mut(horse).unwrap().set_attribute(crate::entity::attribute::JUMP_STRENGTH, 0.9);
		ctx.sync_entities();
		assert_eq!(count(&packets(&mut rx), |p| matches!(p, Packet::UpdateAttributes(u) if u.modifiers.slice().len() == 2)), 1);
	}
}
