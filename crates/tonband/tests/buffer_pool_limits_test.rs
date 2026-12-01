#![cfg(feature = "std")]
use core::sync::atomic::Ordering;

use tonband::buffer_pool::{self, AudioBufferPool, POOL_EXHAUSTION_COUNT};

#[test]
fn test_buffer_pool_limits() {
    let _guard = buffer_pool::TEST_MUTEX.lock();
    // Ensure we start fresh
    POOL_EXHAUSTION_COUNT.store(0, Ordering::Relaxed);
    buffer_pool::set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    // pool.prewarm() has already filled the local pool with 1024 buffers.

    // Allocate 1025 more buffers to fill the global pool and drop 1.
    let count = 1025;
    let mut buffers = Vec::with_capacity(count);

    for _ in 0..count {
        buffers.push(pool.get_audio_buffer(1024, 2));
    }

    for buf in buffers {
        pool.return_audio_buffer(buf);
    }

    // Disallow expansion.
    // Post-M3 the expansion policy is a per-pool value seeded at construction;
    // the process-global setter (`set_allow_pool_expansion`) only seeds NEW
    // pools and is deliberately NOT re-read mid-allocation (removes a TOCTOU
    // race). To change the policy on this already-constructed pool we must use
    // the per-pool API, otherwise the pool keeps the `true` value it captured
    // at construction and the exhaustion path is never exercised.
    pool.set_expansion_policy(false);

    // Try to get all buffers back (128 from pre-warm + 1025 we added = 1153)
    // We request 2000 to force exhaustion.
    let total_to_get = 10_000;

    let mut retrieved = Vec::with_capacity(total_to_get);
    for _ in 0..total_to_get {
        retrieved.push(pool.get_audio_buffer(1024, 2));
    }

    // The last one should have triggered exhaustion.
    let exhaustion = POOL_EXHAUSTION_COUNT.load(Ordering::Relaxed);
    assert!(
        exhaustion >= 1,
        "Expected at least 1 exhaustion event, got {exhaustion}"
    );

    // Return all retrieved buffers and clean up
    for buf in retrieved {
        pool.return_audio_buffer(buf);
    }
    buffer_pool::set_allow_pool_expansion(true);
}
