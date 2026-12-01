use core::sync::atomic::{AtomicUsize, Ordering};

use tonband::modules::shm::ShmHeader;

#[test]
fn test_shm_header_construction() {
    let header = ShmHeader {
        head: AtomicUsize::new(0),
        tail: AtomicUsize::new(0),
    };
    assert_eq!(
        header.head.load(Ordering::Relaxed),
        0,
        "Head should initialize to 0"
    );
    assert_eq!(
        header.tail.load(Ordering::Relaxed),
        0,
        "Tail should initialize to 0"
    );
}

#[test]
fn test_shm_header_atomic_operations() {
    let header = ShmHeader {
        head: AtomicUsize::new(0),
        tail: AtomicUsize::new(0),
    };

    // Simulate producer writing: advance head
    header.head.store(128, Ordering::Release);
    assert_eq!(header.head.load(Ordering::Acquire), 128);

    // Simulate consumer reading: advance tail
    header.tail.store(64, Ordering::Release);
    assert_eq!(header.tail.load(Ordering::Acquire), 64);

    // Verify independent operation
    assert_eq!(
        header.head.load(Ordering::Relaxed),
        128,
        "Head should remain unchanged after tail update"
    );
}

#[test]
fn test_shm_header_repr_c_layout() {
    // ShmHeader is #[repr(C)], meaning it has a guaranteed layout.
    // Each AtomicUsize is the same size as usize.
    let size = core::mem::size_of::<ShmHeader>();
    let expected_size = 2 * core::mem::size_of::<AtomicUsize>();
    assert_eq!(
        size, expected_size,
        "ShmHeader should be exactly 2 × AtomicUsize in size (repr(C))"
    );
}

#[test]
fn test_shm_header_debug() {
    let header = ShmHeader {
        head: AtomicUsize::new(42),
        tail: AtomicUsize::new(7),
    };
    let debug_str = format!("{header:?}");
    assert!(
        debug_str.contains("42"),
        "Debug output should contain head value: {debug_str}"
    );
    assert!(
        debug_str.contains('7'),
        "Debug output should contain tail value: {debug_str}"
    );
}
