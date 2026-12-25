//! The fixed decoration order (`DecorationOrder::Fixed`, milestone 16): the finished chunks do
//! not depend on the order of the requests, on the number of workers, or on the cache.
//!
//! The decoration of a chunk reads and writes the 9 chunks of its area, so two decorations
//! interact only if their areas overlap (the chunks are at most 2 chunks apart). Each chunk has a
//! phase from 0 to 8 from its X and Z modulo 3 (`phase`). Two chunks with the same phase are at
//! least 3 chunks apart, so their areas do not overlap. The rule is:
//!
//! > Of two chunks whose areas overlap, the chunk with the lower phase is decorated first.
//!
//! Before the stage decorates a chunk, it decorates each overlapping chunk with a lower phase
//! (`before`), and these chunks do the same. The phase goes down at each step, so this stops
//! after at most 8 steps. The order of the phases is the order with the smallest number of extra
//! decorations at the border of a square area.
//!
//! Each area of 3 x 3 chunks has each phase one time. So the 9 neighbors of a chunk are
//! decorated in the order of their phases, and the state of a chunk is set by its level: the
//! number of its neighbors that are decorated. The decoration of a chunk with phase `p` takes the
//! 9 chunks of its area at level `p` and gives them level `p + 1`. A chunk at level 9 does not
//! change again.
//!
//! The stage keeps these rules:
//!
//! - The decorated set is closed: if a chunk is decorated, each overlapping chunk with a lower
//!   phase is decorated. Thus the decorated neighbors of a chunk are the first neighbors in the
//!   order of the phases, and a cached chunk has the level of its decorated neighbors.
//! - The cache can remove any chunk that is not busy. A removed chunk that is needed again is
//!   made again in a local cache from the terrain, with the same decorations in the same order
//!   (`raise`).
//! - The stage forgets a decorated chunk only if no chunk of its area is cached or busy, and no
//!   overlapping chunk with a higher phase is decorated (`evict_fixed`). Then the chunk is
//!   decorated again as a new chunk when it is needed, with the same result.
//!
//! The postprocessing of a chunk reads its 8 neighbors, so it needs these neighbors at level 9:
//! the 5 x 5 chunks around the chunk are decorated before the chunk is finished. The cached
//! chunks are never postprocessed. A finished chunk is a postprocessed copy.
//!
//! A request runs its cascade in parallel (`run_cascade`). It finds all the chunks that the
//! cascade decorates (`cascade`), makes the terrain of their areas on the helper threads, then
//! decorates the chunks one phase at a time, with the chunks of one phase in parallel. The areas
//! of two chunks with the same phase do not overlap, and each chunk waits for the chunks before
//! it (`decorate_one`), so the result is the same as in one thread.

use super::{Busy, CachedChunk, Claimed, FeatureCache, FeatureStage, ProtoChunk, SharedTerrain, TerrainSource, neighbors};
use scaffolding_core::{Chunk, ChunkPos};
use std::borrow::Cow;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::atomic::Ordering;

/// The phase of each chunk position, by X modulo 3, then Z modulo 3.
const PHASES: [[u8; 3]; 3] = [[0, 1, 2], [4, 5, 3], [7, 6, 8]];

/// The level of a chunk whose 9 neighbors are decorated.
const FULL_LEVEL: u8 = 9;

/// The phase of a chunk: of two chunks whose areas overlap, the chunk with the lower phase is
/// decorated first.
pub(super) fn phase(pos: ChunkPos) -> u8 {
	PHASES[pos.x.rem_euclid(3) as usize][pos.z.rem_euclid(3) as usize]
}

/// The chunks at most 2 chunks away from `pos` (the 5 x 5 chunks), `pos` included.
fn within_two(pos: ChunkPos) -> impl Iterator<Item = ChunkPos> {
	(-2..=2).flat_map(move |dz| (-2..=2).map(move |dx| ChunkPos::new(pos.x + dx, pos.z + dz)))
}

/// The chunks that are decorated before `pos`: the overlapping chunks with a lower phase.
fn before(pos: ChunkPos) -> impl Iterator<Item = ChunkPos> {
	let p = phase(pos);
	within_two(pos).filter(move |n| phase(*n) < p)
}

/// The chunks that are decorated after `pos`: the overlapping chunks with a higher phase.
fn after(pos: ChunkPos) -> impl Iterator<Item = ChunkPos> {
	let p = phase(pos);
	within_two(pos).filter(move |n| phase(*n) > p)
}

/// The neighbor of `pos` with the phase `p`. Each area of 3 x 3 chunks has each phase one time.
fn neighbor_with_phase(pos: ChunkPos, p: u8) -> Option<ChunkPos> {
	neighbors(pos).find(|n| phase(*n) == p)
}

/// The chunks of a local cache, with their levels.
type Local = HashMap<ChunkPos, (ProtoChunk, u8)>;

impl FeatureStage {
	/// Decorate `pos` in the fixed order, if it is not decorated yet: first the chunks that come
	/// before it (`before`), then the chunk.
	pub(super) fn ensure_decorated(&self, source: &dyn TerrainSource, pos: ChunkPos) {
		let plan = Self::cascade(&self.lock(), [pos]);
		self.run_cascade(source, plan);
	}

	/// The chunks of `targets` that are not decorated, and the chunks that must be decorated before
	/// them, recursively. The decorated set is closed, so the search stops at a decorated chunk.
	fn cascade(cache: &FeatureCache, targets: impl IntoIterator<Item = ChunkPos>) -> Vec<ChunkPos> {
		let mut seen: HashSet<ChunkPos> = HashSet::new();
		let mut stack: Vec<ChunkPos> = targets.into_iter().collect();
		let mut plan = Vec::new();
		while let Some(p) = stack.pop() {
			if cache.decorated.contains(&p) || !seen.insert(p) {
				continue;
			}
			plan.push(p);
			stack.extend(before(p));
		}
		plan
	}

	/// Decorate the chunks of a cascade: make the terrain of their areas in parallel, then decorate
	/// one phase at a time, with the chunks of one phase in parallel. The handles of the terrain
	/// stay here until the cascade is done, so the shared terrain cache does not remove terrain that
	/// the cascade still needs.
	fn run_cascade(&self, source: &dyn TerrainSource, plan: Vec<ChunkPos>) {
		if plan.is_empty() {
			return;
		}
		let t = &self.timings;
		t.cascades.fetch_add(1, Ordering::Relaxed);
		t.cascade_chunks.fetch_add(plan.len() as u64, Ordering::Relaxed);
		t.largest_cascade.fetch_max(plan.len() as u64, Ordering::Relaxed);
		let fetch: Vec<ChunkPos> = {
			let cache = self.lock();
			let mut seen = HashSet::new();
			plan.iter()
				.flat_map(|p| neighbors(*p))
				.filter(|p| !cache.chunks.contains_key(p) && !cache.busy.contains(p) && seen.insert(*p))
				.collect()
		};
		let prefetched: HashMap<ChunkPos, SharedTerrain> = fetch.iter().map(|p| (*p, self.terrain_handle(*p))).collect();
		self.make_terrain(source, &fetch, &prefetched);
		let mut by_phase: [Vec<ChunkPos>; 9] = Default::default();
		for p in plan {
			by_phase[phase(p) as usize].push(p);
		}
		for chunks in &by_phase {
			self.parallel_for(chunks, |p| self.decorate_one(source, *p, &prefetched));
		}
	}

	/// Make the terrain of the chunks of `fetch` that have none yet, in parallel.
	fn make_terrain(&self, source: &dyn TerrainSource, fetch: &[ChunkPos], prefetched: &HashMap<ChunkPos, SharedTerrain>) {
		let todo: Vec<(ChunkPos, &SharedTerrain)> = fetch.iter().filter_map(|p| prefetched.get(p).filter(|t| t.get().is_none()).map(|t| (*p, t))).collect();
		self.parallel_for(&todo, |(p, terrain)| {
			terrain.get_or_init(|| self.timings.terrain.time(|| source.terrain(*p)));
		});
	}

	/// Decorate one chunk whose earlier chunks (`before`) are decorated, if it is not decorated
	/// yet. If another worker forgot an earlier chunk, this decorates it again first. If another
	/// worker is decorating `pos`, this returns at once. The 9 chunks of that decoration are busy,
	/// so a decoration that overlaps it waits.
	fn decorate_one(&self, source: &dyn TerrainSource, pos: ChunkPos, shared: &HashMap<ChunkPos, SharedTerrain>) {
		let area: Vec<ChunkPos> = neighbors(pos).collect();
		let level = phase(pos);
		loop {
			let (missing, fetch): (Vec<ChunkPos>, Vec<ChunkPos>) = {
				let cache = self.lock();
				if cache.decorated.contains(&pos) {
					return;
				}
				let missing: Vec<ChunkPos> = before(pos).filter(|p| !cache.decorated.contains(p)).collect();
				let fetch = if missing.is_empty() {
					Self::restore_terrain(&cache, &area)
				} else {
					Vec::new()
				};
				(missing, fetch)
			};
			if !missing.is_empty() {
				let plan = Self::cascade(&self.lock(), missing);
				self.run_cascade(source, plan);
				continue;
			}
			// Make the terrain of the new chunks with no chunk busy, so that other workers can
			// decorate near chunks at the same time.
			let prefetched: Cow<HashMap<ChunkPos, SharedTerrain>> = if fetch.iter().all(|p| shared.contains_key(p)) {
				Cow::Borrowed(shared)
			} else {
				let mut own = shared.clone();
				for p in &fetch {
					own.entry(*p).or_insert_with(|| self.terrain_handle(*p));
				}
				Cow::Owned(own)
			};
			self.make_terrain(source, &fetch, &prefetched);

			let mut cache = self.wait_free(self.lock(), &area);
			if cache.decorated.contains(&pos) {
				return;
			}
			// Another worker can forget a chunk of `before` while this worker waits.
			if before(pos).any(|p| !cache.decorated.contains(&p)) {
				continue;
			}
			let claimed = cache.claim(&area);
			cache.decorated.insert(pos);
			drop(cache);
			let busy = Busy {
				stage: self,
				area: area.clone(),
			};
			let (protos, local) = self.take_claimed(source, &area, claimed, level, &prefetched);
			let protos = self.decorate(source, pos, protos);
			let mut cache = self.lock();
			Self::put_back(&mut cache, &area, protos);
			Self::keep_local(&mut cache, local);
			busy.release(&mut cache);
			return;
		}
	}

	/// `generate` in the fixed order: decorate the 5 x 5 chunks around `pos`, then postprocess a
	/// copy of the chunk.
	pub(super) fn generate_fixed(&self, source: &dyn TerrainSource, pos: ChunkPos, out: &mut Chunk) {
		let area: Vec<ChunkPos> = neighbors(pos).collect();
		loop {
			let plan = Self::cascade(&self.lock(), within_two(pos));
			self.run_cascade(source, plan);
			// Make the terrain of the restores with no chunk busy, in parallel.
			let fetch = Self::restore_terrain(&self.lock(), &area);
			let prefetched: HashMap<ChunkPos, SharedTerrain> = fetch.iter().map(|p| (*p, self.terrain_handle(*p))).collect();
			self.make_terrain(source, &fetch, &prefetched);
			let mut cache = self.wait_free(self.lock(), &area);
			// Another worker can forget a decorated chunk while this worker waits.
			if within_two(pos).any(|p| !cache.decorated.contains(&p)) {
				continue;
			}
			let claimed = cache.claim(&area);
			drop(cache);
			let busy = Busy {
				stage: self,
				area: area.clone(),
			};
			let (protos, local) = self.take_claimed(source, &area, claimed, FULL_LEVEL, &prefetched);
			// The postprocessing changes only the center chunk. The cache keeps the chunk before
			// the postprocessing, because the postprocessing of its neighbors reads it.
			let center = protos[4].clone();
			let mut protos = self.finish(source, pos, protos);
			out.copy_from(protos[4].chunk());
			protos[4] = center;
			let mut cache = self.lock();
			Self::put_back(&mut cache, &area, protos);
			Self::keep_local(&mut cache, local);
			busy.release(&mut cache);
			self.evict_fixed(&mut cache);
			return;
		}
	}

	/// The chunks whose terrain `take_claimed` needs to claim `area` now: the chunks of the area
	/// that are not in the cache, and for a chunk that must be restored, all the chunks of its
	/// restore (`raise`). A restore can need the terrain of more than 100 chunks. The caller makes
	/// this terrain in parallel before it claims the area, so that the restore does not make it
	/// one chunk at a time while the area is busy. Another worker can change the cache after this,
	/// so the list is only a prefetch: a chunk that is not in it is made when it is needed.
	fn restore_terrain(cache: &FeatureCache, area: &[ChunkPos]) -> Vec<ChunkPos> {
		let mut levels: HashMap<ChunkPos, u8> = HashMap::new();
		let mut order: Vec<ChunkPos> = Vec::new();
		for &p in area {
			if cache.chunks.contains_key(&p) || cache.busy.contains(&p) {
				continue;
			}
			let level = neighbors(p).filter(|n| cache.decorated.contains(n)).count() as u8;
			Self::plan_raise(&mut levels, &mut order, p, level);
		}
		// A restore makes each chunk of its local cache from the terrain, also the chunks that the
		// shared cache has.
		order
	}

	/// `raise` with only the levels: add each chunk that the restore makes from its terrain to
	/// `order`.
	fn plan_raise(levels: &mut HashMap<ChunkPos, u8>, order: &mut Vec<ChunkPos>, pos: ChunkPos, level: u8) {
		loop {
			let current = *levels.entry(pos).or_insert_with(|| {
				order.push(pos);
				0
			});
			if current >= level {
				return;
			}
			let Some(n) = neighbor_with_phase(pos, current) else { return };
			let p = phase(n);
			for m in neighbors(n) {
				Self::plan_raise(levels, order, m, p);
			}
			for m in neighbors(n) {
				levels.insert(m, p + 1);
			}
		}
	}

	/// Put the chunks of an area back into the cache.
	fn put_back(cache: &mut FeatureCache, area: &[ChunkPos], protos: Vec<ProtoChunk>) {
		for (p, proto) in area.iter().zip(protos) {
			cache.insert(
				*p,
				CachedChunk {
					proto,
					finished: false,
					used: 0,
				},
			);
		}
	}

	/// Put the chunks of a local cache into the cache, if the cache does not have them and their
	/// level is the level that the decorated set gives them. Then the next decorations near these
	/// chunks do not make them again.
	fn keep_local(cache: &mut FeatureCache, local: Local) {
		for (pos, (proto, level)) in local {
			if cache.chunks.contains_key(&pos) || cache.busy.contains(&pos) {
				continue;
			}
			if neighbors(pos).filter(|n| cache.decorated.contains(n)).count() == level as usize {
				cache.insert(
					pos,
					CachedChunk {
						proto,
						finished: false,
						used: 0,
					},
				);
			}
		}
	}

	/// The chunks that a worker claimed, each at `level`, and the other chunks of the local cache.
	/// A chunk that was not in the cache is made from its terrain, with the decorations of its
	/// first `level` neighbors in a local cache. The chunks made here share one local cache.
	fn take_claimed(
		&self,
		source: &dyn TerrainSource,
		area: &[ChunkPos],
		claimed: Vec<Claimed>,
		level: u8,
		prefetched: &HashMap<ChunkPos, SharedTerrain>,
	) -> (Vec<ProtoChunk>, Local) {
		let mut local = Local::new();
		let claimed: Vec<Option<ProtoChunk>> = claimed
			.into_iter()
			.zip(area)
			.map(|(claimed, p)| match claimed {
				Claimed::Cached(cached) => Some(cached.proto),
				Claimed::Make(decorated) => {
					debug_assert_eq!(decorated.len(), level as usize, "the decorated neighbors of {p:?}");
					self.raise(source, &mut local, *p, level, prefetched);
					None
				}
			})
			.collect();
		let protos = claimed
			.into_iter()
			.zip(area)
			.map(|(proto, p)| match proto {
				Some(proto) => proto,
				None => match local.remove(p) {
					Some((proto, _)) => proto,
					None => ProtoChunk::from_terrain(self.terrain(source, *p, prefetched)),
				},
			})
			.collect();
		(protos, local)
	}

	/// Bring a chunk of a local cache to `level`: make it from its terrain if it is not there, then
	/// decorate its neighbors in the order of their phases.
	fn raise(&self, source: &dyn TerrainSource, local: &mut Local, pos: ChunkPos, level: u8, prefetched: &HashMap<ChunkPos, SharedTerrain>) {
		loop {
			let current = match local.get(&pos) {
				Some((_, current)) => *current,
				None => {
					local.insert(pos, (ProtoChunk::from_terrain(self.terrain(source, pos, prefetched)), 0));
					0
				}
			};
			if current >= level {
				return;
			}
			let Some(n) = neighbor_with_phase(pos, current) else { return };
			self.decorate_local(source, local, n, prefetched);
		}
	}

	/// Decorate a chunk of a local cache: bring its area to its phase, then decorate it.
	fn decorate_local(&self, source: &dyn TerrainSource, local: &mut Local, pos: ChunkPos, prefetched: &HashMap<ChunkPos, SharedTerrain>) {
		let p = phase(pos);
		for n in neighbors(pos) {
			self.raise(source, local, n, p, prefetched);
		}
		let protos = neighbors(pos)
			.map(|n| match local.remove(&n) {
				Some((proto, level)) => {
					debug_assert_eq!(level, p, "the level of {n:?} before the decoration of {pos:?}");
					proto
				}
				None => ProtoChunk::from_terrain(self.terrain(source, n, prefetched)),
			})
			.collect();
		self.timings.restores.fetch_add(1, Ordering::Relaxed);
		let protos = self.decorate(source, pos, protos);
		for (n, proto) in neighbors(pos).zip(protos) {
			local.insert(n, (proto, p + 1));
		}
	}

	/// Remove the least recently used chunks until the cache has `capacity` chunks, then forget
	/// the decorated chunks that the rules allow (see the module documentation), from the highest
	/// phase down.
	fn evict_fixed(&self, cache: &mut FeatureCache) {
		if cache.chunks.len() <= self.capacity {
			return;
		}
		let FeatureCache {
			chunks,
			decorated,
			busy,
			..
		} = cache;
		let mut by_use: Vec<(u64, ChunkPos)> = chunks.iter().map(|(pos, c)| (c.used, *pos)).collect();
		let excess = chunks.len() - self.capacity;
		by_use.select_nth_unstable(excess - 1);
		by_use.truncate(excess);
		let mut heap: BinaryHeap<(u8, i32, i32)> = BinaryHeap::new();
		for &(_, p) in &by_use {
			chunks.remove(&p);
		}
		self.timings.evicted.fetch_add(by_use.len() as u64, Ordering::Relaxed);
		for (_, p) in by_use {
			for d in neighbors(p).filter(|d| decorated.contains(d)) {
				heap.push((phase(d), d.x, d.z));
			}
		}
		let has_chunks = |d: ChunkPos| neighbors(d).any(|n| chunks.contains_key(&n) || busy.contains(&n));
		let mut kept: HashSet<ChunkPos> = HashSet::new();
		while let Some((_, x, z)) = heap.pop() {
			let d = ChunkPos::new(x, z);
			if !decorated.contains(&d) || kept.contains(&d) {
				continue;
			}
			if has_chunks(d) {
				kept.insert(d);
				continue;
			}
			let later: Vec<ChunkPos> = after(d).filter(|e| decorated.contains(e)).collect();
			if later.is_empty() {
				decorated.remove(&d);
				self.timings.forgotten.fetch_add(1, Ordering::Relaxed);
				for e in before(d).filter(|e| decorated.contains(e) && !kept.contains(e)) {
					heap.push((phase(e), e.x, e.z));
				}
			} else if later.iter().any(|e| kept.contains(e)) {
				kept.insert(d);
			} else {
				// Check the later chunks first (they have higher phases), then this chunk again.
				heap.push((phase(d), x, z));
				for e in later {
					heap.push((phase(e), e.x, e.z));
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::worldgen::carver::GenerationContext;
	use crate::worldgen::feature::TerrainChunk;
	use crate::worldgen::feature::end::end_feature_steps;
	use crate::worldgen::structure::StructureStart;
	use scaffolding_core::instance::dimension::DimensionType;
	use std::sync::atomic::{AtomicUsize, Ordering};

	/// Empty chunks, with counts of the terrain chunks and of the decorations.
	#[derive(Default)]
	struct Counting {
		terrain: AtomicUsize,
		decorations: AtomicUsize,
	}

	impl TerrainSource for Counting {
		fn terrain(&self, pos: ChunkPos) -> TerrainChunk {
			self.terrain.fetch_add(1, Ordering::Relaxed);
			Chunk::new(pos, &DimensionType::THE_END).into()
		}

		fn uncached_noise_biome(&self, _: i32, _: i32, _: i32) -> i32 {
			0
		}

		fn structure_starts(&self, _pos: ChunkPos) -> Vec<StructureStart> {
			self.decorations.fetch_add(1, Ordering::Relaxed);
			Vec::new()
		}
	}

	fn stage(capacity: usize) -> FeatureStage {
		let dimension = DimensionType::THE_END;
		let context = GenerationContext {
			min_y: dimension.min_y,
			height: dimension.height,
		};
		let mut stage = FeatureStage::new(1, dimension, context, end_feature_steps());
		stage.set_cache_capacity(capacity);
		stage
	}

	/// The work of a view distance of 12: the first area, then a flight of 60 chunks. With a
	/// cache of 1536 chunks or more, the first area decorates 1299 chunks, and the flight
	/// decorates 1.56 chunks and makes the terrain of 1.92 chunks for each new chunk. With 1024
	/// chunks, the first area decorates 6376 chunks.
	#[test]
	#[ignore = "prints the work for each cache size"]
	fn work_of_a_flight() {
		for capacity in [1024, 1536, 2048] {
			let stage = stage(capacity);
			let source = Counting::default();
			let mut out = Chunk::new(ChunkPos::new(0, 0), &DimensionType::THE_END);
			let mut area: Vec<ChunkPos> = within_r(ChunkPos::new(0, 0), 12).collect();
			area.sort_by_key(|p| p.x.abs().max(p.z.abs()));
			for p in &area {
				stage.generate_fixed(&source, *p, &mut out);
			}
			let first = (source.decorations.load(Ordering::Relaxed), source.terrain.load(Ordering::Relaxed));
			for x in 13..73 {
				for z in -12..=12 {
					stage.generate_fixed(&source, ChunkPos::new(x, z), &mut out);
				}
			}
			let total = (source.decorations.load(Ordering::Relaxed), source.terrain.load(Ordering::Relaxed));
			println!(
				"capacity {capacity}: first area {} chunks, {first:?} decorations and terrain; flight {:.2} decorations and {:.2} terrain for each chunk",
				area.len(),
				(total.0 - first.0) as f64 / (60.0 * 25.0),
				(total.1 - first.1) as f64 / (60.0 * 25.0)
			);
		}
	}

	/// Empty chunks, with the positions of the terrain chunks that were made.
	#[derive(Default)]
	struct Recording {
		terrain: std::sync::Mutex<HashSet<ChunkPos>>,
	}

	impl TerrainSource for Recording {
		fn terrain(&self, pos: ChunkPos) -> TerrainChunk {
			self.terrain.lock().unwrap().insert(pos);
			Chunk::new(pos, &DimensionType::THE_END).into()
		}

		fn uncached_noise_biome(&self, _: i32, _: i32, _: i32) -> i32 {
			0
		}

		fn structure_starts(&self, _pos: ChunkPos) -> Vec<StructureStart> {
			Vec::new()
		}
	}

	/// The plan of a restore (`plan_raise`) has each chunk that the restore (`raise`) makes from
	/// its terrain, and no other chunk, so the terrain of a restore can be made in parallel first.
	#[test]
	fn the_restore_plan_has_the_terrain_of_the_restore() {
		for pos in [ChunkPos::new(0, 0), ChunkPos::new(4, -7), ChunkPos::new(-2, 5)] {
			for level in 0..=FULL_LEVEL {
				let stage = stage(2048);
				let source = Recording::default();
				let mut local = Local::new();
				stage.raise(&source, &mut local, pos, level, &HashMap::new());
				let made = source.terrain.into_inner().unwrap();

				let mut levels = HashMap::new();
				let mut order = Vec::new();
				FeatureStage::plan_raise(&mut levels, &mut order, pos, level);
				let planned: HashSet<ChunkPos> = order.iter().copied().collect();
				assert_eq!(planned.len(), order.len(), "a chunk is planned once");
				assert_eq!(planned, made, "{pos:?} at level {level}");
				assert_eq!(local.get(&pos).map(|(_, l)| *l), Some(level));
			}
		}
	}

	fn within_r(pos: ChunkPos, r: i32) -> impl Iterator<Item = ChunkPos> {
		(-r..=r).flat_map(move |dz| (-r..=r).map(move |dx| ChunkPos::new(pos.x + dx, pos.z + dz)))
	}

	/// Two chunks with the same phase are at least 3 chunks apart, and each 3 x 3 area has each
	/// phase one time.
	#[test]
	fn phases_of_overlapping_chunks_differ() {
		for x in -3..3 {
			for z in -3..3 {
				let pos = ChunkPos::new(x, z);
				assert!(within_two(pos).filter(|n| *n != pos).all(|n| phase(n) != phase(pos)), "{pos:?}");
				let mut seen: Vec<u8> = neighbors(pos).map(phase).collect();
				seen.sort_unstable();
				assert_eq!(seen, (0..9).collect::<Vec<u8>>());
			}
		}
	}
}
