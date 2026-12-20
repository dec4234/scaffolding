//! The world border of a dimension: `dimensions/<namespace>/<path>/data/minecraft/world_border.dat`,
//! the vanilla 26.x saved data (`WorldBorder.Settings`).
//!
//! ```text
//! data: {center_x, center_z, damage_per_block, safe_zone, size, lerp_target: double,
//!        warning_blocks, warning_time: int, lerp_time: long}
//! DataVersion: int
//! ```
//!
//! `warning_time` and `lerp_time` are in ticks. A moving border saves its current size, its
//! target and the ticks that are left, so it moves on after a restart.

use crate::storage::{LevelStorage, read_nbt_file, write_nbt_file};
use sandstone::protocol::game::world::anvil::DATA_VERSION;
use sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtTag};
use scaffolding_core::instance::border::WorldBorder;
use scaffolding_core::instance::dimension::DimensionKey;
use std::path::{Path, PathBuf};

impl LevelStorage {
	/// The world border file of one dimension.
	pub fn world_border_path(&self, key: &DimensionKey) -> PathBuf {
		self.dimension_dir(key).join("data").join("minecraft").join("world_border.dat")
	}
}

/// The file content of a border.
pub fn to_nbt(border: &WorldBorder) -> NbtCompound {
	let mut data = NbtCompound::new_no_name();
	data.add("center_x", border.center_x());
	data.add("center_z", border.center_z());
	data.add("damage_per_block", border.damage_per_block());
	data.add("safe_zone", border.safe_zone());
	data.add("warning_blocks", border.warning_blocks());
	data.add("warning_time", border.warning_time());
	data.add("size", border.size());
	data.add("lerp_time", border.remaining_ticks());
	data.add("lerp_target", border.target_size());
	let mut root = NbtCompound::new(Some(""));
	root.add("data", data);
	root.add("DataVersion", DATA_VERSION);
	root
}

/// A number tag of any type, as vanilla `NbtOps` reads numbers.
fn number(data: &NbtCompound, name: &str) -> Option<f64> {
	Some(match data.get(name)? {
		NbtTag::Byte(v) => f64::from(*v),
		NbtTag::Short(v) => f64::from(*v),
		NbtTag::Int(v) => f64::from(*v),
		NbtTag::Long(v) => *v as f64,
		NbtTag::Float(v) => f64::from(*v),
		NbtTag::Double(v) => *v,
		_ => return None,
	})
}

/// The border in the file content. A missing value keeps the vanilla default. `None` if there
/// is no `data` compound.
pub fn from_nbt(root: &NbtCompound) -> Option<WorldBorder> {
	let Some(NbtTag::Compound(data)) = root.get("data") else { return None };
	let mut border = WorldBorder::new();
	let get = |name: &str| number(data, name).filter(|v| v.is_finite());
	border.set_center(get("center_x").unwrap_or(0.0), get("center_z").unwrap_or(0.0));
	if let Some(damage) = get("damage_per_block") {
		border.set_damage_per_block(damage);
	}
	if let Some(distance) = get("safe_zone") {
		border.set_safe_zone(distance);
	}
	if let Some(blocks) = get("warning_blocks") {
		border.set_warning_blocks(blocks as i32);
	}
	if let Some(ticks) = get("warning_time") {
		border.set_warning_time(ticks as i32);
	}
	let size = get("size").unwrap_or(border.size());
	let ticks = get("lerp_time").map_or(0, |t| t as i64);
	match get("lerp_target") {
		// Vanilla `applyInitialSettings`: move on from the saved size.
		Some(target) if ticks > 0 => border.lerp_size(size, target, ticks),
		_ => border.set_size(size),
	}
	Some(border)
}

/// Read the border of a dimension. `Ok(None)` if the file does not exist.
pub fn read(path: &Path) -> anyhow::Result<Option<WorldBorder>> {
	if !path.exists() {
		return Ok(None);
	}
	let root = read_nbt_file(path)?;
	from_nbt(&root).map(Some).ok_or_else(|| anyhow::anyhow!("{} has no data compound", path.display()))
}

/// Write the border of a dimension (a temporary file, then a rename).
pub fn write(path: &Path, border: &WorldBorder) -> anyhow::Result<()> {
	write_nbt_file(path, &to_nbt(border))
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::instance::border::{BorderStatus, DEFAULT_WARNING_TIME};

	#[test]
	fn a_moving_border_saves_and_loads() {
		let mut border = WorldBorder::with_center_and_size(100.5, -20.5, 500.0);
		border.lerp_size_to(100.0, 1200);
		border.set_damage_per_block(1.5);
		border.set_safe_zone(2.0);
		border.set_warning_blocks(8);
		border.set_warning_time(100);

		let dir = std::env::temp_dir().join(format!("scaffolding-border-{}", std::process::id()));
		let storage = LevelStorage::new(&dir);
		let path = storage.world_border_path(&DimensionKey::overworld());
		assert!(path.ends_with("dimensions/minecraft/overworld/data/minecraft/world_border.dat"));
		write(&path, &border).unwrap();
		let loaded = read(&path).unwrap().unwrap();
		std::fs::remove_dir_all(&dir).ok();

		assert_eq!((loaded.center_x(), loaded.center_z()), (100.5, -20.5));
		assert_eq!((loaded.size(), loaded.target_size(), loaded.remaining_ticks()), (500.0, 100.0, 1200));
		assert_eq!(loaded.status(), BorderStatus::Shrinking);
		assert_eq!((loaded.damage_per_block(), loaded.safe_zone()), (1.5, 2.0));
		assert_eq!((loaded.warning_blocks(), loaded.warning_time()), (8, 100));
	}

	#[test]
	fn missing_values_keep_the_defaults() {
		let mut data = NbtCompound::new_no_name();
		data.add("size", 64i32);
		let mut root = NbtCompound::new(Some(""));
		root.add("data", data);
		let border = from_nbt(&root).unwrap();
		assert_eq!(border.size(), 64.0);
		assert_eq!(border.warning_time(), DEFAULT_WARNING_TIME);
		assert!(from_nbt(&NbtCompound::new(Some(""))).is_none());
		assert!(read(Path::new("does/not/exist.dat")).unwrap().is_none());
	}
}
