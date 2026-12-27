//! The shapes and the area operations of the commands: spheres, cylinders, pyramids, lines,
//! smoothing, hollow objects, trees and flood fills.

use crate::edit::EditSession;
use crate::pattern::{Mask, Pattern, is_solid};
use crate::region::Cuboid;
use scaffolding_core::instance::block::{block_name, default_state, is_air, parse_state};
use scaffolding_core::{BlockPos, CommandError};
use std::collections::{HashSet, VecDeque};

type EditResult<T = usize> = Result<T, CommandError>;

/// A sphere or an ellipsoid with radii on X, Y and Z. A hollow sphere has only the shell.
pub fn sphere(edit: &mut EditSession, center: BlockPos, pattern: &Pattern, radius: (f64, f64, f64), filled: bool) -> EditResult {
	let (rx, ry, rz) = (radius.0 + 0.5, radius.1 + 0.5, radius.2 + 0.5);
	let inside = |x: f64, y: f64, z: f64| (x / rx).powi(2) + (y / ry).powi(2) + (z / rz).powi(2) <= 1.0;
	let (cx, cy, cz) = (rx.ceil() as i32, ry.ceil() as i32, rz.ceil() as i32);
	let before = edit.changed();
	for x in -cx..=cx {
		for y in -cy..=cy {
			for z in -cz..=cz {
				let (fx, fy, fz) = (x as f64, y as f64, z as f64);
				if !inside(fx, fy, fz) {
					continue;
				}
				let shell = !inside(fx + 1.0, fy, fz) || !inside(fx - 1.0, fy, fz) || !inside(fx, fy + 1.0, fz) || !inside(fx, fy - 1.0, fz) || !inside(fx, fy, fz + 1.0) || !inside(fx, fy, fz - 1.0);
				if filled || shell {
					edit.set_pattern(center.offset(x, y, z), pattern)?;
				}
			}
		}
	}
	Ok(edit.changed() - before)
}

/// A cylinder with radii on X and Z, from `base` up (or down, for a negative height).
pub fn cylinder(edit: &mut EditSession, base: BlockPos, pattern: &Pattern, radius: (f64, f64), height: i32, filled: bool) -> EditResult {
	let (rx, rz) = (radius.0 + 0.5, radius.1 + 0.5);
	let inside = |x: f64, z: f64| (x / rx).powi(2) + (z / rz).powi(2) <= 1.0;
	let (cx, cz) = (rx.ceil() as i32, rz.ceil() as i32);
	let (y0, y1) = if height >= 0 {
		(0, height.max(1) - 1)
	} else {
		(height + 1, 0)
	};
	let before = edit.changed();
	for x in -cx..=cx {
		for z in -cz..=cz {
			let (fx, fz) = (x as f64, z as f64);
			if !inside(fx, fz) {
				continue;
			}
			let shell = !inside(fx + 1.0, fz) || !inside(fx - 1.0, fz) || !inside(fx, fz + 1.0) || !inside(fx, fz - 1.0);
			if !filled && !shell {
				continue;
			}
			for y in y0..=y1 {
				edit.set_pattern(base.offset(x, y, z), pattern)?;
			}
		}
	}
	Ok(edit.changed() - before)
}

/// A pyramid with its base at `base` and `size` layers.
pub fn pyramid(edit: &mut EditSession, base: BlockPos, pattern: &Pattern, size: i32, filled: bool) -> EditResult {
	let before = edit.changed();
	for y in 0..size {
		let r = size - 1 - y;
		for x in -r..=r {
			for z in -r..=r {
				let edge = x.abs() == r || z.abs() == r || y == 0;
				if filled || edge {
					edit.set_pattern(base.offset(x, y, z), pattern)?;
				}
			}
		}
	}
	Ok(edit.changed() - before)
}

/// A line from `a` to `b`. A thickness above 0 puts a ball of that radius at each point.
pub fn line(edit: &mut EditSession, a: BlockPos, b: BlockPos, pattern: &Pattern, thickness: i32) -> EditResult {
	let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
	let steps = dx.abs().max(dy.abs()).max(dz.abs()).max(1);
	let mut points = Vec::with_capacity(steps as usize + 1);
	for i in 0..=steps {
		let t = i as f64 / steps as f64;
		let point = BlockPos::new(a.x + (dx as f64 * t).round() as i32, a.y + (dy as f64 * t).round() as i32, a.z + (dz as f64 * t).round() as i32);
		if points.last() != Some(&point) {
			points.push(point);
		}
	}
	let before = edit.changed();
	let mut done = HashSet::new();
	let r = thickness.max(0);
	for point in points {
		for x in -r..=r {
			for y in -r..=r {
				for z in -r..=r {
					if x * x + y * y + z * z > r * r {
						continue;
					}
					let pos = point.offset(x, y, z);
					if done.insert(pos) {
						edit.set_pattern(pos, pattern)?;
					}
				}
			}
		}
	}
	Ok(edit.changed() - before)
}

/// The Y of the highest block of a column in the region that the mask accepts (or that is solid),
/// or `None` if the column has none.
fn column_height(edit: &mut EditSession, x: i32, z: i32, region: &Cuboid, mask: Option<&Mask>) -> Option<i32> {
	(region.min.y..=region.max.y).rev().find(|y| {
		let state = edit.get_or_air(BlockPos::new(x, *y, z));
		match mask {
			Some(mask) => mask.test(state),
			None => is_solid(state) && !is_air(state),
		}
	})
}

/// Smooth the ground of a region: a blur of the height map, the same as WorldEdit `//smooth`.
pub fn smooth(edit: &mut EditSession, region: Cuboid, iterations: i32, mask: Option<&Mask>) -> EditResult {
	let (w, _, l) = region.size();
	let (w, l) = (w as usize, l as usize);
	let mut heights: Vec<Option<f64>> = Vec::with_capacity(w * l);
	for z in region.min.z..=region.max.z {
		for x in region.min.x..=region.max.x {
			heights.push(column_height(edit, x, z, &region, mask).map(|h| h as f64));
		}
	}
	let original = heights.clone();
	// A Gaussian kernel of size 5 with sigma 1.
	let kernel: Vec<(i32, i32, f64)> = (-2..=2).flat_map(|dz| (-2..=2).map(move |dx| (dx, dz, (-((dx * dx + dz * dz) as f64) / 2.0).exp()))).collect();
	for _ in 0..iterations.max(1) {
		let mut next = heights.clone();
		for z in 0..l {
			for x in 0..w {
				if heights[x + z * w].is_none() {
					continue;
				}
				let (mut sum, mut weight) = (0.0, 0.0);
				for (dx, dz, k) in &kernel {
					let (nx, nz) = (x as i32 + dx, z as i32 + dz);
					if nx < 0 || nz < 0 || nx >= w as i32 || nz >= l as i32 {
						continue;
					}
					if let Some(h) = heights[nx as usize + nz as usize * w] {
						sum += h * k;
						weight += k;
					}
				}
				next[x + z * w] = Some(sum / weight);
			}
		}
		heights = next;
	}

	let before = edit.changed();
	for z in 0..l {
		for x in 0..w {
			let (Some(old), Some(new)) = (original[x + z * w], heights[x + z * w]) else { continue };
			let (old, new) = (old as i32, (new.round() as i32).clamp(region.min.y, region.max.y));
			if old == new {
				continue;
			}
			let (bx, bz) = (region.min.x + x as i32, region.min.z + z as i32);
			let top = edit.get_or_air(BlockPos::new(bx, old, bz));
			if new > old {
				let below = edit.get_or_air(BlockPos::new(bx, old - 1, bz));
				let fill = if is_solid(below) {
					below
				} else {
					top
				};
				for y in old..new {
					edit.set(BlockPos::new(bx, y, bz), fill)?;
				}
				edit.set(BlockPos::new(bx, new, bz), top)?;
			} else {
				edit.set(BlockPos::new(bx, new, bz), top)?;
				for y in new + 1..=old {
					edit.set(BlockPos::new(bx, y, bz), 0)?;
				}
			}
		}
	}
	Ok(edit.changed() - before)
}

/// The positions in a region that the outside air can get to: a flood fill of the blocks that
/// are not solid, from the faces of the region.
fn outside(edit: &mut EditSession, region: &Cuboid) -> HashSet<BlockPos> {
	let mut seen = HashSet::new();
	let mut queue = VecDeque::new();
	for pos in region.iter().filter(|p| region.is_face(*p, false)) {
		if !is_solid(edit.get_or_air(pos)) && seen.insert(pos) {
			queue.push_back(pos);
		}
	}
	while let Some(pos) = queue.pop_front() {
		for next in pos.neighbors() {
			if region.contains(next) && !seen.contains(&next) && !is_solid(edit.get_or_air(next)) {
				seen.insert(next);
				queue.push_back(next);
			}
		}
	}
	seen
}

/// Make the objects in a region hollow: keep a shell of `thickness` blocks and fill the inside
/// with the pattern.
pub fn hollow(edit: &mut EditSession, region: Cuboid, thickness: i32, pattern: &Pattern) -> EditResult {
	let outside = outside(edit, &region);
	let in_object = |p: &BlockPos| region.contains(*p) && !outside.contains(p);
	// Peel the shell one layer at a time, from the outside in. The faces of the region count as
	// outside, so an object that touches them keeps its shell there.
	let mut shell: HashSet<BlockPos> = HashSet::new();
	let mut layer: HashSet<BlockPos> = region
		.iter()
		.filter(|p| in_object(p) && (region.is_face(*p, false) || p.neighbors().iter().any(|n| outside.contains(n))))
		.collect();
	for _ in 0..thickness.max(1) {
		shell.extend(layer.iter().copied());
		let mut next = HashSet::new();
		for pos in &layer {
			for n in pos.neighbors() {
				if in_object(&n) && !shell.contains(&n) {
					next.insert(n);
				}
			}
		}
		layer = next;
	}
	let before = edit.changed();
	for pos in region.iter() {
		if in_object(&pos) && !shell.contains(&pos) {
			edit.set_pattern(pos, pattern)?;
		}
	}
	Ok(edit.changed() - before)
}

/// The highest block of a column in a region that is not air, or `None`.
pub fn top_block(edit: &mut EditSession, x: i32, z: i32, min_y: i32, max_y: i32) -> Option<(i32, i32)> {
	(min_y..=max_y).rev().find_map(|y| {
		let state = edit.get_or_air(BlockPos::new(x, y, z));
		(!is_air(state)).then_some((y, state))
	})
}

fn is_named(state: i32, names: &[&str]) -> bool {
	block_name(state).and_then(|n| n.strip_prefix("minecraft:")).is_some_and(|n| names.contains(&n))
}

/// The tree types of `//forest`.
pub const TREE_TYPES: &[&str] = &["oak", "birch", "spruce", "jungle", "acacia", "dark_oak", "cherry", "mangrove"];

/// Put one simple tree with its trunk at `base`.
pub fn tree(edit: &mut EditSession, base: BlockPos, kind: &str) -> EditResult {
	let log = default_state(&format!("{kind}_log")).ok_or_else(|| CommandError::new(format!("Unknown tree type: {kind}")))?;
	let leaves = parse_state(&format!("{kind}_leaves[persistent=true]")).ok_or_else(|| CommandError::new(format!("Unknown tree type: {kind}")))?;
	let height = 4 + edit.rng.below(3) as i32;
	let before = edit.changed();
	for y in height - 3..=height {
		let r: i32 = if y >= height - 1 {
			1
		} else {
			2
		};
		for x in -r..=r {
			for z in -r..=r {
				// Round the corners, at random on the lower layers.
				if x.abs() == r && z.abs() == r && (y >= height - 1 || edit.rng.below(2) == 0) {
					continue;
				}
				let pos = base.offset(x, y, z);
				if is_air(edit.get_or_air(pos)) {
					edit.set(pos, leaves)?;
				}
			}
		}
	}
	for y in 0..height {
		edit.set(base.offset(0, y, 0), log)?;
	}
	Ok(edit.changed() - before)
}

/// Put trees on the grass and dirt of a region. `density` is the chance (0 to 1) for each
/// column.
pub fn forest(edit: &mut EditSession, region: Cuboid, kind: &str, density: f64) -> EditResult<usize> {
	let mut trees = 0;
	for (x, z) in region.columns() {
		if edit.rng.next_f64() >= density {
			continue;
		}
		let Some((y, ground)) = top_block(edit, x, z, region.min.y, region.max.y) else { continue };
		if !is_named(ground, &["grass_block", "dirt", "podzol", "coarse_dirt", "moss_block"]) {
			continue;
		}
		let base = BlockPos::new(x, y + 1, z);
		// Keep a space between the trunks.
		let crowded = (-1..=1).any(|dx| (-1..=1).any(|dz| !is_air(edit.get_or_air(base.offset(dx, 0, dz)))));
		if crowded {
			continue;
		}
		tree(edit, base, kind)?;
		trees += 1;
	}
	Ok(trees)
}

/// Put grass and flowers on the grass blocks of a region.
pub fn flora(edit: &mut EditSession, region: Cuboid, density: f64) -> EditResult {
	let grass = default_state("short_grass").or_else(|| default_state("grass")).unwrap_or(0);
	let flowers: Vec<i32> = ["dandelion", "poppy", "blue_orchid", "allium", "azure_bluet", "oxeye_daisy", "cornflower"]
		.iter()
		.filter_map(|f| default_state(f))
		.collect();
	let before = edit.changed();
	for (x, z) in region.columns() {
		if edit.rng.next_f64() >= density {
			continue;
		}
		let Some((y, ground)) = top_block(edit, x, z, region.min.y, region.max.y) else { continue };
		if !is_named(ground, &["grass_block"]) {
			continue;
		}
		let pos = BlockPos::new(x, y + 1, z);
		if !region.contains(pos) || !is_air(edit.get_or_air(pos)) {
			continue;
		}
		let plant = if edit.rng.below(10) == 0 && !flowers.is_empty() {
			flowers[edit.rng.below(flowers.len() as u32) as usize]
		} else {
			grass
		};
		edit.set(pos, plant)?;
	}
	Ok(edit.changed() - before)
}

/// A flood fill from `start` over the blocks that `accept` takes, in a horizontal radius and to
/// a depth below the start. The fill does not go above the start.
pub fn flood(edit: &mut EditSession, start: BlockPos, radius: i32, depth: i32, accept: impl Fn(i32) -> bool) -> Vec<BlockPos> {
	let mut seen = HashSet::new();
	let mut out = Vec::new();
	let mut queue = VecDeque::new();
	if accept(edit.get_or_air(start)) {
		seen.insert(start);
		queue.push_back(start);
	}
	let r2 = radius * radius;
	while let Some(pos) = queue.pop_front() {
		out.push(pos);
		for next in [
			pos.offset(1, 0, 0),
			pos.offset(-1, 0, 0),
			pos.offset(0, 0, 1),
			pos.offset(0, 0, -1),
			pos.offset(0, -1, 0),
			pos.offset(0, 1, 0),
		] {
			let (dx, dz) = (next.x - start.x, next.z - start.z);
			if dx * dx + dz * dz > r2 || next.y > start.y || start.y - next.y >= depth || seen.contains(&next) {
				continue;
			}
			if let Some(state) = edit.get(next)
				&& accept(state)
			{
				seen.insert(next);
				queue.push_back(next);
			}
		}
	}
	out
}

/// A flood fill in a sphere: the blocks that `accept` takes and that touch the start.
pub fn flood_sphere(edit: &mut EditSession, start: BlockPos, radius: i32, accept: impl Fn(i32) -> bool) -> Vec<BlockPos> {
	let mut seen = HashSet::new();
	let mut out = Vec::new();
	let mut queue = VecDeque::new();
	let r2 = radius * radius;
	for pos in std::iter::once(start).chain(start.neighbors()) {
		if accept(edit.get_or_air(pos)) && seen.insert(pos) {
			queue.push_back(pos);
		}
	}
	while let Some(pos) = queue.pop_front() {
		out.push(pos);
		for next in pos.neighbors() {
			let (dx, dy, dz) = (next.x - start.x, next.y - start.y, next.z - start.z);
			if dx * dx + dy * dy + dz * dz > r2 || seen.contains(&next) {
				continue;
			}
			if let Some(state) = edit.get(next)
				&& accept(state)
			{
				seen.insert(next);
				queue.push_back(next);
			}
		}
	}
	out
}
