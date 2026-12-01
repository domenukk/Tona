use core::sync::atomic::AtomicUsize;

/// Shared memory layout for legacy ring-buffer IPC (`no_std` compatible).
/// Placed at the beginning of the mapped file.
///
/// For the typed binary planar out-of-process plugin IPC header, see
/// `modules::plugin_host_common::protocol::PluginShmHeader`.
#[repr(C)]
#[derive(Debug)]
pub struct ShmHeader {
    pub head: AtomicUsize, // Written by producer, read by consumer
    pub tail: AtomicUsize, // Written by consumer, read by producer
}

#[cfg(test)]
mod tests {
    use core::sync::atomic::Ordering;

    use super::*;

    #[test]
    fn test_shm_header_construction_and_atomics() {
        let header = ShmHeader {
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        };
        assert_eq!(header.head.load(Ordering::Relaxed), 0);
        assert_eq!(header.tail.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn test_shm_header_atomic_store_load() {
        let header = ShmHeader {
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        };
        header.head.store(42, Ordering::SeqCst);
        header.tail.store(17, Ordering::SeqCst);
        assert_eq!(header.head.load(Ordering::SeqCst), 42);
        assert_eq!(header.tail.load(Ordering::SeqCst), 17);
    }

    #[test]
    fn test_shm_header_is_repr_c() {
        // ShmHeader is #[repr(C)] — verify the struct size is two usizes.
        assert_eq!(
            core::mem::size_of::<ShmHeader>(),
            2 * core::mem::size_of::<AtomicUsize>()
        );
    }
}
