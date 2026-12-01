/// Maximum ratio of cutoff to `sample_rate` to prevent `tan()` blowup at Nyquist.
const MAX_NYQUIST_RATIO: f32 = 0.49;

use serde::{Deserialize, Serialize};

use crate::fast_math::ext::FastMathExt;

/// Minimum valid sample rate to prevent division-by-zero.
const MIN_SAMPLE_RATE: f32 = 1.0;

/// Cytomic SVF quality factor of the maximally-flat (Butterworth) 2-pole response.
pub const BUTTERWORTH_Q: f32 = core::f32::consts::FRAC_1_SQRT_2;
/// Highest SVF quality factor an explicit `Q > 1.0` resonance value may request.
const MAX_EXPLICIT_SVF_Q: f32 = 20.0;
/// Linear weight of the normalized-resonance → extra-Q curve.
const RESONANCE_Q_LINEAR: f32 = 1.5;
/// Quadratic weight of the normalized-resonance → extra-Q curve.
const RESONANCE_Q_QUADRATIC: f32 = 5.8;

/// Maps a filter resonance control to a Cytomic SVF quality factor `Q >= 0.7071`.
///
/// A normalized `[0.0, 1.0]` resonance follows a rising curve whose `0.0` is the neutral
/// Butterworth response rather than an over-damped filter; an explicit `Q > 1.0` passes through,
/// bounded to a stable maximum.
#[inline]
#[must_use]
pub fn resonance_to_svf_q(resonance: f32) -> f32 {
    if resonance <= 1.0 {
        let r = resonance.clamp(0.0, 1.0);
        BUTTERWORTH_Q + r * (RESONANCE_Q_LINEAR + r * RESONANCE_Q_QUADRATIC)
    } else {
        resonance.clamp(BUTTERWORTH_Q, MAX_EXPLICIT_SVF_Q)
    }
}

/// Flushes tiny values and NaNs/Infs to zero to prevent denormals in feedback state.
/// Uses a single unsigned integer range check (~2 cycles).
#[inline(always)]
const fn flush_denormal(x: f32) -> f32 {
    const DENORMAL_BOUND: u32 = 0x1600_0000;
    const FINITE_BOUND: u32 = 0x7F80_0000 - DENORMAL_BOUND;
    let bits = x.to_bits() & 0x7FFF_FFFF;
    if bits.wrapping_sub(DENORMAL_BOUND) >= FINITE_BOUND {
        0.0
    } else {
        x
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FilterType {
    #[default]
    Lowpass,
    Highpass,
    Bandpass,
    Notch,
    Allpass,
    Ladder,
}

/// A lightweight 2-pole State Variable Filter with non-linear saturation and SIMD support.
#[derive(Debug, Clone, Default)]
pub struct LiteSvf {
    pub ic1eq: f32,
    pub ic2eq: f32,
    pub a1: f32,
    pub a2: f32,
    pub a3: f32,
    pub k: f32,
    pub filter_type: FilterType,
    pub ladder: LiteLadder,
    pub ladder_g: f32,
    pub ladder_k: f32,
    pub ladder_factor: f32,
}

/// Lowest explicit physical SVF quality factor accepted by [`LiteSvf::set_svf_q`].
const MIN_EXPLICIT_SVF_Q: f32 = 0.05;
/// Upper clamp bound on `g` for the `LiteLadder` path.
const MAX_LITE_LADDER_G: f32 = 32.0;
/// Scale mapping explicit `Q > 1.0` into ladder feedback `k`.
const EXPLICIT_Q_TO_LADDER_K_SCALE: f32 = 0.25;

impl LiteSvf {
    #[inline]
    pub const fn reset(&mut self) {
        self.ic1eq = 0.0;
        self.ic2eq = 0.0;
        self.ladder.reset();
    }

    fn apply_svf_coeffs(
        &mut self,
        cutoff: f32,
        resolved_q: f32,
        raw_res: f32,
        new_filter_type: FilterType,
        sample_rate: f32,
    ) {
        let valid_sample_rate = if sample_rate.is_finite() && sample_rate > MIN_SAMPLE_RATE {
            sample_rate
        } else {
            MIN_SAMPLE_RATE
        };
        let max_cutoff = valid_sample_rate * MAX_NYQUIST_RATIO;
        let cutoff = if cutoff.is_finite() {
            cutoff.clamp(0.0, max_cutoff)
        } else {
            max_cutoff
        };
        let g = crate::fast_math::trig::fast_tan_for_filter(cutoff, 1.0 / valid_sample_rate);
        let k = 1.0 / resolved_q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        self.a1 = if a1.is_finite() { a1 } else { 0.0 };
        self.a2 = if a2.is_finite() { a2 } else { 0.0 };
        self.a3 = if a3.is_finite() { a3 } else { 0.0 };
        self.k = if k.is_finite() { k } else { 0.0 };
        self.filter_type = new_filter_type;

        let g_clamped = if g.is_finite() {
            g.clamp(0.0, MAX_LITE_LADDER_G)
        } else {
            0.0
        };
        self.ladder_factor = 1.0 / (1.0 + g_clamped);
        self.ladder_g = g_clamped;
        let ladder_res = if raw_res.is_finite() && raw_res > 0.0 {
            if raw_res <= 1.0 {
                raw_res * crate::dsp::zdf_ladder::SELF_OSC_RESONANCE_K
            } else {
                (raw_res * EXPLICIT_Q_TO_LADDER_K_SCALE)
                    .clamp(0.0, crate::dsp::zdf_ladder::SELF_OSC_RESONANCE_K)
            }
        } else {
            0.0
        };
        self.ladder_k = ladder_res.clamp(0.0, crate::dsp::zdf_ladder::SELF_OSC_RESONANCE_K);
    }

    /// Configures the SVF from cutoff frequency (Hz) and normalized resonance (`0.0..=1.0`, or explicit `Q > 1.0`),
    /// mapping `res` monotonically via [`resonance_to_svf_q`].
    pub fn set_svf(
        &mut self,
        cutoff: f32,
        res: f32,
        new_filter_type: FilterType,
        sample_rate: f32,
    ) {
        let resolved_q = if res.is_finite() {
            resonance_to_svf_q(res)
        } else {
            BUTTERWORTH_Q
        };
        self.apply_svf_coeffs(cutoff, resolved_q, res, new_filter_type, sample_rate);
    }

    /// Configures the SVF from cutoff frequency (Hz) and an explicit physical quality factor `Q`
    /// (`Q = FRAC_1_SQRT_2` for Butterworth / Linkwitz-Riley crossovers).
    pub fn set_svf_q(
        &mut self,
        cutoff: f32,
        q: f32,
        new_filter_type: FilterType,
        sample_rate: f32,
    ) {
        let valid_q = if q.is_finite() && q >= MIN_EXPLICIT_SVF_Q {
            q.clamp(MIN_EXPLICIT_SVF_Q, MAX_EXPLICIT_SVF_Q)
        } else {
            BUTTERWORTH_Q
        };
        self.apply_svf_coeffs(cutoff, valid_q, valid_q, new_filter_type, sample_rate);
    }

    /// Fast-path lowpass SVF processing.
    #[inline(always)]
    pub fn process_lowpass(&mut self, in_sample: f32, a1: f32, a2: f32, a3: f32) -> f32 {
        let in_sample = if in_sample.is_finite() {
            in_sample
        } else {
            0.0
        };
        let ic1eq = if self.ic1eq.is_finite() {
            self.ic1eq
        } else {
            0.0
        };
        let ic2eq = if self.ic2eq.is_finite() {
            self.ic2eq
        } else {
            0.0
        };
        let v3 = in_sample - ic2eq;
        let v1 = a1 * ic1eq + a2 * v3;
        let v2 = ic2eq + a2 * ic1eq + a3 * v3;

        self.ic1eq = flush_denormal((2.0 * v1 - ic1eq).clamp(-64.0, 64.0));
        self.ic2eq = flush_denormal((2.0 * v2 - ic2eq).clamp(-64.0, 64.0));

        flush_denormal(v2)
    }

    /// Fast-path highpass SVF processing.
    #[inline(always)]
    pub fn process_highpass(&mut self, in_sample: f32, a1: f32, a2: f32, a3: f32) -> f32 {
        let in_sample = if in_sample.is_finite() {
            in_sample
        } else {
            0.0
        };
        let ic1eq = if self.ic1eq.is_finite() {
            self.ic1eq
        } else {
            0.0
        };
        let ic2eq = if self.ic2eq.is_finite() {
            self.ic2eq
        } else {
            0.0
        };
        let v3 = in_sample - ic2eq;
        let v1 = a1 * ic1eq + a2 * v3;
        let v2 = ic2eq + a2 * ic1eq + a3 * v3;

        self.ic1eq = flush_denormal((2.0 * v1 - ic1eq).clamp(-64.0, 64.0));
        self.ic2eq = flush_denormal((2.0 * v2 - ic2eq).clamp(-64.0, 64.0));

        flush_denormal(in_sample - self.k * v1 - v2)
    }

    /// Fast-path bandpass SVF processing.
    #[inline(always)]
    pub fn process_bandpass(&mut self, in_sample: f32, a1: f32, a2: f32, a3: f32) -> f32 {
        let in_sample = if in_sample.is_finite() {
            in_sample
        } else {
            0.0
        };
        let ic1eq = if self.ic1eq.is_finite() {
            self.ic1eq
        } else {
            0.0
        };
        let ic2eq = if self.ic2eq.is_finite() {
            self.ic2eq
        } else {
            0.0
        };
        let v3 = in_sample - ic2eq;
        let v1 = a1 * ic1eq + a2 * v3;
        let v2 = ic2eq + a2 * ic1eq + a3 * v3;

        self.ic1eq = flush_denormal((2.0 * v1 - ic1eq).clamp(-64.0, 64.0));
        self.ic2eq = flush_denormal((2.0 * v2 - ic2eq).clamp(-64.0, 64.0));

        flush_denormal(v1)
    }

    /// Fast-path allpass SVF processing.
    #[inline(always)]
    pub fn process_allpass(&mut self, in_sample: f32, a1: f32, a2: f32, a3: f32) -> f32 {
        let in_sample = if in_sample.is_finite() {
            in_sample
        } else {
            0.0
        };
        let ic1eq = if self.ic1eq.is_finite() {
            self.ic1eq
        } else {
            0.0
        };
        let ic2eq = if self.ic2eq.is_finite() {
            self.ic2eq
        } else {
            0.0
        };
        let v3 = in_sample - ic2eq;
        let v1 = a1 * ic1eq + a2 * v3;
        let v2 = ic2eq + a2 * ic1eq + a3 * v3;

        self.ic1eq = flush_denormal((2.0 * v1 - ic1eq).clamp(-64.0, 64.0));
        self.ic2eq = flush_denormal((2.0 * v2 - ic2eq).clamp(-64.0, 64.0));

        flush_denormal(in_sample - 2.0 * self.k * v1)
    }

    /// Fast-path notch SVF processing.
    #[inline(always)]
    pub fn process_notch(&mut self, in_sample: f32, a1: f32, a2: f32, a3: f32) -> f32 {
        let in_sample = if in_sample.is_finite() {
            in_sample
        } else {
            0.0
        };
        let ic1eq = if self.ic1eq.is_finite() {
            self.ic1eq
        } else {
            0.0
        };
        let ic2eq = if self.ic2eq.is_finite() {
            self.ic2eq
        } else {
            0.0
        };
        let v3 = in_sample - ic2eq;
        let v1 = a1 * ic1eq + a2 * v3;
        let v2 = ic2eq + a2 * ic1eq + a3 * v3;

        self.ic1eq = flush_denormal((2.0 * v1 - ic1eq).clamp(-64.0, 64.0));
        self.ic2eq = flush_denormal((2.0 * v2 - ic2eq).clamp(-64.0, 64.0));

        flush_denormal(in_sample - self.k * v1)
    }

    #[inline(always)]
    pub fn process_sample(&mut self, in_sample: f32, a1: f32, a2: f32, a3: f32) -> f32 {
        match self.filter_type {
            FilterType::Lowpass => self.process_lowpass(in_sample, a1, a2, a3),
            FilterType::Highpass => self.process_highpass(in_sample, a1, a2, a3),
            FilterType::Bandpass => self.process_bandpass(in_sample, a1, a2, a3),
            FilterType::Notch => self.process_notch(in_sample, a1, a2, a3),
            FilterType::Allpass => self.process_allpass(in_sample, a1, a2, a3),
            FilterType::Ladder => self.ladder.process_sample(
                in_sample,
                self.ladder_g,
                self.ladder_k,
                self.ladder_factor,
                0.0,
            ),
        }
    }

    #[inline(always)]
    pub fn process(&mut self, in_sample: f32) -> f32 {
        self.process_sample(in_sample, self.a1, self.a2, self.a3)
    }
}

#[derive(Debug, Clone, Default)]
pub struct LiteLadder {
    pub s1: f32,
    pub s2: f32,
    pub s3: f32,
    pub s4: f32,
}

impl LiteLadder {
    #[inline]
    pub const fn reset(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
        self.s3 = 0.0;
        self.s4 = 0.0;
    }

    #[inline]
    pub fn process_sample(
        &mut self,
        in_sample: f32,
        g: f32,
        k: f32,
        _factor: f32,
        drive: f32,
    ) -> f32 {
        let valid_drive = if drive.is_finite() && drive > 0.0 {
            drive
        } else {
            0.0
        };
        let input_gain = (1.0 + valid_drive).fast_sqrt();
        let coeffs = crate::dsp::zdf_ladder::ZdfLadderCoeffs::from_g_and_k(g, k, input_gain, 0.0);
        let mut kernel = crate::dsp::zdf_ladder::ZdfLadderKernel {
            s1: self.s1,
            s2: self.s2,
            s3: self.s3,
            s4: self.s4,
        };
        let out = kernel.process_sample(
            in_sample,
            &coeffs,
            crate::dsp::zdf_ladder::LadderMode::LowPass24,
        );
        self.s1 = kernel.s1;
        self.s2 = kernel.s2;
        self.s3 = kernel.s3;
        self.s4 = kernel.s4;
        out
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_arch = "wasm32")]
    use wasm_bindgen_test::*;

    use super::*;

    /// Resolution of the monotonicity sweep over the normalized resonance range.
    const RESONANCE_SWEEP_STEPS: u16 = 100;

    #[test]
    fn test_resonance_to_svf_q_neutral_monotonic_and_bounded() {
        assert!(
            (resonance_to_svf_q(0.0) - BUTTERWORTH_Q).abs() < f32::EPSILON,
            "resonance 0 must be the flat Butterworth response, not an over-damped filter"
        );
        assert!(
            (resonance_to_svf_q(-1.0) - BUTTERWORTH_Q).abs() < f32::EPSILON,
            "negative resonance clamps to Butterworth"
        );
        let mut previous_q = resonance_to_svf_q(0.0);
        for step in 1..=RESONANCE_SWEEP_STEPS {
            let q = resonance_to_svf_q(f32::from(step) / f32::from(RESONANCE_SWEEP_STEPS));
            assert!(
                q > previous_q,
                "Q must rise with resonance (step {step}: {q} <= {previous_q})"
            );
            previous_q = q;
        }
        assert!(
            (resonance_to_svf_q(5.0) - 5.0).abs() < f32::EPSILON,
            "an explicit Q > 1 passes through"
        );
        assert!(
            (resonance_to_svf_q(1.0e6) - MAX_EXPLICIT_SVF_Q).abs() < f32::EPSILON,
            "explicit Q is bounded"
        );
    }

    #[test]
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
    fn test_lite_svf_ladder_applies_lowpass() {
        let mut svf = LiteSvf::default();
        svf.set_svf(500.0, 0.1, FilterType::Ladder, 44100.0);

        // A 5000Hz sine wave should be attenuated by a 500Hz lowpass filter
        let mut out_hf_sum = 0.0;
        for i in 0..1000 {
            let sample = (i as f32 * 5000.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
            out_hf_sum += svf.process(sample).abs();
        }

        svf.reset();
        svf.set_svf(20000.0, 0.1, FilterType::Ladder, 44100.0);
        // The same 5000Hz signal should pass through more with a 20000Hz cutoff
        let mut out_hf_open_sum = 0.0;
        for i in 0..1000 {
            let sample = (i as f32 * 5000.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
            out_hf_open_sum += svf.process(sample).abs();
        }

        assert!(
            out_hf_sum < out_hf_open_sum,
            "Ladder should act as a lowpass filter: {out_hf_sum} vs {out_hf_open_sum}"
        );
    }

    #[test]
    fn test_svf_lowpass_attenuates_high_frequency() {
        let mut svf = LiteSvf::default();
        svf.set_svf(200.0, 0.707, FilterType::Lowpass, 44100.0);

        // Feed a high-frequency sine (10 kHz) through a 200 Hz lowpass
        let mut energy = 0.0;
        for i in 0..2000 {
            let input = (i as f32 * 10000.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
            let out = svf.process(input);
            energy += out * out;
        }

        // The energy should be heavily attenuated
        let input_energy: f32 = (0..2000)
            .map(|i| {
                let s = (i as f32 * 10000.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
                s * s
            })
            .sum();

        assert!(
            energy < input_energy * 0.1,
            "10 kHz through 200 Hz lowpass should be heavily attenuated: output energy {energy}, input energy {input_energy}"
        );
    }

    #[test]
    fn test_svf_highpass_attenuates_low_frequency() {
        let mut svf = LiteSvf::default();
        svf.set_svf(5000.0, 0.707, FilterType::Highpass, 44100.0);

        // Feed a low-frequency sine (100 Hz) through a 5000 Hz highpass
        let mut energy = 0.0;
        for i in 0..4000 {
            let input = (i as f32 * 100.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
            let out = svf.process(input);
            energy += out * out;
        }

        let input_energy: f32 = (0..4000)
            .map(|i| {
                let s = (i as f32 * 100.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
                s * s
            })
            .sum();

        assert!(
            energy < input_energy * 0.1,
            "100 Hz through 5000 Hz highpass should be heavily attenuated: output {energy}, input {input_energy}"
        );
    }

    #[test]
    fn test_svf_allpass_flat_magnitude() {
        let mut svf = LiteSvf::default();
        let sample_rate = 44100.0;
        svf.set_svf(1000.0, 0.707, FilterType::Allpass, sample_rate);

        for freq in [100.0, 500.0, 1000.0, 3000.0, 8000.0, 15000.0] {
            svf.reset();
            let mut in_energy = 0.0f32;
            let mut out_energy = 0.0f32;
            for i in 0..2048 {
                let t = i as f32 / sample_rate;
                let input = (t * freq * core::f32::consts::TAU).sin();
                let out = svf.process(input);
                if i >= 512 {
                    in_energy += input * input;
                    out_energy += out * out;
                }
            }
            let diff = (out_energy - in_energy).abs() / in_energy;
            assert!(
                diff < 0.01,
                "Allpass at freq {freq} should have unity gain: in={in_energy}, out={out_energy}, diff={diff}"
            );
        }
    }

    #[test]
    fn test_svf_reset_clears_state() {
        let mut svf = LiteSvf::default();
        svf.set_svf(1000.0, 0.707, FilterType::Lowpass, 44100.0);

        // Process some samples to build up state
        for i in 0..500 {
            let input = (i as f32 * 440.0 * 2.0 * core::f32::consts::PI / 44100.0).sin();
            svf.process(input);
        }
        assert!(
            svf.ic1eq.abs() > 0.0 || svf.ic2eq.abs() > 0.0,
            "State should be non-zero after processing"
        );

        svf.reset();
        assert!(
            (svf.ic1eq).abs() < f32::EPSILON,
            "ic1eq should be 0 after reset"
        );
        assert!(
            (svf.ic2eq).abs() < f32::EPSILON,
            "ic2eq should be 0 after reset"
        );
    }

    #[test]
    fn test_svf_nan_cutoff_produces_finite_output() {
        let mut svf = LiteSvf::default();
        svf.set_svf(f32::NAN, 0.707, FilterType::Lowpass, 44100.0);

        for i in 0..100 {
            let input = (i as f32 * 0.1).sin();
            let out = svf.process(input);
            assert!(
                out.is_finite(),
                "NaN cutoff should still produce finite output, got {out}"
            );
        }
    }

    #[test]
    fn test_lite_svf_high_q_resonance_peak_not_hard_clipped_at_two() {
        let mut svf = LiteSvf::default();
        let sr = 48_000.0;
        let fc = 1_000.0;
        svf.set_svf(fc, 10.0, FilterType::Lowpass, sr);

        let mut peak = 0.0_f32;
        for i in 0..4096 {
            let x = 0.5 * (core::f32::consts::TAU * fc * (i as f32) / sr).sin();
            let y = svf.process(x);
            if i >= 2048 {
                peak = peak.max(y.abs());
            }
        }
        assert!(
            peak > 3.5,
            "High-Q (Q=10) resonant peak at fc with 0.5 input should approach ~5.0 without clipping at 2.0, got {peak}"
        );
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod filter_proptest;
