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
//! - The server keeps the movement keys of each client (Player Input) and the paddles of a boat
//!   (Paddle Boat) in `Player::input`. `rider_intent` turns the keys of a rider into a direction
//!   in the world, for vehicles that the server moves (for example a minecart).
//! - A vehicle that the client of its rider moves (`is_driven`) gets no physics step on the
//!   server, so that gravity and drag do not pull it away between two Move Vehicle packets.
//! - `remove_entity` takes the passengers off. `transfer_vehicle` moves a vehicle with all its
//!   passengers to another instance (or another place), and they stay on it.

use crate::entity::{Entity, EntityId, EntityRef};
use crate::event::{PlayerDismount, VehicleInventoryOpen, VehicleJump, VehicleMove};
use crate::game::GameContext;
use crate::instance::InstanceId;
use crate::player::{Location, PlayerId, Vec3};
use sandstone::protocol::packets::{MoveVehiclePacket, Packet};

/// The longest move of a vehicle in one packet, in blocks.
const MAX_VEHICLE_MOVE: f64 = 10.0;

/// True if a player drives the entity: its first passenger is a player whose client moved it
/// (Move Vehicle) in this tick or the last one.
pub(crate) fn driven(entity: &Entity, tick: u64) -> bool {
	entity.driven_tick.is_some_and(|t| t.saturating_add(1) >= tick) && matches!(entity.tracked.passengers.first(), Some(EntityRef::Player(_)))
}

impl GameContext {
	/// True if the client of the first passenger moves the entity (it sent Move Vehicle in this
	/// tick or the last one). The physics step skips a driven entity.
	pub fn is_driven(&self, vehicle: EntityId) -> bool {
		self.entities.get(vehicle).is_some_and(|e| driven(e, self.tick))
	}

	/// The direction in the world that the movement keys of a player point to, from its look
	/// direction (yaw): a unit vector on X and Z, or zero if the player holds no movement key (or
	/// opposite keys). Vehicles that the server moves (a minecart) use it for their rider.
	pub fn rider_intent(&self, player: PlayerId) -> Vec3 {
		let Some(p) = self.players.get(player) else { return Vec3::default() };
		let (sideways, forward) = p.input.movement();
		let length = (sideways * sideways + forward * forward).sqrt();
		if length == 0.0 {
			return Vec3::default();
		}
		let (sideways, forward) = (sideways / length, forward / length);
		let yaw = (p.yaw as f64).to_radians();
		let (sin, cos) = (yaw.sin(), yaw.cos());
		// Vanilla `Entity.getInputVector`.
		Vec3::new(sideways * cos - forward * sin, 0.0, forward * cos + sideways * sin)
	}

	pub(crate) fn handle_paddle_boat(&mut self, player: PlayerId, left: bool, right: bool) {
		if let Some(p) = self.players.get_mut(player) {
			p.input.left_paddle = left;
			p.input.right_paddle = right;
		}
	}

	/// Move a vehicle and all its passengers (and their passengers) to `position` in `instance`.
	/// They stay on the vehicle: a player passenger goes to the new instance the same way as
	/// with `transfer`, and the clients see it on the vehicle again.
	///
	/// The move happens after the current handler returns. If the vehicle is gone or the
	/// instance does not exist at that time, nothing happens.
	pub fn transfer_vehicle(&mut self, vehicle: EntityId, instance: InstanceId, position: Vec3) {
		self.queue.push(super::GameCommand::TransferVehicle {
			vehicle,
			instance,
			position,
		});
	}

	/// Apply `transfer_vehicle`: take the passengers off, move each one, then put them on again.
	pub(crate) fn apply_transfer_vehicle(&mut self, vehicle: EntityId, instance: InstanceId, position: Vec3) {
		if !self.instances.contains(instance) || !self.entities.contains(vehicle) || !position.is_finite() {
			return;
		}
		// The tree of the passengers, vehicles first.
		let mut seats: Vec<(EntityRef, EntityRef)> = Vec::new();
		let mut next = vec![EntityRef::Entity(vehicle)];
		while let Some(v) = next.pop() {
			for passenger in self.tracked(v).map(|t| t.passengers.clone()).unwrap_or_default() {
				seats.push((v, passenger));
				next.push(passenger);
			}
		}
		if !self.transfer_entity(vehicle, instance, position) {
			return;
		}
		for &(_, passenger) in &seats {
			self.unmount_all(passenger);
			match passenger {
				EntityRef::Entity(id) => {
					self.transfer_entity(id, instance, position);
				}
				EntityRef::Player(id) => super::join::transfer(self, id, instance, position, None),
			}
		}
		for (v, passenger) in seats {
			self.mount(v, passenger);
		}
	}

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
		entity.set_velocity_silent(Vec3::default());
		entity.driven_tick = Some(self.tick);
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
	use sandstone::protocol::packets::packet_parts::entity::{EntityDeltaMovement, EntityPositionDelta, PositionPath};
	use sandstone::protocol::packets::packet_parts::{PlayerCommandAction, PlayerInputFlags};
	use sandstone::protocol::packets::{MoveVehicleServerPacket, Packet, PaddleBoatPacket, PlayerCommandPacket, PlayerInputPacket};
	use sandstone::protocol_types::datatypes::var_types::VarInt;
	use std::collections::HashMap;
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

	/// A second player in the instance of `like`.
	fn add_player(
		ctx: &mut crate::game::GameContext,
		like: crate::player::PlayerId,
		n: u64,
		position: Vec3,
	) -> (crate::player::PlayerId, tokio::sync::mpsc::UnboundedReceiver<crate::network::Outbound>) {
		let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
		let profile = crate::network::login::GameProfile {
			name: format!("P{n}"),
			uuid: uuid::Uuid::from_u128(100 + n as u128),
			properties: vec![],
		};
		let spawn = crate::player::PlayerSpawn {
			instance: ctx.players.get(like).unwrap().instance(),
			position,
			yaw: 0.0,
			pitch: 0.0,
			game_mode: crate::player::gamemode::GameMode::Creative,
			previous_game_mode: None,
			permission_level: 0,
			last_death: None,
		};
		let id = crate::game::join::place_new_player(ctx, crate::network::ConnectionHandle::new(crate::network::ConnectionId(n), tx), profile, spawn).unwrap();
		(id, rx)
	}

	/// What a client knows about the entities from the packets that it got: the positions (in
	/// the fixed point of the protocol, 1/4096 block) and the passengers.
	#[derive(Default)]
	struct ClientView {
		positions: HashMap<i32, [i64; 3]>,
		passengers: HashMap<i32, Vec<i32>>,
	}

	impl ClientView {
		fn fixed(x: f64, y: f64, z: f64) -> [i64; 3] {
			[(x * 4096.0).round() as i64, (y * 4096.0).round() as i64, (z * 4096.0).round() as i64]
		}

		fn add(&mut self, id: i32, delta: &EntityPositionDelta) {
			let Some(p) = self.positions.get_mut(&id) else { return };
			let steps: Vec<(i16, i16, i16)> = match &delta.movement {
				EntityDeltaMovement::Linear {
					delta_x,
					delta_y,
					delta_z,
				} => vec![(*delta_x, *delta_y, *delta_z)],
				EntityDeltaMovement::Stepped(steps) => steps.iter().map(|s| (s.delta_x, s.delta_y, s.delta_z)).collect(),
			};
			for (x, y, z) in steps {
				p[0] += i64::from(x);
				p[1] += i64::from(y);
				p[2] += i64::from(z);
			}
		}

		fn apply(&mut self, packets: &[Packet]) {
			for packet in packets {
				match packet {
					Packet::SpawnEntity(s) => {
						self.positions.insert(s.entity_id.0, Self::fixed(s.x, s.y, s.z));
					}
					Packet::EntityPositionSync(s) => {
						if let PositionPath::Linear(t) = &s.path {
							self.positions.insert(s.entity_id.0, Self::fixed(t.x, t.y, t.z));
						}
					}
					Packet::UpdateEntityPosition(u) => self.add(u.entity_id.0, &u.delta),
					Packet::UpdateEntityPostitionRotation(u) => self.add(u.entity_id.0, &u.delta),
					Packet::SetPassengers(s) => {
						self.passengers.insert(s.entity_id.0, s.passengers.slice().iter().map(|v| v.0).collect());
					}
					Packet::RemoveEntities(r) => {
						for id in r.entities.slice() {
							self.positions.remove(&id.0);
							self.passengers.remove(&id.0);
						}
					}
					_ => {}
				}
			}
		}

		fn position(&self, id: i32) -> Option<[i64; 3]> {
			self.positions.get(&id).copied()
		}
	}

	#[test]
	fn two_clients_see_the_same_vehicle_and_passenger_positions() {
		let (mut ctx, a, [instance, _, _], mut rx_a) = setup(2);
		let (b, mut rx_b) = add_player(&mut ctx, a, 1, Vec3::new(6.5, -60.0, 6.5));
		crate::game::tests::ready(&mut ctx, a, &mut rx_a);
		crate::game::tests::ready(&mut ctx, b, &mut rx_b);
		let horse = ctx.spawn_entity(instance, Entity::new(EntityType::from_name("horse").unwrap(), Vec3::new(2.5, -60.0, 2.5))).unwrap();
		assert!(ctx.mount(horse, a));
		ctx.move_passengers();
		ctx.sync_entities();
		let (mut view_a, mut view_b) = (ClientView::default(), ClientView::default());
		view_a.apply(&packets(&mut rx_a));
		view_b.apply(&packets(&mut rx_b));
		let horse_id = ctx.entities.get(horse).unwrap().network_id();
		let a_id = ctx.players.get(a).unwrap().entity_id();
		assert_eq!(view_a.passengers.get(&horse_id), Some(&vec![a_id]), "the rider knows that it rides");
		assert_eq!(view_b.passengers.get(&horse_id), Some(&vec![a_id]), "the other client sees the rider on the horse");
		let _ = b;

		let check = |ctx: &crate::game::GameContext, view_a: &ClientView, view_b: &ClientView| {
			let at = ctx.entities.get(horse).unwrap().position();
			let server = ClientView::fixed(at.x, at.y, at.z);
			assert_eq!(view_a.position(horse_id), Some(server), "the rider client has the vehicle position");
			assert_eq!(view_b.position(horse_id), Some(server), "the other client has the same vehicle position");
			// The clients draw the rider on its seat (vanilla sends no position of a passenger),
			// and the server keeps the rider at the vehicle for its chunks and viewers.
			assert_eq!(view_a.passengers.get(&horse_id), Some(&vec![a_id]));
			assert_eq!(view_b.passengers.get(&horse_id), Some(&vec![a_id]));
			assert_eq!(ctx.players.get(a).unwrap().position, at);
		};
		check(&ctx, &view_a, &view_b);

		// The rider drives (the client moves the vehicle).
		for x in [3.0, 3.7, 4.5, 5.25] {
			ctx.handle_packet(a, Packet::MoveVehicleServer(MoveVehicleServerPacket::new(x, -60.0, 2.5 + x / 10.0, 45.0, 0.0, true)));
			ctx.move_passengers();
			ctx.sync_entities();
			view_a.apply(&packets(&mut rx_a));
			view_b.apply(&packets(&mut rx_b));
			check(&ctx, &view_a, &view_b);
		}

		// The server moves the vehicle (as a minecart on rails), also far in one tick.
		for x in [6.0, 6.4, 20.0] {
			ctx.entities.get_mut(horse).unwrap().set_position(Vec3::new(x, -60.0, 4.0));
			ctx.move_passengers();
			ctx.sync_entities();
			view_a.apply(&packets(&mut rx_a));
			view_b.apply(&packets(&mut rx_b));
			check(&ctx, &view_a, &view_b);
		}

		// The vehicle goes away: both clients forget it, and the rider is free.
		ctx.remove_entity(horse);
		ctx.sync_entities();
		view_a.apply(&packets(&mut rx_a));
		view_b.apply(&packets(&mut rx_b));
		assert!(view_a.position(horse_id).is_none() && view_b.position(horse_id).is_none());
		assert!(ctx.players.get(a).unwrap().vehicle().is_none());
	}

	#[test]
	fn the_server_keeps_the_rider_input_and_the_paddles() {
		let (mut ctx, player, _, _rx) = setup(2);
		let mut input = PlayerInputFlags::default();
		input.set_forward(true);
		ctx.handle_packet(player, Packet::PlayerInput(PlayerInputPacket::new(input)));
		let got = ctx.players.get(player).unwrap().input();
		assert!(got.forward && !got.backward && !got.sneak);
		let intent = ctx.rider_intent(player);
		assert!(intent.x.abs() < 1e-9 && (intent.z - 1.0).abs() < 1e-9, "yaw 0 looks to +z: {intent:?}");
		ctx.players.get_mut(player).unwrap().yaw = 90.0;
		let intent = ctx.rider_intent(player);
		assert!((intent.x + 1.0).abs() < 1e-9 && intent.z.abs() < 1e-9, "yaw 90 looks to -x: {intent:?}");
		input.set_left(true);
		ctx.handle_packet(player, Packet::PlayerInput(PlayerInputPacket::new(input)));
		let intent = ctx.rider_intent(player);
		assert!((intent.x * intent.x + intent.z * intent.z - 1.0).abs() < 1e-9, "a unit vector: {intent:?}");

		ctx.handle_packet(player, Packet::PaddleBoat(PaddleBoatPacket::new(true, false)));
		let got = ctx.players.get(player).unwrap().input();
		assert!(got.left_paddle && !got.right_paddle);
		assert!(got.forward, "the paddles keep the keys");
	}

	#[test]
	fn a_driven_vehicle_gets_no_physics_step() {
		let (mut ctx, player, [a, _, _], _rx) = setup(2);
		let entity_type = EntityType::from_name("horse").unwrap();
		let entity = Entity::new(entity_type, Vec3::new(2.5, -50.0, 2.5)).with_physics(crate::entity::physics::Physics::for_type(entity_type));
		let horse = ctx.spawn_entity(a, entity).unwrap();
		assert!(ctx.mount(horse, player));
		ctx.handle_packet(player, Packet::MoveVehicleServer(MoveVehicleServerPacket::new(2.5, -50.0, 3.5, 0.0, 0.0, false)));
		assert!(ctx.is_driven(horse));
		ctx.tick_physics();
		assert_eq!(ctx.entities.get(horse).unwrap().position().y, -50.0, "the rider holds it in the air");
		ctx.tick += 2;
		assert!(!ctx.is_driven(horse), "no Move Vehicle for two ticks");
		// The first step moves with the velocity (zero), then adds the gravity.
		ctx.tick_physics();
		ctx.tick_physics();
		assert!(ctx.entities.get(horse).unwrap().position().y < -50.0, "it falls again");
	}

	#[test]
	fn transfer_vehicle_keeps_the_passengers() {
		let (mut ctx, player, [a, b, end], mut rx) = setup(2);
		let horse = ctx.spawn_entity(a, Entity::new(EntityType::from_name("horse").unwrap(), Vec3::new(2.5, -60.0, 2.5))).unwrap();
		let display = ctx.spawn_entity(a, Entity::new(EntityType::from_name("text_display").unwrap(), Vec3::new(2.5, -60.0, 2.5))).unwrap();
		assert!(ctx.mount(horse, player));
		assert!(ctx.mount(player, display), "a name tag on the rider");
		ctx.sync_entities();
		packets(&mut rx);

		ctx.transfer_vehicle(horse, b, Vec3::new(100.5, -60.0, 100.5));
		assert_eq!(ctx.entities.get(horse).unwrap().instance(), a, "the move waits for the queue");
		ctx.apply_commands();
		assert_eq!(ctx.entities.get(horse).unwrap().instance(), b);
		assert_eq!(ctx.entities.get(horse).unwrap().position(), Vec3::new(100.5, -60.0, 100.5));
		assert_eq!(ctx.players.get(player).unwrap().instance(), b);
		assert_eq!(ctx.entities.get(display).unwrap().instance(), b);
		assert_eq!(ctx.players.get(player).unwrap().vehicle(), Some(horse.into()));
		assert_eq!(ctx.entities.get(horse).unwrap().passengers(), &[player.into()]);
		assert_eq!(ctx.entities.get(display).unwrap().vehicle(), Some(player.into()));

		// The same dimension type: the client keeps its level and the horse, and gets the new
		// position and the passengers.
		let horse_id = ctx.entities.get(horse).unwrap().network_id();
		let me = ctx.players.get(player).unwrap().entity_id();
		let rides = |sent: &[Packet]| {
			let mine = |p: &Packet| matches!(p, Packet::SetPassengers(s) if s.entity_id.0 == horse_id && s.passengers.slice().iter().any(|v| v.0 == me));
			count(sent, mine)
		};
		crate::game::tests::ready(&mut ctx, player, &mut rx);
		ctx.move_passengers();
		ctx.send_chunks();
		ctx.sync_entities();
		let sent = packets(&mut rx);
		assert_eq!(count(&sent, |p| matches!(p, Packet::EntityPositionSync(s) if s.entity_id.0 == horse_id)), 1);
		assert_eq!(rides(&sent), 1);

		// Another dimension type: the client makes a new level, so it gets the horse again with
		// itself on it.
		ctx.transfer_vehicle(horse, end, Vec3::new(0.5, -60.0, 0.5));
		ctx.apply_commands();
		assert_eq!(ctx.players.get(player).unwrap().instance(), end);
		crate::game::tests::ready(&mut ctx, player, &mut rx);
		ctx.move_passengers();
		ctx.send_chunks();
		ctx.sync_entities();
		let sent = packets(&mut rx);
		assert_eq!(count(&sent, |p| matches!(p, Packet::SpawnEntity(s) if s.entity_id.0 == horse_id)), 1);
		assert_eq!(rides(&sent), 1);
		assert_eq!(ctx.entities.get(horse).unwrap().passengers(), &[player.into()]);

		// A missing instance does nothing.
		ctx.transfer_vehicle(horse, crate::instance::InstanceId::default(), Vec3::new(0.0, 0.0, 0.0));
		ctx.apply_commands();
		assert_eq!(ctx.entities.get(horse).unwrap().instance(), end);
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
