//! Block actions and world events: the two ways that vanilla shows a block animation without a
//! block change.
//!
//! - A block action (vanilla `Level.blockEvent`) has an action ID and a parameter, for example
//!   the lid of a chest (action 1, the number of viewers) or the swing of a bell. Like vanilla,
//!   `GameContext::block_action` puts the action in a queue, and the game loop sends the queue at
//!   the end of the tick, after the block changes, to the players within 64 blocks. An action
//!   whose block changed to another block before the send is dropped. Two equal actions in one
//!   tick are sent once.
//! - A world event (vanilla `Level.levelEvent`) is a sound or particles, for example 1030 (anvil
//!   used). `GameContext::world_event` sends it at once to the players within 64 blocks.
//!
//! See <https://minecraft.wiki/w/Java_Edition_protocol/Block_actions> for the actions of each
//! block.

use crate::game::GameContext;
use crate::instance::InstanceId;
use crate::instance::block::{BlockPos, block_index};
use crate::instance::chunk::ChunkPos;
use crate::player::{PlayerId, Vec3};
use sandstone::protocol::packets::{BlockActionPacket, Packet, WorldEventPacket};
use sandstone::protocol_types::datatypes::game_types::{Position, WorldEventType};
use sandstone::protocol_types::datatypes::var_types::VarInt;

/// The distance at which players get block actions and world events (vanilla: 64 blocks).
pub const BLOCK_EVENT_RANGE: f64 = 64.0;

/// One queued block action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct QueuedAction {
	instance: InstanceId,
	pos: BlockPos,
	/// The block registry ID when the action was queued.
	block: usize,
	action: u8,
	param: u8,
}

/// The block actions of this tick, in order.
#[derive(Debug, Default)]
pub(crate) struct BlockActions(Vec<QueuedAction>);

/// The center of a block.
fn center(pos: BlockPos) -> Vec3 {
	Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5)
}

fn position(pos: BlockPos) -> Position {
	Position::new(pos.x as i64, pos.y as i64, pos.z as i64)
}

/// True if `at` is within `range` blocks of the center of `pos`.
pub(crate) fn within(at: Vec3, pos: BlockPos, range: f64) -> bool {
	let c = center(pos);
	let (dx, dy, dz) = (at.x - c.x, at.y - c.y, at.z - c.z);
	dx * dx + dy * dy + dz * dz <= range * range
}

impl GameContext {
	/// Queue a block action for the block at `pos`, for example action 1 with the number of
	/// viewers for the lid of a chest. The players within 64 blocks get it at the end of the tick,
	/// if the block is still the same block (other states of the block are the same block).
	///
	/// Returns false if the instance does not exist or the block is not loaded.
	pub fn block_action(&mut self, instance: InstanceId, pos: BlockPos, action: u8, param: u8) -> bool {
		let Some(block) = self.instances.get(instance).and_then(|i| i.get_block(pos)).and_then(block_index) else {
			return false;
		};
		let queued = QueuedAction {
			instance,
			pos,
			block,
			action,
			param,
		};
		if !self.block_actions.0.contains(&queued) {
			self.block_actions.0.push(queued);
		}
		true
	}

	/// Send a world event (sounds and particles) at `pos` to the players within 64 blocks. Vanilla
	/// does not send an event that a player makes to that player, because its client shows the
	/// event itself: give that player as `except`.
	pub fn world_event(&self, instance: InstanceId, pos: BlockPos, event: WorldEventType, data: i32, except: Option<PlayerId>) {
		let packet = Packet::WorldEvent(WorldEventPacket::new(event, position(pos), data, false));
		for player in self.players.in_instance(instance).filter(|p| Some(p.id) != except) {
			if within(player.position, pos, BLOCK_EVENT_RANGE) {
				player.connection.send(packet.clone());
			}
		}
	}

	/// The end of the tick: send the queued block actions (after the block changes, so the client
	/// has the block of each action).
	pub(crate) fn send_block_actions(&mut self) {
		if self.block_actions.0.is_empty() {
			return;
		}
		for queued in std::mem::take(&mut self.block_actions.0) {
			let Some(state) = self.instances.get(queued.instance).and_then(|i| i.get_block(queued.pos)) else { continue };
			if block_index(state) != Some(queued.block) {
				continue;
			}
			let Ok(block) = i32::try_from(queued.block) else { continue };
			let packet = Packet::BlockAction(BlockActionPacket::new(position(queued.pos), queued.action, queued.param, VarInt(block)));
			let chunk = ChunkPos::of_block(queued.pos.x, queued.pos.z);
			for player in self.players.in_instance(queued.instance) {
				if player.chunks.has(chunk) && within(player.position, queued.pos, BLOCK_EVENT_RANGE) {
					player.connection.send(packet.clone());
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use crate::game::tests::{packets, ready, setup};
	use crate::instance::block::{BlockPos, default_state};
	use sandstone::protocol::packets::Packet;

	#[test]
	fn block_actions_are_sent_once_at_the_end_of_the_tick() {
		let (mut ctx, player, [overworld, ..], mut rx) = setup(2);
		ready(&mut ctx, player, &mut rx);
		let pos = BlockPos::new(1, -60, 1);
		let chest = default_state("chest").unwrap();
		assert!(ctx.instances.get_mut(overworld).unwrap().set_block(pos, chest));
		ctx.sync_blocks();
		packets(&mut rx);
		assert!(ctx.block_action(overworld, pos, 1, 1));
		assert!(ctx.block_action(overworld, pos, 1, 1));
		assert!(packets(&mut rx).is_empty(), "nothing is sent before the end of the tick");
		ctx.send_block_actions();
		let sent = packets(&mut rx);
		let actions: Vec<_> = sent.iter().filter_map(|p| if let Packet::BlockAction(a) = p { Some(a) } else { None }).collect();
		assert_eq!(actions.len(), 1, "two equal actions are sent once");
		assert_eq!((actions[0].action_id, actions[0].action_param), (1, 1));
	}

	#[test]
	fn a_block_action_is_dropped_when_its_block_changes() {
		let (mut ctx, player, [overworld, ..], mut rx) = setup(2);
		ready(&mut ctx, player, &mut rx);
		let pos = BlockPos::new(1, -60, 1);
		let world = ctx.instances.get_mut(overworld).unwrap();
		assert!(world.set_block(pos, default_state("note_block").unwrap()));
		assert!(ctx.block_action(overworld, pos, 0, 0));
		assert!(ctx.instances.get_mut(overworld).unwrap().set_block(pos, default_state("stone").unwrap()));
		ctx.sync_blocks();
		ctx.send_block_actions();
		assert!(!packets(&mut rx).iter().any(|p| matches!(p, Packet::BlockAction(_))));
	}
}
