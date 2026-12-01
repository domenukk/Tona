//! Lock-free single-producer single-consumer (SPSC) deferred-drop garbage ring (`no_std` + `alloc`).
//!
//! Allows the real-time audio thread (e.g. RP2350 Core 1) to retire owned heap allocations
//! (`Box<T>`, `Box<[T]>`, `Vec<T>`, `String`, `Arc<T>`, `Box<dyn GraphNode>`,
//! `Arc<dyn CustomGraphMessage>`) in $O(1)$ time with **zero** heap allocations and **zero**
//! heap deallocations on the audio thread. Core 0 or a host non-real-time collector thread
//! drains [`DeferredDropConsumer`] and runs the type-erased destructors safely off-RT.

use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use core::{
    mem::{ManuallyDrop, needs_drop, size_of},
    ptr::{NonNull, slice_from_raw_parts_mut},
};

use crate::graph::{CustomGraphMessage, GraphNode, SendConsumer, SendProducer};

/// Default capacity of [`deferred_drop_ring`] (`128` slots).
///
/// On 32-bit ARM (`RP2350`), `128 * size_of::<DeferredDropItem>()` (`>= 2,048 B`, `align == 4`)
/// contains zero atomics and exceeds the `160 B` internal SRAM threshold, routing the ring's
/// backing storage to 8 MiB external PSRAM while `rtrb::RingBuffer`'s `CachePadded` atomic header
/// (`align == 32, size <= 2,048 B`) routes to internal SRAM covered by the Global Exclusive Monitor.
pub const DEFAULT_DEFERRED_DROP_CAPACITY: usize = 128;

enum DeferredDropPayload {
    RawPtr {
        ptr: NonNull<u8>,
        drop_fn: unsafe fn(NonNull<u8>),
    },
    RawSliceOrVec {
        ptr: NonNull<u8>,
        len: usize,
        cap: usize,
        drop_fn: unsafe fn(NonNull<u8>, usize, usize),
    },
    GraphNode(ManuallyDrop<Box<dyn GraphNode>>),
    CustomMessage(ManuallyDrop<Arc<dyn CustomGraphMessage>>),
}

// SAFETY: Every constructor of `DeferredDropPayload` requires `T: Send + 'static` (or
// `Arc<T>` where `T: Send + Sync + 'static`, `Box<dyn GraphNode>` which is `Send`, or
// `Arc<dyn CustomGraphMessage>` which is `Send + Sync`), and `DeferredDropItem::from_raw`
// requires the caller to uphold `Send` ownership transfer across threads. Moving
// `DeferredDropPayload` across the SPSC ring transfers sole ownership to the consumer thread.
unsafe impl Send for DeferredDropPayload {}

/// Type-erased owned heap allocation queued for off-real-time destruction.
pub struct DeferredDropItem {
    payload: DeferredDropPayload,
}

impl core::fmt::Debug for DeferredDropItem {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DeferredDropItem").finish_non_exhaustive()
    }
}

// SAFETY: Caller guarantees `ptr` was produced by `Box::into_raw` on a valid `Box<T>`.
unsafe fn drop_boxed_value<T>(ptr: NonNull<u8>) {
    // SAFETY: `ptr` was produced by `Box::into_raw` on a valid `Box<T>` and sole ownership
    // was transferred into this `DeferredDropItem`.
    unsafe {
        drop(Box::from_raw(ptr.cast::<T>().as_ptr()));
    }
}

// SAFETY: Caller guarantees `ptr` was produced by `Arc::into_raw` on a valid `Arc<T>`.
unsafe fn drop_arc_value<T>(ptr: NonNull<u8>) {
    // SAFETY: `ptr` was produced by `Arc::into_raw` on a valid `Arc<T>` (`T: Send + Sync`)
    // and ownership of that strong reference was transferred into this `DeferredDropItem`.
    unsafe {
        drop(Arc::from_raw(ptr.cast::<T>().as_ptr().cast_const()));
    }
}

// SAFETY: Caller guarantees `(ptr, len)` was produced by `Box::into_raw` on a valid `Box<[T]>`.
unsafe fn drop_boxed_slice<T>(ptr: NonNull<u8>, len: usize, _cap: usize) {
    let raw_slice = slice_from_raw_parts_mut(ptr.cast::<T>().as_ptr(), len);
    // SAFETY: `(ptr, len)` was produced by `Box::into_raw` on a valid `Box<[T]>` and sole
    // ownership was transferred into this `DeferredDropItem`.
    unsafe {
        drop(Box::from_raw(raw_slice));
    }
}

// SAFETY: Caller guarantees `(ptr, len, cap)` came from `Vec<T>` prior to `mem::forget`.
unsafe fn drop_vec_parts<T>(ptr: NonNull<u8>, len: usize, cap: usize) {
    // SAFETY: `(ptr, len, cap)` came directly from `Vec::<T>::as_mut_ptr`, `len`, and
    // `capacity` immediately prior to `core::mem::forget`, transferring sole ownership.
    unsafe {
        drop(Vec::from_raw_parts(ptr.cast::<T>().as_ptr(), len, cap));
    }
}

impl DeferredDropItem {
    /// Wraps a raw non-null pointer and custom destructor function for off-RT execution.
    ///
    /// # Safety
    ///
    /// - `ptr` must own a valid value that may be safely sent to another thread (`Send`) and
    ///   destroyed exactly once by calling `drop_fn(ptr)`.
    /// - The caller must not access or drop `ptr` after passing it to `from_raw`.
    #[inline]
    #[must_use]
    pub const unsafe fn from_raw(ptr: NonNull<u8>, drop_fn: unsafe fn(NonNull<u8>)) -> Self {
        Self {
            payload: DeferredDropPayload::RawPtr { ptr, drop_fn },
        }
    }

    /// Captures a `Box<T>` without allocating or deallocating on the calling thread.
    #[inline]
    #[must_use]
    pub fn from_box<T: Send + 'static>(boxed: Box<T>) -> Self {
        let raw = Box::into_raw(boxed).cast::<u8>();
        // SAFETY: `Box::into_raw` always returns a non-null (aligned, possibly dangling for ZST) pointer.
        let ptr = unsafe { NonNull::new_unchecked(raw) };
        Self {
            payload: DeferredDropPayload::RawPtr {
                ptr,
                drop_fn: drop_boxed_value::<T>,
            },
        }
    }

    /// Captures a `Box<[T]>` without allocating or deallocating on the calling thread.
    ///
    /// Returns `None` if the slice is empty and `T` requires neither element drops nor heap free.
    #[inline]
    #[must_use]
    pub fn from_boxed_slice<T: Send + 'static>(slice: Box<[T]>) -> Option<Self> {
        let len = slice.len();
        if len == 0 || (size_of::<T>() == 0 && !needs_drop::<T>()) {
            core::mem::forget(slice);
            return None;
        }
        let raw = Box::into_raw(slice).cast::<u8>();
        // SAFETY: `Box::into_raw` on a boxed slice always returns a non-null data pointer.
        let ptr = unsafe { NonNull::new_unchecked(raw) };
        Some(Self {
            payload: DeferredDropPayload::RawSliceOrVec {
                ptr,
                len,
                cap: len,
                drop_fn: drop_boxed_slice::<T>,
            },
        })
    }

    /// Captures a `Vec<T>` without allocating or deallocating on the calling thread.
    ///
    /// Returns `None` (consuming `0` ring slots and `0` heap ops) when `vec` has zero capacity
    /// and holds no droppable elements.
    #[inline]
    #[must_use]
    pub fn from_vec<T: Send + 'static>(mut vec: Vec<T>) -> Option<Self> {
        let len = vec.len();
        let cap = vec.capacity();
        if cap == 0 && (len == 0 || !needs_drop::<T>()) {
            core::mem::forget(vec);
            return None;
        }
        let raw = vec.as_mut_ptr().cast::<u8>();
        core::mem::forget(vec);
        // SAFETY: `Vec::as_mut_ptr` is always non-null (`NonNull::dangling` when `cap == 0`).
        let ptr = unsafe { NonNull::new_unchecked(raw) };
        Some(Self {
            payload: DeferredDropPayload::RawSliceOrVec {
                ptr,
                len,
                cap,
                drop_fn: drop_vec_parts::<T>,
            },
        })
    }

    /// Captures a `String` without allocating or deallocating on the calling thread.
    #[inline]
    #[must_use]
    pub fn from_string(s: String) -> Option<Self> {
        Self::from_vec(s.into_bytes())
    }

    /// Captures an `Arc<T>` strong reference for off-RT decrement/deallocation.
    #[inline]
    #[must_use]
    pub fn from_arc<T: Send + Sync + 'static>(arc: Arc<T>) -> Self {
        let raw = Arc::into_raw(arc).cast_mut().cast::<u8>();
        // SAFETY: `Arc::into_raw` always returns a non-null pointer into the `ArcInner<T>` payload.
        let ptr = unsafe { NonNull::new_unchecked(raw) };
        Self {
            payload: DeferredDropPayload::RawPtr {
                ptr,
                drop_fn: drop_arc_value::<T>,
            },
        }
    }

    /// Captures a trait-object `Box<dyn GraphNode>` for off-RT destruction.
    #[inline]
    #[must_use]
    pub fn from_graph_node(node: Box<dyn GraphNode>) -> Self {
        Self {
            payload: DeferredDropPayload::GraphNode(ManuallyDrop::new(node)),
        }
    }

    /// Captures a trait-object `Arc<dyn CustomGraphMessage>` for off-RT destruction.
    #[inline]
    #[must_use]
    pub fn from_custom_message(msg: Arc<dyn CustomGraphMessage>) -> Self {
        Self {
            payload: DeferredDropPayload::CustomMessage(ManuallyDrop::new(msg)),
        }
    }
}

impl Drop for DeferredDropItem {
    fn drop(&mut self) {
        match &mut self.payload {
            &mut DeferredDropPayload::RawPtr { ptr, drop_fn } => {
                // SAFETY: `ptr` and `drop_fn` were paired at construction and `Drop` runs at most once.
                unsafe { drop_fn(ptr) };
            }
            &mut DeferredDropPayload::RawSliceOrVec {
                ptr,
                len,
                cap,
                drop_fn,
            } => {
                // SAFETY: `(ptr, len, cap)` and `drop_fn` were paired at construction and `Drop` runs once.
                unsafe { drop_fn(ptr, len, cap) };
            }
            DeferredDropPayload::GraphNode(node) => {
                // SAFETY: `node` is owned exclusively by this variant and dropped once here.
                unsafe { ManuallyDrop::drop(node) };
            }
            DeferredDropPayload::CustomMessage(msg) => {
                // SAFETY: `msg` is owned exclusively by this variant and dropped once here.
                unsafe { ManuallyDrop::drop(msg) };
            }
        }
    }
}

/// Real-time SPSC producer half of the lock-free deferred-drop garbage ring.
#[derive(Debug)]
pub struct DeferredDropProducer {
    producer: SendProducer<DeferredDropItem>,
    overflow_count: u64,
}

impl DeferredDropProducer {
    /// Pushes `item` onto the lock-free ring without allocating or deallocating.
    ///
    /// # Errors
    ///
    /// Returns `Err(item)` if all ring slots are currently full.
    #[inline]
    pub fn push(&mut self, item: DeferredDropItem) -> Result<(), DeferredDropItem> {
        match self.producer.0.push(item) {
            Ok(()) => Ok(()),
            Err(rtrb::PushError::Full(rejected)) => {
                self.overflow_count = self.overflow_count.saturating_add(1);
                Err(rejected)
            }
        }
    }

    /// Returns the number of free slots remaining in the ring.
    #[inline]
    #[must_use]
    pub fn available_slots(&self) -> usize {
        self.producer.0.slots()
    }

    /// Returns the cumulative count of full-ring push rejections observed.
    #[inline]
    #[must_use]
    pub const fn overflow_count(&self) -> u64 {
        self.overflow_count
    }
}

/// Non-real-time SPSC consumer half of the lock-free deferred-drop garbage ring.
///
/// Hold on Core 0 or a host background collector thread and invoke [`Self::drain`] periodically
/// (e.g. once per UI tick) to free retired audio-thread allocations off the real-time core.
#[derive(Debug)]
pub struct DeferredDropConsumer {
    consumer: SendConsumer<DeferredDropItem>,
}

/// Canonical alias for [`DeferredDropConsumer`] used by host/Core-0 garbage collectors.
pub type AudioDeferredDropCollector = DeferredDropConsumer;

impl DeferredDropConsumer {
    /// Pops and drops all currently queued [`DeferredDropItem`]s, returning the count freed.
    pub fn drain(&mut self) -> usize {
        let mut drained = 0usize;
        while let Ok(item) = self.consumer.0.pop() {
            drop(item);
            drained += 1;
        }
        drained
    }

    /// Pops and drops at most `max_items` queued [`DeferredDropItem`]s, returning the count freed.
    pub fn drain_bounded(&mut self, max_items: usize) -> usize {
        let mut drained = 0usize;
        while drained < max_items {
            match self.consumer.0.pop() {
                Ok(item) => {
                    drop(item);
                    drained += 1;
                }
                Err(rtrb::PopError::Empty) => break,
            }
        }
        drained
    }

    /// Pops a single oldest item and drops it, returning `true` if one was freed.
    #[inline]
    pub fn pop_and_drop_one(&mut self) -> bool {
        match self.consumer.0.pop() {
            Ok(item) => {
                drop(item);
                true
            }
            Err(rtrb::PopError::Empty) => false,
        }
    }

    /// Returns the number of retired items currently waiting to be dropped.
    #[inline]
    #[must_use]
    pub fn pending_len(&self) -> usize {
        self.consumer.0.slots()
    }

    /// Returns `true` when no retired items are waiting in the ring.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.consumer.0.is_empty()
    }
}

/// Creates a bounded lock-free SPSC `(DeferredDropProducer, DeferredDropConsumer)` pair.
#[must_use]
pub fn deferred_drop_ring(capacity: usize) -> (DeferredDropProducer, DeferredDropConsumer) {
    let (prod, cons) = rtrb::RingBuffer::new(capacity.max(1));
    (
        DeferredDropProducer {
            producer: SendProducer(prod),
            overflow_count: 0,
        },
        DeferredDropConsumer {
            consumer: SendConsumer(cons),
        },
    )
}

/// Converts an owned heap-allocated value into an optional [`DeferredDropItem`] without
/// allocating or deallocating on the calling real-time thread.
pub trait IntoDeferredDrop: Sized {
    /// Transfers heap ownership into a [`DeferredDropItem`], or returns `None` when empty/zero-cap.
    fn into_deferred_drop(self) -> Option<DeferredDropItem>;
}

impl<T: Send + 'static> IntoDeferredDrop for Box<T> {
    #[inline]
    fn into_deferred_drop(self) -> Option<DeferredDropItem> {
        Some(DeferredDropItem::from_box(self))
    }
}

impl<T: Send + 'static> IntoDeferredDrop for Box<[T]> {
    #[inline]
    fn into_deferred_drop(self) -> Option<DeferredDropItem> {
        DeferredDropItem::from_boxed_slice(self)
    }
}

impl<T: Send + 'static> IntoDeferredDrop for Vec<T> {
    #[inline]
    fn into_deferred_drop(self) -> Option<DeferredDropItem> {
        DeferredDropItem::from_vec(self)
    }
}

impl IntoDeferredDrop for String {
    #[inline]
    fn into_deferred_drop(self) -> Option<DeferredDropItem> {
        DeferredDropItem::from_string(self)
    }
}

impl IntoDeferredDrop for Box<dyn GraphNode> {
    #[inline]
    fn into_deferred_drop(self) -> Option<DeferredDropItem> {
        Some(DeferredDropItem::from_graph_node(self))
    }
}

impl<T: Send + Sync + 'static> IntoDeferredDrop for Arc<T> {
    #[inline]
    fn into_deferred_drop(self) -> Option<DeferredDropItem> {
        Some(DeferredDropItem::from_arc(self))
    }
}

impl IntoDeferredDrop for Arc<dyn CustomGraphMessage> {
    #[inline]
    fn into_deferred_drop(self) -> Option<DeferredDropItem> {
        Some(DeferredDropItem::from_custom_message(self))
    }
}

impl IntoDeferredDrop for crate::dsp::DelayLine {
    #[inline]
    fn into_deferred_drop(self) -> Option<DeferredDropItem> {
        DeferredDropItem::from_vec(self.into_backing_vec())
    }
}

#[cfg(test)]
mod tests {
    use core::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct DropProbe<'a>(&'a AtomicUsize);

    impl Drop for DropProbe<'_> {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn test_deferred_drop_ring_defers_destruction_until_drain() {
        static DROPS: AtomicUsize = AtomicUsize::new(0);
        DROPS.store(0, Ordering::SeqCst);

        let (mut prod, mut cons) = deferred_drop_ring(8);
        let boxed = Box::new(DropProbe(&DROPS));
        let slice: Box<[DropProbe<'static>]> =
            alloc::vec![DropProbe(&DROPS), DropProbe(&DROPS)].into_boxed_slice();
        let vec_items = alloc::vec![DropProbe(&DROPS), DropProbe(&DROPS), DropProbe(&DROPS)];

        prod.push(DeferredDropItem::from_box(boxed))
            .expect("push box");
        prod.push(DeferredDropItem::from_boxed_slice(slice).expect("non-empty boxed slice"))
            .expect("push slice");
        prod.push(DeferredDropItem::from_vec(vec_items).expect("non-empty vec"))
            .expect("push vec");

        assert_eq!(DROPS.load(Ordering::SeqCst), 0, "Zero drops before drain()");
        assert_eq!(cons.pending_len(), 3);

        let drained = cons.drain();
        assert_eq!(drained, 3);
        assert_eq!(
            DROPS.load(Ordering::SeqCst),
            6,
            "All 6 probes dropped on drain()"
        );
        assert!(cons.is_empty());
    }
}
