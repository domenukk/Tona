//! Wait-free, lock-free multi-producer SWAR Q9.22 stereo aux send/return ring (`SwarStereoAuxBus`).
//!
//! Packs signed `Q9.22` left/right samples into a single `AtomicI64` (`S = (R << 32) + L`),
//! halving locked atomic RMWs across up to `255` simultaneous full-scale voices with a `-132 dBFS`
//! quantization floor, `0.25x–4.0x` fractional speed-matched linear interpolation, guard-band
//! anti-ghost-echo write anchoring, and zero audio-thread heap allocations.

use alloc::{boxed::Box, sync::Arc};
use core::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};

/// Power-of-two stereo frame capacity of [`SwarStereoAuxBus`] (`4,096` frames = `85.3 ms` @ `48 kHz`).
pub const SWAR_AUX_RING_FRAMES: usize = 4_096;

/// Stereo frames drained per consumer refill block (`64` frames = `1.33 ms` @ `48 kHz`).
pub const SWAR_AUX_BLOCK_FRAMES: usize = 64;

const RING_MASK: usize = SWAR_AUX_RING_FRAMES - 1;
const ANCHOR_LEAD_FRAMES: usize = 2 * SWAR_AUX_BLOCK_FRAMES;
const MAX_LEAD_FRAMES: usize = SWAR_AUX_RING_FRAMES - 256;
const FIXED_SCALE: f32 = 4_194_304.0;
const INV_FIXED_SCALE: f32 = 1.0 / FIXED_SCALE;
const MAX_SEND_AMP: f32 = 2.0;
const MIN_SPEED_RATIO: f32 = 0.25;
const MAX_SPEED_RATIO: f32 = 4.0;

/// Per-voice cursor and fractional resampling phase for speed-matched pushes into [`SwarStereoAuxBus`].
#[derive(Debug, Default, Clone, Copy)]
pub struct SwarAuxSendState {
    /// Monotonic consumer-aligned stereo frame write cursor.
    pub cursor: Option<usize>,
    /// Next fractional input sample offset relative to the upcoming block (`[-1.0, step)`).
    next_offset: f64,
    prev_frame: [f32; 2],
    has_prev: bool,
}

impl SwarAuxSendState {
    /// Resets write cursor and linear interpolation state cleanly (e.g., on seek or bypass).
    pub const fn reset(&mut self) {
        self.cursor = None;
        self.next_offset = 0.0;
        self.prev_frame = [0.0, 0.0];
        self.has_prev = false;
    }
}

#[inline]
#[must_use]
fn sample_to_q22(sample: f32) -> i32 {
    let clamped = if sample.is_finite() {
        sample.clamp(-MAX_SEND_AMP, MAX_SEND_AMP)
    } else {
        0.0
    };
    (clamped * FIXED_SCALE) as i32
}

/// Packs stereo `(left, right)` samples into commutative SWAR signed-sum `Q9.22` inside `i64`.
#[inline]
#[must_use]
pub fn pack_stereo_q22(left: f32, right: f32) -> i64 {
    let ql = sample_to_q22(left);
    let qr = sample_to_q22(right);
    (i64::from(qr) << 32).wrapping_add(i64::from(ql))
}

/// Unpacks a SWAR `Q9.22` stereo accumulator slot back into `(left, right)` `f32` samples.
#[inline]
#[must_use]
pub fn unpack_stereo_q22(packed: i64) -> (f32, f32) {
    let ql = packed as i32;
    let qr = (packed.wrapping_sub(i64::from(ql)) >> 32) as i32;
    ((ql as f32) * INV_FIXED_SCALE, (qr as f32) * INV_FIXED_SCALE)
}

#[derive(Debug)]
struct SwarAuxInner {
    slots: Box<[AtomicI64]>,
    read_frame: AtomicUsize,
    active_consumers: AtomicUsize,
    reset_generation: AtomicU64,
}

/// Lock-free, wait-free multi-producer stereo aux send/return ring (`32 KiB`, zero RT allocs).
#[derive(Debug, Clone)]
pub struct SwarStereoAuxBus {
    inner: Arc<SwarAuxInner>,
}

impl Default for SwarStereoAuxBus {
    fn default() -> Self {
        Self::new()
    }
}

impl SwarStereoAuxBus {
    /// Pre-allocates the fixed `4,096`-frame SWAR `AtomicI64` ring once off the audio thread.
    #[must_use]
    pub fn new() -> Self {
        let slots: Box<[AtomicI64]> = (0..SWAR_AUX_RING_FRAMES)
            .map(|_| AtomicI64::new(0))
            .collect();
        Self {
            inner: Arc::new(SwarAuxInner {
                slots,
                read_frame: AtomicUsize::new(0),
                active_consumers: AtomicUsize::new(0),
                reset_generation: AtomicU64::new(0),
            }),
        }
    }

    /// Registers an active consumer (call when a live return decoder attaches).
    pub fn attach_consumer(&self) {
        self.inner.active_consumers.fetch_add(1, Ordering::AcqRel);
    }

    /// Unregisters an active consumer with saturating underflow guard, returning the remaining
    /// active consumer count.
    #[must_use]
    pub fn detach_consumer(&self) -> usize {
        let mut current = self.inner.active_consumers.load(Ordering::Acquire);
        while let Some(next) = current.checked_sub(1) {
            match self.inner.active_consumers.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_prev) => return next,
                Err(observed) => current = observed,
            }
        }
        0
    }

    /// Returns `true` when at least one return consumer is attached.
    #[inline]
    #[must_use]
    pub fn has_active_consumer(&self) -> bool {
        self.inner.active_consumers.load(Ordering::Acquire) > 0
    }

    /// Returns the monotonic reset generation incremented by [`Self::clear_ring`].
    #[inline]
    #[must_use]
    pub fn reset_generation(&self) -> u64 {
        self.inner.reset_generation.load(Ordering::Acquire)
    }

    /// Wait-free zeroes every buffered stereo frame and bumps [`Self::reset_generation`].
    pub fn clear_ring(&self) {
        for slot in &self.inner.slots {
            slot.store(0, Ordering::Release);
        }
        self.inner.reset_generation.fetch_add(1, Ordering::Release);
    }

    #[inline]
    fn resolve_write_pos(read_pos: usize, voice_cursor: Option<usize>) -> usize {
        match voice_cursor {
            Some(prev) => {
                let ahead = prev.wrapping_sub(read_pos);
                if (SWAR_AUX_BLOCK_FRAMES..=MAX_LEAD_FRAMES).contains(&ahead) {
                    prev
                } else {
                    read_pos.wrapping_add(ANCHOR_LEAD_FRAMES)
                }
            }
            None => read_pos.wrapping_add(ANCHOR_LEAD_FRAMES),
        }
    }

    #[inline]
    fn accumulate_frame(&self, write_pos: usize, left: f32, right: f32) {
        let packed = pack_stereo_q22(left, right);
        if packed != 0
            && let Some(slot) = self.inner.slots.get(write_pos & RING_MASK)
        {
            slot.fetch_add(packed, Ordering::Release);
        }
    }

    /// Wait-free sums `1.0x` interleaved stereo frames into the ring (`0` allocations).
    pub fn push_stereo(&self, voice_cursor: &mut Option<usize>, interleaved: &[f32]) -> usize {
        if interleaved.len() < 2 || !self.has_active_consumer() {
            return 0;
        }
        let frame_count = interleaved.len() / 2;
        let read_pos = self.inner.read_frame.load(Ordering::Acquire);
        let write_pos = Self::resolve_write_pos(read_pos, *voice_cursor);
        let budget = MAX_LEAD_FRAMES
            .saturating_sub(write_pos.wrapping_sub(read_pos))
            .min(frame_count);
        if budget == 0 {
            return 0;
        }
        let mut cursor = write_pos;
        for &[l, r] in interleaved.as_chunks::<2>().0.iter().take(budget) {
            self.accumulate_frame(cursor, l, r);
            cursor = cursor.wrapping_add(1);
        }
        *voice_cursor = Some(cursor);
        budget
    }

    /// Wait-free sums speed-scaled (`0.25x..=4.0x`) interleaved stereo frames with `C^0` linear
    /// interpolation across block boundaries.
    ///
    /// Returns `0` without mutating `state` if ring backpressure leaves zero write budget. If
    /// partial backpressure truncates a block mid-stream, `state.prev_frame` records the last
    /// consumed input frame and `next_offset` resets to `0.0` so the following block resumes
    /// cleanly without stale phase drift.
    pub fn push_stereo_scaled(
        &self,
        state: &mut SwarAuxSendState,
        interleaved: &[f32],
        speed: f32,
    ) -> usize {
        if interleaved.len() < 2 || !self.has_active_consumer() {
            return 0;
        }
        let safe_speed = if speed.is_finite() {
            speed.clamp(MIN_SPEED_RATIO, MAX_SPEED_RATIO)
        } else {
            1.0
        };
        let frame_count = interleaved.len() / 2;
        let read_pos = self.inner.read_frame.load(Ordering::Acquire);
        let mut write_pos = Self::resolve_write_pos(read_pos, state.cursor);
        let budget = MAX_LEAD_FRAMES.saturating_sub(write_pos.wrapping_sub(read_pos));
        if budget == 0 {
            return 0;
        }

        if (safe_speed - 1.0).abs() <= 1.0e-4 && state.next_offset.abs() <= 1.0e-6 {
            let written = self.push_stereo(&mut state.cursor, interleaved);
            if written > 0
                && let Some(&[l, r]) = interleaved.as_chunks::<2>().0.get(written - 1)
            {
                state.prev_frame = [l, r];
                state.has_prev = true;
                state.next_offset = 0.0;
            }
            return written;
        }

        let pairs = interleaved.as_chunks::<2>().0;
        let last_idx = frame_count - 1;
        let max_sample_pos = last_idx as f64;
        let step = f64::from(safe_speed);
        let mut sample_pos = if state.has_prev {
            state.next_offset
        } else {
            0.0
        };
        let mut written = 0_usize;
        let mut last_consumed_idx = 0_usize;

        while sample_pos <= max_sample_pos && written < budget {
            let idx_f = libm::floor(sample_pos);
            let frac = (sample_pos - idx_f) as f32;
            let i0 = idx_f as isize;
            let [l0, r0] = sample_frame_at(pairs, state.prev_frame, i0);
            let [l1, r1] = sample_frame_at(pairs, state.prev_frame, i0 + 1);
            let l = l0 + (l1 - l0) * frac;
            let r = r0 + (r1 - r0) * frac;
            self.accumulate_frame(write_pos, l, r);
            write_pos = write_pos.wrapping_add(1);
            written += 1;
            if i0 >= 0 {
                last_consumed_idx = (i0 as usize).min(last_idx);
            }
            sample_pos += step;
        }

        let completed_block = sample_pos > max_sample_pos;
        if completed_block {
            state.next_offset = sample_pos - (frame_count as f64);
            if let Some(&last_pair) = pairs.get(last_idx) {
                state.prev_frame = last_pair;
                state.has_prev = true;
            }
        } else if written > 0 {
            state.next_offset = 0.0;
            if let Some(&consumed_pair) = pairs.get(last_consumed_idx) {
                state.prev_frame = consumed_pair;
                state.has_prev = true;
            }
        }
        state.cursor = Some(write_pos);
        written
    }

    /// Wait-free drains one `64`-frame interleaved stereo block, atomically zeroing consumed slots.
    pub fn pop_block_into(&self, dst: &mut [f32; SWAR_AUX_BLOCK_FRAMES * 2]) {
        let read_pos = self.inner.read_frame.load(Ordering::Relaxed);
        for (i, pair) in dst.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let idx = read_pos.wrapping_add(i) & RING_MASK;
            let packed = match self.inner.slots.get(idx) {
                Some(slot) => slot.swap(0, Ordering::Acquire),
                None => 0,
            };
            let (l, r) = unpack_stereo_q22(packed);
            pair[0] = l;
            pair[1] = r;
        }
        self.inner.read_frame.store(
            read_pos.wrapping_add(SWAR_AUX_BLOCK_FRAMES),
            Ordering::Release,
        );
    }
}

#[inline]
fn sample_frame_at(pairs: &[[f32; 2]], prev: [f32; 2], idx: isize) -> [f32; 2] {
    if idx < 0 {
        return prev;
    }
    let clamped = (idx as usize).min(pairs.len().saturating_sub(1));
    match pairs.get(clamped) {
        Some(&pair) => pair,
        None => prev,
    }
}
