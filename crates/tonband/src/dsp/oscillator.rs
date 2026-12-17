use core::f32::consts::PI;

#[cfg(feature = "simd")]
use wide::f32x8;

pub use crate::{data_model::Waveform, fast_math::ext::FastMathExt};

const DEFAULT_SAMPLE_RATE: f32 = 44_100.0;
const DRIFT_WARMTH_EPSILON: f32 = 1.0e-6;
const DRIFT_LFO_HZ: f32 = 0.473;
const DRIFT_DETUNE_RATIO: f32 = 2.378_414;
const DRIFT_PHASE_OFFSET_RAD: f32 = 1.123_45;
const DRIFT_S1_WEIGHT: f32 = 0.65;
const DRIFT_S2_WEIGHT: f32 = 0.35;
const DRIFT_DEPTH: f32 = 0.003;

#[inline(always)]
#[must_use]
fn wrap_unit_phase(next_phase: f32) -> f32 {
    if next_phase < 0.0 {
        let frac = next_phase - next_phase.fast_floor();
        if frac >= 1.0 || frac.is_nan() {
            0.0
        } else {
            frac
        }
    } else if next_phase < 1.0 {
        next_phase
    } else if next_phase < 2.0 {
        next_phase - 1.0
    } else {
        let frac = next_phase - next_phase.fast_floor();
        if frac >= 1.0 || frac.is_nan() {
            0.0
        } else {
            frac
        }
    }
}

/// A lightweight phase-accumulator oscillator with `PolyBLEP` anti-aliasing and analog warmth.
#[derive(Debug, Clone, Copy)]
pub struct LiteOscillator {
    pub phase: f32, // 0.0 to 1.0 (synchronized with `phase_u64`)
    pub phase_u64: u64,
    pub last_synced_phase: f32,
    pub drift_phase: f32,
    pub warmth: f32,
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub cached_sr_bits: u32,
    pub sample_rate_scale: crate::fast_math::SampleRatePhaseScale,
}

impl Default for LiteOscillator {
    fn default() -> Self {
        Self::new()
    }
}

impl LiteOscillator {
    /// Creates a new `LiteOscillator` initialized at zero phase.
    #[must_use]
    #[inline]
    pub const fn new() -> Self {
        Self {
            phase: 0.0,
            phase_u64: 0,
            last_synced_phase: 0.0,
            drift_phase: 0.0,
            warmth: 0.0,
            sample_rate: DEFAULT_SAMPLE_RATE,
            sample_rate_inv: 1.0 / DEFAULT_SAMPLE_RATE,
            cached_sr_bits: DEFAULT_SAMPLE_RATE.to_bits(),
            sample_rate_scale: crate::fast_math::SampleRatePhaseScale::from_sample_rate(
                DEFAULT_SAMPLE_RATE,
            ),
        }
    }

    /// Resets the oscillator phase and drift accumulator to zero.
    #[inline]
    pub const fn reset(&mut self) {
        self.phase = 0.0;
        self.phase_u64 = 0;
        self.last_synced_phase = 0.0;
        self.drift_phase = 0.0;
    }

    #[inline(always)]
    fn sync_external_phase(&mut self) {
        if self.phase.to_bits() != self.last_synced_phase.to_bits() {
            let wrapped = wrap_unit_phase(self.phase);
            self.phase_u64 = crate::fast_math::unit_f32_to_phase_u64(wrapped);
            let synced = crate::fast_math::phase_u64_to_unit_f32(self.phase_u64);
            self.phase = synced;
            self.last_synced_phase = synced;
        }
    }

    #[inline(always)]
    fn ensure_sample_rate_cached(&mut self) {
        let sr = if self.sample_rate > 0.0 && self.sample_rate.is_finite() {
            self.sample_rate
        } else {
            DEFAULT_SAMPLE_RATE
        };
        let bits = sr.to_bits();
        if bits != self.cached_sr_bits {
            self.sample_rate = sr;
            self.sample_rate_inv = 1.0 / sr;
            self.cached_sr_bits = bits;
            self.sample_rate_scale = crate::fast_math::SampleRatePhaseScale::from_sample_rate(sr);
        }
    }

    /// Sets the sample rate in Hz.
    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = if sample_rate > 0.0 && sample_rate.is_finite() {
            sample_rate
        } else {
            DEFAULT_SAMPLE_RATE
        };
        self.ensure_sample_rate_cached();
    }

    /// Sets the analog warmth / organic micro-variation amount (0.0 to 1.0).
    #[inline]
    pub const fn set_warmth(&mut self, warmth: f32) {
        self.warmth = warmth.clamp(0.0, 1.0);
    }

    /// Sets the analog drift amount (alias for warmth, 0.0 to 1.0).
    #[inline]
    pub const fn set_drift(&mut self, drift: f32) {
        self.set_warmth(drift);
    }

    /// Computes an organic low-frequency pitch drift multiplier (e.g. 1.0 ± 0.003 * warmth).
    #[inline]
    pub fn compute_drift_mod(&mut self, sample_rate_inv: f32) -> f32 {
        if self.warmth <= DRIFT_WARMTH_EPSILON {
            return 1.0;
        }
        let drift_inc = sample_rate_inv * DRIFT_LFO_HZ;
        self.drift_phase = wrap_unit_phase(self.drift_phase + drift_inc);
        let t = self.drift_phase * 2.0 * PI;
        let s1 = crate::fast_math::fast_sin(t);
        let s2 = crate::fast_math::fast_sin(t * DRIFT_DETUNE_RATIO + DRIFT_PHASE_OFFSET_RAD);
        let wander = (s1 * DRIFT_S1_WEIGHT + s2 * DRIFT_S2_WEIGHT) * DRIFT_DEPTH * self.warmth;
        1.0 + wander
    }

    /// Computes the sub-block pitch drift multiplier and advances `self.drift_phase` by 8 samples.
    #[cfg(feature = "simd")]
    #[inline]
    fn compute_drift_mod_vec(&mut self, sample_rate_inv: f32) -> f32x8 {
        let drift_inc = sample_rate_inv * DRIFT_LFO_HZ;
        let mut dp = self.drift_phase;
        let mut dp_mid = dp;
        for step in 0..8 {
            dp = wrap_unit_phase(dp + drift_inc);
            if step == 3 {
                dp_mid = dp;
            }
        }
        self.drift_phase = dp;
        let t = dp_mid * core::f32::consts::TAU;
        let s1 = crate::fast_math::fast_sin(t);
        let s2 = crate::fast_math::fast_sin(t * DRIFT_DETUNE_RATIO + DRIFT_PHASE_OFFSET_RAD);
        let wander = (s1 * DRIFT_S1_WEIGHT + s2 * DRIFT_S2_WEIGHT) * DRIFT_DEPTH * self.warmth;
        f32x8::splat(1.0 + wander)
    }

    #[must_use]
    #[inline]
    /// Band-limited step residual for a wrapped phase `t` with its discontinuity at `t = 0`,
    /// scaled for a bipolar (`-1..1`) waveform. Eight-point septic B-spline kernel; see
    /// [`crate::dsp::blep`].
    pub fn poly_blep(t: f32, dt: f32) -> f32 {
        crate::dsp::blep::bipolar_blep(t, dt)
    }

    #[must_use]
    #[inline]
    pub fn poly_blamp(t: f32, dt: f32) -> f32 {
        let dt = dt.max(1e-9);
        let abs_t = t.abs();
        if abs_t < dt {
            let u = abs_t / dt;
            let v = 1.0 - u;
            v * v * v / 6.0
        } else {
            0.0
        }
    }

    #[cfg(feature = "simd")]
    #[must_use]
    #[inline]
    /// Pure-SIMD 8-lane [`Self::poly_blep`] via [`crate::dsp::blep::bipolar_blep_vec`].
    pub fn poly_blep_vec(t: f32x8, dt: f32x8) -> f32x8 {
        crate::dsp::blep::bipolar_blep_vec(t, dt)
    }

    #[cfg(feature = "simd")]
    #[must_use]
    #[inline]
    pub fn poly_blamp_vec(t: f32x8, dt: f32x8) -> f32x8 {
        let abs_t = t.abs();
        let mask = abs_t.simd_lt(dt);
        let u = abs_t / dt;
        let one = f32x8::splat(1.0);
        let v = one - u;
        let res = v * v * v / f32x8::splat(6.0);
        mask.select(res, f32x8::ZERO)
    }

    #[inline(always)]
    #[must_use]
    fn eval_waveform_at_phase(p: f32, abs_inc: f32, pw: f32, waveform: Waveform) -> f32 {
        const MIN_PULSE_WIDTH: f32 = 0.01;
        const MAX_PULSE_WIDTH: f32 = 0.99;
        const DEFAULT_PULSE_WIDTH: f32 = 0.5;
        const PULSE_DC_SCALE: f32 = 2.0;

        if abs_inc >= crate::dsp::blep::BLEP_NYQUIST_PHASE_INC {
            return 0.0;
        }
        let dt = abs_inc.max(crate::dsp::blep::BLEP_MIN_PHASE_INC);
        match waveform {
            Waveform::Saw => (2.0 * p - 1.0) - Self::poly_blep(p, dt),
            Waveform::Square => {
                let pw_clamped = if pw.is_nan() {
                    DEFAULT_PULSE_WIDTH
                } else {
                    pw.clamp(MIN_PULSE_WIDTH, MAX_PULSE_WIDTH)
                };
                let shifted = p + 1.0 - pw_clamped;
                let shifted_wrapped = if shifted >= 1.0 {
                    shifted - 1.0
                } else {
                    shifted
                };
                let mut v = if p < pw_clamped { 1.0 } else { -1.0 };
                if dt <= crate::dsp::blep::BLEP_MAX_PHASE_INC {
                    v += Self::poly_blep(p, dt);
                    v -= Self::poly_blep(shifted_wrapped, dt);
                } else {
                    let min_pw = pw_clamped.min(1.0 - pw_clamped);
                    let dt_2pt = dt.min(0.5 * min_pw);
                    v += crate::dsp::blep::two_point_bipolar_blep(p, dt_2pt);
                    v -= crate::dsp::blep::two_point_bipolar_blep(shifted_wrapped, dt_2pt);
                }
                let peak_norm = PULSE_DC_SCALE * pw_clamped.max(1.0 - pw_clamped);
                ((v - (PULSE_DC_SCALE * pw_clamped - 1.0)) / peak_norm).clamp(-1.0, 1.0)
            }
            Waveform::Triangle => {
                let dt_tri = dt.min(0.25);
                let mut v = (2.0 * p - 1.0).abs() * 2.0 - 1.0;
                let t_05 = p - 0.5;
                v += 8.0 * dt_tri * Self::poly_blamp(t_05, dt_tri);
                let t_00 = if p > 0.5 { p - 1.0 } else { p };
                v -= 8.0 * dt_tri * Self::poly_blamp(t_00, dt_tri);
                v
            }
            Waveform::Sine => crate::fast_math::fast_sin_norm(p),
        }
    }

    #[inline]
    pub fn process_sample(&mut self, phase_inc: f32, waveform: Waveform) -> f32 {
        self.process_sample_pw(phase_inc, 0.5, waveform)
    }

    /// Synthesizes one sample from `freq_hz` directly in wrapping `u64` normalized phase (`< 0.05°` drift over 300s).
    #[inline]
    pub fn process_sample_hz(&mut self, freq_hz: f32, waveform: Waveform) -> f32 {
        self.process_sample_hz_pw(freq_hz, 0.5, waveform)
    }

    /// Synthesizes one sample with pulse width `pw` from `freq_hz` using exact `u64` `freq / sr` ratio.
    #[inline]
    pub fn process_sample_hz_pw(&mut self, freq_hz: f32, pw: f32, waveform: Waveform) -> f32 {
        self.sync_external_phase();
        self.ensure_sample_rate_cached();
        let inv_sr = self.sample_rate_inv;
        let eff_freq = if freq_hz.is_finite() {
            if self.warmth > DRIFT_WARMTH_EPSILON {
                freq_hz * self.compute_drift_mod(inv_sr)
            } else {
                freq_hz
            }
        } else {
            0.0
        };
        let p = crate::fast_math::phase_u64_to_unit_f32(self.phase_u64);
        let val = Self::eval_waveform_at_phase(p, (eff_freq * inv_sr).abs(), pw, waveform);
        let inc_u64 = self.sample_rate_scale.hz_to_inc_u64(eff_freq);
        self.phase_u64 = self.phase_u64.wrapping_add(inc_u64);
        let next_p = crate::fast_math::phase_u64_to_unit_f32(self.phase_u64);
        self.phase = next_p;
        self.last_synced_phase = next_p;
        val
    }

    #[inline]
    pub fn process_sample_pw(&mut self, phase_inc: f32, pw: f32, waveform: Waveform) -> f32 {
        self.sync_external_phase();
        let eff_inc = if phase_inc.is_finite() {
            if self.warmth > DRIFT_WARMTH_EPSILON {
                self.ensure_sample_rate_cached();
                phase_inc * self.compute_drift_mod(self.sample_rate_inv)
            } else {
                phase_inc
            }
        } else {
            0.0
        };
        let p = crate::fast_math::phase_u64_to_unit_f32(self.phase_u64);
        let val = Self::eval_waveform_at_phase(p, eff_inc.abs(), pw, waveform);

        let inc_u64 = crate::fast_math::unit_f32_to_phase_u64(eff_inc);
        self.phase_u64 = self.phase_u64.wrapping_add(inc_u64);
        let next_p = crate::fast_math::phase_u64_to_unit_f32(self.phase_u64);
        self.phase = next_p;
        self.last_synced_phase = next_p;
        val
    }

    #[cfg(feature = "simd")]
    #[inline]
    pub fn process_vector(&mut self, phase_inc: f32x8, waveform: Waveform) -> f32x8 {
        self.process_vector_pw(phase_inc, f32x8::splat(0.5), waveform)
    }

    #[cfg(feature = "simd")]
    #[inline]
    pub fn process_vector_pw(&mut self, phase_inc: f32x8, pw: f32x8, waveform: Waveform) -> f32x8 {
        const MIN_PULSE_WIDTH: f32 = 0.01;
        const MAX_PULSE_WIDTH: f32 = 0.99;

        let raw_inc = phase_inc.abs().simd_lt(f32x8::INFINITY) & phase_inc;
        let phase_inc = if self.warmth > DRIFT_WARMTH_EPSILON {
            self.ensure_sample_rate_cached();
            raw_inc * self.compute_drift_mod_vec(self.sample_rate_inv)
        } else {
            raw_inc
        };
        let one = f32x8::splat(1.0);
        let two = f32x8::splat(2.0);
        let half = f32x8::splat(0.5);
        let abs_inc = phase_inc.abs();
        let below_nyq = abs_inc.simd_lt(half);
        let dt = abs_inc
            .max(f32x8::splat(crate::dsp::blep::BLEP_MIN_PHASE_INC))
            .min(half);

        self.sync_external_phase();
        let inc_arr: [f32; 8] = phase_inc.into();
        let mut phases_arr = [0.0_f32; 8];
        let mut p_acc = self.phase_u64;
        for (lane, &inc) in phases_arr.iter_mut().zip(&inc_arr) {
            *lane = crate::fast_math::phase_u64_to_unit_f32(p_acc);
            p_acc = p_acc.wrapping_add(crate::fast_math::unit_f32_to_phase_u64(inc));
        }
        self.phase_u64 = p_acc;
        let next_p = crate::fast_math::phase_u64_to_unit_f32(p_acc);
        self.phase = next_p;
        self.last_synced_phase = next_p;
        let phases = f32x8::from_array(phases_arr);

        let val = match waveform {
            Waveform::Saw => {
                let mut v = two * phases - one;
                v -= Self::poly_blep_vec(phases, dt);
                v
            }
            Waveform::Square => {
                let pw_safe = pw.simd_eq(pw).select(pw, half);
                let pw_clamped = pw_safe
                    .max(f32x8::splat(MIN_PULSE_WIDTH))
                    .min(f32x8::splat(MAX_PULSE_WIDTH));
                let septic_ok = dt.simd_le(f32x8::splat(crate::dsp::blep::BLEP_MAX_PHASE_INC));
                let mask = phases.simd_lt(pw_clamped);
                let mut v = mask.select(one, -one);
                let p_shifted = phases + one - pw_clamped;
                let p_shifted = p_shifted - crate::fast_math::fast_floor_f32x8(p_shifted);
                if septic_ok.all() {
                    v += Self::poly_blep_vec(phases, dt);
                    v -= Self::poly_blep_vec(p_shifted, dt);
                } else {
                    let min_pw = pw_clamped.min(one - pw_clamped);
                    let dt_2pt = dt.min(half * min_pw);
                    let corr_2pt = crate::dsp::blep::two_point_bipolar_blep_vec(phases, dt_2pt)
                        - crate::dsp::blep::two_point_bipolar_blep_vec(p_shifted, dt_2pt);
                    if septic_ok.any() {
                        let corr_septic =
                            Self::poly_blep_vec(phases, dt) - Self::poly_blep_vec(p_shifted, dt);
                        v += septic_ok.select(corr_septic, corr_2pt);
                    } else {
                        v += corr_2pt;
                    }
                }
                let peak_norm = two * pw_clamped.max(one - pw_clamped);
                ((v - (two * pw_clamped - one)) / peak_norm)
                    .max(-one)
                    .min(one)
            }
            Waveform::Triangle => {
                let dt_tri = dt.min(f32x8::splat(0.25));
                let mut v = (two * phases - one).abs() * two - one;
                let t_05 = phases - half;
                v += f32x8::splat(8.0) * dt_tri * Self::poly_blamp_vec(t_05, dt_tri);
                let mask = phases.simd_gt(half);
                let t_00 = mask.select(phases - one, phases);
                v -= f32x8::splat(8.0) * dt_tri * Self::poly_blamp_vec(t_00, dt_tri);
                v
            }
            Waveform::Sine => crate::fast_math::fast_sin_norm_f32x8(phases),
        };

        below_nyq.select(val, f32x8::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    const SAMPLE_RATE: f32 = 44100.0;
    const A440_INC: f32 = 440.0 / SAMPLE_RATE;
    /// Lead-register test pitch (C6) where two-point `PolyBLEP` aliases sit near -35 dBc.
    const ALIAS_TEST_F0_HZ: f32 = 1046.5;
    /// Harmonics 23..27 of C6 fold back from above Nyquist into the 15-21 kHz region.
    const FOLDED_HARMONICS: [u32; 5] = [23, 24, 25, 26, 27];
    /// Required suppression of the strongest folded harmonic below the fundamental.
    const MIN_WORST_ALIAS_SUPPRESSION_DB: f32 = 50.0;
    const ALIAS_TEST_SECONDS: f32 = 2.0;
    const ALIAS_TEST_SETTLE_SAMPLES: usize = 4096;

    fn goertzel_power(signal: &[f32], freq_hz: f32) -> f64 {
        let omega = 2.0 * core::f64::consts::PI * (freq_hz as f64) / (SAMPLE_RATE as f64);
        let coeff = 2.0 * omega.cos();
        let (mut s_prev, mut s_prev2) = (0.0_f64, 0.0_f64);
        for (i, &x) in signal.iter().enumerate() {
            let hann = 0.5
                - 0.5 * (2.0 * core::f64::consts::PI * (i as f64) / (signal.len() as f64)).cos();
            let s = (x as f64) * hann + coeff * s_prev - s_prev2;
            s_prev2 = s_prev;
            s_prev = s;
        }
        s_prev * s_prev + s_prev2 * s_prev2 - coeff * s_prev * s_prev2
    }

    /// Aliasing regression check for the eight-point BLEP: with a two-point residual the strongest folded
    /// harmonic of a C6 saw measured about -35 dBc; the septic B-spline kernel must keep every
    /// folded harmonic at least 50 dB below the fundamental.
    #[test]
    fn saw_folded_harmonics_are_suppressed_below_minus_50_dbc() {
        let mut osc = LiteOscillator::default();
        let phase_inc = ALIAS_TEST_F0_HZ / SAMPLE_RATE;
        let total = (ALIAS_TEST_SECONDS * SAMPLE_RATE) as usize;
        let samples: Vec<f32> = (0..total)
            .map(|_| osc.process_sample(phase_inc, Waveform::Saw))
            .skip(ALIAS_TEST_SETTLE_SAMPLES)
            .collect();
        let fundamental = goertzel_power(&samples, ALIAS_TEST_F0_HZ);
        assert!(fundamental > 0.0);
        for harmonic in FOLDED_HARMONICS {
            let alias_hz = SAMPLE_RATE - (harmonic as f32) * ALIAS_TEST_F0_HZ;
            let suppression_db = 10.0 * (fundamental / goertzel_power(&samples, alias_hz)).log10();
            assert!(
                suppression_db >= MIN_WORST_ALIAS_SUPPRESSION_DB as f64,
                "folded harmonic {harmonic} at {alias_hz:.0} Hz only {suppression_db:.1} dB below the fundamental"
            );
        }
    }

    /// Verify that a 440 Hz sine oscillator produces the correct number of
    /// zero-crossings over one second, confirming pitch accuracy.
    #[test]
    fn test_sine_pitch_accuracy_via_zero_crossings() {
        let mut osc = LiteOscillator::default();
        let freq = 440.0;
        let phase_inc = freq / SAMPLE_RATE;
        let num_samples = SAMPLE_RATE as usize; // 1 second

        let mut prev = 0.0_f32;
        let mut zero_crossings = 0u32;
        for i in 0..num_samples {
            let sample = osc.process_sample(phase_inc, Waveform::Sine);
            if i > 0 && prev.signum() != sample.signum() && sample != 0.0 {
                zero_crossings += 1;
            }
            prev = sample;
        }

        // A sine at F Hz has 2*F zero crossings per second
        let expected = 2 * 440;
        assert!(
            (zero_crossings as i32 - expected).abs() <= 2,
            "Expected ~{expected} zero crossings for 440 Hz sine, got {zero_crossings}"
        );
    }

    /// Verify that sine output is bounded within [-1, 1].
    #[test]
    fn test_sine_waveform_bounded() {
        let mut osc = LiteOscillator::default();
        let phase_inc = 1000.0 / SAMPLE_RATE;

        for _ in 0..10_000 {
            let sample = osc.process_sample(phase_inc, Waveform::Sine);
            assert!(
                (-1.01..=1.01).contains(&sample),
                "Sine sample out of bounds: {sample}"
            );
        }
    }

    #[test]
    fn test_square_output_bounded() {
        let mut osc = LiteOscillator::default();
        for _ in 0..1000 {
            let sample = osc.process_sample(A440_INC, Waveform::Square);
            assert!(
                (-1.5..=1.5).contains(&sample),
                "Square sample out of range: {sample}"
            );
        }
    }

    #[test]
    fn test_triangle_output_bounded() {
        let mut osc = LiteOscillator::default();
        for _ in 0..1000 {
            let sample = osc.process_sample(A440_INC, Waveform::Triangle);
            assert!(
                (-1.5..=1.5).contains(&sample),
                "Triangle sample out of range: {sample}"
            );
        }
    }

    #[test]
    fn test_phase_wraps_within_zero_to_one() {
        let mut osc = LiteOscillator::default();
        // Run many samples to force multiple phase wraps
        for _ in 0..10_000 {
            osc.process_sample(A440_INC, Waveform::Sine);
        }
        assert!(
            osc.phase >= 0.0 && osc.phase < 1.0,
            "Phase should be in [0,1) after wrapping, got {}",
            osc.phase
        );
    }

    #[test]
    fn test_zero_frequency_produces_constant_output() {
        let mut osc = LiteOscillator::default();
        let first = osc.process_sample(0.0, Waveform::Sine);
        for _ in 0..100 {
            let sample = osc.process_sample(0.0, Waveform::Sine);
            assert!(
                (sample - first).abs() < 1e-6,
                "Zero frequency should produce constant output"
            );
        }
    }

    /// Verify that the saw waveform covers most of the [-1, 1] range.
    #[test]
    fn test_saw_waveform_range() {
        let mut osc = LiteOscillator::default();
        let phase_inc = 100.0 / SAMPLE_RATE;
        let mut min_val = f32::MAX;
        let mut max_val = f32::MIN;

        for _ in 0..SAMPLE_RATE as usize {
            let sample = osc.process_sample(phase_inc, Waveform::Saw);
            min_val = min_val.min(sample);
            max_val = max_val.max(sample);
        }

        assert!(min_val < -0.8, "Saw min should be near -1.0, got {min_val}");
        assert!(max_val > 0.8, "Saw max should be near 1.0, got {max_val}");
    }

    /// Verify that square wave output alternates near ±1.
    #[test]
    fn test_square_waveform_values() {
        let mut osc = LiteOscillator::default();
        let phase_inc = 200.0 / SAMPLE_RATE;

        let mut near_pos = false;
        let mut near_neg = false;
        for _ in 0..SAMPLE_RATE as usize {
            let sample = osc.process_sample(phase_inc, Waveform::Square);
            if sample > 0.8 {
                near_pos = true;
            }
            if sample < -0.8 {
                near_neg = true;
            }
        }

        assert!(near_pos, "Square wave should reach near +1");
        assert!(near_neg, "Square wave should reach near -1");
    }

    /// Verify that non-finite `phase_inc` (NaN, Inf) does not corrupt output.
    #[test]
    fn test_nonfinite_phase_inc_produces_safe_output() {
        let mut osc = LiteOscillator::default();

        // Process with NaN
        for _ in 0..100 {
            let sample = osc.process_sample(f32::NAN, Waveform::Sine);
            assert!(
                sample.is_finite(),
                "NaN phase_inc produced non-finite output: {sample}"
            );
        }

        // Process with Inf
        let mut osc2 = LiteOscillator::default();
        for _ in 0..100 {
            let sample = osc2.process_sample(f32::INFINITY, Waveform::Saw);
            assert!(
                sample.is_finite(),
                "Inf phase_inc produced non-finite output: {sample}"
            );
        }
    }

    #[test]
    fn test_oscillator_warmth_drift_modulates_pitch() {
        let mut osc_warm = LiteOscillator::default();
        osc_warm.set_warmth(0.5);
        let mut osc_cold = LiteOscillator::default();

        let inc = A440_INC;
        let mut diffs = 0;
        for _ in 0..1000 {
            let s_warm = osc_warm.process_sample(inc, Waveform::Sine);
            let s_cold = osc_cold.process_sample(inc, Waveform::Sine);
            if (s_warm - s_cold).abs() > 1e-6 {
                diffs += 1;
            }
        }
        assert!(diffs > 0, "Warmth should introduce subtle pitch drift");
    }

    #[test]
    fn test_oscillator_zero_warmth_is_exact() {
        let mut osc1 = LiteOscillator::default();
        osc1.set_warmth(0.0);
        let mut osc2 = LiteOscillator::default();

        let inc = A440_INC;
        for _ in 0..100 {
            let s1 = osc1.process_sample_pw(inc, 0.25, Waveform::Square);
            let s2 = osc2.process_sample_pw(inc, 0.25, Waveform::Square);
            assert_eq!(s1, s2, "0.0 warmth should match default exactly");
        }
    }

    #[test]
    fn test_oscillator_drift_sample_rate_invariance() {
        let mut osc_44k = LiteOscillator::default();
        osc_44k.set_warmth(1.0);
        osc_44k.set_sample_rate(44100.0);

        let mut osc_96k = LiteOscillator::default();
        osc_96k.set_warmth(1.0);
        osc_96k.set_sample_rate(96000.0);

        // Process exactly 1.0 second of audio on both oscillators
        for _ in 0..44100 {
            osc_44k.process_sample(440.0 / 44100.0, Waveform::Sine);
        }
        for _ in 0..96000 {
            osc_96k.process_sample(440.0 / 96000.0, Waveform::Sine);
        }

        // Both should have completed approximately 0.473 cycles of drift LFO
        assert!(
            (osc_44k.drift_phase - osc_96k.drift_phase).abs() < 1e-3,
            "Drift phase after 1.0s must be invariant to sample rate: 44.1k={:.5}, 96k={:.5}",
            osc_44k.drift_phase,
            osc_96k.drift_phase
        );
    }

    #[test]
    fn test_oscillator_u64_phase_wrap_continuity_zero_glitch() {
        let mut osc = LiteOscillator::new();
        osc.set_sample_rate(48_000.0);
        // Start just below u64::MAX wrap boundary (~0.9995 cycles)
        osc.phase = 0.9995;
        let freq = 440.0_f32;
        let omega = core::f32::consts::TAU * freq / 48_000.0;
        let twice_cos = 2.0 * libm::cosf(omega);
        let mut s = [0.0_f32; 64];
        for slot in &mut s {
            *slot = osc.process_sample_hz(freq, Waveform::Sine);
            assert!(
                osc.phase >= 0.0 && osc.phase < 1.0,
                "Wrapped phase must stay strictly in [0, 1), got {}",
                osc.phase
            );
        }
        let max_rec_err = s
            .windows(3)
            .map(|w| (w[2] + w[0] - twice_cos * w[1]).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_rec_err < 2e-4,
            "LiteOscillator u64 wrap must be C2-continuous across u64::MAX->0, residual={max_rec_err}"
        );
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod oscillator_proptest;
