//! The heap analysis of the timings: `TrackingAllocator` counts each allocation of the process.
//!
//! A library cannot select the allocator of a program, so the tracking is off until the program
//! installs the allocator:
//!
//! ```ignore
//! #[global_allocator]
//! static ALLOCATOR: scaffolding::TrackingAllocator = scaffolding::TrackingAllocator::new();
//! ```
//!
//! With the allocator, the timings show the live heap bytes, the peak, the allocations in each
//! history interval, and the bytes and the allocations of each system, listener, task, command,
//! packet type and entity type on the game thread. Without it, `heap()` gives `None` and the
//! allocation columns stay at 0. The cost is a few atomic additions for each allocation.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static INSTALLED: AtomicBool = AtomicBool::new(false);
static LIVE: AtomicU64 = AtomicU64::new(0);
static PEAK: AtomicU64 = AtomicU64::new(0);
static ALLOCATED: AtomicU64 = AtomicU64::new(0);
static FREED: AtomicU64 = AtomicU64::new(0);
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static FREES: AtomicU64 = AtomicU64::new(0);

thread_local! {
	/// The bytes and the allocations of this thread. The const initializer does not allocate.
	static THREAD: Cell<AllocCount> = const { Cell::new(AllocCount::ZERO) };
}

/// A global allocator that counts the allocations, then uses the system allocator. See the
/// module documentation.
#[derive(Debug, Default, Clone, Copy)]
pub struct TrackingAllocator;

impl TrackingAllocator {
	pub const fn new() -> Self {
		Self
	}
}

#[inline]
fn count_alloc(size: u64) {
	INSTALLED.store(true, Ordering::Relaxed);
	ALLOCATED.fetch_add(size, Ordering::Relaxed);
	ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
	let live = LIVE.fetch_add(size, Ordering::Relaxed) + size;
	PEAK.fetch_max(live, Ordering::Relaxed);
	// `try_with` fails while the thread ends; then the thread count is not needed.
	let _ = THREAD.try_with(|count| {
		let mut c = count.get();
		c.bytes += size;
		c.allocations += 1;
		count.set(c);
	});
}

#[inline]
fn count_free(size: u64) {
	FREED.fetch_add(size, Ordering::Relaxed);
	FREES.fetch_add(1, Ordering::Relaxed);
	LIVE.fetch_sub(size, Ordering::Relaxed);
}

// SAFETY: each method calls the same method of `System` with the same arguments, and only adds
// to counters. The counters do not allocate.
unsafe impl GlobalAlloc for TrackingAllocator {
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		// SAFETY: the caller obeys the contract of `GlobalAlloc::alloc`.
		let ptr = unsafe { System.alloc(layout) };
		if !ptr.is_null() {
			count_alloc(layout.size() as u64);
		}
		ptr
	}

	unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
		// SAFETY: the caller obeys the contract of `GlobalAlloc::alloc_zeroed`.
		let ptr = unsafe { System.alloc_zeroed(layout) };
		if !ptr.is_null() {
			count_alloc(layout.size() as u64);
		}
		ptr
	}

	unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
		// SAFETY: the caller obeys the contract of `GlobalAlloc::dealloc`.
		unsafe { System.dealloc(ptr, layout) };
		count_free(layout.size() as u64);
	}

	unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
		// SAFETY: the caller obeys the contract of `GlobalAlloc::realloc`.
		let new = unsafe { System.realloc(ptr, layout, new_size) };
		if !new.is_null() {
			// A reallocation counts as a free of the old block and an allocation of the new one.
			count_free(layout.size() as u64);
			count_alloc(new_size as u64);
		}
		new
	}
}

/// Bytes and allocations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct AllocCount {
	pub bytes: u64,
	pub allocations: u64,
}

impl AllocCount {
	pub const ZERO: Self = Self {
		bytes: 0,
		allocations: 0,
	};

	/// The difference to an earlier count (0 if `earlier` is larger).
	pub fn since(self, earlier: Self) -> Self {
		Self {
			bytes: self.bytes.saturating_sub(earlier.bytes),
			allocations: self.allocations.saturating_sub(earlier.allocations),
		}
	}
}

impl std::ops::Add for AllocCount {
	type Output = Self;

	fn add(self, other: Self) -> Self {
		Self {
			bytes: self.bytes + other.bytes,
			allocations: self.allocations + other.allocations,
		}
	}
}

impl std::ops::AddAssign for AllocCount {
	fn add_assign(&mut self, other: Self) {
		*self = *self + other;
	}
}

/// The heap of the process, from `TrackingAllocator`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct HeapStats {
	/// The bytes that are allocated now.
	pub live_bytes: u64,
	/// The most live bytes since the start, or since `reset_peak`.
	pub peak_bytes: u64,
	/// All bytes allocated since the start.
	pub allocated_bytes: u64,
	/// All bytes freed since the start.
	pub freed_bytes: u64,
	pub allocations: u64,
	pub frees: u64,
}

impl HeapStats {
	/// The allocated bytes and the allocations since an earlier value.
	pub fn allocated_since(&self, earlier: &HeapStats) -> AllocCount {
		AllocCount {
			bytes: self.allocated_bytes.saturating_sub(earlier.allocated_bytes),
			allocations: self.allocations.saturating_sub(earlier.allocations),
		}
	}
}

/// True if the program installed `TrackingAllocator` (it made at least one allocation).
pub fn is_tracking() -> bool {
	INSTALLED.load(Ordering::Relaxed)
}

/// The heap of the process, or `None` if the program did not install `TrackingAllocator`.
pub fn heap() -> Option<HeapStats> {
	is_tracking().then(|| HeapStats {
		live_bytes: LIVE.load(Ordering::Relaxed),
		peak_bytes: PEAK.load(Ordering::Relaxed),
		allocated_bytes: ALLOCATED.load(Ordering::Relaxed),
		freed_bytes: FREED.load(Ordering::Relaxed),
		allocations: ALLOCATIONS.load(Ordering::Relaxed),
		frees: FREES.load(Ordering::Relaxed),
	})
}

/// Start the peak again from the live bytes now.
pub fn reset_peak() {
	PEAK.store(LIVE.load(Ordering::Relaxed), Ordering::Relaxed);
}

/// The bytes and the allocations of the current thread since it started (0 without
/// `TrackingAllocator`).
pub fn thread_allocations() -> AllocCount {
	THREAD.try_with(Cell::get).unwrap_or_default()
}

/// The tests of the crate run with the tracking allocator, so that they can check the counts.
#[cfg(test)]
#[global_allocator]
static TEST_ALLOCATOR: TrackingAllocator = TrackingAllocator::new();

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_allocator_counts_this_thread() {
		let before = thread_allocations();
		let data = std::hint::black_box(vec![0u8; 10_000]);
		let after = thread_allocations().since(before);
		drop(data);
		assert!(after.bytes >= 10_000 && after.allocations >= 1, "{after:?}");
		assert!(heap().is_some_and(|h| h.allocated_bytes >= 10_000));
	}

	#[test]
	fn counts_subtract_and_add() {
		let a = AllocCount {
			bytes: 100,
			allocations: 3,
		};
		let b = AllocCount {
			bytes: 40,
			allocations: 1,
		};
		assert_eq!(
			a.since(b),
			AllocCount {
				bytes: 60,
				allocations: 2
			}
		);
		assert_eq!(b.since(a), AllocCount::ZERO);
		assert_eq!(
			a + b,
			AllocCount {
				bytes: 140,
				allocations: 4
			}
		);
	}

	#[test]
	fn the_counters_follow_alloc_and_free() {
		let thread_before = thread_allocations();
		count_alloc(64);
		let thread = thread_allocations().since(thread_before);
		count_free(64);
		assert_eq!(
			thread,
			AllocCount {
				bytes: 64,
				allocations: 1
			}
		);
	}
}
