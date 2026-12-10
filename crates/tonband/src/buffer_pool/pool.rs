//! Thread-local `AudioBufferPool` for real-time audio processing.

use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use super::{
    global::{
        ALLOW_POOL_EXPANSION, DEFAULT_MIDI_CAPACITY, EMERGENCY_SCRATCH_COUNT, LOCAL_BATCH_LIMIT,
        LOCAL_MIDI_LIMIT, LOCAL_POOL_LIMIT, MAX_CHANNELS, MAX_FRAMES, NUM_BUCKETS,
        POOL_EXHAUSTION_COUNT, flush_buckets_to_global, global_pool, interleave_planar,
        return_to_local_or_global, try_pop_from_global_buckets, try_pop_from_local_buckets,
    },
    pooled_buffer::PooledBuffer,
};
use crate::events::TimedMidiEvent;

/// A thread-local buffer pool.
pub(crate) const MIDI_SCRATCH_CAPACITY: usize =
    if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
        64
    } else {
        256
    };

const DATA_VALUE_SCRATCH_CAPACITY: usize =
    if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
        96
    } else {
        256
    };

/// Compact embedded-voice audio buffer capacity (`512` stereo frames = `4 KiB` per buffer).
const EMBEDDED_VOICE_AUDIO_CAP: usize = 1024;
/// Compact embedded-voice MIDI scratch buffer capacity.
const EMBEDDED_VOICE_MIDI_CAP: usize = 64;
/// Compact embedded-voice `DataValue` batch vector capacity (covers large Mixer/Sequencer ports).
const EMBEDDED_VOICE_DATA_CAP: usize = 128;
/// Compact embedded-voice pre-warmed audio/MIDI/DataValue slot counts and local bucket ceiling.
const EMBEDDED_VOICE_PREWARM_AUDIO: usize = 32;
const EMBEDDED_VOICE_PREWARM_MIDI: usize = 16;
const EMBEDDED_VOICE_PREWARM_DATA: usize = 16;
const EMBEDDED_VOICE_LOCAL_LIMIT: usize = 64;
const EMBEDDED_VOICE_EMERGENCY_SCRATCH: usize = 2;

/// Pre-warming and capacity profile for [`AudioBufferPool`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BufferPoolProfile {
    /// Full DAW / studio session pool sized for large multi-track graphs and `MAX_FRAMES` blocks.
    #[default]
    StudioDefault,
    /// Compact per-voice embedded pool sized for game engines, multi-voice synths, and WASM
    /// (`512`-frame stereo audio buffers = `4 KiB` each, `32` audio / `16` MIDI / `16` data-value
    /// slots pre-warmed, capped at `64` local buffers -> `~250 KiB` vs `~150 MiB` desktop /
    /// `~18 MiB` `wasm32`).
    EmbeddedVoice,
}

impl BufferPoolProfile {
    #[inline]
    #[must_use]
    const fn audio_cap(self) -> usize {
        let full = MAX_FRAMES * MAX_CHANNELS;
        match self {
            Self::StudioDefault => full,
            Self::EmbeddedVoice => {
                if EMBEDDED_VOICE_AUDIO_CAP < full {
                    EMBEDDED_VOICE_AUDIO_CAP
                } else {
                    full
                }
            }
        }
    }

    #[inline]
    #[must_use]
    const fn midi_cap(self) -> usize {
        match self {
            Self::StudioDefault => MIDI_SCRATCH_CAPACITY,
            Self::EmbeddedVoice => {
                if EMBEDDED_VOICE_MIDI_CAP < MIDI_SCRATCH_CAPACITY {
                    EMBEDDED_VOICE_MIDI_CAP
                } else {
                    MIDI_SCRATCH_CAPACITY
                }
            }
        }
    }

    #[inline]
    #[must_use]
    const fn data_cap(self) -> usize {
        match self {
            Self::StudioDefault => DATA_VALUE_SCRATCH_CAPACITY,
            Self::EmbeddedVoice => {
                if EMBEDDED_VOICE_DATA_CAP < DATA_VALUE_SCRATCH_CAPACITY {
                    EMBEDDED_VOICE_DATA_CAP
                } else {
                    DATA_VALUE_SCRATCH_CAPACITY
                }
            }
        }
    }

    #[inline]
    #[must_use]
    const fn local_audio_limit(self) -> usize {
        match self {
            Self::StudioDefault => LOCAL_POOL_LIMIT,
            Self::EmbeddedVoice => {
                if EMBEDDED_VOICE_LOCAL_LIMIT < LOCAL_POOL_LIMIT {
                    EMBEDDED_VOICE_LOCAL_LIMIT
                } else {
                    LOCAL_POOL_LIMIT
                }
            }
        }
    }

    #[inline]
    #[must_use]
    const fn local_midi_limit(self) -> usize {
        match self {
            Self::StudioDefault => LOCAL_MIDI_LIMIT,
            Self::EmbeddedVoice => {
                if EMBEDDED_VOICE_LOCAL_LIMIT < LOCAL_MIDI_LIMIT {
                    EMBEDDED_VOICE_LOCAL_LIMIT
                } else {
                    LOCAL_MIDI_LIMIT
                }
            }
        }
    }

    #[inline]
    #[must_use]
    const fn local_batch_limit(self) -> usize {
        match self {
            Self::StudioDefault => LOCAL_BATCH_LIMIT,
            Self::EmbeddedVoice => {
                if EMBEDDED_VOICE_LOCAL_LIMIT < LOCAL_BATCH_LIMIT {
                    EMBEDDED_VOICE_LOCAL_LIMIT
                } else {
                    LOCAL_BATCH_LIMIT
                }
            }
        }
    }

    #[inline]
    #[must_use]
    const fn emergency_scratch_count(self) -> usize {
        match self {
            Self::StudioDefault => EMERGENCY_SCRATCH_COUNT,
            Self::EmbeddedVoice => {
                if EMBEDDED_VOICE_EMERGENCY_SCRATCH < EMERGENCY_SCRATCH_COUNT {
                    EMBEDDED_VOICE_EMERGENCY_SCRATCH
                } else {
                    EMERGENCY_SCRATCH_COUNT
                }
            }
        }
    }

    #[inline]
    #[must_use]
    const fn prewarm_counts(self) -> (usize, usize, usize) {
        match self {
            Self::EmbeddedVoice => (
                if EMBEDDED_VOICE_PREWARM_AUDIO < LOCAL_POOL_LIMIT {
                    EMBEDDED_VOICE_PREWARM_AUDIO
                } else {
                    LOCAL_POOL_LIMIT
                },
                if EMBEDDED_VOICE_PREWARM_MIDI < LOCAL_MIDI_LIMIT {
                    EMBEDDED_VOICE_PREWARM_MIDI
                } else {
                    LOCAL_MIDI_LIMIT
                },
                if EMBEDDED_VOICE_PREWARM_DATA < LOCAL_BATCH_LIMIT {
                    EMBEDDED_VOICE_PREWARM_DATA
                } else {
                    LOCAL_BATCH_LIMIT
                },
            ),
            Self::StudioDefault => {
                if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
                    (LOCAL_POOL_LIMIT, LOCAL_MIDI_LIMIT, LOCAL_BATCH_LIMIT)
                } else if cfg!(any(target_os = "android", target_os = "ios")) {
                    const MOBILE_PREWARM_BUFFERS: usize = 64;
                    (
                        MOBILE_PREWARM_BUFFERS,
                        MOBILE_PREWARM_BUFFERS,
                        MOBILE_PREWARM_BUFFERS,
                    )
                } else if cfg!(target_arch = "wasm32") {
                    (512, 512, 512)
                } else {
                    (1024, 1024, 1024)
                }
            }
        }
    }
}

/// Snapshot of buffer pool free-list counts across local buckets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolStats {
    /// Total free audio buffers currently held in local buckets.
    pub audio_pool_free: usize,
    /// Total free MIDI buffers currently held in local buckets.
    pub midi_pool_free: usize,
    /// Total free `DataValue` batch vectors currently held in local buckets.
    pub data_batch_pool_free: usize,
}

#[derive(Debug)]
pub struct AudioBufferPool {
    pub(crate) audio_buckets: Vec<Vec<Vec<f32>>>,
    pub(crate) midi_buckets: Vec<Vec<Vec<TimedMidiEvent>>>,
    pub(crate) data_value_buckets: Vec<Vec<Vec<crate::graph::DataValue>>>,
    /// Pre-allocated emergency audio scratch buffers used when the pool is
    /// exhausted and expansion is disabled, avoiding a heap allocation on
    /// the real-time audio thread.
    pub(crate) emergency_scratch: Vec<Vec<f32>>,
    /// Pre-allocated emergency MIDI scratch buffers used when the pool is
    /// exhausted and expansion is disabled, avoiding a heap allocation on
    /// the real-time audio thread while honoring requested capacity.
    pub(crate) emergency_midi_scratch: Vec<Vec<TimedMidiEvent>>,
    /// Pre-allocated emergency `DataValue` scratch buffers used when the pool
    /// is exhausted and expansion is disabled, avoiding a heap allocation on
    /// the real-time audio thread while honoring requested capacity.
    pub(crate) emergency_data_value_scratch: Vec<Vec<crate::graph::DataValue>>,
    /// Whether this pool may allocate beyond its pre-warmed sizes.
    ///
    /// This is the authoritative, **per-pool** expansion policy. It is read
    /// once per allocation (never re-read from the process-global
    /// `ALLOW_POOL_EXPANSION` atomic mid-allocation), so the decision is a
    /// single consistent value. That removes the time-of-check/time-of-use
    /// race that previously existed between two independent reads of the
    /// global atomic and made parallel allocations memory-unsafe.
    allow_expansion: bool,
    /// Number of pool exhaustion events recorded on this pool instance.
    exhaustion_count: usize,
    /// Number of buffers returned to this pool that overflowed both local and global buckets.
    leak_count: usize,
    /// Net count of buffers checked out (`get_*`) minus returned (`return_*`) on this pool.
    in_flight_count: isize,
    /// Sizing profile governing prewarm and `ensure_warm` capacities on this pool instance.
    profile: BufferPoolProfile,
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    shm_buffers: Vec<crate::shm::ShmRingBuffer>,
}

impl Default for AudioBufferPool {
    fn default() -> Self {
        Self::empty_with_profile(BufferPoolProfile::StudioDefault)
    }
}

impl AudioBufferPool {
    /// Creates an empty (un-prewarmed) buffer pool configured with `profile`.
    #[must_use]
    fn empty_with_profile(profile: BufferPoolProfile) -> Self {
        let local_audio = profile.local_audio_limit();
        let local_midi = profile.local_midi_limit();
        let local_data = profile.local_batch_limit();
        let mut audio_buckets = Vec::with_capacity(NUM_BUCKETS);
        let mut midi_buckets = Vec::with_capacity(NUM_BUCKETS);
        let mut data_value_buckets = Vec::with_capacity(NUM_BUCKETS);
        for _ in 0..NUM_BUCKETS {
            audio_buckets.push(Vec::with_capacity(local_audio));
            midi_buckets.push(Vec::with_capacity(local_midi));
            data_value_buckets.push(Vec::with_capacity(local_data));
        }
        let cap = profile.audio_cap();
        let midi_cap = profile.midi_cap();
        let data_cap = profile.data_cap();
        let emergency_count = profile.emergency_scratch_count();
        let mut emergency_scratch = Vec::with_capacity(emergency_count);
        let mut emergency_midi_scratch = Vec::with_capacity(emergency_count);
        let mut emergency_data_value_scratch = Vec::with_capacity(emergency_count);
        for _ in 0..emergency_count {
            emergency_scratch.push(Vec::with_capacity(cap));
            emergency_midi_scratch.push(Vec::with_capacity(midi_cap));
            emergency_data_value_scratch.push(Vec::with_capacity(data_cap));
        }
        Self {
            audio_buckets,
            midi_buckets,
            data_value_buckets,
            emergency_scratch,
            emergency_midi_scratch,
            emergency_data_value_scratch,
            // Seed the per-pool policy from the process-global default once, at
            // construction. After this the pool never consults the global for
            // allocation decisions (see `allow_expansion`).
            allow_expansion: ALLOW_POOL_EXPANSION.load(Ordering::Relaxed),
            exhaustion_count: 0,
            leak_count: 0,
            in_flight_count: 0,
            profile,
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            shm_buffers: Vec::new(),
        }
    }

    /// Creates a new buffer pool using [`BufferPoolProfile::StudioDefault`].
    #[must_use]
    pub fn new() -> Self {
        Self::new_with_profile(BufferPoolProfile::StudioDefault)
    }

    /// Creates and pre-warms a new buffer pool using the specified [`BufferPoolProfile`].
    #[must_use]
    pub fn new_with_profile(profile: BufferPoolProfile) -> Self {
        let mut pool = Self::empty_with_profile(profile);
        pool.prewarm();
        pool
    }

    /// Returns the sizing profile active on this buffer pool.
    #[inline]
    #[must_use]
    pub const fn profile(&self) -> BufferPoolProfile {
        self.profile
    }

    /// Sets whether this pool may allocate beyond its pre-warmed sizes.
    ///
    /// This is the authoritative, per-pool expansion policy consulted by every
    /// allocation path. It is independent of the process-global
    /// [`set_allow_pool_expansion`](crate::buffer_pool::set_allow_pool_expansion),
    /// which now only seeds the initial value at construction. Configuring the
    /// policy on the pool instance (rather than a shared global) avoids
    /// cross-thread interference between pools.
    pub const fn set_expansion_policy(&mut self, allow: bool) {
        self.allow_expansion = allow;
    }

    /// Refreshes `self.allow_expansion` from the process-global expansion policy flag.
    #[inline]
    pub fn sync_expansion_policy_from_global(&mut self) {
        self.allow_expansion = ALLOW_POOL_EXPANSION.load(Ordering::Relaxed);
    }

    /// Returns a snapshot of current local bucket free-list counts.
    #[must_use]
    pub fn stats(&self) -> PoolStats {
        PoolStats {
            audio_pool_free: self.audio_buckets.iter().map(Vec::len).sum(),
            midi_pool_free: self.midi_buckets.iter().map(Vec::len).sum(),
            data_batch_pool_free: self.data_value_buckets.iter().map(Vec::len).sum(),
        }
    }

    /// Returns the number of pool exhaustion events recorded on this pool instance.
    #[must_use]
    pub const fn exhaustion_count(&self) -> usize {
        self.exhaustion_count
    }

    /// Returns the number of buffers returned to this pool instance that overflowed both
    /// local and global buckets.
    #[must_use]
    pub const fn leak_count(&self) -> usize {
        self.leak_count
    }

    /// Returns the net count of buffers checked out minus returned on this pool instance.
    #[must_use]
    pub const fn in_flight_count(&self) -> isize {
        self.in_flight_count
    }

    #[inline]
    fn record_exhaustion(&mut self) {
        self.exhaustion_count = self.exhaustion_count.saturating_add(1);
        POOL_EXHAUSTION_COUNT.fetch_add(1, Ordering::Relaxed);
    }

    /// Pre-allocate buffers for common sizes.
    ///
    /// Reuses buffers already in the global pool (left by previous pool
    /// instances) before allocating fresh ones.  This prevents unbounded
    /// accumulation in the global pool across pool create/destroy cycles.
    pub fn prewarm(&mut self) {
        let (audio_prewarm_count, midi_prewarm_count, data_prewarm_count) =
            self.profile.prewarm_counts();
        let global = global_pool();
        let cap = self.profile.audio_cap();
        for _ in 0..audio_prewarm_count {
            let vec = try_pop_from_global_buckets(&global.audio_buckets, cap)
                .unwrap_or_else(|| Vec::with_capacity(cap));
            self.return_vec_f32(vec);
        }

        // Pre-warm MIDI buffers.
        let midi_capacity = self.profile.midi_cap();
        for _ in 0..midi_prewarm_count {
            let vec = try_pop_from_global_buckets(&global.midi_buckets, midi_capacity)
                .unwrap_or_else(|| Vec::with_capacity(midi_capacity));
            self.return_midi_buffer(PooledBuffer::new(vec));
        }

        // Pre-warm DataValue buckets (node inputs/outputs containers — Mixer/Sequencer have >80 ports).
        let data_capacity = self.profile.data_cap();
        for _ in 0..data_prewarm_count {
            let vec = try_pop_from_global_buckets(&global.data_value_buckets, data_capacity)
                .unwrap_or_else(|| Vec::with_capacity(data_capacity));
            self.return_data_value_vec(vec);
        }
    }

    /// Ensures at least `min_buffers` pre-allocated audio buffers, MIDI buffers,
    /// and `DataBatch` instances are present in the local pool before entering a
    /// real-time processing section.
    ///
    /// In steady state, when local buckets already hold at least `min_buffers`
    /// entries of sufficient capacity, this performs a simple count check and
    /// does zero allocations.
    pub fn ensure_warm(&mut self, min_buffers: usize) {
        #[cfg(feature = "std")]
        let in_rt = crate::safety::is_in_real_time_context();
        #[cfg(not(feature = "std"))]
        let in_rt = false;
        let can_expand = self.allow_expansion && !in_rt;

        let audio_target = min_buffers.min(self.profile.local_audio_limit());
        let cap = self.profile.audio_cap();
        let bucket_idx = cap.max(1).ilog2() as usize;
        let current_audio: usize = self
            .audio_buckets
            .iter()
            .skip(bucket_idx)
            .map(Vec::len)
            .sum();
        if current_audio < audio_target {
            let global = global_pool();
            for _ in current_audio..audio_target {
                if let Some(vec) = try_pop_from_global_buckets(&global.audio_buckets, cap) {
                    self.return_vec_f32(vec);
                } else if can_expand {
                    self.return_vec_f32(Vec::with_capacity(cap));
                } else {
                    break;
                }
            }
        }

        let midi_target = min_buffers.min(self.profile.local_midi_limit());
        let midi_capacity: usize = self.profile.midi_cap();
        let midi_idx = midi_capacity.max(1).ilog2() as usize;
        let current_midi: usize = self.midi_buckets.iter().skip(midi_idx).map(Vec::len).sum();
        if current_midi < midi_target {
            let global = global_pool();
            for _ in current_midi..midi_target {
                if let Some(vec) = try_pop_from_global_buckets(&global.midi_buckets, midi_capacity)
                {
                    self.return_midi_buffer(PooledBuffer::new(vec));
                } else if can_expand {
                    self.return_midi_buffer(PooledBuffer::new(Vec::with_capacity(midi_capacity)));
                } else {
                    break;
                }
            }
        }

        let data_target = min_buffers.min(self.profile.local_batch_limit());
        let data_capacity: usize = self.profile.data_cap();
        let data_idx = data_capacity.max(1).ilog2() as usize;
        let current_data: usize = self
            .data_value_buckets
            .iter()
            .skip(data_idx)
            .map(Vec::len)
            .sum();
        if current_data < data_target {
            let global = global_pool();
            for _ in current_data..data_target {
                if let Some(vec) =
                    try_pop_from_global_buckets(&global.data_value_buckets, data_capacity)
                {
                    self.return_data_value_vec(vec);
                } else if can_expand {
                    self.return_data_value_vec(Vec::with_capacity(data_capacity));
                } else {
                    break;
                }
            }
        }
    }

    fn flush_to_global(&mut self) {
        let global = global_pool();
        flush_buckets_to_global(&mut self.audio_buckets, &global.audio_buckets);
        flush_buckets_to_global(&mut self.midi_buckets, &global.midi_buckets);
        flush_buckets_to_global(&mut self.data_value_buckets, &global.data_value_buckets);
    }

    /// Pushes surplus free buffers above `keep_per_bucket` back to the lock-free global pool
    /// so parallel worker-thread pools stay warm without allocating or dropping on the RT thread.
    pub fn rebalance_excess_to_global(&mut self, keep_per_bucket: usize) {
        let global = global_pool();
        for (idx, bucket) in self.audio_buckets.iter_mut().enumerate() {
            if let Some(queue) = global.audio_buckets.get(idx) {
                while bucket.len() > keep_per_bucket {
                    let Some(vec) = bucket.pop() else { break };
                    if let Err(rejected) = queue.push(vec) {
                        bucket.push(rejected);
                        break;
                    }
                }
            }
        }
        for (idx, bucket) in self.midi_buckets.iter_mut().enumerate() {
            if let Some(queue) = global.midi_buckets.get(idx) {
                while bucket.len() > keep_per_bucket {
                    let Some(vec) = bucket.pop() else { break };
                    if let Err(rejected) = queue.push(vec) {
                        bucket.push(rejected);
                        break;
                    }
                }
            }
        }
        for (idx, bucket) in self.data_value_buckets.iter_mut().enumerate() {
            if let Some(queue) = global.data_value_buckets.get(idx) {
                while bucket.len() > keep_per_bucket {
                    let Some(vec) = bucket.pop() else { break };
                    if let Err(rejected) = queue.push(vec) {
                        bucket.push(rejected);
                        break;
                    }
                }
            }
        }
    }

    /// Gets an audio buffer with at least `capacity`.
    /// Buffers are always zeroed to prevent stale audio data from leaking.
    pub fn get_audio_buffer(
        &mut self,
        frames: usize,
        channels: usize,
    ) -> crate::graph::AudioBuffer {
        let capacity = frames * channels;
        let mut vec = self.get_vec_f32(capacity);
        vec.clear();
        let target_len = if !self.allow_expansion && capacity > vec.capacity() {
            #[cfg(feature = "std")]
            let is_rt = crate::safety::is_in_real_time_context();
            #[cfg(not(feature = "std"))]
            let is_rt = true;
            if is_rt { vec.capacity() } else { capacity }
        } else {
            capacity
        };
        vec.resize(target_len, 0.0);
        let mut buf = crate::graph::AudioBuffer::from_pooled(PooledBuffer::new(vec), channels);
        buf.make_silent();
        buf
    }

    /// Convenience alias for [`get_audio_buffer`](Self::get_audio_buffer) –
    /// buffers from the pool are always zeroed, so this behaves identically.
    #[inline]
    pub fn get_audio_buffer_zeroed(
        &mut self,
        frames: usize,
        channels: usize,
    ) -> crate::graph::AudioBuffer {
        self.get_audio_buffer(frames, channels)
    }

    /// Gets an automation buffer with at least `frames` capacity.
    pub fn get_automation_buffer(&mut self, frames: usize) -> crate::graph::AutomationBuffer {
        let mut vec = self.get_vec_f32(frames);
        vec.clear();
        let target_len = if !self.allow_expansion && frames > vec.capacity() {
            #[cfg(feature = "std")]
            let is_rt = crate::safety::is_in_real_time_context();
            #[cfg(not(feature = "std"))]
            let is_rt = true;
            if is_rt { vec.capacity() } else { frames }
        } else {
            frames
        };
        vec.resize(target_len, 0.0);
        crate::graph::AutomationBuffer::new(PooledBuffer::new(vec))
    }

    pub(crate) fn get_vec_f32(&mut self, capacity: usize) -> Vec<f32> {
        self.in_flight_count = self.in_flight_count.saturating_add(1);
        if let Some(vec) = try_pop_from_local_buckets(&mut self.audio_buckets, capacity) {
            return vec;
        }

        if let Some(vec) = try_pop_from_global_buckets(&global_pool().audio_buckets, capacity) {
            return vec;
        }

        // Pool overflow — dynamic expansion mid-callback is restricted.
        #[cfg(feature = "std")]
        {
            let is_rt = crate::safety::is_in_real_time_context();
            if is_rt {
                // Format diagnostics into a stack buffer to avoid heap
                // allocation on the real-time audio thread.
                struct StackWriter<'a> {
                    buf: &'a mut [u8],
                    pos: usize,
                }
                impl core::fmt::Write for StackWriter<'_> {
                    fn write_str(&mut self, s: &str) -> core::fmt::Result {
                        let bytes = s.as_bytes();
                        let space = self.buf.len() - self.pos;
                        let n = bytes.len().min(space);
                        self.buf[self.pos..self.pos + n].copy_from_slice(&bytes[..n]);
                        self.pos += n;
                        Ok(())
                    }
                }
                let mut buf = [0u8; 256];
                let mut w = StackWriter {
                    buf: &mut buf,
                    pos: 0,
                };
                for (i, bucket) in self.audio_buckets.iter().enumerate() {
                    let len = bucket.len();
                    if len > 0 {
                        use core::fmt::Write;
                        if core::write!(w, " {i}:{len}").is_err() {
                            break; // diagnostic buffer full, truncate
                        }
                    }
                }
                let pos = w.pos;
                let diag = core::str::from_utf8(&buf[..pos]).unwrap_or("<invalid>");
                crate::logging::error!(
                    "POOL FALLBACK: req_cap={capacity}, local_buckets_occupied:{diag}"
                );
            }
        }

        if self.allow_expansion {
            return Vec::with_capacity(capacity.max(MAX_FRAMES * MAX_CHANNELS));
        }
        self.record_exhaustion();
        // Prefer a pre-allocated emergency scratch buffer to avoid heap
        // allocation on the real-time audio thread. The scratch buffers are
        // pre-sized to `MAX_FRAMES * MAX_CHANNELS`, so they can only satisfy a
        // request that fits. Returning an undersized scratch would violate this
        // method's "at least `capacity`" contract and cause capacity-checking
        // callers (e.g. `PooledBuffer::clone_f32_with_pool`) to silently drop
        // data by returning an empty buffer. For an oversized request, put the
        // scratch back and fall through to a correctly-sized allocation instead.
        if let Some(mut scratch) = self.emergency_scratch.pop() {
            if scratch.capacity() >= capacity {
                scratch.clear();
                return scratch;
            }
            self.emergency_scratch.push(scratch);
        }
        Vec::with_capacity(capacity.max(MAX_FRAMES * MAX_CHANNELS))
    }

    /// Returns an audio buffer to the pool.
    pub fn return_audio_buffer(&mut self, buf: crate::graph::AudioBuffer) {
        let vec = buf.into_inner().into_inner();
        self.return_vec_f32(vec);
    }

    /// Returns a raw f32 pooled buffer to the pool.
    pub fn return_f32_buffer(&mut self, buf: PooledBuffer<f32>) {
        let vec = buf.into_inner();
        self.return_vec_f32(vec);
    }

    pub(crate) fn return_vec_f32(&mut self, mut vec: Vec<f32>) {
        self.in_flight_count = self.in_flight_count.saturating_sub(1);
        vec.clear();
        if self.emergency_scratch.len() < EMERGENCY_SCRATCH_COUNT
            && vec.capacity() >= MAX_FRAMES * MAX_CHANNELS
        {
            self.emergency_scratch.push(vec);
            return;
        }
        return_to_local_or_global(
            &mut self.audio_buckets,
            &global_pool().audio_buckets,
            vec,
            &mut self.leak_count,
        );
    }

    /// Gets a MIDI buffer with at least `capacity` when available.
    ///
    /// When dynamic pool expansion is disabled (`allow_expansion == false`) and `capacity`
    /// exceeds the largest pre-allocated bucket (e.g. `MIDI_SCRATCH_CAPACITY = 64` on
    /// `embedded-dsp`), this returns the largest available pre-allocated buffer (zero heap
    /// allocations, never panicking) so callers can clamp bursts while preserving releases.
    pub fn get_midi_buffer_with_capacity(
        &mut self,
        capacity: usize,
    ) -> PooledBuffer<TimedMidiEvent> {
        self.in_flight_count = self.in_flight_count.saturating_add(1);
        if let Some(vec) = try_pop_from_local_buckets(&mut self.midi_buckets, capacity) {
            return PooledBuffer::new(vec);
        }

        if let Some(vec) = try_pop_from_global_buckets(&global_pool().midi_buckets, capacity) {
            return PooledBuffer::new(vec);
        }

        // Pool overflow — dynamic expansion mid-callback is restricted.
        if self.allow_expansion {
            return PooledBuffer::new(Vec::with_capacity(capacity.max(MIDI_SCRATCH_CAPACITY)));
        }
        self.record_exhaustion();
        if capacity <= MIDI_SCRATCH_CAPACITY
            && let Some(mut scratch) = self.emergency_midi_scratch.pop()
        {
            if scratch.capacity() >= capacity {
                scratch.clear();
                return PooledBuffer::new(scratch);
            }
            self.emergency_midi_scratch.push(scratch);
        }
        for bucket in self.midi_buckets.iter_mut().rev() {
            if let Some(mut vec) = bucket.pop() {
                vec.clear();
                return PooledBuffer::new(vec);
            }
        }
        for queue in global_pool().midi_buckets.iter().rev() {
            if let Some(mut vec) = queue.pop() {
                vec.clear();
                return PooledBuffer::new(vec);
            }
        }
        if let Some(mut scratch) = self.emergency_midi_scratch.pop() {
            scratch.clear();
            return PooledBuffer::new(scratch);
        }
        PooledBuffer::new(Vec::new())
    }

    /// Gets a MIDI buffer with default capacity.
    pub fn get_midi_buffer(&mut self) -> PooledBuffer<TimedMidiEvent> {
        self.get_midi_buffer_with_capacity(DEFAULT_MIDI_CAPACITY)
    }

    /// Returns a MIDI buffer.
    pub fn return_midi_buffer(&mut self, buf: PooledBuffer<TimedMidiEvent>) {
        self.in_flight_count = self.in_flight_count.saturating_sub(1);
        let mut vec = buf.into_inner();
        vec.clear();
        if self.emergency_midi_scratch.len() < EMERGENCY_SCRATCH_COUNT
            && vec.capacity() >= MIDI_SCRATCH_CAPACITY
        {
            self.emergency_midi_scratch.push(vec);
            return;
        }
        return_to_local_or_global(
            &mut self.midi_buckets,
            &global_pool().midi_buckets,
            vec,
            &mut self.leak_count,
        );
    }

    #[must_use]
    pub const fn create_automation_from_vec(&self, data: Vec<f32>) -> PooledBuffer<f32> {
        PooledBuffer::new(data)
    }

    /// Creates a pooled MIDI buffer from a vector of events.
    #[must_use]
    pub const fn midi_from(events: Vec<TimedMidiEvent>) -> PooledBuffer<TimedMidiEvent> {
        PooledBuffer::new(events)
    }

    #[must_use]
    pub fn audio_from(data: Vec<f32>, channels: usize) -> crate::graph::AudioBuffer {
        crate::graph::AudioBuffer::from_pooled(PooledBuffer::new(data), channels)
    }

    /// Creates a pooled buffer from planar data (Vec of channels).
    /// Assumes all channels have the same length.
    #[must_use]
    pub fn create_from_planar(planar: &[Vec<f32>]) -> PooledBuffer<f32> {
        PooledBuffer::new(interleave_planar(planar))
    }

    /// Gets a `Vec<DataValue>` from the pool.
    ///
    /// When dynamic pool expansion is disabled (`allow_expansion == false`) and `capacity`
    /// exceeds the largest pre-allocated bucket or the pool is exhausted, this records
    /// pool exhaustion and returns the largest available pre-allocated vector (or `Vec::new()`
    /// as last resort, never panicking on the real-time audio thread).
    pub fn get_data_value_vec(&mut self, capacity: usize) -> Vec<crate::graph::DataValue> {
        self.in_flight_count = self.in_flight_count.saturating_add(1);
        if let Some(vec) = try_pop_from_local_buckets(&mut self.data_value_buckets, capacity) {
            return vec;
        }

        if let Some(vec) = try_pop_from_global_buckets(&global_pool().data_value_buckets, capacity)
        {
            return vec;
        }

        // Pool overflow — dynamic expansion mid-callback is restricted.
        if self.allow_expansion {
            return Vec::with_capacity(capacity.max(DATA_VALUE_SCRATCH_CAPACITY));
        }
        self.record_exhaustion();
        if capacity <= DATA_VALUE_SCRATCH_CAPACITY
            && let Some(mut scratch) = self.emergency_data_value_scratch.pop()
        {
            if scratch.capacity() >= capacity {
                scratch.clear();
                return scratch;
            }
            self.emergency_data_value_scratch.push(scratch);
        }
        for bucket in self.data_value_buckets.iter_mut().rev() {
            if let Some(mut vec) = bucket.pop() {
                vec.clear();
                return vec;
            }
        }
        for queue in global_pool().data_value_buckets.iter().rev() {
            if let Some(mut vec) = queue.pop() {
                vec.clear();
                return vec;
            }
        }
        if let Some(mut scratch) = self.emergency_data_value_scratch.pop() {
            scratch.clear();
            return scratch;
        }
        Vec::new()
    }

    /// Returns a `Vec<DataValue>` container to the pool, guaranteeing that all contained buffers are also returned.
    pub fn return_data_value_vec(&mut self, mut vec: Vec<crate::graph::DataValue>) {
        self.in_flight_count = self.in_flight_count.saturating_sub(1);
        for val in &mut vec {
            match core::mem::replace(val, crate::graph::DataValue::Control(0.0)) {
                crate::graph::DataValue::Audio(buf) => self.return_audio_buffer(buf),
                crate::graph::DataValue::Midi(buf) => self.return_midi_buffer(buf),
                crate::graph::DataValue::Automation(buf) => {
                    self.return_f32_buffer(buf.audio.buffer);
                }
                _ => {}
            }
        }
        vec.clear();
        if self.emergency_data_value_scratch.len() < EMERGENCY_SCRATCH_COUNT
            && vec.capacity() >= DATA_VALUE_SCRATCH_CAPACITY
        {
            self.emergency_data_value_scratch.push(vec);
            return;
        }

        return_to_local_or_global(
            &mut self.data_value_buckets,
            &global_pool().data_value_buckets,
            vec,
            &mut self.leak_count,
        );
    }

    /// Gets a `DataBatch` from the pool.
    pub fn get_data_batch(&mut self, capacity: usize) -> crate::graph::DataBatch {
        let vec = self.get_data_value_vec(capacity);
        crate::graph::DataBatch(PooledBuffer::new(vec))
    }

    /// Returns a `DataBatch` to the pool.
    pub fn return_data_batch(&mut self, batch: crate::graph::DataBatch) {
        self.return_data_value_vec(batch.into_inner());
    }

    /// Map chunks of this buffer pool over shared POSIX memory or memory-mapped files.
    /// This eliminates IPC serialization overhead when shipping audio context frames to an external plugin daemon.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the shared memory ring buffer cannot be created.
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub fn map_shm_ring_buffer(
        &mut self,
        shm_path: &str,
        size: usize,
    ) -> Result<usize, &'static str> {
        let shm = crate::shm::ShmRingBuffer::create(shm_path, size).map_err(|e| {
            crate::logging::error!("Failed to create SHM ring buffer: {e}");
            "Failed to create SHM ring buffer"
        })?;
        let id = self.shm_buffers.len();
        self.shm_buffers.push(shm);
        Ok(id)
    }

    /// # Errors
    ///
    /// Always returns `Err` on platforms without shared memory support.
    #[cfg(any(not(feature = "std"), target_arch = "wasm32"))]
    pub const fn map_shm_ring_buffer(
        &self,
        _shm_path: &str,
        _size: usize,
    ) -> Result<usize, &'static str> {
        Err("Shared memory mapping is not supported on this platform.")
    }

    /// Synchronize the given shared memory ring buffer id.
    ///
    /// Issues a full memory fence (`SeqCst`) to ensure all prior writes to the
    /// shared-memory region are visible to readers on other threads/processes.
    /// # Errors
    ///
    /// Currently infallible but returns `Result` for future compatibility.
    pub fn sync_shm_ring_buffer(&self, _shm_id: usize) -> Result<(), &'static str> {
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

impl Drop for AudioBufferPool {
    fn drop(&mut self) {
        self.flush_to_global();
    }
}
