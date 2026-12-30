//! Block break and block place by players, neighbor updates, and the block and chunk sync pass.
//!
//! The client predicts each block change and sends a sequence number with it. The server
//! acknowledges the highest sequence at the end of the tick, after the block updates. Then the
//! client keeps the server state of each predicted block: the new block if the server changed it,
//! or the old block if a listener cancelled the change.

use crate::event::{BlockAttack, BlockBreak, BlockBreakByUpdate, BlockPlace, BlockUse, Event, NeighborUpdate, PlayerInteractBlock, PlayerPickBlock};
use crate::game::GameContext;
use crate::instance::InstanceId;
use crate::instance::block::{ALL_FACES, BlockPos, block_for_item, block_name, is_air, opposite};
use crate::instance::chunk::ChunkPos;
use crate::instance::light::Lighting;
use crate::instance::placement::{PlacementState, UpdateState, UseState};
use crate::player::gamemode::GameMode;
use crate::player::{Hand, Player, PlayerId, Vec3};
use sandstone::protocol::game::world::block_physics::collision_shape;
use sandstone::protocol::game::world::block_states::AIR;
use sandstone::protocol::packets::packet_parts::block::BlockFace;
use sandstone::protocol::packets::packet_parts::player::PlayerActionStatus;
use sandstone::protocol::packets::{AcknowledgeBlockChangePacket, BlockUpdatePacket, Packet, UseItemOnPacket};
use sandstone::protocol_types::datatypes::game_types::Position;
use sandstone::protocol_types::datatypes::var_types::VarInt;
use std::collections::{HashSet, VecDeque};

/// The vanilla `block_interaction_range` attribute: 4.5 blocks, and 5 in creative mode.
const SURVIVAL_RANGE: f64 = 4.5;
const CREATIVE_RANGE: f64 = 5.0;
/// Vanilla allows one more block, for the delay between the client and the server.
const RANGE_BUFFER: f64 = 1.0;
/// The most blocks that one change can change with placement rules.
const MAX_NEIGHBOR_UPDATES: usize = 512;
/// The player hitbox, for the check that a new block is not in a player.
const PLAYER_HALF_WIDTH: f64 = 0.3;
const PLAYER_HEIGHT: f64 = 1.8;

/// True if the block is near enough to the eyes of the player (the vanilla check).
fn within_reach(player: &Player, pos: BlockPos) -> bool {
	fn axis(eye: f64, min: i32) -> f64 {
		let min = min as f64;
		if eye < min {
			min - eye
		} else if eye > min + 1.0 {
			eye - min - 1.0
		} else {
			0.0
		}
	}
	let eye = player.eye_position();
	let range = if player.game_mode == GameMode::Creative {
		CREATIVE_RANGE
	} else {
		SURVIVAL_RANGE
	} + RANGE_BUFFER;
	let (dx, dy, dz) = (axis(eye.x, pos.x), axis(eye.y, pos.y), axis(eye.z, pos.z));
	dx * dx + dy * dy + dz * dz < range * range
}

/// True if the player hitbox is in a collision box of `state` at `pos`. A block with no collision
/// (a torch, a flower) is never in a player. A state that sandstone does not know is a full block.
///
/// For blocks whose shape changes with the position or the entity (scaffolding, powder snow),
/// this uses the default shape of sandstone.
fn in_block(position: Vec3, pos: BlockPos, state: i32) -> bool {
	const FULL: &[[f64; 6]] = &[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
	let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
	collision_shape(state).unwrap_or(FULL).iter().any(|[min_x, min_y, min_z, max_x, max_y, max_z]| {
		position.x - PLAYER_HALF_WIDTH < x + max_x
			&& position.x + PLAYER_HALF_WIDTH > x + min_x
			&& position.y < y + max_y
			&& position.y + PLAYER_HEIGHT > y + min_y
			&& position.z - PLAYER_HALF_WIDTH < z + max_z
			&& position.z + PLAYER_HALF_WIDTH > z + min_z
	})
}

/// True if a new block can go in place of `state`: air, water and lava.
fn can_replace(state: i32) -> bool {
	is_air(state) || matches!(block_name(state), Some("minecraft:water" | "minecraft:lava"))
}

impl GameContext {
	pub(crate) fn handle_player_action(&mut self, id: PlayerId, status: PlayerActionStatus, location: Position, sequence: i32) {
		let pos = BlockPos::from_position(&location);
		let Some(player) = self.players.get(id) else { return };
		let state = self.instances.get(player.instance).and_then(|i| i.get_block(pos));
		let may_dig = state.is_some_and(|s| self.may_dig(player, pos, s));
		let creative = player.game_mode == GameMode::Creative;
		let breaks = match status {
			// A creative mode player breaks a block at once. A survival mode player breaks a block
			// at once if one tick of digging breaks it (flowers, or Efficiency with Haste), and the
			// client sends only StartedDigging.
			PlayerActionStatus::StartedDigging => creative || (may_dig && self.player_destroy_progress(id, pos) >= 1.0),
			// The dig must have taken the time that the hardness and the tool give (see `dig`).
			PlayerActionStatus::FinishedDigging => may_dig && self.finish_dig(id, pos),
			PlayerActionStatus::CancelledDigging | PlayerActionStatus::ChangeDiggingDirection => false,
			// Drop and swap are not block changes and have no sequence.
			PlayerActionStatus::DropItem => return self.handle_drop_key(id, false),
			PlayerActionStatus::DropItemStack => return self.handle_drop_key(id, true),
			PlayerActionStatus::SwapItemInHand => return self.handle_swap_hands(id),
			PlayerActionStatus::ShootArrowOrFinishEating => return self.release_item(id),
			PlayerActionStatus::Stab => return,
		};
		let Some(player) = self.players.get_mut(id) else { return };
		player.ack_block_change(sequence);
		match status {
			PlayerActionStatus::StartedDigging => self.player_attack_block(id, pos, breaks),
			// A finish that is too early keeps the dig: the block breaks when the dig is done.
			PlayerActionStatus::FinishedDigging if !breaks => {}
			PlayerActionStatus::CancelledDigging | PlayerActionStatus::FinishedDigging => self.end_dig(id),
			_ => {}
		}
		if breaks {
			self.end_dig(id);
			self.player_break_block(id, pos);
		}
	}

	/// True if the player may dig the block in survival mode: a survival mode player digs all
	/// blocks, and an adventure mode player only the blocks that the `can_break` component of
	/// the held item allows.
	fn may_dig(&self, player: &Player, pos: BlockPos, state: i32) -> bool {
		match player.game_mode {
			GameMode::Survival => true,
			GameMode::Adventure => {
				let block_entity = self.instances.get(player.instance).and_then(|i| i.block_entity(pos)).map(|b| &b.data);
				crate::item::adventure::can_break(player.item_in_hand(Hand::Main), state, block_entity)
			}
			_ => false,
		}
	}

	/// The block of a delayed dig is done: break it.
	pub(crate) fn break_dug_block(&mut self, id: PlayerId, pos: BlockPos) {
		self.player_break_block(id, pos);
	}

	/// The start of a dig: fire `BlockAttack` (not in creative mode), and start the crack that
	/// the other players see if the block does not break at once.
	fn player_attack_block(&mut self, id: PlayerId, pos: BlockPos, breaks: bool) {
		let Some(player) = self.players.get(id) else { return };
		if !matches!(player.game_mode, GameMode::Survival | GameMode::Adventure) || !within_reach(player, pos) || !player.chunks.has(ChunkPos::of_block(pos.x, pos.z)) {
			return;
		}
		let instance = player.instance;
		let Some(block) = self.instances.get(instance).and_then(|i| i.get_block(pos)).filter(|b| !is_air(*b)) else { return };
		let survival = self.may_dig(player, pos, block);
		self.fire(&mut BlockAttack {
			player: id,
			instance,
			position: pos,
			block,
		});
		// A listener can change the block (a note block does not, but other blocks can).
		let block = self.instances.get(instance).and_then(|i| i.get_block(pos));
		if survival && !breaks && let Some(block) = block.filter(|b| !is_air(*b)) {
			self.start_dig(id, pos, block);
		}
	}

	fn player_break_block(&mut self, id: PlayerId, pos: BlockPos) {
		let Some(player) = self.players.get(id) else { return };
		let instance_id = player.instance;
		let Some(block) = self.instances.get(instance_id).and_then(|i| i.get_block(pos)) else { return };
		let outside_border = self.instances.get(instance_id).is_some_and(|i| !i.world_border().contains_block(pos));
		if is_air(block) || outside_border || !within_reach(player, pos) || !player.chunks.has(ChunkPos::of_block(pos.x, pos.z)) {
			self.resend_blocks(id, &[pos]);
			return;
		}

		let mut event = BlockBreak::new(id, instance_id, pos, block);
		self.fire(&mut event);
		if event.is_cancelled() {
			self.resend_blocks(id, &[pos]);
			return;
		}
		if let Some(instance) = self.instances.get_mut(instance_id) {
			instance.set_block(pos, AIR);
			self.update_neighbors_from(instance_id, pos, Some(id));
		}
	}

	/// Fire `PlayerPickBlock` if the block is loaded and in reach. Spectators do not pick blocks.
	pub(crate) fn handle_pick_block(&mut self, id: PlayerId, location: Position, include_data: bool) {
		let Some(player) = self.players.get(id) else { return };
		if player.game_mode == GameMode::Spectator {
			return;
		}
		let pos = BlockPos::from_position(&location);
		if !within_reach(player, pos) {
			return;
		}
		let instance = player.instance;
		let Some(block) = self.instances.get(instance).and_then(|i| i.get_block(pos)) else { return };
		self.fire(&mut PlayerPickBlock::new(id, instance, pos, block, include_data));
	}

	pub(crate) fn handle_use_item_on(&mut self, id: PlayerId, p: UseItemOnPacket) {
		let Some(player) = self.players.get_mut(id) else { return };
		player.ack_block_change(p.sequence.0);
		if player.game_mode == GameMode::Spectator {
			return;
		}
		let hand = super::inventory::to_hand(p.hand);
		let against = BlockPos::from_position(&p.location);
		let target = against.relative(p.face);
		let cursor = Vec3::new(p.cursor_position_x as f64, p.cursor_position_y as f64, p.cursor_position_z as f64);
		// Vanilla `mayInteract`: no use of a block outside the world border.
		if let Some(player) = self.players.get_mut(id)
			&& self.instances.get(player.instance).is_some_and(|i| !i.world_border().contains_block(against))
		{
			let slot = player.hand_slot(hand);
			player.resync_slot(slot);
			self.resend_blocks(id, &[against, target]);
			return;
		}
		if self.events.has_listeners::<PlayerInteractBlock>()
			&& let Some(player) = self.players.get(id)
			&& let Some(block) = self.instances.get(player.instance).and_then(|i| i.get_block(against))
			&& within_reach(player, against)
		{
			let mut event = PlayerInteractBlock::new(id, player.instance, against, p.face, cursor, hand, block, player.item_in_hand(hand).cloned());
			self.fire(&mut event);
			if event.is_cancelled() {
				self.resend_blocks(id, &[against, target]);
				if let Some(player) = self.players.get_mut(id) {
					let slot = player.hand_slot(hand);
					player.resync_slot(slot);
				}
				return;
			}
		}
		if self.player_use_block(id, hand, against, p.face, cursor) {
			return;
		}
		let mut resend = vec![against, target];
		if !self.player_place_block(id, hand, against, p.face, cursor, &mut resend) {
			self.resend_blocks(id, &resend);
			// The client may have used an item for a block that it predicted.
			if let Some(player) = self.players.get_mut(id) {
				let slot = player.hand_slot(hand);
				player.resync_slot(slot);
			}
		}
	}

	/// Run the `block_use` of the rule of the clicked block. Returns true if the block used the
	/// click, so the item in the hand is not placed.
	fn player_use_block(&mut self, id: PlayerId, hand: Hand, pos: BlockPos, face: BlockFace, cursor: Vec3) -> bool {
		let Some(player) = self.players.get(id) else { return false };
		// Like vanilla: a sneaking player with an item in a hand uses the item, not the block.
		if player.is_sneaking() && (player.item_in_hand(Hand::Main).is_some() || player.item_in_hand(Hand::Off).is_some()) {
			return false;
		}
		let instance_id = player.instance;
		let Some(instance) = self.instances.get(instance_id) else { return false };
		let Some(block) = instance.get_block(pos) else { return false };
		let Some(rule) = self.placement_rules.get(block) else { return false };
		if !within_reach(player, pos) {
			return false;
		}
		let state = UseState {
			instance,
			position: pos,
			block,
			face,
			cursor,
			hand,
			player_position: player.position,
			yaw: player.yaw,
			pitch: player.pitch,
		};
		let Some(new) = rule.block_use(&state) else { return false };

		let mut event = BlockUse::new(id, instance_id, pos, face, cursor, hand, block, new);
		self.fire(&mut event);
		if event.is_cancelled() {
			// The client can show the change first, for example a door that opens. A door has
			// two blocks.
			self.resend_blocks(id, &[pos, pos.offset(0, 1, 0), pos.offset(0, -1, 0)]);
			return true;
		}
		if event.new_block != block
			&& let Some(instance) = self.instances.get_mut(instance_id)
			&& instance.set_block(pos, event.new_block)
		{
			self.update_neighbors_from(instance_id, pos, Some(id));
		}
		true
	}

	/// Returns false if no block was placed. Adds the positions that the client can have changed
	/// to `resend`.
	fn player_place_block(&mut self, id: PlayerId, hand: Hand, against: BlockPos, face: BlockFace, cursor: Vec3, resend: &mut Vec<BlockPos>) -> bool {
		let Some(player) = self.players.get(id) else { return false };
		let instance_id = player.instance;
		let Some(instance) = self.instances.get(instance_id) else { return false };
		// Adventure mode places only on the blocks that the `can_place_on` component allows.
		if player.game_mode == GameMode::Adventure {
			let clicked = instance.get_block(against);
			let block_entity = instance.block_entity(against).map(|b| &b.data);
			if !clicked.is_some_and(|c| crate::item::adventure::can_place_on(player.item_in_hand(hand), c, block_entity)) {
				return false;
			}
		}
		let Some(item) = player.item_in_hand(hand) else { return false };
		let Some(mut block) = block_for_item(item.item()) else { return false };
		let item = item.clone();
		let state_at = |position: BlockPos, replace_clicked: bool| PlacementState {
			instance,
			position,
			block,
			face,
			cursor,
			replace_clicked,
			player_position: player.position,
			yaw: player.yaw,
			pitch: player.pitch,
			sneaking: player.is_sneaking(),
		};
		let rule_replaces = |position: BlockPos, replace_clicked: bool| {
			instance
				.get_block(position)
				.and_then(|existing| self.placement_rules.get(existing))
				.is_some_and(|rule| rule.can_be_replaced(&state_at(position, replace_clicked)))
		};
		// Like vanilla `BlockPlaceContext`: the new block goes in place of the clicked block if
		// the clicked block lets it (a slab that becomes a double slab), else next to the face.
		let replace_clicked = rule_replaces(against, true);
		let target = if replace_clicked {
			against
		} else {
			against.relative(face)
		};
		if !within_reach(player, against) || !player.chunks.has(ChunkPos::of_block(target.x, target.z)) || !instance.world_border().contains_block(target) {
			return false;
		}
		if !replace_clicked && !instance.get_block(target).is_some_and(can_replace) && !rule_replaces(target, false) {
			return false;
		}
		let mut other_parts = Vec::new();
		if let Some(rule) = self.placement_rules.get(block) {
			let state = state_at(target, replace_clicked);
			match rule.block_place(&state) {
				Some(new) => block = new,
				None => return false,
			}
			other_parts = rule.other_parts(&state, block);
		}
		resend.extend(other_parts.iter().map(|(pos, _)| *pos));
		let parts_fit = other_parts
			.iter()
			.all(|(pos, _)| *pos != target && player.chunks.has(ChunkPos::of_block(pos.x, pos.z)) && instance.get_block(*pos).is_some_and(can_replace));
		if !parts_fit {
			return false;
		}
		// After the placement rule, because the rule can change the shape (for example a top slab).
		let blocks = || std::iter::once((target, block)).chain(other_parts.iter().copied());
		if self
			.players
			.in_instance(instance_id)
			.any(|p| p.game_mode != GameMode::Spectator && blocks().any(|(pos, state)| in_block(p.position, pos, state)))
		{
			return false;
		}

		let mut event = BlockPlace::new(id, instance_id, target, against, face, cursor, hand, item, block, other_parts);
		self.fire(&mut event);
		if event.is_cancelled() {
			resend.extend(event.other_parts.iter().map(|(pos, _)| *pos));
			return false;
		}
		let Some(instance) = self.instances.get_mut(instance_id) else { return false };
		if !instance.set_block(target, event.block) {
			return false;
		}
		// Set all parts before the neighbor updates, so that each part sees the others.
		let placed: Vec<BlockPos> = event.other_parts.iter().filter(|(pos, state)| instance.set_block(*pos, *state)).map(|(pos, _)| *pos).collect();
		self.update_neighbors_from(instance_id, target, Some(id));
		for pos in placed {
			self.update_neighbors_from(instance_id, pos, Some(id));
		}
		self.use_one_item(id, hand);
		true
	}

	/// Run the placement rules of the six blocks next to `pos`, after `pos` changed. A block that
	/// changes also updates its own neighbors, up to 512 changes in total. Call this after
	/// `Instance::set_block` if the blocks near it have placement rules or fluids.
	///
	/// Each changed block fires `NeighborUpdate`, and a block that a rule changes to air fires
	/// `BlockBreakByUpdate`.
	pub fn update_neighbors(&mut self, instance: InstanceId, pos: BlockPos) {
		self.update_neighbors_from(instance, pos, None);
	}

	/// `update_neighbors` after the action of a player: `BlockBreakByUpdate` gets the player as
	/// its cause.
	pub fn update_neighbors_from(&mut self, instance_id: InstanceId, pos: BlockPos, cause: Option<PlayerId>) {
		let Some(instance) = self.instances.get_mut(instance_id) else { return };
		let mut broken = Vec::new();
		let mut changed = vec![pos];
		let mut queue = VecDeque::new();
		if !self.placement_rules.is_empty() {
			queue.push_back(pos);
		}
		let mut budget = MAX_NEIGHBOR_UPDATES;
		while let Some(pos) = queue.pop_front() {
			for face in ALL_FACES {
				let neighbor = pos.relative(face);
				let Some(state) = instance.get_block(neighbor) else { continue };
				let Some(rule) = self.placement_rules.get(state) else { continue };
				let new = rule.block_update(&UpdateState {
					instance,
					position: neighbor,
					block: state,
					from_face: opposite(face),
				});
				if new != state && budget > 0 && instance.set_block(neighbor, new) {
					budget -= 1;
					queue.push_back(neighbor);
					changed.push(neighbor);
					if is_air(new) && !is_air(state) {
						broken.push((neighbor, state));
					}
				}
			}
		}
		for position in changed {
			self.fire(&mut NeighborUpdate {
				instance: instance_id,
				position,
				cause,
			});
		}
		for (position, block) in broken {
			self.fire(&mut BlockBreakByUpdate {
				instance: instance_id,
				position,
				block,
				cause,
				drop_items: true,
			});
		}
	}

	/// Send the server state of some blocks to one player, after a change that the server did not
	/// do.
	fn resend_blocks(&self, id: PlayerId, positions: &[BlockPos]) {
		let Some(player) = self.players.get(id) else { return };
		let Some(instance) = self.instances.get(player.instance) else { return };
		for pos in positions {
			if let Some(state) = instance.get_block(*pos) {
				player.connection.send(Packet::BlockUpdate(BlockUpdatePacket::new(pos.to_position(), VarInt(state))));
			}
		}
	}

	/// The end of the tick: send the block changes to the players that have the chunks, then
	/// the light changes, then the block change acknowledgements.
	pub(crate) fn sync_blocks(&mut self) {
		for (instance_id, instance) in self.instances.iter_mut() {
			let blocks = instance.take_block_changes();
			let light = instance.take_light_updates();
			let packets = blocks.into_iter().flat_map(|(pos, packets)| packets.into_iter().map(move |p| (pos, p)));
			for (pos, packet) in packets.chain(light) {
				for player in self.players.values().filter(|p| p.instance == instance_id && p.chunks.has(pos)) {
					player.connection.send(packet.clone());
				}
			}
		}
		for (_, player) in self.players.iter_mut() {
			if let Some(sequence) = player.block_ack.take() {
				player.connection.send(Packet::AcknowledgeBlockChange(AcknowledgeBlockChangePacket::new(VarInt(sequence))));
			}
		}
	}

	/// Unload the chunks that no player has or waits for. An instance that can save gives its
	/// changed chunks to a save first.
	///
	/// With calculated light, the neighbors of these chunks also stay: the light of a chunk
	/// packet needs them (see `instance::stream`).
	pub(crate) fn unload_unused_chunks(&mut self) {
		self.restore_chunk_entities();
		self.spawn_generated_entities();
		let mut batches = Vec::new();
		let mut entities = self.entities_by_chunk();
		let mut evictions = Vec::new();
		let pregen = self.pregen.as_ref().map(super::pregen::Pregen::kept_chunks);
		for (instance_id, instance) in self.instances.iter() {
			let mut keep: HashSet<ChunkPos> = self.players.values().filter(|p| p.instance == instance_id).flat_map(|p| p.chunks.wanted()).collect();
			if instance.lighting() == Lighting::Calculated {
				let wanted: Vec<ChunkPos> = keep.iter().copied().collect();
				for pos in wanted {
					keep.extend(instance.packet_chunks(pos));
				}
			}
			if let Some((id, positions)) = pregen
				&& id == instance_id
			{
				keep.extend(positions.iter().copied());
			}
			evictions.push((instance_id, instance.unused_chunks(&keep)));
		}
		for (id, positions) in evictions {
			// The chunks keep their ticks. A chunk that cannot save loses them, with its changes.
			self.snapshot_block_ticks(id, &positions);
			self.forget_block_ticks(id, &positions);
			for &pos in &positions {
				let ids = entities.remove(&(id, pos)).unwrap_or_default();
				self.hibernate_chunk_entities(id, pos, &ids);
			}
			if let Some(batch) = self.instances.get_mut(id).and_then(|instance| instance.unload_chunks(positions)) {
				batches.push((id, batch));
			}
		}
		for ((id, pos), ids) in entities {
			if self.instances.get(id).is_some_and(|instance| !instance.is_chunk_loaded(pos)) {
				self.hibernate_chunk_entities(id, pos, &ids);
			}
		}
		for (instance_id, batch) in batches {
			self.save_unloaded(instance_id, batch);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::event::Cancellable;
	use crate::game::join;
	use crate::game::tests::{count, packets, ready, setup, walk};
	use crate::instance::block::{default_state, item_by_name, property, with_property};
	use crate::instance::placement::BlockPlacementRule;
	use crate::network::login::GameProfile;
	use crate::network::{ConnectionHandle, ConnectionId, Outbound};
	use crate::player::PlayerSpawn;
	use sandstone::protocol::game::player::inventory::slotdata::SlotData;
	use sandstone::protocol::game::world::block_states::{BEDROCK, DIRT, SHORT_GRASS, STONE};
	use sandstone::protocol::packets::packet_parts::player::UseItemHand;
	use sandstone::protocol::packets::{ChunkBatchReceivedPacket, PlayerActionPacket, SetCreativeModeSlotPacket, SetHeldItemServerPacket};
	use tokio::sync::mpsc;

	/// Add a second player at the same place as the first.
	fn add_player(ctx: &mut GameContext, instance: InstanceId) -> mpsc::UnboundedReceiver<Outbound> {
		let (tx, rx) = mpsc::unbounded_channel();
		let profile = GameProfile {
			name: "Other".into(),
			uuid: uuid::Uuid::from_u128(2),
			properties: vec![],
		};
		let spawn = PlayerSpawn {
			instance,
			position: Vec3::new(0.5, -60.0, 0.5),
			yaw: 0.0,
			pitch: 0.0,
			game_mode: GameMode::Creative,
			previous_game_mode: None,
			permission_level: 0,
			last_death: None,
		};
		join::place_new_player(ctx, ConnectionHandle::new(ConnectionId(1), tx), profile, spawn).unwrap();
		rx
	}

	fn dig(ctx: &mut GameContext, player: PlayerId, status: PlayerActionStatus, pos: BlockPos, sequence: i32) {
		ctx.handle_packet(player, Packet::PlayerAction(PlayerActionPacket::new(status, pos.to_position(), BlockFace::Top, VarInt(sequence))));
	}

	fn hold(ctx: &mut GameContext, player: PlayerId, item: &str) {
		let item = SlotData {
			item_count: VarInt(1),
			item_id: Some(VarInt(item_by_name(item).unwrap())),
			components_to_add: vec![],
			components_to_remove: vec![],
		};
		ctx.handle_packet(player, Packet::SetCreativeModeSlot(SetCreativeModeSlotPacket::new(38, item.into())));
		ctx.handle_packet(player, Packet::SetHeldItemServer(SetHeldItemServerPacket::new(2)));
	}

	fn click(ctx: &mut GameContext, player: PlayerId, against: BlockPos, face: BlockFace, sequence: i32) {
		ctx.handle_packet(
			player,
			Packet::UseItemOn(UseItemOnPacket::new(UseItemHand::MainHand, against.to_position(), face, 0.5, 1.0, 0.5, false, false, VarInt(sequence))),
		);
	}

	fn block_updates(sent: &[Packet]) -> Vec<(BlockPos, i32)> {
		sent.iter()
			.filter_map(|p| match p {
				Packet::BlockUpdate(p) => Some((BlockPos::from_position(&p.location), p.block_id.0)),
				_ => None,
			})
			.collect()
	}

	fn ack(sent: &[Packet]) -> Option<i32> {
		sent.iter().find_map(|p| match p {
			Packet::AcknowledgeBlockChange(p) => Some(p.sequence_id.0),
			_ => None,
		})
	}

	#[test]
	fn moving_to_a_new_chunk_moves_the_view_at_the_client_speed() {
		let (mut ctx, player, _, mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		walk(&mut ctx, player, 16.5, 0.5);
		ctx.send_chunks();

		let sent = packets(&mut rx);
		assert!(matches!(sent[0], Packet::SetCenterChunk(_)));
		assert_eq!(count(&sent, |p| matches!(p, Packet::UnloadChunk(_))), 3);
		assert_eq!(count(&sent, |p| matches!(p, Packet::ChunkDataUpdateLight(_))), 0, "the join batch has no answer yet");
		assert_eq!(ctx.players.get(player).unwrap().chunks.pending_count(), 3);

		ctx.handle_packet(player, Packet::ChunkBatchReceived(ChunkBatchReceivedPacket::new(2.0)));
		ctx.send_chunks();
		let sent = packets(&mut rx);
		assert!(matches!(sent[0], Packet::ChunkBatchStart(_)));
		assert_eq!(count(&sent, |p| matches!(p, Packet::ChunkDataUpdateLight(_))), 2, "the client asked for 2 chunks each tick");
		assert!(matches!(sent.last(), Some(Packet::ChunkBatchFinished(p)) if p.size.0 == 2));

		// After the first answer, up to 10 batches can wait for an answer.
		ctx.send_chunks();
		let sent = packets(&mut rx);
		assert_eq!(count(&sent, |p| matches!(p, Packet::ChunkDataUpdateLight(_))), 1);
		assert_eq!(ctx.players.get(player).unwrap().chunks.pending_count(), 0);
	}

	#[test]
	fn unused_chunks_unload_and_changed_chunks_stay() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		// The 9 chunks of the view, and their neighbors for the light.
		assert_eq!(ctx.instances.get(a).unwrap().loaded_chunk_count(), 25);
		ctx.instances.get_mut(a).unwrap().set_block(BlockPos::new(-16, -60, 0), STONE);
		walk(&mut ctx, player, 40.5, 0.5);
		ctx.send_chunks();
		ctx.unload_unused_chunks();
		let instance = ctx.instances.get(a).unwrap();
		// The new view is x = 1 to 3. Its chunks and their neighbors (for the light) stay, x = 0
		// to 4.
		assert_eq!(instance.loaded_chunk_count(), 26, "the other old chunks unload");
		assert!(instance.is_chunk_loaded(ChunkPos::new(-1, 0)), "the changed chunk stays");
		assert!(!instance.is_chunk_loaded(ChunkPos::new(-1, 1)), "an old chunk with no change unloads");
		assert!(instance.is_chunk_loaded(ChunkPos::new(4, 2)), "a neighbor of the new view stays");
	}

	fn destroy_stages(sent: &[Packet]) -> Vec<i8> {
		sent.iter()
			.filter_map(|p| match p {
				Packet::SetBlockDestroyStage(s) => Some(s.destroy_stage),
				_ => None,
			})
			.collect()
	}

	#[test]
	fn other_players_see_the_crack_of_a_survival_dig() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		let mut other_rx = add_player(&mut ctx, a);
		ready(&mut ctx, player, &mut rx);
		let digger = ctx.players.get_mut(player).unwrap();
		digger.game_mode = GameMode::Survival;
		digger.on_ground = true;
		let attacks = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
		let seen = attacks.clone();
		ctx.events.listen::<BlockAttack>().handle(move |_, _| {
			seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
		});
		let pos = BlockPos::new(0, -61, 0);
		// Dirt by hand: 1 / 0.5 / 30 = 1/15 of the block each tick.
		ctx.instances.get_mut(a).unwrap().set_block(pos, DIRT);
		packets(&mut other_rx);
		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, pos, 1);
		assert_eq!(attacks.load(std::sync::atomic::Ordering::Relaxed), 1, "a survival dig hits the block");
		let mut stages = Vec::new();
		for _ in 0..6 {
			ctx.tick += 1;
			ctx.tick_digs();
			stages.extend(destroy_stages(&packets(&mut other_rx)));
		}
		assert!(stages.len() >= 3, "the crack grows: {stages:?}");
		assert!(stages.windows(2).all(|w| w[0] < w[1]), "a stage is sent only when it changes: {stages:?}");
		assert!(stages.iter().all(|s| (0..=9).contains(s)));
		assert!(destroy_stages(&packets(&mut rx)).is_empty(), "the digger shows its own crack");
		dig(&mut ctx, player, PlayerActionStatus::CancelledDigging, pos, 2);
		assert_eq!(destroy_stages(&packets(&mut other_rx)), [-1], "a cancelled dig removes the crack");
		ctx.tick += 1;
		ctx.tick_digs();
		assert!(destroy_stages(&packets(&mut other_rx)).is_empty());
	}

	#[test]
	fn creative_break_changes_the_block_for_all_viewers() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		let mut other_rx = add_player(&mut ctx, a);
		ready(&mut ctx, player, &mut rx);
		packets(&mut other_rx);

		let pos = BlockPos::new(0, -61, 0);
		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, pos, 5);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(AIR));
		ctx.sync_blocks();

		let sent = packets(&mut rx);
		assert_eq!(block_updates(&sent), [(pos, AIR)]);
		assert_eq!(ack(&sent), Some(5));
		let update = sent.iter().position(|p| matches!(p, Packet::BlockUpdate(_)));
		let acknowledge = sent.iter().position(|p| matches!(p, Packet::AcknowledgeBlockChange(_)));
		assert!(update < acknowledge, "the update comes before the acknowledgement");
		let sent = packets(&mut other_rx);
		assert_eq!(block_updates(&sent), [(pos, AIR)]);
		assert_eq!(ack(&sent), None);
	}

	#[test]
	fn viewers_get_the_light_after_the_block() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		let pos = BlockPos::new(2, -60, 2);
		ctx.instances.get_mut(a).unwrap().set_block(pos, default_state("torch").unwrap());
		ctx.sync_blocks();

		let sent = packets(&mut rx);
		let update = sent.iter().position(|p| matches!(p, Packet::BlockUpdate(_))).expect("the block");
		let light = sent
			.iter()
			.position(|p| matches!(p, Packet::UpdateLight(p) if p.x_chunk.0 == 0 && p.y_chunk.0 == 0))
			.expect("the light of the chunk");
		assert!(update < light, "the client gets the block before its light");
		assert_eq!(ctx.instances.get(a).unwrap().block_light(pos), Some(14));
		ctx.sync_blocks();
		assert_eq!(count(&packets(&mut rx), |p| matches!(p, Packet::UpdateLight(_))), 0, "the light is sent one time");
	}

	#[test]
	fn cancelled_break_sends_the_block_again() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		let mut other_rx = add_player(&mut ctx, a);
		ready(&mut ctx, player, &mut rx);
		packets(&mut other_rx);
		ctx.events.on(|_, e: &mut BlockBreak| e.cancel());

		let pos = BlockPos::new(0, -61, 0);
		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, pos, 7);
		ctx.sync_blocks();
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(STONE));
		let sent = packets(&mut rx);
		assert_eq!(block_updates(&sent), [(pos, STONE)]);
		assert_eq!(ack(&sent), Some(7));
		assert!(packets(&mut other_rx).is_empty());
	}

	#[test]
	fn survival_breaks_at_the_end_of_the_dig_and_checks_the_reach() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		ctx.players.get_mut(player).unwrap().set_game_mode(GameMode::Survival);
		let pos = BlockPos::new(1, -61, 0);
		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, pos, 1);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(STONE));
		// Stone by hand needs 150 ticks on the ground (750 in the air).
		ctx.tick += 1000;
		dig(&mut ctx, player, PlayerActionStatus::FinishedDigging, pos, 2);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(AIR));

		let far = BlockPos::new(7, -61, 0);
		dig(&mut ctx, player, PlayerActionStatus::FinishedDigging, far, 3);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(far), Some(STONE), "too far");
		ctx.sync_blocks();
		assert_eq!(ack(&packets(&mut rx)), Some(3));
	}

	#[test]
	fn a_dig_that_finishes_too_early_breaks_the_block_when_it_is_done() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		ctx.players.get_mut(player).unwrap().set_game_mode(GameMode::Survival);
		let pos = BlockPos::new(1, -61, 0);
		// A finish with no started dig does nothing.
		dig(&mut ctx, player, PlayerActionStatus::FinishedDigging, pos, 1);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(STONE));
		ctx.tick_digs();
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(STONE));

		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, pos, 2);
		ctx.tick += 5;
		dig(&mut ctx, player, PlayerActionStatus::FinishedDigging, pos, 3);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(STONE), "the dig is too short");
		ctx.tick_digs();
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(STONE));
		ctx.tick += 1000;
		ctx.tick_digs();
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(AIR), "the delayed dig breaks the block");
	}

	#[test]
	fn a_fast_dig_speed_breaks_stone_at_once() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		let p = ctx.players.get_mut(player).unwrap();
		p.set_game_mode(GameMode::Survival);
		p.on_ground = true;
		let held = p.hand_slot(Hand::Main);
		p.inventory.set(held, crate::item::ItemStack::of("diamond_pickaxe").unwrap());
		// Efficiency V and Haste II: (8 + 26) * 1.4 / 1.5 / 30 > 1.
		p.dig_speed = crate::game::dig::DigSpeed {
			efficiency: 26.0,
			multiplier: 1.4,
			submerged: 0.2,
		};
		let pos = BlockPos::new(1, -61, 0);
		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, pos, 1);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(AIR));
	}

	#[test]
	fn adventure_mode_follows_can_break_and_can_place_on() {
		use crate::item::ItemStack;
		use sandstone::protocol::game::player::inventory::components::StructuredComponent;
		use sandstone::protocol::packets::packet_parts::block::BlockPredicate;
		use sandstone::protocol::serialization::serializer_types::{PrefixedArray, PrefixedOptional};
		use sandstone::protocol_types::datatypes::internal_types::IDSet;
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		let stone_set = || IDSet {
			typ: VarInt(2),
			tag_name: None,
			ids: Some(vec![VarInt(crate::instance::block::block_index(STONE).unwrap() as i32)]),
		};
		let predicate = || BlockPredicate {
			blocks: PrefixedOptional::new(Some(stone_set())),
			properties: PrefixedOptional::new(None),
			nbt: PrefixedOptional::new(None),
			components: Default::default(),
		};
		let p = ctx.players.get_mut(player).unwrap();
		p.set_game_mode(GameMode::Adventure);
		let held = p.hand_slot(Hand::Main);
		let pos = BlockPos::new(1, -61, 0);
		// No component: the dig does not break the block.
		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, pos, 1);
		ctx.tick += 1000;
		dig(&mut ctx, player, PlayerActionStatus::FinishedDigging, pos, 2);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(STONE));

		let tool = ItemStack::of("iron_pickaxe").unwrap().with_component(StructuredComponent::CanBreak(PrefixedArray::new(vec![predicate()])));
		ctx.players.get_mut(player).unwrap().inventory.set(held, tool);
		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, pos, 3);
		ctx.tick += 1000;
		dig(&mut ctx, player, PlayerActionStatus::FinishedDigging, pos, 4);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(pos), Some(AIR));

	}

	#[test]
	fn survival_breaks_grass_at_once_and_not_bedrock() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		ctx.players.get_mut(player).unwrap().set_game_mode(GameMode::Survival);
		let grass = BlockPos::new(1, -60, 0);
		let bedrock = BlockPos::new(1, -61, 0);
		let instance = ctx.instances.get_mut(a).unwrap();
		instance.set_block(grass, SHORT_GRASS);
		instance.set_block(bedrock, BEDROCK);

		// Hardness 0: the client sends only StartedDigging.
		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, grass, 1);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(grass), Some(AIR));

		// Hardness -1: a modified client can send FinishedDigging, but the block stays.
		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, bedrock, 2);
		dig(&mut ctx, player, PlayerActionStatus::FinishedDigging, bedrock, 3);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(bedrock), Some(BEDROCK));
	}

	#[test]
	fn a_block_with_no_collision_can_go_in_a_player() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		let feet = BlockPos::new(0, -60, 0);
		hold(&mut ctx, player, "minecraft:stone");
		click(&mut ctx, player, BlockPos::new(0, -61, 0), BlockFace::Top, 1);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(feet), Some(AIR), "stone has collision");

		hold(&mut ctx, player, "minecraft:torch");
		click(&mut ctx, player, BlockPos::new(0, -61, 0), BlockFace::Top, 2);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(feet), block_for_item(item_by_name("minecraft:torch").unwrap()));
	}

	#[test]
	fn players_change_no_blocks_outside_the_world_border() {
		use crate::instance::border::WorldBorder;
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		// The edges are X and Z -2 and 2: the blocks from X 2 are outside.
		ctx.instances.get_mut(a).unwrap().set_world_border(WorldBorder::with_center_and_size(0.0, 0.0, 4.0));
		let block = |ctx: &GameContext, pos: BlockPos| ctx.instances.get(a).unwrap().get_block(pos);

		let outside = BlockPos::new(2, -61, 0);
		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, outside, 1);
		assert_eq!(block(&ctx, outside), Some(STONE));
		ctx.sync_blocks();
		let sent = packets(&mut rx);
		assert_eq!(block_updates(&sent), [(outside, STONE)], "the client gets the block again");
		assert_eq!(ack(&sent), Some(1));

		hold(&mut ctx, player, "minecraft:stone");
		click(&mut ctx, player, outside, BlockFace::Top, 2);
		assert_eq!(block(&ctx, BlockPos::new(2, -60, 0)), Some(AIR), "the clicked block is outside");
		let inside = BlockPos::new(1, -60, 0);
		click(&mut ctx, player, BlockPos::new(1, -61, 0), BlockFace::Top, 3);
		assert_eq!(block(&ctx, inside), Some(STONE));
		click(&mut ctx, player, inside, BlockFace::East, 4);
		assert_eq!(block(&ctx, BlockPos::new(2, -60, 0)), Some(AIR), "the new block is outside");

		dig(&mut ctx, player, PlayerActionStatus::StartedDigging, inside, 5);
		assert_eq!(block(&ctx, inside), Some(AIR));
	}

	#[test]
	fn the_world_border_goes_to_the_client_after_a_change() {
		use crate::instance::border::WorldBorder;
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		let borders = |sent: Vec<Packet>| -> Vec<(f64, f64, i64, i32)> {
			sent.into_iter()
				.filter_map(|p| match p {
					Packet::InitializeWorldBorder(p) => Some((p.old_diameter, p.new_diameter, p.speed.0, p.warning_time.0)),
					_ => None,
				})
				.collect()
		};
		ctx.sync_world_border();
		assert_eq!(
			borders(packets(&mut rx)),
			[(crate::instance::border::MAX_SIZE, crate::instance::border::MAX_SIZE, 0, 300)],
			"the first border"
		);
		ctx.sync_world_border();
		assert!(borders(packets(&mut rx)).is_empty(), "no change");

		let mut border = WorldBorder::with_center_and_size(5.0, 5.0, 100.0);
		border.lerp_size_to(50.0, 10);
		ctx.instances.get_mut(a).unwrap().set_world_border(border);
		ctx.sync_world_border();
		// The border moved one tick before the sync.
		assert_eq!(borders(packets(&mut rx)), [(95.0, 50.0, 9, 300)]);
		for _ in 0..3 {
			ctx.sync_world_border();
		}
		assert!(borders(packets(&mut rx)).is_empty(), "the client moves the border itself");
		assert_eq!(ctx.instances.get(a).unwrap().world_border().size(), 80.0);
	}

	#[test]
	fn place_uses_the_item_in_the_hand() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		let against = BlockPos::new(2, -61, 0);
		let target = BlockPos::new(2, -60, 0);

		click(&mut ctx, player, against, BlockFace::Top, 1);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(target), Some(AIR), "the hand is empty");

		hold(&mut ctx, player, "minecraft:stone");
		click(&mut ctx, player, against, BlockFace::Top, 2);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(target), Some(STONE));
		ctx.sync_blocks();
		let sent = packets(&mut rx);
		assert!(block_updates(&sent).contains(&(target, STONE)));
		assert_eq!(ack(&sent), Some(2));

		hold(&mut ctx, player, "minecraft:dirt");
		click(&mut ctx, player, BlockPos::new(1, -60, 0), BlockFace::East, 3);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(target), Some(STONE));

		click(&mut ctx, player, BlockPos::new(0, -61, 0), BlockFace::Top, 4);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(BlockPos::new(0, -60, 0)), Some(AIR));
	}

	#[test]
	fn place_listener_changes_or_cancels_the_block() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		ctx.events.on(|_, e: &mut BlockPlace| {
			if e.position.x == 3 {
				e.cancel();
			} else {
				e.block = DIRT;
			}
		});
		hold(&mut ctx, player, "minecraft:stone");
		click(&mut ctx, player, BlockPos::new(2, -61, 0), BlockFace::Top, 1);
		click(&mut ctx, player, BlockPos::new(3, -61, 0), BlockFace::Top, 2);
		let instance = ctx.instances.get(a).unwrap();
		assert_eq!(instance.get_block(BlockPos::new(2, -60, 0)), Some(DIRT));
		assert_eq!(instance.get_block(BlockPos::new(3, -60, 0)), Some(AIR));
		let sent = packets(&mut rx);
		assert!(block_updates(&sent).contains(&(BlockPos::new(3, -60, 0), AIR)), "the cancelled block is sent again");
	}

	/// A log gets the axis of the clicked face.
	struct LogRule;

	impl BlockPlacementRule for LogRule {
		fn block_place(&self, state: &PlacementState) -> Option<i32> {
			let axis = match state.face {
				BlockFace::Top | BlockFace::Bottom => "y",
				BlockFace::North | BlockFace::South => "z",
				BlockFace::West | BlockFace::East => "x",
			};
			with_property(state.block, "axis", axis)
		}
	}

	/// Glass changes to dirt when a neighbor changes.
	struct GlassRule;

	impl BlockPlacementRule for GlassRule {
		fn block_update(&self, _state: &UpdateState) -> i32 {
			DIRT
		}
	}

	/// A two-block pillar: dirt with stone on top. Use turns the dirt to grass.
	struct PillarRule;

	impl BlockPlacementRule for PillarRule {
		fn other_parts(&self, state: &PlacementState, _block: i32) -> Vec<(BlockPos, i32)> {
			vec![(state.position.offset(0, 1, 0), STONE)]
		}

		fn block_use(&self, _state: &UseState) -> Option<i32> {
			default_state("grass_block")
		}
	}

	#[test]
	fn rules_place_other_parts_and_use_blocks() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		assert!(ctx.placement_rules.register("dirt", PillarRule));
		let base = BlockPos::new(2, -60, 0);
		ctx.instances.get_mut(a).unwrap().set_block(BlockPos::new(3, -59, 0), STONE);

		hold(&mut ctx, player, "dirt");
		click(&mut ctx, player, BlockPos::new(3, -61, 0), BlockFace::Top, 1);
		assert_eq!(ctx.instances.get(a).unwrap().get_block(BlockPos::new(3, -60, 0)), Some(AIR), "no space for the second part");
		ctx.sync_blocks();
		assert!(
			block_updates(&packets(&mut rx)).contains(&(BlockPos::new(3, -59, 0), STONE)),
			"the client gets the old block of each part"
		);

		let parts = std::sync::Arc::new(std::sync::Mutex::new(0));
		let seen = parts.clone();
		ctx.events.on(move |_, e: &mut BlockPlace| *seen.lock().unwrap() = e.other_parts.len());
		click(&mut ctx, player, BlockPos::new(2, -61, 0), BlockFace::Top, 2);
		let instance = ctx.instances.get(a).unwrap();
		assert_eq!(instance.get_block(base), Some(DIRT));
		assert_eq!(instance.get_block(base.offset(0, 1, 0)), Some(STONE));
		assert_eq!(*parts.lock().unwrap(), 1, "one event for both parts");

		// Use changes the block and places nothing, also with an item in the hand.
		click(&mut ctx, player, base, BlockFace::North, 3);
		let instance = ctx.instances.get(a).unwrap();
		assert_eq!(instance.get_block(base), default_state("grass_block"));
		assert_eq!(instance.get_block(base.relative(BlockFace::North)), Some(AIR));

		ctx.instances.get_mut(a).unwrap().set_block(base, DIRT);
		ctx.events.on(|_, e: &mut BlockUse| e.cancel());
		packets(&mut rx);
		click(&mut ctx, player, base, BlockFace::North, 4);
		ctx.sync_blocks();
		assert_eq!(ctx.instances.get(a).unwrap().get_block(base), Some(DIRT), "a cancelled use keeps the block");
		assert!(block_updates(&packets(&mut rx)).contains(&(base, DIRT)), "the client gets the block again");
	}

	#[test]
	fn placement_rules_change_the_new_block_and_its_neighbors() {
		let (mut ctx, player, [a, ..], mut rx) = setup(1);
		ready(&mut ctx, player, &mut rx);
		assert!(ctx.placement_rules.register("oak_log", LogRule));
		assert!(ctx.placement_rules.register("minecraft:glass", GlassRule));
		assert!(!ctx.placement_rules.register("not_a_block", GlassRule));
		let glass = BlockPos::new(2, -60, 1);
		ctx.instances.get_mut(a).unwrap().set_block(glass, default_state("glass").unwrap());

		hold(&mut ctx, player, "oak_log");
		click(&mut ctx, player, BlockPos::new(1, -60, 0), BlockFace::East, 1);
		let instance = ctx.instances.get(a).unwrap();
		let log = instance.get_block(BlockPos::new(2, -60, 0)).unwrap();
		assert_eq!(property(log, "axis"), Some("x"));
		assert_eq!(instance.get_block(glass), Some(DIRT));
	}
}
