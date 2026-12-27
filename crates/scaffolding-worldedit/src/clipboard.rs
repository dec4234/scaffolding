//! Clipboards: blocks copied from a region, with turns, flips and Sponge schematic files.

use crate::edit::{EditSession, read_block};
use crate::region::Cuboid;
use crate::transform::{Axis, flip_state, rotate_state};
use flate2::Compression;
use flate2::write::GzEncoder;
use scaffolding_core::instance::block::{is_air, state_string};
use scaffolding_core::instance::chunk::BlockEntity;
use scaffolding_core::sandstone::protocol::game::world::anvil::DATA_VERSION;
use scaffolding_core::sandstone::protocol::serialization::{McSerialize, McSerializer};
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::{NbtByteArray, NbtCompound, NbtIntArray, NbtList, NbtTag};
use scaffolding_core::{BlockPos, CommandError, Instance, Schematic};
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

/// Copied blocks. The positions are relative to the origin: the block where the player stood
/// at the copy. A paste puts the origin at the block of the player.
#[derive(Debug, Clone)]
pub struct Clipboard {
	/// The size on the X, Y and Z axes.
	size: (i32, i32, i32),
	/// The lowest corner, relative to the origin.
	offset: BlockPos,
	/// The state of each block. The index is `x + z * width + y * width * length`.
	blocks: Vec<i32>,
	/// The block entities, by position from the lowest corner.
	block_entities: HashMap<BlockPos, BlockEntity>,
}

impl Clipboard {
	/// Copy the blocks of a region. `origin` is the position that the paste puts at the player.
	pub fn copy(instance: &mut Instance, region: Cuboid, origin: BlockPos) -> Self {
		let size = region.size();
		let mut blocks = Vec::with_capacity(region.volume() as usize);
		let mut block_entities = HashMap::new();
		for pos in region.iter() {
			blocks.push(read_block(instance, pos).unwrap_or(0));
			if let Some(entity) = instance.block_entity(pos) {
				block_entities.insert(BlockPos::new(pos.x - region.min.x, pos.y - region.min.y, pos.z - region.min.z), entity.clone());
			}
		}
		Self {
			size,
			offset: BlockPos::new(region.min.x - origin.x, region.min.y - origin.y, region.min.z - origin.z),
			blocks,
			block_entities,
		}
	}

	/// The blocks of a schematic. The offset of the schematic is the offset from the origin.
	pub fn from_schematic(schematic: &Schematic) -> Self {
		let (w, h, l) = schematic.size();
		let mut blocks = Vec::with_capacity(w as usize * h as usize * l as usize);
		for y in 0..h {
			for z in 0..l {
				for x in 0..w {
					blocks.push(schematic.block(x, y, z).unwrap_or(0));
				}
			}
		}
		Self {
			size: (w as i32, h as i32, l as i32),
			offset: schematic.offset(),
			blocks,
			block_entities: schematic.block_entities().iter().cloned().collect(),
		}
	}

	pub fn size(&self) -> (i32, i32, i32) {
		self.size
	}

	/// The lowest corner, relative to the origin.
	pub fn offset(&self) -> BlockPos {
		self.offset
	}

	pub fn volume(&self) -> usize {
		self.blocks.len()
	}

	fn index(&self, x: i32, y: i32, z: i32) -> usize {
		(x + z * self.size.0 + y * self.size.0 * self.size.2) as usize
	}

	/// The block at a position from the lowest corner.
	pub fn block(&self, x: i32, y: i32, z: i32) -> Option<i32> {
		let (w, h, l) = self.size;
		if !(0..w).contains(&x) || !(0..h).contains(&y) || !(0..l).contains(&z) {
			return None;
		}
		self.blocks.get(self.index(x, y, z)).copied()
	}

	/// Each block, with its position from the origin.
	pub fn iter(&self) -> impl Iterator<Item = (BlockPos, i32)> + '_ {
		let (w, _, l) = self.size;
		self.blocks.iter().enumerate().map(move |(i, state)| {
			let i = i as i32;
			let (x, z, y) = (i % w, (i / w) % l, i / (w * l));
			(self.offset.offset(x, y, z), *state)
		})
	}

	/// A new clipboard with each block moved by `f` (a function of the position from the
	/// origin) and changed by `state`.
	fn transform(&self, f: impl Fn(BlockPos) -> BlockPos, state: impl Fn(i32) -> i32) -> Self {
		let moved: Vec<(BlockPos, i32, Option<&BlockEntity>)> = self
			.iter()
			.map(|(pos, block)| {
				let local = BlockPos::new(pos.x - self.offset.x, pos.y - self.offset.y, pos.z - self.offset.z);
				(f(pos), state(block), self.block_entities.get(&local))
			})
			.collect();
		let min = moved
			.iter()
			.fold(BlockPos::new(i32::MAX, i32::MAX, i32::MAX), |m, (p, ..)| BlockPos::new(m.x.min(p.x), m.y.min(p.y), m.z.min(p.z)));
		let max = moved
			.iter()
			.fold(BlockPos::new(i32::MIN, i32::MIN, i32::MIN), |m, (p, ..)| BlockPos::new(m.x.max(p.x), m.y.max(p.y), m.z.max(p.z)));
		if moved.is_empty() {
			return self.clone();
		}
		let mut out = Self {
			size: (max.x - min.x + 1, max.y - min.y + 1, max.z - min.z + 1),
			offset: min,
			blocks: vec![0; moved.len()],
			block_entities: HashMap::new(),
		};
		for (pos, block, entity) in moved {
			let local = BlockPos::new(pos.x - min.x, pos.y - min.y, pos.z - min.z);
			let index = out.index(local.x, local.y, local.z);
			if let Some(slot) = out.blocks.get_mut(index) {
				*slot = block;
			}
			if let Some(entity) = entity {
				out.block_entities.insert(local, entity.clone());
			}
		}
		out
	}

	/// Turn the clipboard around the origin by `turns` quarter turns clockwise (seen from
	/// above).
	pub fn rotate(&self, turns: i32) -> Self {
		let turns = turns.rem_euclid(4);
		self.transform(
			|p| {
				let (mut x, mut z) = (p.x, p.z);
				for _ in 0..turns {
					(x, z) = (-z, x);
				}
				BlockPos::new(x, p.y, z)
			},
			|s| rotate_state(s, turns),
		)
	}

	/// Mirror the clipboard across the origin.
	pub fn flip(&self, axis: Axis) -> Self {
		self.transform(
			|p| match axis {
				Axis::X => BlockPos::new(-p.x, p.y, p.z),
				Axis::Y => BlockPos::new(p.x, -p.y, p.z),
				Axis::Z => BlockPos::new(p.x, p.y, -p.z),
			},
			|s| flip_state(s, axis),
		)
	}

	/// Paste the blocks with the origin at `origin`. With `skip_air`, air does not replace the
	/// blocks that are there. Returns the region of the paste.
	pub fn paste(&self, edit: &mut EditSession, origin: BlockPos, skip_air: bool) -> Result<Cuboid, CommandError> {
		let min = origin.offset(self.offset.x, self.offset.y, self.offset.z);
		for (pos, state) in self.iter() {
			if skip_air && is_air(state) {
				continue;
			}
			let local = BlockPos::new(pos.x - self.offset.x, pos.y - self.offset.y, pos.z - self.offset.z);
			let entity = self.block_entities.get(&local).cloned();
			edit.set_with_entity(origin.offset(pos.x, pos.y, pos.z), state, entity)?;
		}
		let (w, h, l) = self.size;
		Ok(Cuboid::new(min, min.offset(w - 1, h - 1, l - 1)))
	}

	/// The Sponge schematic (version 2) of the clipboard. WorldEdit and other tools read it.
	pub fn to_schematic_nbt(&self) -> Result<NbtCompound, String> {
		let (w, h, l) = self.size;
		let size = |v: i32| i16::try_from(v).map_err(|_| "The clipboard is too large for a schematic".to_string());
		let mut palette: HashMap<i32, i32> = HashMap::new();
		let mut data = Vec::with_capacity(self.blocks.len());
		for state in &self.blocks {
			let next = palette.len() as i32;
			let index = *palette.entry(*state).or_insert(next);
			write_varint(&mut data, index);
		}
		let mut palette_nbt = NbtCompound::new_no_name();
		for (state, index) in &palette {
			let name = state_string(*state).ok_or("The clipboard has an unknown block state")?;
			palette_nbt.add(name, NbtTag::Int(*index));
		}

		let mut entities = Vec::new();
		for (pos, entity) in &self.block_entities {
			let mut tag = entity.data.clone();
			tag.root_name = None;
			tag.add("Pos", NbtTag::IntArray(NbtIntArray::new(vec![pos.x, pos.y, pos.z])));
			tag.add("Id", NbtTag::String(entity.kind().to_string()));
			entities.push(NbtTag::Compound(tag));
		}

		let mut metadata = NbtCompound::new_no_name();
		metadata.add("WEOffsetX", NbtTag::Int(-self.offset.x));
		metadata.add("WEOffsetY", NbtTag::Int(-self.offset.y));
		metadata.add("WEOffsetZ", NbtTag::Int(-self.offset.z));

		let mut root = NbtCompound::new(Some("Schematic"));
		root.add("Version", NbtTag::Int(2));
		root.add("DataVersion", NbtTag::Int(DATA_VERSION));
		root.add("Width", NbtTag::Short(size(w)?));
		root.add("Height", NbtTag::Short(size(h)?));
		root.add("Length", NbtTag::Short(size(l)?));
		root.add("Offset", NbtTag::IntArray(NbtIntArray::new(vec![self.offset.x, self.offset.y, self.offset.z])));
		root.add("Metadata", NbtTag::Compound(metadata));
		root.add("PaletteMax", NbtTag::Int(palette.len() as i32));
		root.add("Palette", NbtTag::Compound(palette_nbt));
		root.add("BlockData", NbtTag::ByteArray(NbtByteArray::new(data.into_iter().map(|b| b as i8).collect())));
		if !entities.is_empty() {
			let list = NbtList::from_vec(entities).map_err(|e| format!("Cannot write the block entities: {e:?}"))?;
			root.add("BlockEntities", NbtTag::List(list));
		}
		Ok(root)
	}

	/// Write the clipboard to a gzip compressed Sponge schematic file.
	pub fn save_schematic(&self, path: &Path) -> anyhow::Result<()> {
		let nbt = self.to_schematic_nbt().map_err(|e| anyhow::anyhow!(e))?;
		let mut serializer = McSerializer::new();
		nbt.mc_serialize(&mut serializer).map_err(|e| anyhow::anyhow!("cannot serialize NBT: {e}"))?;
		if let Some(dir) = path.parent() {
			std::fs::create_dir_all(dir)?;
		}
		let mut encoder = GzEncoder::new(std::fs::File::create(path)?, Compression::default());
		encoder.write_all(&serializer.output)?;
		encoder.finish()?;
		Ok(())
	}
}

fn write_varint(out: &mut Vec<u8>, value: i32) {
	let mut value = value as u32;
	loop {
		if value & !0x7f == 0 {
			out.push(value as u8);
			return;
		}
		out.push((value & 0x7f) as u8 | 0x80);
		value >>= 7;
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::instance::block::parse_state;
	use scaffolding_core::instance::dimension::DimensionType;
	use scaffolding_core::instance::generator::VoidGenerator;

	#[test]
	fn rotate_and_flip_move_the_blocks() {
		let mut instance = Instance::new(DimensionType::OVERWORLD, VoidGenerator);
		let stairs = parse_state("oak_stairs[facing=north]").unwrap();
		instance.set_block(BlockPos::new(2, 0, 0), stairs);
		let clipboard = Clipboard::copy(&mut instance, Cuboid::new(BlockPos::new(0, 0, 0), BlockPos::new(2, 1, 0)), BlockPos::new(0, 0, 0));
		assert_eq!(clipboard.size(), (3, 2, 1));

		let turned = clipboard.rotate(1);
		assert_eq!(turned.size(), (1, 2, 3));
		// (2, 0, 0) turns to (0, 0, 2).
		assert_eq!(turned.offset(), BlockPos::new(0, 0, 0));
		assert_eq!(turned.block(0, 0, 2), parse_state("oak_stairs[facing=east]"));

		let flipped = clipboard.flip(Axis::X);
		assert_eq!(flipped.offset(), BlockPos::new(-2, 0, 0));
		assert_eq!(flipped.block(0, 0, 0), Some(stairs));
	}

	#[test]
	fn schematic_round_trip() {
		let mut instance = Instance::new(DimensionType::OVERWORLD, VoidGenerator);
		let stone = parse_state("stone").unwrap();
		let chest = parse_state("chest[facing=west]").unwrap();
		instance.set_block(BlockPos::new(1, 1, 1), stone);
		instance.set_block(BlockPos::new(0, 0, 0), chest);
		let clipboard = Clipboard::copy(&mut instance, Cuboid::new(BlockPos::new(0, 0, 0), BlockPos::new(1, 1, 1)), BlockPos::new(0, 0, -3));
		let path = std::env::temp_dir().join(format!("scaffolding-worldedit-{}.schem", std::process::id()));
		clipboard.save_schematic(&path).unwrap();
		let loaded = Clipboard::from_schematic(&Schematic::read(&path).unwrap());
		let _ = std::fs::remove_file(&path);
		assert_eq!(loaded.size(), (2, 2, 2));
		assert_eq!(loaded.offset(), BlockPos::new(0, 0, 3));
		assert_eq!(loaded.block(1, 1, 1), Some(stone));
		assert_eq!(loaded.block(0, 0, 0), Some(chest));
		assert_eq!(loaded.block_entities.len(), 1);
	}
}
