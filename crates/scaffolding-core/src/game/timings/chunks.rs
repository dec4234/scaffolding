//! The chunk timings: the chunk loads and generations of the workers and of the game thread, the
//! time that the jobs wait in the worker queues, and the time from the first request of a chunk to
//! its ready packet. The chunk generation tab of the report shows them, with the stages of each
//! generator that measures itself (`ChunkGenerator::generation_stats`).

use crate::instance::chunk::ChunkPos;
use crate::instance::{InstanceId, Instances};
use serde::Serialize;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The upper limits of the chunk wait histogram buckets, in milliseconds. The last bucket has all
/// longer waits.
pub const WAIT_LIMITS_MS: [u64; 10] = [50, 100, 250, 500, 1000, 2000, 3000, 5000, 10000, 20000];

/// The most chunks in the list of the slowest chunks.
const SLOWEST: usize = 25;

/// The calls, the total and the longest time of one kind of chunk work.
#[derive(Debug, Clone, Copy, Default)]
pub struct WorkStat {
	pub calls: u64,
	pub total: Duration,
	pub max: Duration,
}

impl WorkStat {
	pub(crate) fn record(&mut self, time: Duration) {
		self.calls += 1;
		self.total += time;
		self.max = self.max.max(time);
	}

	/// The mean time of a call, or zero.
	pub fn mean(&self) -> Duration {
		if self.calls == 0 {
			Duration::ZERO
		} else {
			self.total / u32::try_from(self.calls).unwrap_or(u32::MAX)
		}
	}
}

/// What a slow chunk waited for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SlowKind {
	/// The time from the first request of a player to the ready packet.
	Request,
	/// A load or generation on the game thread (the tick waited for it).
	GameThread,
	/// A generation on a worker thread.
	Generation,
}

/// One of the slowest chunks since the last reset.
#[derive(Debug, Clone)]
pub struct SlowChunk {
	pub instance: InstanceId,
	pub x: i32,
	pub z: i32,
	pub kind: SlowKind,
	pub time: Duration,
}

/// The chunk measurements since the last reset.
#[derive(Debug, Clone, Default)]
pub struct ChunkTimings {
	/// The worker loads from the loader (or a template).
	pub storage_loads: WorkStat,
	/// The worker loads that the generator made.
	pub generated: WorkStat,
	/// The time that the worker loads waited in their queue.
	pub load_queue_wait: WorkStat,
	/// The loads and generations on the game thread.
	pub game_thread_loads: WorkStat,
	/// The worker results that were not used (the chunk was saved, loaded or reset meanwhile).
	pub discarded_loads: u64,
	/// The queued loads that were removed because no player wanted the chunk any more.
	pub cancelled_loads: u64,
	/// The time of the worker lights and encodes, and their queue wait.
	pub lights: WorkStat,
	pub encodes: WorkStat,
	pub encode_queue_wait: WorkStat,
	/// The time from the first request of a chunk by a player to its ready packet.
	pub request_wait: WorkStat,
	/// The request waits by `WAIT_LIMITS_MS`.
	pub wait_histogram: [u64; WAIT_LIMITS_MS.len() + 1],
	/// The slowest chunks, slowest first.
	pub slowest: Vec<SlowChunk>,
	/// The generators reset their own measurements at the next chunk step.
	pub(crate) reset_generators: bool,
}

impl ChunkTimings {
	pub(crate) fn new() -> Self {
		Self {
			reset_generators: true,
			..Self::default()
		}
	}

	pub(crate) fn record_slow(&mut self, instance: InstanceId, pos: ChunkPos, kind: SlowKind, time: Duration) {
		if self.slowest.len() >= SLOWEST && self.slowest.last().is_some_and(|s| s.time >= time) {
			return;
		}
		let at = self.slowest.partition_point(|s| s.time >= time);
		self.slowest.insert(
			at,
			SlowChunk {
				instance,
				x: pos.x,
				z: pos.z,
				kind,
				time,
			},
		);
		self.slowest.truncate(SLOWEST);
	}

	pub(crate) fn record_request_wait(&mut self, instance: InstanceId, pos: ChunkPos, time: Duration) {
		self.request_wait.record(time);
		let ms = u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
		let bucket = WAIT_LIMITS_MS.iter().position(|limit| ms < *limit).unwrap_or(WAIT_LIMITS_MS.len());
		if let Some(count) = self.wait_histogram.get_mut(bucket) {
			*count += 1;
		}
		self.record_slow(instance, pos, SlowKind::Request, time);
	}
}

/// The chunks that players wait for now, and the time of their first request. It is state, not a
/// measurement, so a reset of the timings keeps it.
#[derive(Debug, Default)]
pub(crate) struct ChunkWaits {
	since: HashMap<(InstanceId, ChunkPos), Instant>,
}

impl ChunkWaits {
	/// Update the waits after the requests of a tick. A chunk that has a ready packet now gives
	/// its wait to `timings`. A chunk that no player requests any more is forgotten.
	pub(crate) fn update<'a>(&mut self, requested: impl Iterator<Item = &'a (InstanceId, ChunkPos)>, instances: &Instances, timings: &mut ChunkTimings) {
		let now = Instant::now();
		let mut next: HashMap<(InstanceId, ChunkPos), Instant> = requested.map(|key| (*key, self.since.get(key).copied().unwrap_or(now))).collect();
		for (key, since) in self.since.drain() {
			if next.contains_key(&key) {
				continue;
			}
			let (instance, pos) = key;
			if instances.get(instance).is_some_and(|i| i.has_ready_frame(pos)) {
				timings.record_request_wait(instance, pos, now - since);
			}
		}
		std::mem::swap(&mut self.since, &mut next);
	}

	/// The number of chunks that players wait for, and the longest wait now.
	pub(crate) fn waiting(&self) -> (usize, Duration) {
		let now = Instant::now();
		(self.since.len(), self.since.values().map(|since| now - *since).max().unwrap_or_default())
	}

	/// The chunks that players wait for now, longest first, at most `limit`.
	pub(crate) fn longest(&self, limit: usize) -> Vec<(InstanceId, ChunkPos, Duration)> {
		let now = Instant::now();
		let mut all: Vec<(InstanceId, ChunkPos, Duration)> = self.since.iter().map(|((i, p), since)| (*i, *p, now - *since)).collect();
		all.sort_by(|a, b| b.2.cmp(&a.2));
		all.truncate(limit);
		all
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_slowest_list_keeps_the_slowest_in_order() {
		let mut t = ChunkTimings::new();
		let id = InstanceId::default();
		for ms in 0..40u64 {
			t.record_slow(id, ChunkPos::new(ms as i32, 0), SlowKind::Generation, Duration::from_millis(ms));
		}
		assert_eq!(t.slowest.len(), SLOWEST);
		assert_eq!(t.slowest[0].time, Duration::from_millis(39));
		assert!(t.slowest.windows(2).all(|w| w[0].time >= w[1].time));
		assert_eq!(t.slowest.last().unwrap().time, Duration::from_millis(15));
	}

	#[test]
	fn request_waits_go_into_the_histogram() {
		let mut t = ChunkTimings::new();
		let id = InstanceId::default();
		t.record_request_wait(id, ChunkPos::new(0, 0), Duration::from_millis(10));
		t.record_request_wait(id, ChunkPos::new(1, 0), Duration::from_millis(2500));
		t.record_request_wait(id, ChunkPos::new(2, 0), Duration::from_secs(60));
		assert_eq!(t.wait_histogram[0], 1);
		assert_eq!(t.wait_histogram[6], 1, "2.5 s is in the 2 to 3 s bucket");
		assert_eq!(t.wait_histogram[WAIT_LIMITS_MS.len()], 1);
		assert_eq!(t.request_wait.calls, 3);
		assert_eq!(t.request_wait.max, Duration::from_secs(60));
	}
}
