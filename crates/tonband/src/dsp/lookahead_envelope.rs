//! Look-ahead gain envelope for brick-wall limiting.
//!
//! Turns a per-sample *required* gain (the gain that would bring that sample under the
//! ceiling) into a smooth applied gain that is guaranteed to be at or below every required
//! gain inside a protected window, without ever stepping:
//!
//! 1. a sliding minimum holds each requirement for `hold_samples`,
//! 2. a moving average of length `ramp_samples` turns the held steps into linear ramps that
//!    reach the held value exactly when the window starts (attack fades in ahead of the peak),
//! 3. a one-pole release lets the gain recover slowly afterwards.
//!
//! Because every stage only ever *lowers* the average of values that are each below the
//! requirement, the output is provably at or below `required[m]` for all outputs
//! `n ∈ [m + ramp_samples - 1, m + hold_samples - 1]`.

use alloc::{collections::VecDeque, vec::Vec};

/// Gain reported while no reduction is required.
const UNITY_GAIN: f32 = 1.0;
/// Fixed-point Q2.30 scale factor (`2^30`), an exact power of two in IEEE-754 `f32`.
const Q30_SCALE: f32 = 1_073_741_824.0;
/// Exact reciprocal of [`Q30_SCALE`] (`2^-30`) in IEEE-754 `f32`.
const INV_Q30_SCALE: f32 = 1.0 / Q30_SCALE;
/// Upper clamp bound before Q2.30 conversion so `(gain * Q30_SCALE) as i32` never overflows `i32::MAX`.
const MAX_Q30_GAIN: f32 = 1.999_999_9;
/// Exact Q2.30 representation of [`UNITY_GAIN`].
const UNITY_GAIN_Q30: i32 = 1 << 30;

/// Quantizes a finite gain in `[0.0, 2.0)` to signed Q2.30 fixed-point.
#[inline(always)]
#[must_use]
fn gain_to_q30(gain: f32) -> i32 {
    if gain.is_finite() {
        (gain.clamp(0.0, MAX_Q30_GAIN) * Q30_SCALE) as i32
    } else {
        0
    }
}

/// Smooth look-ahead gain envelope (see the module docs).
#[derive(Debug)]
pub struct LookaheadGainEnvelope {
    /// Monotonic deque of `(sample_index, required_gain)` for the sliding minimum.
    minimum_candidates: VecDeque<(u64, f32)>,
    /// Largest ramp/hold length the pre-allocated storage holds without reallocating.
    capacity_samples: usize,
    /// Length of the sliding-minimum window.
    hold_samples: usize,
    /// Ring of Q2.30 held gains averaged by the ramp stage.
    ramp_ring: Vec<i32>,
    /// Next write slot in `ramp_ring`.
    ramp_cursor: usize,
    /// Exact integer running sum of `ramp_ring` in Q2.30 (zero cumulative drift over infinite frames).
    ramp_sum_q30: i64,
    /// Exact Q2.30 sum when every slot in `ramp_ring` equals [`UNITY_GAIN_Q30`].
    unity_sum_q30: i64,
    /// Precomputed `1.0 / (ramp_samples as f32 * Q30_SCALE)` updated whenever `ramp_samples` changes.
    inv_ramp_len_q30: f32,
    /// One-pole release coefficient per sample (0 = instant recovery).
    release_coeff: f32,
    /// Gain emitted for the previous sample.
    released_gain: f32,
    /// Index of the next sample.
    sample_index: u64,
}

impl Default for LookaheadGainEnvelope {
    fn default() -> Self {
        Self::new(1, 1, 0.0)
    }
}

/// Clones keep the pre-allocated capacity, so a clone can also be reconfigured without
/// allocating.
impl Clone for LookaheadGainEnvelope {
    fn clone(&self) -> Self {
        let mut minimum_candidates = VecDeque::with_capacity(self.capacity_samples + 1);
        minimum_candidates.extend(self.minimum_candidates.iter().copied());
        let mut ramp_ring = Vec::with_capacity(self.capacity_samples);
        ramp_ring.extend_from_slice(&self.ramp_ring);
        Self {
            minimum_candidates,
            capacity_samples: self.capacity_samples,
            hold_samples: self.hold_samples,
            ramp_ring,
            ramp_cursor: self.ramp_cursor,
            ramp_sum_q30: self.ramp_sum_q30,
            unity_sum_q30: self.unity_sum_q30,
            inv_ramp_len_q30: self.inv_ramp_len_q30,
            release_coeff: self.release_coeff,
            released_gain: self.released_gain,
            sample_index: self.sample_index,
        }
    }
}

impl LookaheadGainEnvelope {
    /// Creates an envelope; `ramp_samples` must not exceed `hold_samples` (both ≥ 1).
    #[must_use]
    pub fn new(ramp_samples: usize, hold_samples: usize, release_coeff: f32) -> Self {
        let ramp_samples = ramp_samples.max(1);
        let hold_samples = hold_samples.max(ramp_samples);
        let mut envelope = Self::with_capacity(hold_samples);
        envelope.reconfigure(ramp_samples, hold_samples, release_coeff);
        envelope
    }

    /// Creates a unity envelope (ramp and hold of one sample, instant release) whose ramp
    /// and hold can later grow up to `max_samples` through [`Self::reconfigure`] without
    /// allocating. Use this on the audio thread when the look-ahead length can change.
    #[must_use]
    pub fn with_capacity(max_samples: usize) -> Self {
        let capacity_samples = max_samples.max(1);
        let mut ramp_ring = Vec::with_capacity(capacity_samples);
        ramp_ring.push(UNITY_GAIN_Q30);
        Self {
            minimum_candidates: VecDeque::with_capacity(capacity_samples + 1),
            capacity_samples,
            hold_samples: 1,
            ramp_ring,
            ramp_cursor: 0,
            ramp_sum_q30: i64::from(UNITY_GAIN_Q30),
            unity_sum_q30: i64::from(UNITY_GAIN_Q30),
            inv_ramp_len_q30: INV_Q30_SCALE,
            release_coeff: 0.0,
            released_gain: UNITY_GAIN,
            sample_index: 0,
        }
    }

    /// Largest ramp/hold length [`Self::reconfigure`] accepts without clamping.
    #[must_use]
    pub const fn capacity_samples(&self) -> usize {
        self.capacity_samples
    }

    /// Changes the ramp and hold lengths (clamped to `1..=capacity_samples`, hold ≥ ramp)
    /// and the release coefficient without allocating.
    ///
    /// When a length changes, pending requirements are dropped and the ramp restarts from
    /// the gain emitted last, so the applied gain continues without a step. Unchanged
    /// lengths keep the full envelope state (only the release coefficient is updated).
    pub fn reconfigure(&mut self, ramp_samples: usize, hold_samples: usize, release_coeff: f32) {
        self.set_release_coeff(release_coeff);
        let ramp_samples = ramp_samples.clamp(1, self.capacity_samples);
        let hold_samples = hold_samples.clamp(ramp_samples, self.capacity_samples);
        if ramp_samples == self.ramp_ring.len() && hold_samples == self.hold_samples {
            return;
        }
        let init_q30 = gain_to_q30(self.released_gain);
        self.hold_samples = hold_samples;
        self.minimum_candidates.clear();
        self.ramp_ring.clear();
        self.ramp_ring.resize(ramp_samples, init_q30);
        self.ramp_cursor = 0;
        self.ramp_sum_q30 = i64::from(init_q30) * (ramp_samples as i64);
        self.unity_sum_q30 = i64::from(UNITY_GAIN_Q30) * (ramp_samples as i64);
        self.inv_ramp_len_q30 = INV_Q30_SCALE / (ramp_samples as f32);
    }

    /// Length of the attack ramp in samples.
    #[must_use]
    pub const fn ramp_samples(&self) -> usize {
        self.ramp_ring.len()
    }

    /// Length of the hold window in samples.
    #[must_use]
    pub const fn hold_samples(&self) -> usize {
        self.hold_samples
    }

    /// Updates the release coefficient without disturbing the envelope state.
    pub const fn set_release_coeff(&mut self, release_coeff: f32) {
        self.release_coeff = release_coeff.clamp(0.0, 1.0);
    }

    /// Returns to unity gain with empty history.
    pub fn reset(&mut self) {
        self.minimum_candidates.clear();
        self.ramp_ring.fill(UNITY_GAIN_Q30);
        self.ramp_cursor = 0;
        let len = self.ramp_ring.len() as i64;
        self.unity_sum_q30 = i64::from(UNITY_GAIN_Q30) * len;
        self.ramp_sum_q30 = self.unity_sum_q30;
        self.inv_ramp_len_q30 = INV_Q30_SCALE / (self.ramp_ring.len().max(1) as f32);
        self.released_gain = UNITY_GAIN;
        self.sample_index = 0;
    }

    /// Feeds the required gain of the newest sample and returns the gain to apply now.
    #[inline]
    pub fn process(&mut self, required_gain: f32) -> f32 {
        let required_gain = if required_gain.is_finite() {
            required_gain.clamp(0.0, UNITY_GAIN)
        } else {
            0.0
        };
        let held = self.push_sliding_minimum(required_gain);
        let averaged = self.push_ramp(held);
        self.released_gain = if averaged < self.released_gain {
            averaged
        } else {
            averaged + (self.released_gain - averaged) * self.release_coeff
        };
        self.released_gain
    }

    /// Sliding minimum over the last `hold_samples` requirements.
    fn push_sliding_minimum(&mut self, required_gain: f32) -> f32 {
        let index = self.sample_index;
        self.sample_index += 1;
        while self
            .minimum_candidates
            .back()
            .is_some_and(|&(_, gain)| gain >= required_gain)
        {
            self.minimum_candidates.pop_back();
        }
        self.minimum_candidates.push_back((index, required_gain));
        let oldest_in_window = (index + 1).saturating_sub(self.hold_samples as u64);
        while self
            .minimum_candidates
            .front()
            .is_some_and(|&(candidate_index, _)| candidate_index < oldest_in_window)
        {
            self.minimum_candidates.pop_front();
        }
        self.minimum_candidates
            .front()
            .map_or(required_gain, |&(_, gain)| gain)
    }

    /// Drift-free Q2.30 moving average over the last `ramp_samples` held gains.
    #[inline]
    fn push_ramp(&mut self, held: f32) -> f32 {
        let held_q30 = gain_to_q30(held);
        let old_q30 = self.ramp_ring[self.ramp_cursor];
        self.ramp_sum_q30 += i64::from(held_q30) - i64::from(old_q30);
        self.ramp_ring[self.ramp_cursor] = held_q30;
        self.ramp_cursor += 1;
        if self.ramp_cursor == self.ramp_ring.len() {
            self.ramp_cursor = 0;
        }
        if self.ramp_sum_q30 >= self.unity_sum_q30 {
            UNITY_GAIN
        } else {
            (self.ramp_sum_q30.max(0) as f32 * self.inv_ramp_len_q30).min(UNITY_GAIN)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAMP: usize = 16;
    const HOLD: usize = 24;
    const RELEASE_COEFF: f32 = 0.99;
    const DIP_INDEX: usize = 40;
    const DIP_GAIN: f32 = 0.5;
    const TOTAL: usize = 400;

    fn dip_response() -> Vec<f32> {
        let mut envelope = LookaheadGainEnvelope::new(RAMP, HOLD, RELEASE_COEFF);
        (0..TOTAL)
            .map(|i| envelope.process(if i == DIP_INDEX { DIP_GAIN } else { UNITY_GAIN }))
            .collect()
    }

    #[test]
    fn protects_the_whole_window() {
        let gains = dip_response();
        for (n, &gain) in gains
            .iter()
            .enumerate()
            .take(DIP_INDEX + HOLD)
            .skip(DIP_INDEX + RAMP - 1)
        {
            assert!(gain <= DIP_GAIN + 1e-6, "sample {n} gain {gain}");
        }
    }

    #[test]
    fn attack_is_a_monotonic_ramp_without_steps() {
        const MAX_ATTACK_STEP: f32 = (UNITY_GAIN - DIP_GAIN) / RAMP as f32 + 1e-6;
        let gains = dip_response();
        assert!((gains[DIP_INDEX - 1] - UNITY_GAIN).abs() < f32::EPSILON);
        for n in DIP_INDEX..DIP_INDEX + RAMP {
            let step = gains[n - 1] - gains[n];
            assert!(
                (0.0..=MAX_ATTACK_STEP).contains(&step),
                "step {step} at {n}"
            );
        }
    }

    #[test]
    fn releases_slowly_back_to_unity() {
        let gains = dip_response();
        let after_hold = DIP_INDEX + HOLD + RAMP;
        assert!(gains[after_hold] < UNITY_GAIN);
        assert!(
            gains
                .windows(2)
                .skip(after_hold)
                .all(|pair| pair[1] >= pair[0])
        );
        assert!(gains[TOTAL - 1] > 0.9);
    }

    #[test]
    fn reconfigured_envelope_matches_freshly_built_one() {
        const CAPACITY: usize = 4 * HOLD;
        let mut reconfigured = LookaheadGainEnvelope::with_capacity(CAPACITY);
        reconfigured.reconfigure(RAMP, HOLD, RELEASE_COEFF);
        let reference = dip_response();
        for (n, &expected) in reference.iter().enumerate() {
            let gain = reconfigured.process(if n == DIP_INDEX { DIP_GAIN } else { UNITY_GAIN });
            assert!(
                (gain - expected).abs() < f32::EPSILON,
                "sample {n}: {gain} vs {expected}"
            );
        }
    }

    #[test]
    fn reconfigure_never_reallocates_and_continues_without_a_step() {
        const CAPACITY: usize = 4 * HOLD;
        let mut envelope = LookaheadGainEnvelope::with_capacity(CAPACITY);
        envelope.reconfigure(RAMP, HOLD, RELEASE_COEFF);
        let ring_ptr = envelope.ramp_ring.as_ptr();
        let deque_capacity = envelope.minimum_candidates.capacity();
        let mut last = UNITY_GAIN;
        for _ in 0..TOTAL {
            last = envelope.process(DIP_GAIN);
        }
        envelope.reconfigure(CAPACITY, CAPACITY, RELEASE_COEFF);
        let continued = envelope.process(DIP_GAIN);
        assert!(
            (continued - last).abs() < 1e-6,
            "step {last} -> {continued}"
        );
        for _ in 0..TOTAL {
            envelope.process(DIP_GAIN);
        }
        envelope.reconfigure(CAPACITY * 2, CAPACITY * 2, RELEASE_COEFF);
        assert_eq!(
            envelope.ramp_samples(),
            CAPACITY,
            "lengths clamp to the capacity"
        );
        assert_eq!(envelope.ramp_ring.as_ptr(), ring_ptr);
        assert_eq!(envelope.minimum_candidates.capacity(), deque_capacity);
        let cloned = envelope.clone();
        assert_eq!(cloned.capacity_samples(), CAPACITY);
        assert!(cloned.ramp_ring.capacity() >= CAPACITY);
    }

    #[test]
    fn reset_restores_unity() {
        let mut envelope = LookaheadGainEnvelope::new(RAMP, HOLD, RELEASE_COEFF);
        envelope.process(DIP_GAIN);
        envelope.reset();
        assert!((envelope.process(UNITY_GAIN) - UNITY_GAIN).abs() < f32::EPSILON);
    }

    #[test]
    fn q30_accumulator_matches_f64_reference_and_has_zero_million_frame_drift() {
        const PARITY_RAMP: usize = 241; // Non-power-of-two (5 ms @ 48 kHz + 1)
        const PARITY_HOLD: usize = 241;
        const PARITY_FRAMES: usize = 16_384;
        const MILLION_FRAMES: usize = 1_000_000;
        const MAX_REF_ERR: f32 = 1.0e-6;

        let mut q30_env = LookaheadGainEnvelope::new(PARITY_RAMP, PARITY_HOLD, 0.995);
        let mut ref_deque: VecDeque<(u64, f32)> = VecDeque::with_capacity(PARITY_HOLD + 1);
        let mut ref_ring = vec![UNITY_GAIN; PARITY_RAMP];
        let mut ref_cursor = 0usize;
        let mut ref_released = UNITY_GAIN;

        let mut rng_state = 0x9E37_79B9_u32;
        let mut max_err = 0.0_f32;
        for i in 0..PARITY_FRAMES {
            rng_state ^= rng_state << 13;
            rng_state ^= rng_state >> 17;
            rng_state ^= rng_state << 5;
            let raw = (rng_state as f32) / (u32::MAX as f32);
            let req = if i % 97 == 0 {
                0.15 + 0.85 * raw
            } else {
                UNITY_GAIN
            };

            let got = q30_env.process(req);

            let idx = i as u64;
            while ref_deque.back().is_some_and(|&(_, g)| g >= req) {
                ref_deque.pop_back();
            }
            ref_deque.push_back((idx, req));
            let oldest = (idx + 1).saturating_sub(PARITY_HOLD as u64);
            while ref_deque.front().is_some_and(|&(ci, _)| ci < oldest) {
                ref_deque.pop_front();
            }
            let held = ref_deque.front().map_or(req, |&(_, g)| g);
            ref_ring[ref_cursor] = held;
            ref_cursor = (ref_cursor + 1) % PARITY_RAMP;
            let exact_avg = (ref_ring.iter().copied().map(f64::from).sum::<f64>()
                / PARITY_RAMP as f64)
                .min(f64::from(UNITY_GAIN)) as f32;
            ref_released = if exact_avg < ref_released {
                exact_avg
            } else {
                exact_avg + (ref_released - exact_avg) * 0.995
            };

            max_err = max_err.max((got - ref_released).abs());
        }
        assert!(
            max_err < MAX_REF_ERR,
            "Q2.30 envelope diverged from f64 reference: max_err={max_err:e}"
        );

        let mut drift_env = LookaheadGainEnvelope::new(PARITY_RAMP, PARITY_HOLD, 0.5);
        for i in 0..MILLION_FRAMES {
            rng_state ^= rng_state << 13;
            rng_state ^= rng_state >> 17;
            rng_state ^= rng_state << 5;
            let req = if i < MILLION_FRAMES - 2_048 {
                (rng_state as f32) / (u32::MAX as f32)
            } else {
                UNITY_GAIN
            };
            drift_env.process(req);
        }
        let final_gain = drift_env.process(UNITY_GAIN);
        assert_eq!(
            final_gain.to_bits(),
            UNITY_GAIN.to_bits(),
            "After 1,000,000 frames returning to unity, gain must be bit-exact 1.0, got {final_gain:.9}"
        );
    }
}
