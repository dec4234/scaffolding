//! Scheduled block ticks: a plugin asks for a `BlockTick` event at a block after some ticks
//! (vanilla `scheduleTick`). For example, a pressed button goes up again after 20 or 30 ticks.
//!
//! A tick is for one block at one position. A second request for the same block and position
//! does nothing while the first waits. When the tick is due, the event fires only if the block
//! at the position is still of the same block and its chunk is loaded. A tick in a chunk that is
//! not loaded, or in an instance that was removed, is dropped.
//!
//! The ticks are saved with their chunks (see `Chunk::block_ticks`): a save writes the ticks of
//! each saved chunk, an unload takes the ticks of the chunk out of the queue, and a load puts the
//! saved ticks back with the same delay.

use crate::event::BlockTick;
use crate::game::GameContext;
use crate::instance::InstanceId;
use crate::instance::block::{BlockPos, block_index};
use crate::instance::chunk::{ChunkPos, SavedBlockTick};
use std::collections::{BTreeMap, HashMap, HashSet};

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

	/// The ticks of an instance, by chunk: `(due tick, position)`, in the order that they fire.
	pub(crate) fn of_instance(&self, instance: InstanceId) -> HashMap<ChunkPos, Vec<(u64, BlockPos)>> {
		let mut out: HashMap<ChunkPos, Vec<(u64, BlockPos)>> = HashMap::new();
		for ((due, _), (id, pos, _)) in &self.queue {
			if *id == instance {
				out.entry(ChunkPos::of_block(pos.x, pos.z)).or_default().push((*due, *pos));
			}
		}
		out
	}

	/// Remove the ticks of some chunks of an instance, or of all its chunks if `chunks` is `None`.
	fn remove(&mut self, instance: InstanceId, chunks: Option<&HashSet<ChunkPos>>) {
		let pending = &mut self.pending;
		self.queue.retain(|_, key| {
			let (id, pos, _) = *key;
			let remove = id == instance && chunks.is_none_or(|c| c.contains(&ChunkPos::of_block(pos.x, pos.z)));
			if remove {
				pending.remove(key);
			}
			!remove
		});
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

	/// Write the waiting ticks of some loaded chunks into them, for the next save. A chunk whose
	/// ticks changed needs a save.
	pub(crate) fn snapshot_block_ticks(&mut self, instance: InstanceId, positions: &[ChunkPos]) {
		let mut by_chunk = if self.block_ticks.len() == 0 {
			HashMap::new()
		} else {
			self.block_ticks.of_instance(instance)
		};
		let now = self.tick;
		let Some(world) = self.instances.get_mut(instance) else { return };
		for pos in positions {
			let ticks = by_chunk.remove(pos).unwrap_or_default();
			let saved = ticks
				.into_iter()
				.filter_map(|(due, block)| {
					Some(SavedBlockTick {
						x: (block.x & 15) as u8,
						y: block.y,
						z: (block.z & 15) as u8,
						block: world.get_block(block)?,
						delay: u32::try_from(due.saturating_sub(now)).unwrap_or(u32::MAX).max(1),
					})
				})
				.collect();
			world.update_chunk_block_ticks(*pos, saved);
		}
	}

	/// Take the ticks of chunks that unload out of the queue. Their chunks keep them.
	pub(crate) fn forget_block_ticks(&mut self, instance: InstanceId, positions: &[ChunkPos]) {
		if self.block_ticks.len() > 0 && !positions.is_empty() {
			let chunks: HashSet<ChunkPos> = positions.iter().copied().collect();
			self.block_ticks.remove(instance, Some(&chunks));
		}
	}

	/// Remove all waiting ticks of an instance (for example after a reset).
	pub fn clear_block_ticks(&mut self, instance: InstanceId) {
		self.block_ticks.remove(instance, None);
	}

	/// Schedule the saved ticks of the chunks that loaded since the last call.
	pub(crate) fn restore_block_ticks(&mut self) {
		let loads: Vec<_> = self.instances.iter_mut().map(|(id, world)| (id, world.take_block_tick_loads())).filter(|(_, l)| !l.is_empty()).collect();
		for (instance, chunks) in loads {
			for (pos, ticks) in chunks {
				for tick in ticks {
					let block = BlockPos::new(pos.x * 16 + tick.x as i32, tick.y, pos.z * 16 + tick.z as i32);
					let current = self.instances.get(instance).and_then(|w| w.get_block(block)).and_then(block_index);
					// A tick for another block than the block in the chunk would not fire.
					if current.is_some() && current == block_index(tick.block) {
						self.schedule_block_tick(instance, block, tick.delay);
					}
				}
			}
		}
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
