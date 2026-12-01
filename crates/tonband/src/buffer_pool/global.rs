//! Global buffer pool, constants, statics, and bucket-management helpers.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use crossbeam_queue::ArrayQueue;

use crate::events::TimedMidiEvent;

/// Maximum block size supported by the pool without reallocation.
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
pub const MAX_FRAMES: usize = 256;
#[cfg(all(
    any(target_arch = "wasm32", target_os = "android", target_os = "ios"),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const MAX_FRAMES: usize = 2048;
#[cfg(all(
    feature = "std",
    not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const MAX_FRAMES: usize = 8192;
#[cfg(all(
    not(feature = "std"),
    not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const MAX_FRAMES: usize = 256;

/// Maximum channels supported by the pool for pre-allocation.
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
pub const MAX_CHANNELS: usize = 2;
#[cfg(all(
    any(target_arch = "wasm32", target_os = "android", target_os = "ios"),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const MAX_CHANNELS: usize = 2;
#[cfg(all(
    feature = "std",
    not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const MAX_CHANNELS: usize = 4;
#[cfg(all(
    not(feature = "std"),
    not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const MAX_CHANNELS: usize = 2;

/// Limit for local buckets before overflowing to global pool.
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
pub const LOCAL_POOL_LIMIT: usize = 32;
#[cfg(all(
    target_arch = "wasm32",
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const LOCAL_POOL_LIMIT: usize = 512;
#[cfg(all(
    any(target_os = "android", target_os = "ios"),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const LOCAL_POOL_LIMIT: usize = 128;
#[cfg(all(
    feature = "std",
    not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const LOCAL_POOL_LIMIT: usize = 1024;
#[cfg(all(
    not(feature = "std"),
    not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const LOCAL_POOL_LIMIT: usize = 32;

/// Target pre-warm / `ensure_warm` cap for local MIDI buffer buckets.
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
pub const LOCAL_MIDI_LIMIT: usize = 12;
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub const LOCAL_MIDI_LIMIT: usize = LOCAL_POOL_LIMIT;

/// Target pre-warm / `ensure_warm` cap for local `DataBatch` (`DataValue` vec) buckets.
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
pub const LOCAL_BATCH_LIMIT: usize = 8;
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub const LOCAL_BATCH_LIMIT: usize = LOCAL_POOL_LIMIT;

#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
pub const GLOBAL_POOL_LIMIT: usize = 4;
#[cfg(all(
    any(target_arch = "wasm32", target_os = "android", target_os = "ios"),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const GLOBAL_POOL_LIMIT: usize = 512;
#[cfg(all(
    feature = "std",
    not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const GLOBAL_POOL_LIMIT: usize = 4096;
#[cfg(all(
    not(feature = "std"),
    not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")),
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
pub const GLOBAL_POOL_LIMIT: usize = 48;

#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub const NUM_BUCKETS: usize = 32;
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
pub const NUM_BUCKETS: usize = 16;

#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub const DEFAULT_MIDI_CAPACITY: usize = 64;
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
pub const DEFAULT_MIDI_CAPACITY: usize = 64;

/// Number of pre-allocated emergency scratch buffers returned when the
/// pool is exhausted and dynamic allocation is disabled.
pub const EMERGENCY_SCRATCH_COUNT: usize = if cfg!(all(
    not(test),
    any(target_os = "none", feature = "embedded-dsp")
)) {
    2
} else {
    4
};

pub static SHUTDOWN_FLAG: AtomicBool = AtomicBool::new(false);
pub static ALLOW_POOL_EXPANSION: AtomicBool =
    AtomicBool::new(cfg!(not(any(target_os = "none", feature = "embedded-dsp"))));

/// Counter for pool exhaustion events.
pub static POOL_EXHAUSTION_COUNT: core::sync::atomic::AtomicU32 =
    core::sync::atomic::AtomicU32::new(0);

/// Counter for buffer pool leaks.
pub static POOL_LEAK_COUNT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Returns the number of leaked buffers.
pub fn get_leaked_buffers() -> u32 {
    POOL_LEAK_COUNT.load(Ordering::Relaxed)
}

/// Mutex for serializing pool-related tests.
pub static TEST_MUTEX: spin::Mutex<()> = spin::Mutex::new(());

/// Marks the application as shutting down, suppressing buffer leak panics.
pub fn set_shutdown_flag() {
    SHUTDOWN_FLAG.store(true, Ordering::Relaxed);
}

/// Allows pool expansion in tests.
pub fn set_allow_pool_expansion(allow: bool) {
    ALLOW_POOL_EXPANSION.store(allow, Ordering::Relaxed);
}

/// RAII guard that temporarily disables dynamic buffer pool expansion and restores
/// the previous `ALLOW_POOL_EXPANSION` policy on `Drop`.
#[derive(Debug)]
pub struct PoolExpansionGuard {
    prev_allow: bool,
}

impl PoolExpansionGuard {
    /// Disables dynamic buffer pool expansion until the returned guard is dropped.
    #[must_use]
    pub fn disable() -> Self {
        let prev_allow = ALLOW_POOL_EXPANSION.swap(false, Ordering::Relaxed);
        Self { prev_allow }
    }
}

impl Drop for PoolExpansionGuard {
    fn drop(&mut self) {
        ALLOW_POOL_EXPANSION.store(self.prev_allow, Ordering::Relaxed);
    }
}

pub struct GlobalBufferPool {
    pub(crate) audio_buckets: Vec<ArrayQueue<Vec<f32>>>,
    pub(crate) midi_buckets: Vec<ArrayQueue<Vec<TimedMidiEvent>>>,
    pub(crate) data_value_buckets: Vec<ArrayQueue<Vec<crate::graph::DataValue>>>,
}

#[cfg(not(feature = "std"))]
static GLOBAL_POOL: spin::Once<GlobalBufferPool> = spin::Once::new();
#[cfg(feature = "std")]
static GLOBAL_POOL: std::sync::OnceLock<GlobalBufferPool> = std::sync::OnceLock::new();

pub fn global_pool() -> &'static GlobalBufferPool {
    #[cfg(feature = "std")]
    {
        GLOBAL_POOL.get_or_init(create_global_pool)
    }
    #[cfg(not(feature = "std"))]
    {
        GLOBAL_POOL.call_once(create_global_pool)
    }
}

fn create_global_pool() -> GlobalBufferPool {
    let mut audio_buckets = Vec::with_capacity(NUM_BUCKETS);
    for _ in 0..NUM_BUCKETS {
        audio_buckets.push(ArrayQueue::new(GLOBAL_POOL_LIMIT));
    }
    let mut midi_buckets = Vec::with_capacity(NUM_BUCKETS);
    for _ in 0..NUM_BUCKETS {
        midi_buckets.push(ArrayQueue::new(GLOBAL_POOL_LIMIT));
    }
    let mut data_value_buckets = Vec::with_capacity(NUM_BUCKETS);
    for _ in 0..NUM_BUCKETS {
        data_value_buckets.push(ArrayQueue::new(GLOBAL_POOL_LIMIT));
    }
    GlobalBufferPool {
        audio_buckets,
        midi_buckets,
        data_value_buckets,
    }
}

/// Clears the global pool and resets leak counters. Useful for tests.
pub fn clear_global_pool() {
    let global = global_pool();
    for bucket in &global.audio_buckets {
        while bucket.pop().is_some() {}
    }
    for bucket in &global.midi_buckets {
        while bucket.pop().is_some() {}
    }
    for bucket in &global.data_value_buckets {
        while bucket.pop().is_some() {}
    }
    POOL_LEAK_COUNT.store(0, core::sync::atomic::Ordering::Relaxed);
    POOL_EXHAUSTION_COUNT.store(0, core::sync::atomic::Ordering::Relaxed);
    ALLOW_POOL_EXPANSION.store(true, core::sync::atomic::Ordering::Relaxed);
    SHUTDOWN_FLAG.store(false, core::sync::atomic::Ordering::Relaxed);
}

/// Shared logic for returning a `Vec<T>` to the appropriate global bucket.
/// Increments `POOL_LEAK_COUNT` if the global queue is full.
pub fn return_vec_to_global_buckets<T>(mut vec: Vec<T>, buckets: &[ArrayQueue<Vec<T>>]) {
    vec.clear();
    let cap = vec.capacity();
    if cap == 0 {
        return;
    }
    let idx = cap.ilog2() as usize;
    let Some(queue) = buckets.get(idx) else {
        return;
    };
    if let Err(rejected) = queue.push(vec) {
        #[cfg(feature = "std")]
        if crate::safety::is_in_real_time_context() {
            core::mem::forget(rejected);
        }
        #[cfg(not(feature = "std"))]
        drop(rejected);
        POOL_LEAK_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

/// Flushes all local buckets into the corresponding global `ArrayQueue` buckets.
///
/// Each local bucket is drained and its buffers pushed to the matching global
/// queue. Buffers that cannot fit are dropped and counted via `POOL_LEAK_COUNT`.
pub fn flush_buckets_to_global<T>(local: &mut [Vec<Vec<T>>], global: &[ArrayQueue<Vec<T>>]) {
    for (idx, bucket) in local.iter_mut().enumerate() {
        let Some(queue) = global.get(idx) else {
            continue;
        };
        for vec in bucket.drain(..) {
            if let Err(rejected) = queue.push(vec) {
                // Global pool full — buffer dropped. Cannot log here because
                // this runs during TLS destruction where tracing may be torn down.
                #[cfg(feature = "std")]
                if crate::safety::is_in_real_time_context() {
                    core::mem::forget(rejected);
                }
                #[cfg(not(feature = "std"))]
                drop(rejected);
                POOL_LEAK_COUNT.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// Pops a `Vec` with at least `capacity` from local buckets.
///
/// Buckets are indexed by `floor(log2(capacity))`. Within the starting
/// bucket some entries may be undersized, so we scan there. All higher
/// buckets are guaranteed to hold buffers ≥ `capacity`, so a simple
/// `pop()` suffices — `O(1)` in the common case.
pub fn try_pop_from_local_buckets<T>(
    buckets: &mut [Vec<Vec<T>>],
    capacity: usize,
) -> Option<Vec<T>> {
    let start = capacity.max(1).ilog2() as usize;
    // Starting bucket: may contain undersized entries, scan for a fit.
    if let Some(bucket) = buckets.get_mut(start)
        && let Some(pos) = bucket.iter().position(|v| v.capacity() >= capacity)
    {
        return Some(bucket.swap_remove(pos));
    }
    // Higher buckets: every entry is guaranteed large enough, just pop.
    for bucket in buckets.iter_mut().skip(start + 1) {
        if let Some(vec) = bucket.pop() {
            return Some(vec);
        }
    }
    None
}

/// Scans global `ArrayQueue` buckets for a `Vec` with at least the requested
/// capacity. Returns `None` when no suitable buffer exists.
pub fn try_pop_from_global_buckets<T>(
    buckets: &[ArrayQueue<Vec<T>>],
    capacity: usize,
) -> Option<Vec<T>> {
    let start = capacity.max(1).ilog2() as usize;
    if let Some(queue) = buckets.get(start) {
        let count = queue.len();
        for _ in 0..count {
            if let Some(vec) = queue.pop() {
                if vec.capacity() >= capacity {
                    return Some(vec);
                }
                if let Err(rejected) = queue.push(vec) {
                    POOL_LEAK_COUNT.fetch_add(1, Ordering::Relaxed);
                    #[cfg(feature = "std")]
                    if crate::safety::is_in_real_time_context() {
                        core::mem::forget(rejected);
                    }
                    #[cfg(not(feature = "std"))]
                    core::mem::drop(rejected);
                }
            } else {
                break;
            }
        }
    }
    for queue in buckets.iter().skip(start + 1) {
        if let Some(vec) = queue.pop() {
            return Some(vec);
        }
    }
    None
}

/// Returns a `Vec` to the appropriate local bucket, overflowing into the global
/// queue when the local bucket is at capacity and incrementing `pool_leaks` when
/// both the local bucket and global `ArrayQueue` are full.
pub fn return_to_local_or_global<T>(
    local: &mut [Vec<Vec<T>>],
    global: &[ArrayQueue<Vec<T>>],
    vec: Vec<T>,
    pool_leaks: &mut usize,
) {
    let cap = vec.capacity();
    if cap == 0 {
        return;
    }
    let idx = cap.ilog2() as usize;
    if idx >= local.len() {
        *pool_leaks = pool_leaks.saturating_add(1);
        POOL_LEAK_COUNT.fetch_add(1, Ordering::Relaxed);
        #[cfg(feature = "std")]
        if crate::safety::is_in_real_time_context() {
            core::mem::forget(vec);
        }
        return;
    }

    if local[idx].len() >= LOCAL_POOL_LIMIT {
        if let Some(queue) = global.get(idx) {
            if let Err(rejected) = queue.push(vec) {
                *pool_leaks = pool_leaks.saturating_add(1);
                POOL_LEAK_COUNT.fetch_add(1, Ordering::Relaxed);
                #[cfg(feature = "std")]
                if crate::safety::is_in_real_time_context() {
                    core::mem::forget(rejected);
                }
                #[cfg(not(feature = "std"))]
                core::mem::drop(rejected);
            }
        } else {
            *pool_leaks = pool_leaks.saturating_add(1);
            POOL_LEAK_COUNT.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "std")]
            if crate::safety::is_in_real_time_context() {
                core::mem::forget(vec);
            }
        }
    } else {
        if local[idx].capacity() == 0 {
            local[idx].reserve_exact(LOCAL_POOL_LIMIT);
        }
        local[idx].push(vec);
    }
}

/// Interleaves planar audio data (one `Vec` per channel) into a single
/// frame-interleaved buffer: `[ch0_f0, ch1_f0, ch0_f1, ch1_f1, …]`.
///
/// Channels shorter than the first channel are padded with `0.0`.
pub fn interleave_planar(planar: &[Vec<f32>]) -> Vec<f32> {
    let channels = planar.len();
    if channels == 0 {
        return Vec::new();
    }
    let frames = planar[0].len();
    let mut data = Vec::with_capacity(frames * channels);

    // Fast path: stereo is the overwhelmingly common case.
    // Avoids inner-loop branching, `.get()` bounds checks, and
    // per-channel iteration overhead.
    if channels == 2 {
        let (left, right) = (&planar[0], &planar[1]);
        let common = left.len().min(right.len());
        data.resize(frames * 2, 0.0);
        crate::dsp::simd::interleave_stereo(
            &left[..common],
            &right[..common],
            &mut data[..common * 2],
        );
        // Pad if right channel was shorter than left.
        for (i, &l) in left.iter().enumerate().skip(common) {
            data[i * 2] = l;
        }
    } else {
        for i in 0..frames {
            for ch_data in planar {
                data.push(ch_data.get(i).copied().unwrap_or(0.0));
            }
        }
    }
    data
}
