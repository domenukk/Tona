use serde::{Deserialize, Serialize};

use crate::{
    fast_math::{
        Q64_ONE_I128, Q64_SHIFT, f32_to_i64_q32_32_soft_free, f64_to_f32_soft_free,
        f64_to_i64_q32_32_soft_free, f64_to_i128_q64_soft_free, i64_q32_32_to_f64_soft_free,
        i128_q64_to_f64_soft_free, q32_mul_i64, q64_mul_q32, samples_per_step_q64,
    },
    graph::ProcessContext,
};

const MICRO_TIMING_TICKS_PER_STEP_F32: f32 = 96.0;
const MICRO_TIMING_TICKS_PER_STEP_I128: i128 = 96;
/// Minimum odd-step length in Q63.64 (`0.001` samples) preventing division by zero at extreme swing.
const MIN_SWUNG_STEP_LEN_Q64: i128 = 18_446_744_073_709_552;
const Q64_DIV_F32_PRECISION_BITS: u32 = 30;

/// Divides two Q63.64 values and converts the quotient to `f32` using integer math + hardware `f32` FPU (`0` soft-float).
#[inline]
#[must_use]
fn q64_div_to_f32(num_q64: i128, den_q64: i128) -> f32 {
    if den_q64 <= 0 {
        return 0.0;
    }
    let whole = num_q64.div_euclid(den_q64);
    let rem = num_q64.rem_euclid(den_q64);
    let bit_width = 128 - den_q64.leading_zeros();
    let shift = bit_width.saturating_sub(Q64_DIV_F32_PRECISION_BITS);
    let rem_u32 = (rem >> shift) as u32;
    let den_u32 = (den_q64 >> shift).max(1) as u32;
    let frac = (rem_u32 as f32) / (den_u32 as f32);
    (whole as i32) as f32 + frac
}

/// Handles sequencer timing and step calculations.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SequencerClock {
    /// Last processed sample position (absolute).
    pub last_processed_sample: Option<i64>,
    /// Last processed absolute step index, used to detect step transitions
    /// when a buffer boundary aligns exactly with a step boundary.
    pub last_processed_step: Option<i64>,
    /// Continuous virtual sample accumulator when `transport_speed != 1.0`.
    #[serde(default)]
    pub virtual_sample_pos: f64,
    /// Exact Q63.64 shadow accumulator synchronized with `virtual_sample_pos` (`0` soft-float).
    #[serde(skip)]
    #[doc(hidden)]
    pub virtual_sample_pos_q64: i128,
    /// Bit pattern of `virtual_sample_pos` when `virtual_sample_pos_q64` was last synchronized.
    #[serde(skip)]
    #[doc(hidden)]
    pub last_synced_virtual_bits: u64,
    /// Last host transport sample observed in variable-speed mode.
    #[serde(default)]
    pub last_transport_sample: Option<i64>,
    /// True once non-unity `transport_speed` has engaged virtual sample tracking.
    #[serde(default)]
    pub variable_speed_active: bool,
    /// Previous block's base `samples_per_step` in Q63.64 (`0` = unset), used to distinguish
    /// live tempo/sample-rate rescales from user transport backward seeks (`0` soft-float).
    #[serde(skip)]
    #[doc(hidden)]
    pub last_samples_per_step_q64: i128,
}

impl SequencerClock {
    /// `new()` function.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Synchronizes `virtual_sample_pos_q64` with any external mutations to `virtual_sample_pos`.
    #[inline]
    pub(crate) const fn sync_virtual_sample_pos_q64(&mut self) -> i128 {
        let bits = self.virtual_sample_pos.to_bits();
        if bits != self.last_synced_virtual_bits {
            self.virtual_sample_pos_q64 = f64_to_i128_q64_soft_free(self.virtual_sample_pos);
            self.last_synced_virtual_bits = bits;
        }
        self.virtual_sample_pos_q64
    }

    /// Stores a new Q63.64 virtual sample position and updates `virtual_sample_pos` with zero soft-float calls.
    #[inline]
    pub(crate) const fn store_virtual_sample_pos_q64(&mut self, pos_q64: i128) {
        self.virtual_sample_pos_q64 = pos_q64;
        let pos_f64 = i128_q64_to_f64_soft_free(pos_q64);
        self.virtual_sample_pos = pos_f64;
        self.last_synced_virtual_bits = pos_f64.to_bits();
    }

    /// Calculates the current fractional step based on transport position and timing offset.
    #[must_use]
    pub fn calculate_step_f(&self, context: &ProcessContext<'_>, bpm: f32, timing: u32) -> f32 {
        let sr = f64_to_f32_soft_free(context.sample_rate);
        if !(sr > 0.0 && bpm > 0.0) {
            return 0.0;
        }
        let sps_q64 = samples_per_step_q64(sr, bpm);
        let pos_samples = context
            .transport
            .position_samples
            .saturating_add(i64::from(timing));
        q64_div_to_f32(i128::from(pos_samples) << Q64_SHIFT, sps_q64)
    }

    /// Determines the absolute step at `sample` using exact Q63.64 `samples_per_step_base_q64` (`0` soft-float).
    #[must_use]
    pub fn get_step_at_sample_q64(
        sample: i64,
        samples_per_step_base_q64: i128,
        swing_offset: f32,
    ) -> i64 {
        if samples_per_step_base_q64 <= 0 {
            return 0;
        }
        let pos_q64 = i128::from(sample) << Q64_SHIFT;
        if swing_offset == 0.0 {
            return pos_q64.div_euclid(samples_per_step_base_q64) as i64;
        }
        let scale_q32 = f32_to_i64_q32_32_soft_free(1.0 + swing_offset);
        let step_0_len_q64 = q64_mul_q32(samples_per_step_base_q64, scale_q32);
        let pair_len_q64 = samples_per_step_base_q64.saturating_mul(2);
        let total_pairs = pos_q64.div_euclid(pair_len_q64);
        let remainder = pos_q64.rem_euclid(pair_len_q64);
        let step_in_pair = i64::from(remainder >= step_0_len_q64);
        (total_pairs as i64) * 2 + step_in_pair
    }

    /// Determines the absolute step at a given sample index, accounting for swing.
    #[must_use]
    pub fn get_step_at_sample(sample: i64, samples_per_step_base: f64, swing_offset: f32) -> i64 {
        Self::get_step_at_sample_q64(
            sample,
            f64_to_i128_q64_soft_free(samples_per_step_base),
            swing_offset,
        )
    }

    /// Exact Q63.64 counterpart of [`Self::step_start_sample`]: smallest integer `s` with
    /// `(s << 64) >= step * samples_per_step_base_q64` (`0` soft-float, `0` drift).
    #[must_use]
    pub const fn step_start_sample_q64(step: i64, samples_per_step_base_q64: i128) -> i64 {
        let prod_q64 = (step as i128).saturating_mul(samples_per_step_base_q64);
        let frac_mask = Q64_ONE_I128 - 1;
        let floored = (prod_q64 >> Q64_SHIFT) as i64;
        if (prod_q64 & frac_mask) != 0 {
            floored.saturating_add(1)
        } else {
            floored
        }
    }

    /// First absolute sample at which `step` is active (unswung grid): the
    /// smallest integer sample `s` with `s >= step * samples_per_step_base`.
    ///
    /// Step detection (`get_step_at_sample`) is floor-based, so the boundary
    /// must be the ceiling. Rounding instead can put a boundary one sample
    /// before the block in which the step is detected; the trigger is then
    /// clamped to frame 0 and lands a sample late.
    #[must_use]
    pub const fn step_start_sample(step: i64, samples_per_step_base: f64) -> i64 {
        Self::step_start_sample_q64(step, f64_to_i128_q64_soft_free(samples_per_step_base))
    }

    /// Converts a normalized groove amount `[0.0, 1.0]` into an MPC-style swing curve.
    ///
    /// Standard MPC swing percentages range from 50% (straight 1:1) to 75% (dotted-16th 3:1).
    /// Uses a quadratic MPC curve where lower groove amounts create a subtle, musical pocket
    /// and higher amounts ramp smoothly into triplet (66.7%) and hard shuffle (75%).
    #[must_use]
    pub fn mpc_swing_curve(groove_amount: f32) -> f32 {
        let g = groove_amount.clamp(0.0, 1.0);
        0.7 * g + 0.3 * (g * g)
    }

    /// Calculates the MPC-style velocity accent for a note based on groove amount and step index.
    ///
    /// In authentic MPC rhythms, on-beat 16th notes receive a subtle downbeat accent, while
    /// swung off-beat notes receive a syncopated groove dynamic, giving drum patterns an
    /// organic, musical dance feel.
    #[must_use]
    pub fn mpc_velocity_accent(base_velocity: f32, groove_amount: f32, step: usize) -> f32 {
        if groove_amount <= 0.0 {
            return base_velocity;
        }
        let g = groove_amount.clamp(0.0, 1.0);
        let accent_mod = if step.is_multiple_of(2) {
            0.05 * g
        } else {
            -0.05 * g
        };
        (base_velocity * (1.0 + accent_mod)).clamp(0.01, 1.0)
    }

    /// Q31.32 counterpart of [`Self::organic_timing_jitter`] (`0` soft-float calls).
    #[must_use]
    pub fn organic_timing_jitter_q32(
        rng: &mut fast_rands::StdRand,
        humanize: f32,
        max_samples_q32: i64,
    ) -> i64 {
        use fast_rands::Rand;
        if humanize <= 0.0 {
            return 0;
        }
        let r1 = (f32::from((rng.next() % 10_000) as u16) / 10_000.0) - 0.5;
        let r2 = (f32::from((rng.next() % 10_000) as u16) / 10_000.0) - 0.5;
        let bipolar_q32 = f32_to_i64_q32_32_soft_free((r1 + r2) * humanize);
        q32_mul_i64(bipolar_q32, max_samples_q32)
    }

    /// Calculates bipolar, organic timing humanization jitter in samples.
    ///
    /// Unlike simple uniform positive delay, organic humanization uses a symmetric
    /// triangular distribution centered at 0.0 (both slightly ahead of and behind the beat)
    /// so beats feel like a real musician rather than rigid or always late.
    #[must_use]
    pub fn organic_timing_jitter(
        rng: &mut fast_rands::StdRand,
        humanize: f32,
        max_samples: f64,
    ) -> f64 {
        i64_q32_32_to_f64_soft_free(Self::organic_timing_jitter_q32(
            rng,
            humanize,
            f64_to_i64_q32_32_soft_free(max_samples),
        ))
    }

    /// Calculates organic velocity humanization around a base velocity.
    ///
    /// Applies subtle, musical velocity variations centered on `base_velocity`
    /// when humanization is active, preventing robotic, rigid dynamic repetition.
    #[must_use]
    pub fn organic_velocity_jitter(
        rng: &mut fast_rands::StdRand,
        base_velocity: f32,
        humanize: f32,
    ) -> f32 {
        use fast_rands::Rand;
        if humanize <= 0.0 {
            return base_velocity;
        }
        let r1 = (f32::from((rng.next() % 10000) as u16) / 10000.0) - 0.5;
        let r2 = (f32::from((rng.next() % 10000) as u16) / 10000.0) - 0.5;
        let jitter = (r1 + r2) * 0.3 * humanize;
        (base_velocity + jitter).clamp(0.01, 1.0)
    }

    /// Q31.32 counterpart of [`Self::resolve_micro_timing_offset`] (`0` soft-float calls).
    #[must_use]
    pub fn resolve_micro_timing_offset_q32(nudge: f32, samples_per_step_q32: i64) -> i64 {
        let clamped_nudge = nudge.clamp(-0.5, 0.5);
        let tick =
            crate::fast_math::round_f32(clamped_nudge * MICRO_TIMING_TICKS_PER_STEP_F32) as i64;
        ((i128::from(tick) * i128::from(samples_per_step_q32)) / MICRO_TIMING_TICKS_PER_STEP_I128)
            as i64
    }

    /// Resolves a micro-timing offset (`nudge` in `[-0.5, 0.5]` steps) to sample offset
    /// with high-precision 384 PPQN micro-timing tick resolution.
    ///
    /// In standard MPC sequencers, 1 step (16th note) is subdivided into 96 micro-timing
    /// ticks (at 384 PPQN). This ensures micro-timed notes land on deterministic musical ticks
    /// rather than arbitrary floating-point sample drift.
    #[must_use]
    pub fn resolve_micro_timing_offset(nudge: f32, samples_per_step: f64) -> f64 {
        i64_q32_32_to_f64_soft_free(Self::resolve_micro_timing_offset_q32(
            nudge,
            f64_to_i64_q32_32_soft_free(samples_per_step),
        ))
    }

    /// Calculates the current fractional step accounting for MPC-style swing timing.
    ///
    /// When swing is active, even steps (on-beats) are elongated and odd steps
    /// (off-beats) are compressed in time. This method maps absolute sample
    /// position to fractional step space accurately under any swing curve.
    #[must_use]
    pub fn calculate_swung_step_f(
        &self,
        context: &ProcessContext<'_>,
        bpm: f32,
        timing: u32,
        swing_offset: f32,
    ) -> f32 {
        let sr = f64_to_f32_soft_free(context.sample_rate);
        if !(sr > 0.0 && bpm > 0.0) {
            return 0.0;
        }
        let sps_q64 = samples_per_step_q64(sr, bpm);
        if sps_q64 <= 0 {
            return 0.0;
        }
        let pos_samples = context
            .transport
            .position_samples
            .saturating_add(i64::from(timing));
        let pos_q64 = i128::from(pos_samples) << Q64_SHIFT;

        if swing_offset == 0.0 {
            return q64_div_to_f32(pos_q64, sps_q64);
        }

        let pair_len_q64 = sps_q64.saturating_mul(2);
        let max_step_0_q64 = pair_len_q64.saturating_sub(MIN_SWUNG_STEP_LEN_Q64);
        let step_0_len_q64 = q64_mul_q32(sps_q64, f32_to_i64_q32_32_soft_free(1.0 + swing_offset))
            .clamp(MIN_SWUNG_STEP_LEN_Q64, max_step_0_q64);
        let step_1_len_q64 = pair_len_q64
            .saturating_sub(step_0_len_q64)
            .max(MIN_SWUNG_STEP_LEN_Q64);

        let total_pairs = pos_q64.div_euclid(pair_len_q64);
        let remainder = pos_q64.rem_euclid(pair_len_q64);

        let pair_f = if remainder < step_0_len_q64 {
            q64_div_to_f32(remainder, step_0_len_q64).min(0.999_999)
        } else {
            (1.0 + q64_div_to_f32(remainder - step_0_len_q64, step_1_len_q64)).min(1.999_999)
        };

        ((total_pairs as i32) * 2) as f32 + pair_f
    }

    /// Advances the internal transport tracking and returns the current absolute sample.
    pub const fn advance_transport(&mut self, context: &ProcessContext<'_>, _frames: usize) -> i64 {
        let transport_pos = context.transport.position_samples;

        if transport_pos < 0 { 0 } else { transport_pos }
    }

    /// `reset(&mut` function.
    pub const fn reset(&mut self) {
        self.last_processed_sample = None;
        self.last_processed_step = None;
        self.virtual_sample_pos = 0.0;
        self.virtual_sample_pos_q64 = 0;
        self.last_synced_virtual_bits = 0;
        self.last_transport_sample = None;
        self.variable_speed_active = false;
        self.last_samples_per_step_q64 = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Transport;

    #[test]
    fn test_sequencer_deadband_regression() {
        let mut clock = SequencerClock::new();
        let mut transport = Transport {
            playing: true,
            bpm: 120.0,
            position_samples: 1000,
            ..Default::default()
        };
        let mut context = crate::graph::ProcessContext::new(44100.0, 2, u64::MAX);
        context.transport = &transport;

        // First block
        let pos1 = clock.advance_transport(&context, 128);
        assert_eq!(pos1, 1000);

        // Update transport position with a SMALL jump (e.g. +130 instead of +128)
        transport.position_samples = 1130;
        let context2 = crate::graph::ProcessContext {
            transport: &transport,
            ..crate::graph::ProcessContext::new(44100.0, 2, u64::MAX)
        };
        let pos2 = clock.advance_transport(&context2, 128);

        // It must be 1130.
        assert_eq!(pos2, 1130, "SequencerClock ignored small forward jump!");
    }

    #[test]
    fn test_step_start_sample_matches_step_detection() {
        const SAMPLES_PER_STEP: [f64; 3] = [5_512.5, 4_828.467_153_284_672, 2_205.0];
        const STEPS_CHECKED: i64 = 256;
        for sps in SAMPLES_PER_STEP {
            for step in 0..STEPS_CHECKED {
                let start = SequencerClock::step_start_sample(step, sps);
                assert_eq!(SequencerClock::get_step_at_sample(start, sps, 0.0), step);
                assert_eq!(
                    SequencerClock::get_step_at_sample(start - 1, sps, 0.0),
                    step - 1,
                    "sample before step {step} start {start} (sps {sps}) is already in the step"
                );
            }
        }
    }

    #[test]
    fn test_mpc_swing_curve_mapping() {
        assert_eq!(SequencerClock::mpc_swing_curve(0.0), 0.0);
        assert_eq!(SequencerClock::mpc_swing_curve(1.0), 1.0);
        let mid = SequencerClock::mpc_swing_curve(0.5);
        assert!(
            (mid - 0.425).abs() < 1e-4,
            "Mid swing should follow quadratic MPC curve (~0.425), got {mid}"
        );
    }

    #[test]
    fn test_mpc_velocity_accent_even_odd() {
        let even_acc = SequencerClock::mpc_velocity_accent(0.8, 1.0, 0);
        let odd_acc = SequencerClock::mpc_velocity_accent(0.8, 1.0, 1);
        assert!(
            even_acc > 0.8,
            "Even step should receive downbeat accent, got {even_acc}"
        );
        assert!(
            odd_acc < 0.8,
            "Odd step should receive syncopated groove dynamic, got {odd_acc}"
        );
        assert_eq!(SequencerClock::mpc_velocity_accent(0.8, 0.0, 1), 0.8);
    }

    #[test]
    fn test_organic_timing_jitter_bipolar() {
        let mut rng = fast_rands::StdRand::new();
        let jitter = SequencerClock::organic_timing_jitter(&mut rng, 0.5, 100.0);
        assert!(
            (-50.0..=50.0).contains(&jitter),
            "Jitter {jitter} should be bounded in [-50.0, 50.0]"
        );
        assert_eq!(
            SequencerClock::organic_timing_jitter(&mut rng, 0.0, 100.0),
            0.0
        );
    }

    #[test]
    fn test_resolve_micro_timing_offset_384_ppqn() {
        let samples_per_step = 960.0; // exactly 10 samples per 384 PPQN tick (96 ticks)
        let snapped = SequencerClock::resolve_micro_timing_offset(0.25, samples_per_step);
        assert!(
            (snapped - 240.0).abs() < 1e-6,
            "0.25 nudge should snap to 24 ticks (240.0 samples), got {snapped}"
        );
    }

    #[test]
    fn test_calculate_swung_step_f_continuity() {
        let clock = SequencerClock::new();
        let transport = Transport {
            playing: true,
            bpm: 120.0,
            position_samples: 0,
            ..Default::default()
        };
        let context = crate::graph::ProcessContext {
            transport: &transport,
            ..crate::graph::ProcessContext::new(44100.0, 2, u64::MAX)
        };

        assert_eq!(clock.calculate_swung_step_f(&context, 120.0, 0, 0.33), 0.0);
    }

    #[test]
    fn test_q32_q64_soft_free_roundtrip_and_zero_drift_100k_blocks() {
        use crate::fast_math::{
            Q32_ONE_U64, beats_delta_q64, f32_to_f64_soft_free, f64_eq_soft_free,
            f64_partial_cmp_soft_free, f64_to_u64_q32_32_soft_free, i64_to_f64_soft_free,
            u64_q32_32_to_f64_soft_free, u64_to_f64_soft_free,
        };
        const BLOCKS: u64 = 100_000;
        const FRAMES_PER_BLOCK: u64 = 128;
        const NON_INT_BPM: f32 = 127.3;

        // 1. Bit-exact IEEE-754 integer conversion round-trips.
        for sample in [
            0_u64,
            1,
            42,
            Q32_ONE_U64,
            Q32_ONE_U64 * 12345 + 0x8000_0000,
            u64::MAX - 2048,
        ] {
            let as_f64 = u64_q32_32_to_f64_soft_free(sample);
            let expected = (sample as f64) / 4_294_967_296.0;
            assert_eq!(as_f64.to_bits(), expected.to_bits());
            let back = f64_to_u64_q32_32_soft_free(as_f64);
            assert!(
                back.abs_diff(sample) <= 2048,
                "Q32 round-trip mismatch: {sample} vs {back}"
            );
        }
        for v in [0_u64, 1, 48_000, 1_000_000_000, u64::MAX - 1024] {
            assert_eq!(u64_to_f64_soft_free(v).to_bits(), (v as f64).to_bits());
        }
        for v in [i64::MIN + 1024, -123_456_789, -1, 0, 1, 987_654_321] {
            assert_eq!(i64_to_f64_soft_free(v).to_bits(), (v as f64).to_bits());
        }
        for x in [
            0.0_f32,
            -0.0,
            1.0,
            -44_100.0,
            127.3,
            f32::MIN_POSITIVE,
            f32::MAX,
        ] {
            assert_eq!(f32_to_f64_soft_free(x).to_bits(), f64::from(x).to_bits());
        }
        assert!(f64_eq_soft_free(0.0, -0.0));
        assert!(!f64_eq_soft_free(f64::NAN, f64::NAN));
        assert_eq!(
            f64_partial_cmp_soft_free(-1.5, 2.5),
            Some(core::cmp::Ordering::Less)
        );
        assert_eq!(f64_partial_cmp_soft_free(f64::NAN, 1.0), None);

        // 2. Zero drift over 100,000 blocks (128 frames/block) at 127.3 BPM @ 44.1 kHz & 48 kHz.
        for sr in [44_100.0_f32, 48_000.0_f32] {
            let delta_q64 = beats_delta_q64(FRAMES_PER_BLOCK, NON_INT_BPM, 1.0, sr);
            let mut beat_q64 = 0_i128;
            let mut naive_f32 = 0.0_f32;
            let delta_f32 = (FRAMES_PER_BLOCK as f32 / sr) * (NON_INT_BPM / 60.0);
            for _ in 0..BLOCKS {
                beat_q64 = beat_q64.saturating_add(delta_q64);
                naive_f32 += delta_f32;
            }
            let total_samples = (BLOCKS * FRAMES_PER_BLOCK) as i64;
            let ref_beats =
                (total_samples as f64) * f64::from(NON_INT_BPM) / (60.0 * f64::from(sr));
            let got_beats = i128_q64_to_f64_soft_free(beat_q64);
            let q64_err = (got_beats - ref_beats).abs();
            let naive_err = (f64::from(naive_f32) - ref_beats).abs();
            assert!(
                q64_err < 1e-7,
                "Q63.64 beat drift at {sr} Hz must be < 1e-7 beats, got {q64_err:e}"
            );
            assert!(
                naive_err > 1e-3,
                "Sanity check: naive f32 accumulation should drift significantly, got {naive_err:e}"
            );

            // Step detection & step start boundary match with 0-sample drift at 12.8M samples.
            let sps_q64 = samples_per_step_q64(sr, NON_INT_BPM);
            let expected_step = libm::floor(
                (total_samples as f64) / ((f64::from(sr) * 15.0) / f64::from(NON_INT_BPM)),
            ) as i64;
            let got_step = SequencerClock::get_step_at_sample_q64(total_samples, sps_q64, 0.0);
            assert_eq!(got_step, expected_step, "0-drift step mismatch at {sr} Hz");
            let step_start = SequencerClock::step_start_sample_q64(got_step, sps_q64);
            assert_eq!(
                SequencerClock::get_step_at_sample_q64(step_start, sps_q64, 0.0),
                got_step
            );
            assert_eq!(
                SequencerClock::get_step_at_sample_q64(step_start - 1, sps_q64, 0.0),
                got_step - 1
            );
        }
    }

    #[test]
    fn test_samples_to_seconds_q64_negation_saturates() {
        use crate::fast_math::samples_to_seconds_q64;
        const NEG_ONE_SAMPLE: i64 = -1;
        const TINY_NEG_SAMPLE_RATE_HZ: f32 = -1.0e-30;
        assert_eq!(
            samples_to_seconds_q64(NEG_ONE_SAMPLE, TINY_NEG_SAMPLE_RATE_HZ),
            i128::MAX
        );
    }

    #[test]
    fn test_swung_step_extreme_sps_and_tiny_bpm_never_overflow_sign_bit() {
        const HUGE_SPS: f64 = 5.0e18;
        const SWING_OFFSET: f32 = 0.3;
        const TINY_BPM_WRAP: f32 = 1.0e-13;
        const TINY_BPM_SAT: f32 = 1.0e-20;
        const SAMPLE_RATE_HZ: f32 = 44_100.0;
        const SMALL_POS_SAMPLE: i64 = 100;
        const ONE_SAMPLE: i64 = 1;
        const SMALL_NEG_SAMPLE: i64 = -100;
        const LARGE_POS_SAMPLE: i64 = 9_000_000_000_000_000_000;
        const SWUNG_LARGE_POS_SAMPLE: i64 = 6_000_000_000_000_000_000;

        // Huge finite and infinite samples_per_step must never flip pair_len_q64 negative.
        assert_eq!(
            SequencerClock::get_step_at_sample(SMALL_POS_SAMPLE, HUGE_SPS, SWING_OFFSET),
            0
        );
        assert_eq!(
            SequencerClock::get_step_at_sample(LARGE_POS_SAMPLE, HUGE_SPS, SWING_OFFSET),
            1
        );
        assert_eq!(
            SequencerClock::get_step_at_sample(SMALL_NEG_SAMPLE, HUGE_SPS, SWING_OFFSET),
            -1
        );
        assert_eq!(
            SequencerClock::get_step_at_sample(SMALL_POS_SAMPLE, f64::INFINITY, SWING_OFFSET),
            0
        );
        assert_eq!(
            SequencerClock::get_step_at_sample(ONE_SAMPLE, f64::INFINITY, SWING_OFFSET),
            0
        );

        // Tiny positive BPMs in calculate_swung_step_f must keep pair_len_q64 positive.
        let clock = SequencerClock::new();
        for (pos, bpm, expect_non_neg) in [
            (SMALL_POS_SAMPLE, TINY_BPM_WRAP, true),
            (SWUNG_LARGE_POS_SAMPLE, TINY_BPM_WRAP, true),
            (SMALL_NEG_SAMPLE, TINY_BPM_WRAP, false),
            (SMALL_POS_SAMPLE, TINY_BPM_SAT, true),
            (ONE_SAMPLE, TINY_BPM_SAT, true),
        ] {
            let transport = Transport {
                playing: true,
                bpm,
                position_samples: pos,
                ..Default::default()
            };
            let context = crate::graph::ProcessContext {
                transport: &transport,
                ..crate::graph::ProcessContext::new(SAMPLE_RATE_HZ, 2, u64::MAX)
            };
            let step_f = clock.calculate_swung_step_f(&context, bpm, 0, SWING_OFFSET);
            assert!(
                step_f.is_finite(),
                "expected finite swung step for pos={pos}, bpm={bpm:e}, got {step_f}"
            );
            if expect_non_neg {
                assert!(
                    (0.0..1.0).contains(&step_f),
                    "expected step in [0, 1) for pos={pos}, bpm={bpm:e}, got {step_f}"
                );
            } else {
                assert!(
                    step_f < 0.0,
                    "expected negative step for pos={pos}, bpm={bpm:e}, got {step_f}"
                );
            }
        }
    }

    #[test]
    fn test_q64_mul_q32_overflow_saturation_is_strictly_monotonic() {
        const OFFSET: i128 = 12_345;
        const ONE_Q32_STEP: i128 = 1_i128 << 32;
        assert_eq!(q64_mul_q32(i128::MIN + OFFSET, i64::MAX), i128::MIN);
        assert_eq!(q64_mul_q32(i128::MIN + OFFSET, i64::MIN), i128::MAX);
        assert!(
            q64_mul_q32(i128::MIN + OFFSET, i64::MAX)
                <= q64_mul_q32(i128::MIN + ONE_Q32_STEP, i64::MAX)
        );
        assert_eq!(q64_mul_q32(i128::MAX - OFFSET, i64::MAX), i128::MAX);
        assert_eq!(q64_mul_q32(i128::MAX - OFFSET, i64::MIN), i128::MIN);
    }
}
