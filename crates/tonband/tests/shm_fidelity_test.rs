use core::sync::atomic::Ordering;

use tonband::modules::shm::ShmHeader;

#[test]
fn test_shm_header_init() {
    // ShmHeader fields should be accessible and default to zero when
    // zero-initialized (as would happen with a memory-mapped file).
    let header = ShmHeader {
        head: core::sync::atomic::AtomicUsize::new(0),
        tail: core::sync::atomic::AtomicUsize::new(0),
    };

    assert_eq!(
        header.head.load(Ordering::Relaxed),
        0,
        "Initial head should be 0"
    );
    assert_eq!(
        header.tail.load(Ordering::Relaxed),
        0,
        "Initial tail should be 0"
    );
}

#[test]
fn test_shm_header_atomic_operations() {
    // Verify that atomic operations work correctly on the header fields.
    let header = ShmHeader {
        head: core::sync::atomic::AtomicUsize::new(0),
        tail: core::sync::atomic::AtomicUsize::new(0),
    };

    // Simulate producer writing
    header.head.store(100, Ordering::Release);
    assert_eq!(header.head.load(Ordering::Acquire), 100);

    // Simulate consumer reading
    header.tail.store(50, Ordering::Release);
    assert_eq!(header.tail.load(Ordering::Acquire), 50);

    // Available data = head - tail
    let available = header.head.load(Ordering::Acquire) - header.tail.load(Ordering::Acquire);
    assert_eq!(available, 50, "Available should be head - tail = 50");
}

#[test]
fn test_shm_header_repr_c_layout() {
    // Verify the struct has the expected layout properties for IPC use.
    // With #[repr(C)], the fields should be at predictable offsets.
    let size = core::mem::size_of::<ShmHeader>();
    let align = core::mem::align_of::<ShmHeader>();

    // Two AtomicUsize fields: each is usize-sized and usize-aligned.
    let expected_size = core::mem::size_of::<core::sync::atomic::AtomicUsize>() * 2;
    assert_eq!(
        size, expected_size,
        "ShmHeader size should be 2 * AtomicUsize: expected {expected_size}, got {size}"
    );
    assert!(
        align >= core::mem::align_of::<core::sync::atomic::AtomicUsize>(),
        "ShmHeader alignment ({align}) should be >= AtomicUsize alignment"
    );
}

#[test]
fn test_shm_header_compare_exchange() {
    // Verify compare-and-swap works, which is essential for lock-free IPC.
    let header = ShmHeader {
        head: core::sync::atomic::AtomicUsize::new(0),
        tail: core::sync::atomic::AtomicUsize::new(0),
    };

    // CAS should succeed when current value matches
    let result = header
        .head
        .compare_exchange(0, 42, Ordering::AcqRel, Ordering::Relaxed);
    assert_eq!(result, Ok(0), "CAS should succeed, returning old value 0");
    assert_eq!(header.head.load(Ordering::Relaxed), 42);

    // CAS should fail when current value doesn't match
    let result = header
        .head
        .compare_exchange(0, 99, Ordering::AcqRel, Ordering::Relaxed);
    assert_eq!(
        result,
        Err(42),
        "CAS should fail, returning current value 42"
    );
    assert_eq!(
        header.head.load(Ordering::Relaxed),
        42,
        "Value should remain 42 after failed CAS"
    );
}
