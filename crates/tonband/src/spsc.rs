use alloc::{sync::Arc, vec::Vec};
use core::{
    cell::UnsafeCell,
    mem::MaybeUninit,
    sync::atomic::{AtomicU32, Ordering},
};

/// An error returned when constructing an SPSC channel fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpscError {
    /// Capacity cannot be 0.
    ZeroCapacity,
    /// Capacity must be a power of 2.
    NotPowerOfTwo,
    /// Capacity exceeds u32 limits.
    CapacityOverflow,
}

impl core::fmt::Display for SpscError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ZeroCapacity => write!(f, "Capacity cannot be zero"),
            Self::NotPowerOfTwo => write!(f, "Size must be a power of 2"),
            Self::CapacityOverflow => write!(f, "Capacity mask exceeds u32 limit"),
        }
    }
}

impl core::error::Error for SpscError {}

/// A lock-free Single Producer Single Consumer queue.
/// Safe to share between threads via Arc.
#[derive(Debug)]
pub struct Spsc<T> {
    entries: Vec<UnsafeCell<MaybeUninit<T>>>,
    mask: u32,
    rd_idx: AtomicU32,
    wr_idx_pub: AtomicU32,
}

// SAFETY: Spsc is safe to share between threads because access to elements
// is synchronized via atomic indices with acquire/release semantics.
unsafe impl<T> Sync for Spsc<T> where T: Send {}
// SAFETY: Spsc owns its elements and only exposes them through the synchronized
// atomic indices, so transferring ownership across threads is sound when `T: Send`.
unsafe impl<T> Send for Spsc<T> where T: Send {}

// SAFETY: All mutating methods require `&mut self`. Not `Sync` — sharing
// `&Sender` across threads would violate the single-producer invariant.
unsafe impl<T> Send for Sender<T> where T: Send {}

// SAFETY: All mutating methods require `&mut self`. Not `Sync` — concurrent
// `recv()` via shared references would cause data races.
unsafe impl<T> Send for Receiver<T> where T: Send {}

impl<T> Spsc<T> {
    fn with_validated_mask(sz: usize, mask: u32) -> Self {
        let mut entries = Vec::with_capacity(sz);
        for _ in 0..sz {
            entries.push(UnsafeCell::new(MaybeUninit::uninit()));
        }
        Self {
            entries,
            mask,
            rd_idx: AtomicU32::new(0),
            wr_idx_pub: AtomicU32::new(0),
        }
    }

    /// Creates a new Spsc queue with the given size, or returns an error if invalid.
    ///
    /// # Errors
    /// Returns `Err(SpscError)` if `sz` is 0, not a power of 2, or exceeds `u32` limit.
    pub fn try_new(sz: usize) -> Result<Self, SpscError> {
        if sz == 0 {
            return Err(SpscError::ZeroCapacity);
        }
        if sz & (sz - 1) != 0 {
            return Err(SpscError::NotPowerOfTwo);
        }
        let mask = u32::try_from(sz - 1).map_err(|_overflow_err| SpscError::CapacityOverflow)?;
        Ok(Self::with_validated_mask(sz, mask))
    }

    /// Creates a new Spsc queue with the given size.
    ///
    /// # Panics
    /// Panics if `sz` is 0, not a power of 2, or exceeds `u32` capacity mask limits.
    #[must_use]
    pub fn new(sz: usize) -> Self {
        assert!(sz > 0);
        assert_eq!(sz & (sz - 1), 0, "Size must be a power of 2");
        let Ok(mask) = u32::try_from(sz - 1) else {
            panic!("Capacity mask exceeds u32 limit");
        };
        Self::with_validated_mask(sz, mask)
    }

    #[inline]
    // SAFETY: Caller must ensure `idx < self.entries.len()`. The returned pointer is only valid while `self` is alive.
    unsafe fn get_entry(&self, idx: u32) -> *mut MaybeUninit<T> {
        // SAFETY: The caller must ensure that idx is in bounds.
        unsafe { self.entries.get_unchecked(idx as usize).get() }
    }
}

#[derive(Debug)]
pub struct Sender<T> {
    channel: Arc<Spsc<T>>,
    fifo_len_mask: u32,
    rd_idx_cache: u32,
    wr_idx_cache: u32,
    _not_sync: core::marker::PhantomData<core::cell::Cell<()>>,
}

impl<T> Sender<T> {
    /// Sends an object into the queue.
    ///
    /// # Errors
    /// Returns `Err(obj)` if the queue is full.
    pub fn send(&mut self, obj: T) -> Result<(), T> {
        let channel = &self.channel;
        let idx = self.wr_idx_cache;
        let next_idx = (idx + 1) & self.fifo_len_mask;

        if next_idx == self.rd_idx_cache {
            self.rd_idx_cache = channel.rd_idx.load(Ordering::Acquire);
        }

        if next_idx == self.rd_idx_cache {
            Err(obj)
        } else {
            // SAFETY: We have verified that the queue is not full, so `idx` (wr_idx_cache)
            // points to a valid entry that is safe to write to.
            unsafe {
                core::ptr::write((*channel.get_entry(idx)).as_mut_ptr(), obj);
            }
            self.wr_idx_cache = next_idx;
            channel.wr_idx_pub.store(next_idx, Ordering::Release);
            Ok(())
        }
    }
}

#[derive(Debug)]
pub struct Receiver<T> {
    channel: Arc<Spsc<T>>,
    fifo_len_mask: u32,
    wr_idx_cache: u32,
    _not_sync: core::marker::PhantomData<core::cell::Cell<()>>,
}

impl<T> Receiver<T> {
    pub fn recv(&mut self) -> Option<T> {
        let channel = &self.channel;
        let idx = channel.rd_idx.load(Ordering::Relaxed);
        if idx == self.wr_idx_cache {
            self.wr_idx_cache = channel.wr_idx_pub.load(Ordering::Acquire);
        }
        if idx == self.wr_idx_cache {
            None
        } else {
            let next_idx = (idx + 1) & self.fifo_len_mask;
            // SAFETY: We have verified that `idx` is less than `wr_idx_cache` (loaded with Acquire),
            // meaning the producer has fully initialized this entry.
            let obj = unsafe { (*channel.get_entry(idx)).assume_init_read() };
            channel.rd_idx.store(next_idx, Ordering::Release);
            Some(obj)
        }
    }
}

/// Attempts to create an SPSC channel pair of the given size.
///
/// # Errors
/// Returns `Err(SpscError)` if `sz` is 0, not a power of 2, or exceeds `u32` capacity limit.
pub fn try_channel<T>(sz: usize) -> Result<(Sender<T>, Receiver<T>), SpscError> {
    let spsc = Arc::new(Spsc::try_new(sz)?);
    let sender = Sender::new(spsc.clone());
    let receiver = Receiver::new(spsc);
    Ok((sender, receiver))
}

#[must_use]
pub fn channel<T>(sz: usize) -> (Sender<T>, Receiver<T>) {
    let spsc = Arc::new(Spsc::new(sz));
    let sender = Sender::new(spsc.clone());
    let receiver = Receiver::new(spsc);
    (sender, receiver)
}

impl<T> Sender<T> {
    fn new(spsc: Arc<Spsc<T>>) -> Self {
        let fifo_len_mask = spsc.mask;
        Self {
            channel: spsc,
            fifo_len_mask,
            rd_idx_cache: 0,
            wr_idx_cache: 0,
            _not_sync: core::marker::PhantomData,
        }
    }
}

impl<T> Receiver<T> {
    fn new(spsc: Arc<Spsc<T>>) -> Self {
        let fifo_len_mask = spsc.mask;
        Self {
            channel: spsc,
            fifo_len_mask,
            wr_idx_cache: 0,
            _not_sync: core::marker::PhantomData,
        }
    }
}

impl<T> Drop for Spsc<T> {
    fn drop(&mut self) {
        let rd = self.rd_idx.load(Ordering::Relaxed);
        let wr = self.wr_idx_pub.load(Ordering::Relaxed);
        let mask = self.mask;

        let mut cur = rd;
        while cur != wr {
            // SAFETY: Dropping unread initialized elements from read index to published write index.
            unsafe {
                let entry = self.entries.get_unchecked(cur as usize).get();
                core::ptr::drop_in_place((*entry).as_mut_ptr());
            }
            cur = (cur + 1) & mask;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_send_and_recv_single_item() {
        let (mut tx, mut rx) = channel::<u32>(4);
        assert!(tx.send(42).is_ok());
        assert_eq!(rx.recv(), Some(42));
    }

    #[test]
    fn test_recv_from_empty_returns_none() {
        let (_tx, mut rx) = channel::<u32>(4);
        assert_eq!(rx.recv(), None);
    }

    #[test]
    fn test_send_to_full_queue_returns_err() {
        // Queue capacity is 4, but usable slots = size - 1 = 3
        let (mut tx, _rx) = channel::<u32>(4);
        assert!(tx.send(1).is_ok());
        assert!(tx.send(2).is_ok());
        assert!(tx.send(3).is_ok());
        // Queue is now full (3 items in a size-4 ring buffer)
        assert!(tx.send(4).is_err());
    }

    #[test]
    fn test_fifo_ordering_preserved() {
        let (mut tx, mut rx) = channel::<u32>(8);
        for i in 0..7 {
            assert!(tx.send(i).is_ok());
        }
        for i in 0..7 {
            assert_eq!(rx.recv(), Some(i));
        }
        assert_eq!(rx.recv(), None);
    }

    #[test]
    fn test_interleaved_send_recv() {
        let (mut tx, mut rx) = channel::<u32>(4);
        assert!(tx.send(10).is_ok());
        assert!(tx.send(20).is_ok());
        assert_eq!(rx.recv(), Some(10));
        assert!(tx.send(30).is_ok());
        assert_eq!(rx.recv(), Some(20));
        assert_eq!(rx.recv(), Some(30));
        assert_eq!(rx.recv(), None);
    }

    #[test]
    fn test_wrap_around_maintains_ordering() {
        let (mut tx, mut rx) = channel::<u32>(4);
        // Fill and drain multiple times to force wrap-around
        for round in 0..5 {
            let base = round * 3;
            assert!(tx.send(base).is_ok());
            assert!(tx.send(base + 1).is_ok());
            assert!(tx.send(base + 2).is_ok());
            assert_eq!(rx.recv(), Some(base));
            assert_eq!(rx.recv(), Some(base + 1));
            assert_eq!(rx.recv(), Some(base + 2));
        }
    }

    #[test]
    #[should_panic(expected = "Size must be a power of 2")]
    fn test_non_power_of_two_panics() {
        drop(Spsc::<u32>::new(3));
    }

    #[test]
    #[should_panic(expected = "sz > 0")]
    fn test_zero_size_panics() {
        drop(Spsc::<u32>::new(0));
    }

    #[test]
    fn test_channel_helper_creates_working_pair() {
        let (mut tx, mut rx) = channel::<alloc::string::String>(4);
        assert!(tx.send(alloc::string::String::from("hello")).is_ok());
        assert_eq!(rx.recv(), Some(alloc::string::String::from("hello")));
    }

    #[test]
    fn test_try_channel_errors() {
        assert_eq!(try_channel::<u32>(0).unwrap_err(), SpscError::ZeroCapacity);
        assert_eq!(try_channel::<u32>(3).unwrap_err(), SpscError::NotPowerOfTwo);
        assert_eq!(try_channel::<u32>(6).unwrap_err(), SpscError::NotPowerOfTwo);
    }

    #[test]
    fn test_try_channel_success() {
        let (mut tx, mut rx) = try_channel::<u32>(4).expect("valid capacity");
        assert!(tx.send(99).is_ok());
        assert_eq!(rx.recv(), Some(99));
    }
}
