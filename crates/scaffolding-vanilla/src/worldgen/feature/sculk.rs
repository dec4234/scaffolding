//! Sculk charge cursors and vein spreading during world generation.

use super::Region;
use super::cave::{add, distance_squared};
use super::multiface::{shuffle, vein_spread_state};
use super::placement::Pos;
use super::predicate::{BlockSet, Fluid};
use super::vegetation::{block, relative, set, with_waterlogged};
use crate::worldgen::random::RandomSource;
use sandstone::protocol::game::world::block_states::{AIR, SCULK, SCULK_SENSOR, SCULK_SHRIEKER, SCULK_VEIN, WATER};
use sandstone::protocol::packets::packet_parts::block::BlockFace::{self, Top};
use scaffolding_core::instance::block::{ALL_FACES, block_by_name, default_state, face_name, face_offset, is_air, opposite, with_property};
use scaffolding_core::instance::placement::{is_face_sturdy, is_full_block};
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq)]
pub struct SculkPatch {
	pub charge_count: i32,
	pub amount_per_charge: i32,
	pub spread_attempts: i32,
	pub spread_rounds: i32,
	pub growth_rounds: i32,
}

impl SculkPatch {
	pub(super) fn place(&self, region: &mut Region, random: &mut impl RandomSource, origin: Pos) -> bool {
		let start = block(region, origin);
		if !is_sculk_behaviour(start) && (!(is_air(start) || source_water(start)) || !ALL_FACES.into_iter().any(|face| is_full_block(block(region, relative(origin, face))))) {
			return false;
		}
		for round in 0..self.spread_rounds + self.growth_rounds {
			let mut cursors = Vec::new();
			for _ in 0..self.charge_count {
				let mut charge = self.amount_per_charge;
				while cursors.len() < 32 && charge > 0 {
					let amount = charge.min(1000);
					cursors.push(Cursor {
						pos: origin,
						charge: amount,
						delay: false,
						decay_delay: true,
						faces: None,
					});
					charge -= amount;
				}
			}
			for _ in 0..self.spread_attempts {
				if cursors.is_empty() {
					break;
				}
				// World generation keeps cursors in insertion order and never merges them.
				cursors.retain_mut(|cursor| {
					cursor.update(region, random, origin, round < self.spread_rounds);
					cursor.charge > 0
				});
			}
		}
		true
	}
}

struct Cursor {
	pos: Pos,
	charge: i32,
	delay: bool,
	decay_delay: bool,
	faces: Option<u8>,
}

impl Cursor {
	fn update(&mut self, region: &mut Region, random: &mut impl RandomSource, origin: Pos, spread_veins: bool) {
		if self.delay {
			self.delay = false;
			return;
		}
		let pos = self.pos;
		let mut state = block(region, pos);
		if spread_veins {
			if is_sculk_behaviour(state) || self.faces == Some(0) {
				spread_all(region, pos, state, false);
			} else if let Some(faces) = self.faces {
				if is_air(state) || Fluid::of(state) == Fluid::Water {
					regrow(region, pos, state, faces);
				}
			} else {
				spread_all(region, pos, state, true);
			}
			state = block(region, pos);
		}
		let is_vein = vein(state);
		let is_sculk = state == SCULK;
		self.charge = if is_sculk {
			use_sculk_charge(region, random, pos, origin, self.charge)
		} else if is_vein {
			if spread_veins && place_sculk(region, random, pos, state) {
				self.charge - 1
			} else if random.next_int_bounded(5) == 0 {
				self.charge / 2
			} else {
				self.charge
			}
		} else if self.decay_delay {
			self.charge
		} else {
			0
		};
		if self.charge <= 0 {
			discharge(region, pos, state);
			return;
		}
		let transfer = find_transfer(region, random, pos, origin);
		discharge(region, pos, state);
		let Some(transfer) = transfer else {
			self.charge = 0;
			return;
		};
		self.pos = transfer;
		let transferred = block(region, transfer);
		if is_sculk_behaviour(transferred) {
			let faces = ALL_FACES.into_iter().enumerate().fold(0, |mask, (i, face)| mask | (u8::from(has_face(transferred, face)) << i));
			self.faces = Some(faces);
		}
		self.decay_delay = is_sculk || is_vein;
		self.delay = true;
	}
}

/// Where the face properties of `minecraft:sculk_vein` are in its state IDs. A cursor tests and
/// changes these faces very often, and the property functions compare strings each time.
struct VeinLayout {
	first: i32,
	end: i32,
	default: i32,
	/// For each face in the order of `ALL_FACES`: the stride and the number of values of its
	/// property, and the indexes of `true` and `false`.
	faces: [Face; 6],
}

#[derive(Clone, Copy)]
struct Face {
	stride: i32,
	len: i32,
	on: i32,
	off: i32,
}

impl VeinLayout {
	fn get() -> &'static Self {
		static LAYOUT: OnceLock<VeinLayout> = OnceLock::new();
		LAYOUT.get_or_init(Self::new)
	}

	fn new() -> Self {
		let unknown = Face {
			stride: 1,
			len: 1,
			on: 1,
			off: 1,
		};
		let empty = Self {
			first: 0,
			end: 0,
			default: SCULK_VEIN,
			faces: [unknown; 6],
		};
		let Some(info) = block_by_name("minecraft:sculk_vein") else { return empty };
		let mut faces = [unknown; 6];
		let mut stride = 1;
		// The last property changes fastest.
		for (name, values) in info.properties.iter().rev() {
			let len = values.len() as i32;
			if let Some(i) = ALL_FACES.iter().position(|&face| face_name(face) == *name) {
				let index = |value: &str| values.iter().position(|v| *v == value).map(|i| i as i32);
				let (Some(on), Some(off)) = (index("true"), index("false")) else { return empty };
				faces[i] = Face {
					stride,
					len,
					on,
					off,
				};
			}
			stride *= len;
		}
		Self {
			first: info.first_id,
			end: info.first_id + stride,
			default: info.default_id,
			faces,
		}
	}

	fn contains(&self, state: i32) -> bool {
		(self.first..self.end).contains(&state)
	}

	fn has_face(&self, state: i32, face: BlockFace) -> bool {
		let f = self.faces[face_index(face)];
		self.contains(state) && ((state - self.first) / f.stride) % f.len == f.on
	}

	/// The same vein state with one face changed. Another state does not change.
	fn with_face(&self, state: i32, face: BlockFace, on: bool) -> i32 {
		if !self.contains(state) {
			return state;
		}
		let f = self.faces[face_index(face)];
		let current = ((state - self.first) / f.stride) % f.len;
		let target = if on {
			f.on
		} else {
			f.off
		};
		state + (target - current) * f.stride
	}
}

fn face_index(face: BlockFace) -> usize {
	match face {
		BlockFace::Bottom => 0,
		BlockFace::Top => 1,
		BlockFace::North => 2,
		BlockFace::South => 3,
		BlockFace::West => 4,
		BlockFace::East => 5,
	}
}

fn vein(state: i32) -> bool {
	VeinLayout::get().contains(state)
}

fn is_sculk_behaviour(state: i32) -> bool {
	state == SCULK || vein(state)
}

fn has_face(state: i32, face: BlockFace) -> bool {
	VeinLayout::get().has_face(state, face)
}

fn with_face(state: i32, face: BlockFace, on: bool) -> i32 {
	VeinLayout::get().with_face(state, face, on)
}

/// A water source block. `WATER` is the first water state, `level=0`.
fn source_water(state: i32) -> bool {
	state == WATER
}

fn vein_default() -> i32 {
	VeinLayout::get().default
}

fn can_attach(region: &Region, pos: Pos, face: BlockFace) -> bool {
	is_face_sturdy(block(region, relative(pos, face)), opposite(face))
}

fn regrow(region: &mut Region, pos: Pos, old: i32, faces: u8) {
	let mut state = vein_default();
	for (i, face) in ALL_FACES.into_iter().enumerate() {
		if faces & (1 << i) != 0 && can_attach(region, pos, face) {
			state = with_face(state, face, true);
		}
	}
	if state != vein_default() {
		set(region, pos, with_waterlogged(state, Fluid::of(old) != Fluid::Empty));
	}
}

fn spread_all(region: &mut Region, origin: Pos, source: i32, same_space_only: bool) {
	for from in ALL_FACES {
		if vein(source) && !has_face(source, from) {
			continue;
		}
		for direction in ALL_FACES {
			if direction == from || direction == opposite(from) || (vein(source) && has_face(source, direction)) {
				continue;
			}
			let next = relative(origin, direction);
			let candidates = [(origin, direction), (next, from), (relative(next, from), opposite(direction))];
			let count = if same_space_only {
				1
			} else {
				3
			};
			for (index, (pos, face)) in candidates.into_iter().take(count).enumerate() {
				if let Some(state) = vein_spread_state(region, origin, pos, face, vein_default(), index == 2) {
					set(region, pos, state);
					break;
				}
			}
		}
	}
}

fn place_sculk(region: &mut Region, random: &mut impl RandomSource, pos: Pos, state: i32) -> bool {
	static REPLACEABLE: OnceLock<BlockSet> = OnceLock::new();
	let replaceable = REPLACEABLE.get_or_init(|| BlockSet::tag("minecraft:sculk_replaceable_world_gen"));
	let mut faces = ALL_FACES;
	shuffle(&mut faces, random);
	for face in faces {
		let target = relative(pos, face);
		if has_face(state, face) && replaceable.contains(block(region, target)) {
			set(region, target, SCULK);
			spread_all(region, target, SCULK, false);
			for side in ALL_FACES {
				if side != opposite(face) {
					let neighbor = relative(target, side);
					discharge(region, neighbor, block(region, neighbor));
				}
			}
			return true;
		}
	}
	false
}

fn discharge(region: &mut Region, pos: Pos, mut state: i32) {
	if !vein(state) {
		return;
	}
	for face in ALL_FACES {
		if has_face(state, face) && block(region, relative(pos, face)) == SCULK {
			state = with_face(state, face, false);
		}
	}
	if !ALL_FACES.into_iter().any(|face| has_face(state, face)) {
		state = if Fluid::of(block(region, pos)) == Fluid::Empty {
			AIR
		} else {
			WATER
		};
	}
	set(region, pos, state);
}

fn use_sculk_charge(region: &mut Region, random: &mut impl RandomSource, pos: Pos, origin: Pos, charge: i32) -> i32 {
	if random.next_int_bounded(5) != 0 {
		return charge;
	}
	let distance = distance_squared(pos, origin);
	if distance >= 1.0 && can_grow(region, pos) {
		if random.next_int_bounded(50) < charge {
			let target = relative(pos, Top);
			let growth = if random.next_int_bounded(11) == 0 {
				let state = default_state("minecraft:sculk_shrieker").unwrap_or(SCULK_SHRIEKER);
				with_property(state, "can_summon", "true").unwrap_or(state)
			} else {
				default_state("minecraft:sculk_sensor").unwrap_or(SCULK_SENSOR)
			};
			set(region, target, with_waterlogged(growth, Fluid::of(block(region, target)) != Fluid::Empty));
		}
		return (charge - 50).max(0);
	}
	if random.next_int_bounded(10) == 0 {
		let outer = distance.sqrt() as f32 - 1.0;
		let factor = (outer * outer / 529.0).min(1.0);
		charge
			- if distance < 1.0 {
				1
			} else {
				(charge as f32 * factor * 0.5) as i32
			}
			.max(1)
	} else {
		charge
	}
}

fn can_grow(region: &Region, pos: Pos) -> bool {
	static INHIBITORS: OnceLock<BlockSet> = OnceLock::new();
	let above = block(region, relative(pos, Top));
	if !is_air(above) && !source_water(above) {
		return false;
	}
	let inhibitors = INHIBITORS.get_or_init(|| BlockSet::tag("minecraft:sculk_growth_inhibitors"));
	let mut count = 0;
	for dz in -4..=4 {
		for dy in 0..=2 {
			for dx in -4..=4 {
				if inhibitors.contains(block(region, add(pos, (dx, dy, dz)))) {
					count += 1;
					if count > 2 {
						return false;
					}
				}
			}
		}
	}
	true
}

fn find_transfer(region: &Region, random: &mut impl RandomSource, pos: Pos, origin: Pos) -> Option<Pos> {
	static SUBSTRATE: OnceLock<BlockSet> = OnceLock::new();
	// BlockPos.betweenClosed iterates X first, then Y, then Z.
	const OFFSETS: [Pos; 18] = [
		(0, -1, -1),
		(-1, 0, -1),
		(0, 0, -1),
		(1, 0, -1),
		(0, 1, -1),
		(-1, -1, 0),
		(0, -1, 0),
		(1, -1, 0),
		(-1, 0, 0),
		(1, 0, 0),
		(-1, 1, 0),
		(0, 1, 0),
		(1, 1, 0),
		(0, -1, 1),
		(-1, 0, 1),
		(0, 0, 1),
		(1, 0, 1),
		(0, 1, 1),
	];
	let substrate = SUBSTRATE.get_or_init(|| BlockSet::tag("minecraft:sculk_replaceable"));
	let mut offsets = OFFSETS;
	shuffle(&mut offsets, random);
	let mut transfer = None;
	for offset in offsets {
		let target = add(pos, offset);
		let dx = target.0 - origin.0;
		let dz = target.2 - origin.2;
		let state = block(region, target);
		if dx * dx + dz * dz > 144 || !is_sculk_behaviour(state) || !unobstructed(region, pos, offset) {
			continue;
		}
		transfer = Some(target);
		if vein(state) && ALL_FACES.into_iter().any(|face| has_face(state, face) && substrate.contains(block(region, relative(target, face)))) {
			break;
		}
	}
	transfer
}

fn unobstructed(region: &Region, from: Pos, (dx, dy, dz): Pos) -> bool {
	if dx.abs() + dy.abs() + dz.abs() == 1 {
		return true;
	}
	ALL_FACES.into_iter().any(|face| {
		let (x, y, z) = face_offset(face);
		x * dx + y * dy + z * dz > 0 && !can_attach(region, from, face)
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::worldgen::carver::GenerationContext;
	use crate::worldgen::feature::ProtoChunk;
	use crate::worldgen::random::{Random, WorldgenRandom, XoroshiroRandom};
	use sandstone::protocol::game::world::block_states::{DEEPSLATE, STONE};
	use scaffolding_core::ChunkPos;
	use scaffolding_core::instance::{chunk::Chunk, dimension::DimensionType};

	/// A deep dark area: deepslate with one cave room, then the patches of
	/// `sculk_patch_deep_dark` at random positions. The checksum must not change when the code
	/// gets faster. Run with `--ignored --nocapture` to see the time.
	fn deep_dark_patches() -> u64 {
		let dimension = DimensionType::OVERWORLD;
		let chunks = (-1..=1)
			.flat_map(|z| {
				(-1..=1).map(move |x| {
					ProtoChunk::new(Chunk::new(
						ChunkPos {
							x,
							z,
						},
						&dimension,
					))
				})
			})
			.collect();
		let mut region = Region {
			center: ChunkPos {
				x: 0,
				z: 0,
			},
			chunks,
			seed: 0,
			zoom_seed: 0,
			min_y: dimension.min_y,
			height: dimension.height,
			context: GenerationContext {
				min_y: dimension.min_y,
				height: dimension.height,
			},
			sea_level: dimension.sea_level,
			has_skylight: dimension.has_skylight,
			fast_lava: crate::worldgen::feature::fast_lava(&dimension),
			uncached_biome: &|_, _, _| 0,
			random: None,
			templates: None,
		};
		for x in -16..32 {
			for z in -16..32 {
				for y in -64..0 {
					// A room from y -50 to -40, with pillars of stone.
					let room = (-50..-40).contains(&y) && !(x % 5 == 0 && z % 7 == 0);
					let state = if room {
						AIR
					} else if (x + y + z) % 11 == 0 {
						STONE
					} else {
						DEEPSLATE
					};
					region.set_block_raw(x, y, z, state);
				}
			}
		}
		let patch = SculkPatch {
			charge_count: 10,
			amount_per_charge: 32,
			spread_attempts: 64,
			spread_rounds: 1,
			growth_rounds: 0,
		};
		let mut random = WorldgenRandom::new(Random::Xoroshiro(XoroshiroRandom::new(4242)));
		for _ in 0..256 {
			let x = random.next_int_bounded(16);
			let z = random.next_int_bounded(16);
			let y = -50 + random.next_int_bounded(10);
			patch.place(&mut region, &mut random, (x, y, z));
		}
		let mut hash = 0xcbf2_9ce4_8422_2325u64;
		for x in -16..32 {
			for z in -16..32 {
				for y in -64..0 {
					hash = (hash ^ region.block(x, y, z) as u64).wrapping_mul(0x100_0000_01b3);
				}
			}
		}
		hash ^ random.next_int() as u64
	}

	#[test]
	fn deep_dark_patches_do_not_change() {
		assert_eq!(deep_dark_patches(), 3973020234683089730);
	}

	#[test]
	#[ignore]
	fn deep_dark_patches_time() {
		let start = std::time::Instant::now();
		let rounds = 5;
		for _ in 0..rounds {
			deep_dark_patches();
		}
		println!("sculk_patch_deep_dark x256: {:?} per chunk", start.elapsed() / rounds);
	}
}
