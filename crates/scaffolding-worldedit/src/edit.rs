//! Edit sessions: block changes with a limit, a global mask and a record for undo and redo.

use crate::pattern::{Mask, Pattern, Rng};
use scaffolding_core::instance::chunk::BlockEntity;
use scaffolding_core::{BlockPos, ChunkPos, CommandError, Instance, InstanceId};

/// The block at `pos`. This loads the chunk if necessary. Returns `None` if `y` is outside the
/// height of the world.
pub fn read_block(instance: &mut Instance, pos: BlockPos) -> Option<i32> {
	let chunk = ChunkPos::of_block(pos.x, pos.z);
	if !instance.is_chunk_loaded(chunk) {
		instance.load_chunk(chunk);
	}
	instance.get_block(pos)
}

/// The lowest Y and the highest Y of the world.
pub fn world_height(instance: &Instance) -> (i32, i32) {
	let dimension = &instance.dimension_type;
	(dimension.min_y, dimension.min_y + dimension.height - 1)
}

/// One block change.
#[derive(Debug, Clone)]
pub struct Change {
	pub pos: BlockPos,
	pub old: i32,
	pub new: i32,
	pub old_entity: Option<Box<BlockEntity>>,
	pub new_entity: Option<Box<BlockEntity>>,
}

/// The changes of one command, in order.
#[derive(Debug, Clone)]
pub struct ChangeSet {
	pub instance: InstanceId,
	pub changes: Vec<Change>,
}

impl ChangeSet {
	/// Put back the old blocks. Returns the number of blocks.
	pub fn undo(&self, instance: &mut Instance) -> usize {
		for change in self.changes.iter().rev() {
			instance.set_block(change.pos, change.old);
			if let Some(entity) = &change.old_entity {
				instance.set_block_entity(change.pos, (**entity).clone());
			}
		}
		self.changes.len()
	}

	/// Put the new blocks again. Returns the number of blocks.
	pub fn redo(&self, instance: &mut Instance) -> usize {
		for change in &self.changes {
			instance.set_block(change.pos, change.new);
			if let Some(entity) = &change.new_entity {
				instance.set_block_entity(change.pos, (**entity).clone());
			}
		}
		self.changes.len()
	}
}

/// The undo history of a player.
#[derive(Debug, Clone, Default)]
pub struct History {
	sets: Vec<ChangeSet>,
	/// The number of change sets that are done. The sets after it can be redone.
	position: usize,
}

impl History {
	/// Add the changes of a command. The changes that were undone cannot be redone after this.
	pub fn push(&mut self, set: ChangeSet, max: usize) {
		if set.changes.is_empty() {
			return;
		}
		self.sets.truncate(self.position);
		self.sets.push(set);
		while self.sets.len() > max.max(1) {
			self.sets.remove(0);
		}
		self.position = self.sets.len();
	}

	/// The next change set to undo. It moves the position back.
	pub fn undo(&mut self) -> Option<&ChangeSet> {
		self.position = self.position.checked_sub(1)?;
		self.sets.get(self.position)
	}

	/// The next change set to redo. It moves the position forward.
	pub fn redo(&mut self) -> Option<&ChangeSet> {
		let set = self.sets.get(self.position)?;
		self.position += 1;
		Some(set)
	}

	pub fn clear(&mut self) {
		self.sets.clear();
		self.position = 0;
	}

	/// The number of change sets that can be undone.
	pub fn undo_count(&self) -> usize {
		self.position
	}

	/// The number of change sets that can be redone.
	pub fn redo_count(&self) -> usize {
		self.sets.len() - self.position
	}
}

/// The error when an edit gets to the block limit. The changes before it stay, and the player
/// can undo them.
pub fn limit_error(limit: usize) -> CommandError {
	CommandError::new(format!(
		"The operation stopped at the limit of {limit} block changes. Use //undo to undo it, or //limit to change the limit"
	))
}

/// The block changes of one command. It reads and sets blocks of one instance, and records
/// each change.
pub struct EditSession<'a> {
	instance: &'a mut Instance,
	instance_id: InstanceId,
	changes: Vec<Change>,
	limit: Option<usize>,
	mask: Option<Mask>,
	pub rng: Rng,
}

impl<'a> EditSession<'a> {
	pub fn new(instance: &'a mut Instance, instance_id: InstanceId, limit: Option<usize>, mask: Option<Mask>) -> Self {
		Self {
			instance,
			instance_id,
			changes: Vec::new(),
			limit,
			mask,
			rng: Rng::new(),
		}
	}

	/// The block at `pos`, or `None` outside the height of the world.
	pub fn get(&mut self, pos: BlockPos) -> Option<i32> {
		read_block(self.instance, pos)
	}

	/// The block at `pos`, or air outside the height of the world.
	pub fn get_or_air(&mut self, pos: BlockPos) -> i32 {
		self.get(pos).unwrap_or(0)
	}

	/// The block entity at `pos`.
	pub fn block_entity(&self, pos: BlockPos) -> Option<&BlockEntity> {
		self.instance.block_entity(pos)
	}

	/// The lowest Y and the highest Y of the world.
	pub fn height(&self) -> (i32, i32) {
		world_height(self.instance)
	}

	pub fn instance(&mut self) -> &mut Instance {
		self.instance
	}

	/// Set a block. Returns true if the block changed. Returns an error at the limit.
	pub fn set(&mut self, pos: BlockPos, state: i32) -> Result<bool, CommandError> {
		self.set_with_entity(pos, state, None)
	}

	/// Set a block from a pattern.
	pub fn set_pattern(&mut self, pos: BlockPos, pattern: &Pattern) -> Result<bool, CommandError> {
		let state = pattern.next(&mut self.rng);
		self.set(pos, state)
	}

	/// Set a block and its block entity (for example the items of a chest).
	pub fn set_with_entity(&mut self, pos: BlockPos, state: i32, entity: Option<BlockEntity>) -> Result<bool, CommandError> {
		let Some(old) = self.get(pos) else { return Ok(false) };
		if old == state && entity.is_none() {
			return Ok(false);
		}
		if let Some(mask) = &self.mask
			&& !mask.test(old)
		{
			return Ok(false);
		}
		if let Some(limit) = self.limit
			&& self.changes.len() >= limit
		{
			return Err(limit_error(limit));
		}
		let old_entity = self.instance.block_entity(pos).cloned().map(Box::new);
		if !self.instance.set_block(pos, state) {
			return Ok(false);
		}
		if let Some(entity) = &entity {
			self.instance.set_block_entity(pos, entity.clone());
		}
		self.changes.push(Change {
			pos,
			old,
			new: state,
			old_entity,
			new_entity: entity.map(Box::new),
		});
		Ok(true)
	}

	/// The number of changes so far.
	pub fn changed(&self) -> usize {
		self.changes.len()
	}

	/// The record of the changes, for the history.
	pub fn finish(self) -> ChangeSet {
		ChangeSet {
			instance: self.instance_id,
			changes: self.changes,
		}
	}
}
