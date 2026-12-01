#![cfg(feature = "std")]
use std::sync::atomic::Ordering;

use tonband::buffer_pool::{AudioBufferPool, POOL_EXHAUSTION_COUNT, set_allow_pool_expansion};

#[test]
fn test_buffer_pool_exhaustion_counter() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    set_allow_pool_expansion(false);

    let initial_exhaustions = POOL_EXHAUSTION_COUNT.load(Ordering::SeqCst);

    let mut pool = AudioBufferPool::new();
    // Allocate a lot to exhaust pool
    let mut buffers = Vec::new();
    for _ in 0..10000 {
        buffers.push(pool.get_audio_buffer(1024, 1));
    }

    let final_exhaustions = POOL_EXHAUSTION_COUNT.load(Ordering::SeqCst);
    assert!(
        final_exhaustions > initial_exhaustions,
        "Exhaustion counter should be incremented"
    );

    // Return all buffers and reset global flag
    for buf in buffers {
        pool.return_audio_buffer(buf);
    }
    set_allow_pool_expansion(true);
}
