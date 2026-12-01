//! `PooledBuffer<T>` wrapper and `Poolable` trait for pool-managed buffers.

use alloc::vec::Vec;
use core::ops::{Deref, DerefMut};

use super::{
    global::{SHUTDOWN_FLAG, global_pool, return_vec_to_global_buckets},
    pool::AudioBufferPool,
};
use crate::events::TimedMidiEvent;

/// A buffer that is managed by a pool.
/// It effectively wraps a `Vec<T>` but is intended to be returned to `AudioBufferPool`.
#[derive(Debug)]
pub struct PooledBuffer<T: Poolable> {
    pub(crate) data: Option<Vec<T>>,
}

impl<T: Poolable> Default for PooledBuffer<T> {
    fn default() -> Self {
        Self {
            data: Some(Vec::new()),
        }
    }
}

impl<T: Clone + Poolable> Clone for PooledBuffer<T> {
    /// Performs a deep copy of the buffer by cloning the underlying vector.
    /// Note: The cloned buffer will also be subject to leak detection if not returned to the pool.
    fn clone(&self) -> Self {
        Self {
            data: self.data.clone(),
        }
    }
}

impl<T: Poolable> PooledBuffer<T> {
    /// Creates a new `PooledBuffer` with the given data.
    #[must_use]
    pub const fn new(data: Vec<T>) -> Self {
        Self { data: Some(data) }
    }

    /// Returns the capacity.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.data.as_ref().map_or(0, Vec::capacity)
    }

    /// Returns a slice view of the underlying buffer.
    ///
    /// Returns an empty slice if the inner buffer has already been taken.
    /// Most hot paths should prefer the `Deref<Target = [T]>` impl, which
    /// provides the same result. This explicit method exists for readability
    /// in contexts where the deref coercion is not obvious.
    #[must_use]
    pub fn as_vec(&self) -> &[T] {
        self.data.as_deref().unwrap_or(&[])
    }

    /// Returns a mutable reference to the underlying vector.
    ///
    /// Re-initializes with an empty vector if the inner buffer has already been taken.
    pub fn as_vec_mut(&mut self) -> &mut Vec<T> {
        if self.data.is_none() {
            self.data = Some(Vec::new());
        }
        // Guaranteed `Some` after the check above.
        self.data.as_mut().unwrap_or_else(|| unreachable!())
    }

    /// Clears the buffer.
    pub fn clear(&mut self) {
        if let Some(d) = self.data.as_mut() {
            d.clear();
        }
    }

    /// Appends an element to the underlying vector.
    pub fn push(&mut self, value: T) {
        self.as_vec_mut().push(value);
    }

    /// Consumes the wrapper and returns the inner vector.
    #[must_use]
    pub fn into_inner(mut self) -> Vec<T> {
        if let Some(vec) = self.data.take() {
            return vec;
        }
        crate::logging::warn!(
            "PooledBuffer::into_inner called after buffer data was already taken"
        );
        Vec::new()
    }
}

impl PooledBuffer<f32> {
    /// Clones f32 buffer with pool reuse.
    #[must_use]
    pub fn clone_f32_with_pool(&self, pool: &mut AudioBufferPool) -> Self {
        if let Some(data) = &self.data {
            let mut new_vec = pool.get_vec_f32(data.len());
            if new_vec.capacity() >= data.len() {
                new_vec.clear();
                new_vec.extend_from_slice(data);
                Self::new(new_vec)
            } else {
                pool.return_f32_buffer(Self::new(new_vec));
                Self::new(Vec::new())
            }
        } else {
            Self::new(Vec::new())
        }
    }
}

impl PooledBuffer<TimedMidiEvent> {
    /// Clones MIDI buffer with pool reuse, clamping oversized bursts without reallocating
    /// while preserving note-release events (`NoteOff`, zero-velocity `NoteOn`, CC `120`/`123`).
    #[must_use]
    pub fn clone_midi_with_pool(&self, pool: &mut AudioBufferPool) -> Self {
        if let Some(data) = &self.data {
            let mut new_buf = pool.get_midi_buffer_with_capacity(data.len());
            if new_buf.capacity() >= data.len() {
                new_buf.as_vec_mut().extend_from_slice(data);
                new_buf
            } else if new_buf.capacity() > 0 {
                let dst = new_buf.as_vec_mut();
                for &ev in data {
                    crate::dsp::sub_block_slicer::push_vec_clamped_preserving_releases(dst, ev);
                }
                new_buf
            } else {
                pool.return_midi_buffer(new_buf);
                Self::new(Vec::new())
            }
        } else {
            pool.get_midi_buffer()
        }
    }
}

/// Trait for types whose `Vec<T>` buffers can be returned to the global pool.
pub trait Poolable: Sized {
    /// Return a `Vec<Self>` to the appropriate global bucket.
    fn return_to_global(vec: Vec<Self>);
}

impl Poolable for f32 {
    fn return_to_global(vec: Vec<Self>) {
        return_vec_to_global_buckets(vec, &global_pool().audio_buckets);
    }
}

impl Poolable for TimedMidiEvent {
    fn return_to_global(vec: Vec<Self>) {
        return_vec_to_global_buckets(vec, &global_pool().midi_buckets);
    }
}

impl Poolable for crate::graph::DataValue {
    fn return_to_global(vec: Vec<Self>) {
        return_vec_to_global_buckets(vec, &global_pool().data_value_buckets);
    }
}

impl<T: Poolable> Drop for PooledBuffer<T> {
    fn drop(&mut self) {
        if let Some(data) = self.data.take()
            && !SHUTDOWN_FLAG.load(core::sync::atomic::Ordering::Relaxed)
        {
            T::return_to_global(data);
        }
    }
}

impl<T: Poolable> Deref for PooledBuffer<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        match self.data.as_ref() {
            Some(v) => v.as_slice(),
            None => &[],
        }
    }
}

impl<T: Poolable> DerefMut for PooledBuffer<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        if self.data.is_none() {
            self.data = Some(Vec::new());
        }
        self.data
            .as_mut()
            .unwrap_or_else(|| unreachable!())
            .as_mut_slice()
    }
}
