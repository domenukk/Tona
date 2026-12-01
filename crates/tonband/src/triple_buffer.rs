//! Wait-free single-producer, single-consumer triple buffer (`no_std` + `alloc`).
//!
//! Designed for zero-allocation, wait-free snapshot handoff between the real-time
//! audio thread and UI/worker readers without mutexes or CAS retry loops.
//!
//! # Protocol & Safety Invariants
//!
//! Three buffer slots (`0`, `1`, `2`) are partitioned exclusively among three owners:
//!
//! - **`back`** (owned exclusively by [`TripleBufferProducer`]): safe to mutate
//!   via `&mut T`.
//! - **`middle_slot`** (packed `AtomicU8`: `DIRTY_BIT | middle_idx`): owned by the
//!   shared exchange channel, never dereferenced while stored in `middle_slot`.
//! - **`front`** (owned exclusively by [`TripleBufferConsumer`]): safe to read
//!   via `&T`.
//!
//! Every transition is a single atomic `swap` (`Ordering::AcqRel`) on `middle_slot`:
//!
//! - [`TripleBufferProducer::publish`] swaps `back | DIRTY_BIT` into `middle_slot`
//!   and adopts `prev_middle & INDEX_MASK` as the new `back`.
//! - [`TripleBufferConsumer::refresh`] checks `DIRTY_BIT` and swaps `front` (with
//!   `DIRTY_BIT` cleared) into `middle_slot`, adopting `latest_middle & INDEX_MASK`
//!   as the new `front`.
//!
//! Because `{back, middle_slot & INDEX_MASK, front}` starts as `{2, 1, 0}` and
//! every swap exchanges two distinct elements of this set, all three indices remain
//! strictly disjoint at every point in time.

use alloc::sync::Arc;
use core::{
    cell::UnsafeCell,
    marker::PhantomData,
    sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
};

/// Number of backing buffers in a triple buffer.
const BUFFER_COUNT: usize = 3;

/// Mask extracting the 2-bit slot index (`0..=2`) from `middle_slot`.
const INDEX_MASK: u8 = 0b11;

/// Bit indicating that `middle_slot` holds an unread buffer published by the producer.
const DIRTY_BIT: u8 = 1 << 2;

/// Initial consumer front slot index.
const INITIAL_FRONT_INDEX: usize = 0;

/// Initial shared middle slot index (clean — `DIRTY_BIT` clear).
const INITIAL_MIDDLE_INDEX: u8 = 1;

/// Initial producer back slot index.
const INITIAL_BACK_INDEX: usize = 2;

#[derive(Debug)]
struct Inner<T> {
    buffers: [UnsafeCell<T>; BUFFER_COUNT],
    middle_slot: AtomicU8,
}

impl<T> Inner<T> {
    #[inline]
    const fn slot_ptr(&self, index: usize) -> *mut T {
        match index {
            0 => self.buffers[0].get(),
            1 => self.buffers[1].get(),
            _ => self.buffers[2].get(),
        }
    }
}

// SAFETY: `Inner<T>` enforces strict disjoint slot ownership across the producer
// (`back`), the exchange slot (`middle_slot`), and the consumer (`front`).
// Every slot handoff synchronizes through `middle_slot.swap(..., Ordering::AcqRel)`,
// guaranteeing happens-before visibility when transferring `T` between threads.
// Requiring `T: Send` permits transferring slot ownership across threads.
unsafe impl<T: Send> Send for Inner<T> {}

// SAFETY: Concurrent access through `&Inner<T>` only touches disjoint slots: the
// producer exclusively mutates `buffers[back]`, while the consumer exclusively
// reads `buffers[front]`. `TripleBufferConsumer<T>` additionally carries
// `PhantomData<T>`, so shared `&TripleBufferConsumer<T>` references require
// `T: Sync`.
unsafe impl<T: Send> Sync for Inner<T> {}

/// Wait-free producer half of a triple buffer.
#[derive(Debug)]
pub struct TripleBufferProducer<T> {
    inner: Arc<Inner<T>>,
    back: usize,
}

/// Wait-free consumer half of a triple buffer.
#[derive(Debug)]
pub struct TripleBufferConsumer<T> {
    inner: Arc<Inner<T>>,
    front: AtomicUsize,
    active: AtomicBool,
    _marker: PhantomData<T>,
}

/// Creates a paired wait-free triple-buffer producer and consumer initialized
/// with three clones of `initial`.
///
/// Note: when `T` contains heap-backed collections such as `Vec<U>`, `Clone`
/// only preserves `len` (not spare `capacity`). Populate `initial` with the
/// target length (or pre-warm all three slots before entering the RT hot path)
/// to guarantee zero allocations during subsequent in-place reuse.
#[must_use]
pub fn triple_buffer<T: Clone>(initial: T) -> (TripleBufferProducer<T>, TripleBufferConsumer<T>) {
    let second = initial.clone();
    let third = initial.clone();
    let inner = Arc::new(Inner {
        buffers: [
            UnsafeCell::new(initial),
            UnsafeCell::new(second),
            UnsafeCell::new(third),
        ],
        middle_slot: AtomicU8::new(INITIAL_MIDDLE_INDEX),
    });
    (
        TripleBufferProducer {
            inner: Arc::clone(&inner),
            back: INITIAL_BACK_INDEX,
        },
        TripleBufferConsumer {
            inner,
            front: AtomicUsize::new(INITIAL_FRONT_INDEX),
            active: AtomicBool::new(false),
            _marker: PhantomData,
        },
    )
}

impl<T> TripleBufferProducer<T> {
    /// Returns a mutable reference to the producer's private back buffer for
    /// in-place writing prior to calling [`Self::publish`].
    #[must_use]
    #[inline]
    pub fn write_buffer(&mut self) -> &mut T {
        // SAFETY: `self.back` is exclusively owned by this producer until
        // `publish()` hands it off to `middle_slot`. Taking `&mut self`
        // prevents overlapping mutable borrows of the same back buffer.
        unsafe { &mut *self.inner.slot_ptr(self.back) }
    }

    /// Publishes the current back buffer and acquires the previous middle
    /// buffer as the new back buffer in a single wait-free atomic swap.
    #[inline]
    pub fn publish(&mut self) {
        let published = (self.back as u8) | DIRTY_BIT;
        let prev_middle = self.inner.middle_slot.swap(published, Ordering::AcqRel);
        self.back = usize::from(prev_middle & INDEX_MASK);
    }
}

impl<T> TripleBufferConsumer<T> {
    /// Returns `true` if the producer has published a newer buffer that has not
    /// yet been adopted by this consumer.
    #[must_use]
    #[inline]
    pub fn has_unread(&self) -> bool {
        (self.inner.middle_slot.load(Ordering::Acquire) & DIRTY_BIT) != 0
    }

    /// Adopts the latest published buffer as the consumer's front buffer.
    ///
    /// Returns `true` if a new buffer was adopted, or `false` if no newer
    /// buffer had been published since the last refresh.
    #[inline]
    pub fn refresh(&mut self) -> bool {
        self.refresh_inner().is_some()
    }

    /// Returns a shared reference to the consumer's current front buffer.
    ///
    /// When using an exclusive consumer (`&mut TripleBufferConsumer<T>`), call
    /// [`Self::refresh`] before calling `read_buffer`. Callers sharing
    /// `&TripleBufferConsumer<T>` across threads should prefer
    /// [`Self::read_latest_clone`] and must not hold a `read_buffer` reference
    /// across a concurrent `read_latest_clone` call.
    #[must_use]
    #[inline]
    pub fn read_buffer(&self) -> &T {
        let front = self.front.load(Ordering::Acquire);
        // SAFETY: `front` is exclusively owned by the consumer side and is never
        // written by the producer while stored in `self.front`.
        unsafe { &*self.inner.slot_ptr(front) }
    }

    /// Atomically refreshes (if dirty) and clones the latest published value.
    ///
    /// Serializes concurrent shared readers via an `AtomicBool` guard with RAII
    /// release on `Drop`. Returns `None` if no new snapshot has been published
    /// or if another shared reader is currently inside `read_latest_clone`.
    #[must_use]
    pub fn read_latest_clone(&self) -> Option<T>
    where
        T: Clone,
    {
        let _guard = self.try_enter()?;
        let front = self.refresh_inner()?;
        // SAFETY: `_guard` serializes all consumer refreshes/clones via
        // `self.active`, and `front` is disjoint from the producer's `back`
        // slot and `middle_slot` until a subsequent refresh swaps it out.
        Some(unsafe { (&*self.inner.slot_ptr(front)).clone() })
    }

    #[inline]
    fn refresh_inner(&self) -> Option<usize> {
        let current_middle = self.inner.middle_slot.load(Ordering::Acquire);
        if (current_middle & DIRTY_BIT) == 0 {
            return None;
        }
        let old_front = self.front.load(Ordering::Relaxed);
        // Wait-free swap: hands `old_front` (clean) into `middle_slot` and
        // retrieves the latest published buffer even if the producer published
        // again after the dirty check above.
        let latest_middle = self
            .inner
            .middle_slot
            .swap(old_front as u8, Ordering::AcqRel);
        let new_front = usize::from(latest_middle & INDEX_MASK);
        self.front.store(new_front, Ordering::Release);
        Some(new_front)
    }

    #[inline]
    fn try_enter(&self) -> Option<ConsumerAccess<'_>> {
        match self
            .active
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        {
            Ok(_was_inactive) => Some(ConsumerAccess {
                active: &self.active,
            }),
            Err(_already_active) => None,
        }
    }
}

struct ConsumerAccess<'a> {
    active: &'a AtomicBool,
}

impl Drop for ConsumerAccess<'_> {
    #[inline]
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "std")]
    use alloc::sync::Arc;
    use alloc::vec::Vec;
    #[cfg(feature = "std")]
    use core::sync::atomic::{AtomicBool, Ordering};

    use super::triple_buffer;

    #[cfg(feature = "std")]
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct MultiFieldSnapshot {
        seq: u64,
        checksum: u64,
        tag: u32,
    }

    #[cfg(feature = "std")]
    impl MultiFieldSnapshot {
        const fn from_seq(seq: u64) -> Self {
            Self {
                seq,
                checksum: seq.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5_5A5A_5A5A_A5A5,
                tag: (seq & 0xFFFF_FFFF) as u32,
            }
        }

        const fn is_consistent(&self) -> bool {
            let expected = Self::from_seq(self.seq);
            self.checksum == expected.checksum && self.tag == expected.tag
        }
    }

    #[test]
    fn consumer_reads_initial_value_before_publish() {
        let (_producer, consumer) = triple_buffer(7usize);
        assert!(!consumer.has_unread());
        assert_eq!(*consumer.read_buffer(), 7);
    }

    #[test]
    fn refresh_publishes_latest_value() {
        let (mut producer, mut consumer) = triple_buffer(0usize);

        *producer.write_buffer() = 1;
        producer.publish();
        *producer.write_buffer() = 2;
        producer.publish();

        assert!(consumer.has_unread());
        assert!(consumer.refresh());
        assert_eq!(*consumer.read_buffer(), 2);
        assert!(!consumer.has_unread());
        assert!(!consumer.refresh());
    }

    #[test]
    fn shared_consumer_clones_latest_value_without_mutex() {
        let (mut producer, consumer) = triple_buffer(0usize);

        *producer.write_buffer() = 11;
        producer.publish();
        assert_eq!(consumer.read_latest_clone(), Some(11));
        assert_eq!(consumer.read_latest_clone(), None);

        *producer.write_buffer() = 12;
        producer.publish();
        assert_eq!(consumer.read_latest_clone(), Some(12));
    }

    #[test]
    fn producer_reuses_buffers_in_place_after_consumer_refresh() {
        let (mut producer, mut consumer) = triple_buffer(Vec::<usize>::with_capacity(8));

        producer.write_buffer().push(1);
        producer.publish();
        assert!(consumer.refresh());
        assert_eq!(consumer.read_buffer().as_slice(), &[1]);

        producer.write_buffer().clear();
        producer.write_buffer().extend_from_slice(&[2, 3]);
        producer.publish();
        assert!(consumer.refresh());
        assert_eq!(consumer.read_buffer().as_slice(), &[2, 3]);
    }

    #[test]
    fn debug_impls_format_cleanly() {
        let (producer, consumer) = triple_buffer(42u32);
        let prod_dbg = alloc::format!("{producer:?}");
        let cons_dbg = alloc::format!("{consumer:?}");
        assert!(prod_dbg.contains("TripleBufferProducer"));
        assert!(cons_dbg.contains("TripleBufferConsumer"));
    }

    #[cfg(feature = "std")]
    #[test]
    fn concurrent_multi_field_snapshots_are_monotonic_and_tear_free() {
        const TOTAL_WRITES: u64 = 20_000;

        let (mut producer, mut consumer) = triple_buffer(MultiFieldSnapshot::from_seq(0));
        let done = Arc::new(AtomicBool::new(false));
        let producer_done = Arc::clone(&done);

        let handle = std::thread::spawn(move || {
            for seq in 1..=TOTAL_WRITES {
                *producer.write_buffer() = MultiFieldSnapshot::from_seq(seq);
                producer.publish();
            }
            producer_done.store(true, Ordering::Release);
        });

        let mut last_seq = 0u64;
        while !done.load(Ordering::Acquire) {
            if consumer.refresh() {
                let snap = consumer.read_buffer();
                assert!(snap.is_consistent(), "Torn multi-field snapshot: {snap:?}");
                assert!(
                    snap.seq >= last_seq,
                    "Non-monotonic sequence: {} < {last_seq}",
                    snap.seq
                );
                last_seq = snap.seq;
            }
        }
        while consumer.refresh() {
            let snap = consumer.read_buffer();
            assert!(snap.is_consistent(), "Torn multi-field snapshot: {snap:?}");
            assert!(snap.seq >= last_seq);
            last_seq = snap.seq;
        }

        match handle.join() {
            Ok(()) => {}
            Err(payload) => panic!("Producer thread panicked: {payload:?}"),
        }
        assert_eq!(last_seq, TOTAL_WRITES);
    }
}
