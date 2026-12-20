//! Scheduled block ticks: a plugin asks for a `BlockTick` event at a block after some ticks
//! (vanilla `scheduleTick`). For example, a pressed button goes up again after 20 or 30 ticks.
//!
//! A tick is for one block at one position. A second request for the same block and position
//! does nothing while the first waits. When the tick is due, the event fires only if the block
//! at the position is still of the same block and its chunk is loaded. A tick in a chunk that is
//! not loaded, or in an instance that was removed, is dropped.

use crate::event::BlockTick;
use crate::game::GameContext;
use crate::instance::InstanceId;
use crate::instance::block::{BlockPos, block_index};
use std::collections::{BTreeMap, HashSet};

/// The most block ticks in one game tick (like vanilla). The others wait for the next tick.
const MAX_TICKS_PER_TICK: usize = 65536;

/// One scheduled tick: the instance, the position and the block index.
type Key = (InstanceId, BlockPos, usize);

/// The scheduled block ticks of all instances.
#[derive(Default)]
pub(crate) struct BlockTicks {
	/// By (due tick, order of scheduling).
	queue: BTreeMap<(u64, u64), Key>,
	pending: HashSet<Key>,
	next_order: u64,
}

impl BlockTicks {
	fn schedule(&mut self, due: u64, key: Key) -> bool {
		if !self.pending.insert(key) {
			return false;
		}
		self.queue.insert((due, self.next_order), key);
		self.next_order += 1;
		true
	}

	/// Remove and return the ticks that are due at `now`, in order.
	fn take_due(&mut self, now: u64) -> Vec<Key> {
		let mut due = Vec::new();
		while due.len() < MAX_TICKS_PER_TICK
			&& let Some(entry) = self.queue.first_entry()
			&& entry.key().0 <= now
		{
			let key = entry.remove();
			self.pending.remove(&key);
			due.push(key);
		}
		due
	}

	fn contains(&self, key: &Key) -> bool {
		self.pending.contains(key)
	}

	pub(crate) fn len(&self) -> usize {
		self.queue.len()
	}
}

impl GameContext {
	/// Fire `BlockTick` for the block at `pos` after `delay` ticks (at least 1). Returns false if
	/// the chunk is not loaded, or if a tick for the same block at `pos` already waits.
	pub fn schedule_block_tick(&mut self, instance: InstanceId, pos: BlockPos, delay: u32) -> bool {
		let Some(index) = self.instances.get(instance).and_then(|i| i.get_block(pos)).and_then(block_index) else {
			return false;
		};
		let due = self.tick + delay.max(1) as u64;
		self.block_ticks.schedule(due, (instance, pos, index))
	}

	/// True if a tick waits for the block that is now at `pos` (vanilla `hasScheduledTick`).
	pub fn has_block_tick(&self, instance: InstanceId, pos: BlockPos) -> bool {
		let Some(index) = self.instances.get(instance).and_then(|i| i.get_block(pos)).and_then(block_index) else {
			return false;
		};
		self.block_ticks.contains(&(instance, pos, index))
	}

	/// Fire `BlockTick` for the ticks that are due.
	pub(crate) fn run_block_ticks(&mut self) {
		if self.block_ticks.len() == 0 {
			return;
		}
		for (instance, position, index) in self.block_ticks.take_due(self.tick) {
			let Some(block) = self.instances.get(instance).and_then(|i| i.get_block(position)) else {
				continue;
			};
			if block_index(block) != Some(index) {
				continue;
			}
			self.fire(&mut BlockTick {
				instance,
				position,
				block,
			});
		}
	}
}

#[cfg(test)]
mod tests {
	use crate::event::BlockTick;
	use crate::game::tests::setup;
	use crate::instance::block::{BlockPos, default_state};
	use std::sync::{Arc, Mutex};

	#[test]
	fn block_ticks_fire_once_after_the_delay_for_the_same_block() {
		let (mut ctx, _player, [instance, ..], _rx) = setup(2);
		let pos = BlockPos::new(1, -60, 1);
		let other = BlockPos::new(2, -60, 1);
		let lever = default_state("lever").unwrap();
		let world = ctx.instances.get_mut(instance).unwrap();
		world.set_block(pos, lever);
		world.set_block(other, lever);
		let fired = Arc::new(Mutex::new(Vec::new()));
		let seen = fired.clone();
		ctx.events.on(move |ctx, e: &mut BlockTick| seen.lock().unwrap().push((ctx.tick, e.position)));

		let start = ctx.tick;
		assert!(ctx.schedule_block_tick(instance, pos, 3));
		assert!(!ctx.schedule_block_tick(instance, pos, 1), "a tick already waits");
		assert!(ctx.has_block_tick(instance, pos));
		assert!(ctx.schedule_block_tick(instance, other, 2));
		// The block changes: its tick does not fire.
		ctx.instances.get_mut(instance).unwrap().set_block(other, default_state("stone").unwrap());
		assert!(!ctx.schedule_block_tick(instance, BlockPos::new(10_000, -60, 0), 1), "the chunk is not loaded");
		for _ in 0..5 {
			ctx.tick += 1;
			ctx.run_tick();
		}
		assert_eq!(*fired.lock().unwrap(), vec![(start + 3, pos)]);
		assert!(!ctx.has_block_tick(instance, pos));
	}
}
