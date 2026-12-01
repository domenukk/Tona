use crate::{
    dsp::filter::{FilterType, LiteSvf},
    fast_math::FastMathExt,
};

/// Crossover frequency for the low-band sidechain filter (Hz).
const CROSSOVER_LOW_FREQ: f32 = 150.0;
/// Crossover frequency for the mid-band sidechain filter (Hz).
const CROSSOVER_MID_FREQ: f32 = 1000.0;
/// Crossover frequency for the high-band sidechain filter (Hz).
const CROSSOVER_HIGH_FREQ: f32 = 2500.0;

/// Q factor for the low and high sidechain filters (Butterworth).
const CROSSOVER_Q_BUTTERWORTH: f32 = 0.707;
/// Reciprocal of `CROSSOVER_Q_BUTTERWORTH` (`1.0 / 0.707`).
const INV_CROSSOVER_Q_BUTTERWORTH: f32 = 1.0 / CROSSOVER_Q_BUTTERWORTH;
/// Q factor for the mid-band sidechain bandpass filter.
const CROSSOVER_Q_MID: f32 = 0.5;

/// Envelope attack time in milliseconds.
const ENVELOPE_ATTACK_MS: f32 = 2.0;
/// Envelope release time in milliseconds.
const ENVELOPE_RELEASE_MS: f32 = 50.0;
/// Second-stage envelope smoothing time in milliseconds to eliminate attack/release slope corners.
const ENVELOPE_SMOOTH_MS: f32 = 10.0;

/// Maximum EQ cut depth per band in dB (maps envelope to cut).
const MAX_CUT_DEPTH_DB: f32 = 24.0;
/// Floor for EQ cut — minimum gain reduction allowed (dB).
const MIN_CUT_FLOOR_DB: f32 = -12.0;
/// Envelope level below which a band's cut is inaudible (`< 3e-5 dB` at full amount).
const IDLE_ENVELOPE_FLOOR: f32 = 1e-6;

/// Zero-Delay-Feedback Cytomic TPT State Variable Filter (SVF) peaking/bell section.
///
/// Unlike Direct Form II Transposed (`Df2tBiquadState`), the trapezoidal integrator
/// states (`ic1eq`, `ic2eq`) are physical energy states whose poles remain strictly
/// inside the unit circle for all `g > 0, k > 0`, making per-sample dynamic gain
/// modulation unconditionally stable and click-free without trigonometric calls.
#[derive(Debug, Clone, Copy, Default)]
struct DemaskBellSvf {
    ic1eq: f32,
    ic2eq: f32,
}

impl DemaskBellSvf {
    #[inline]
    const fn reset(&mut self) {
        self.ic1eq = 0.0;
        self.ic2eq = 0.0;
    }

    /// Processes one sample through a symmetric peaking/bell SVF with pre-warped
    /// cutoff tangent `g = tan(pi * fc / fs)` and dynamic cut `cut_db` (`<= 0.0`).
    #[inline(always)]
    fn process(&mut self, x: f32, g: f32, unity_a: (f32, f32, f32), cut_db: f32) -> f32 {
        let (a1, a2, a3, gain_k) = if cut_db >= -1e-5 {
            (unity_a.0, unity_a.1, unity_a.2, 0.0)
        } else {
            // Smooth C∞ 5th-order Horner expansion of `10^(cut_db / 40) = exp(cut_db * ln(10)/40)`
            // across `cut_db in [-12, 0]`, avoiding `fast_exp`'s `|x| == 0.125` branch step jump.
            let u = cut_db * 0.057_564_627;
            let a = u
                .fast_mul_add(1.0 / 120.0, 1.0 / 24.0)
                .fast_mul_add(u, 1.0 / 6.0)
                .fast_mul_add(u, 0.5)
                .fast_mul_add(u, 1.0)
                .fast_mul_add(u, 1.0)
                .max(0.05);
            let a_sq = a * a;
            let one_plus_g2 = g.fast_mul_add(g, 1.0);
            let denom_a = a.fast_mul_add(one_plus_g2, g * INV_CROSSOVER_Q_BUTTERWORTH);
            let inv_a_denom = 1.0 / (a * denom_a);
            let inv_a = denom_a * inv_a_denom;
            let a1 = a_sq * inv_a_denom;
            let a2 = g * a1;
            let a3 = g * a2;
            (
                a1,
                a2,
                a3,
                (INV_CROSSOVER_Q_BUTTERWORTH * inv_a) * (a_sq - 1.0),
            )
        };

        let v3 = x - self.ic2eq;
        let v1 = a1.fast_mul_add(self.ic1eq, a2 * v3);
        let v2 = self.ic2eq + a2.fast_mul_add(self.ic1eq, a3 * v3);
        self.ic1eq = 2.0f32.fast_mul_add(v1, -self.ic1eq);
        self.ic2eq = 2.0f32.fast_mul_add(v2, -self.ic2eq);
        if self.ic1eq.abs() < 1e-20 || !self.ic1eq.is_finite() {
            self.ic1eq = 0.0;
        }
        if self.ic2eq.abs() < 1e-20 || !self.ic2eq.is_finite() {
            self.ic2eq = 0.0;
        }

        gain_k.fast_mul_add(v1, x)
    }
}

#[inline]
const fn compute_unity_svf_coeffs(g: f32) -> (f32, f32, f32) {
    let k = INV_CROSSOVER_Q_BUTTERWORTH;
    let a1 = 1.0 / (1.0 + g * (g + k));
    let a2 = g * a1;
    let a3 = g * a2;
    (a1, a2, a3)
}

/// A fast, multi-band spectral compressor designed for DJ De-Masking.
/// Analyzes a sidechain signal and applies dynamic TPT SVF bell cuts to the main signal.
#[derive(Debug, Clone)]
pub struct SpectralDemask {
    env_low: f32,
    env_mid: f32,
    env_high: f32,
    smooth_low: f32,
    smooth_mid: f32,
    smooth_high: f32,

    sc_low_pass: LiteSvf,
    sc_band_pass: LiteSvf,
    sc_high_pass: LiteSvf,

    main_low_cut: DemaskBellSvf,
    main_mid_cut: DemaskBellSvf,
    main_high_cut: DemaskBellSvf,

    sample_rate: f32,

    /// Cached envelope coefficients (depend only on `sample_rate`)
    attack_coeff: f32,
    release_coeff: f32,
    smooth_coeff: f32,

    /// Cached pre-warped TPT SVF cutoff tangents `g = tan(pi * fc / fs)` per band
    g_low: f32,
    g_mid: f32,
    g_high: f32,
    unity_low: (f32, f32, f32),
    unity_mid: (f32, f32, f32),
    unity_high: (f32, f32, f32),
}

impl Default for SpectralDemask {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectralDemask {
    #[must_use]
    pub fn new() -> Self {
        let mut demask = Self {
            env_low: 0.0,
            env_mid: 0.0,
            env_high: 0.0,
            smooth_low: 0.0,
            smooth_mid: 0.0,
            smooth_high: 0.0,
            sc_low_pass: LiteSvf::default(),
            sc_band_pass: LiteSvf::default(),
            sc_high_pass: LiteSvf::default(),
            main_low_cut: DemaskBellSvf::default(),
            main_mid_cut: DemaskBellSvf::default(),
            main_high_cut: DemaskBellSvf::default(),
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            attack_coeff: 0.0,
            release_coeff: 0.0,
            smooth_coeff: 0.0,
            g_low: 0.0,
            g_mid: 0.0,
            g_high: 0.0,
            unity_low: (0.0, 0.0, 0.0),
            unity_mid: (0.0, 0.0, 0.0),
            unity_high: (0.0, 0.0, 0.0),
        };
        demask.set_sample_rate(crate::constants::DEFAULT_SAMPLE_RATE);
        demask
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(1000.0);
        self.sample_rate = sr;
        self.sc_low_pass.set_svf_q(
            CROSSOVER_LOW_FREQ,
            CROSSOVER_Q_BUTTERWORTH,
            FilterType::Lowpass,
            sr,
        );
        self.sc_band_pass.set_svf_q(
            CROSSOVER_MID_FREQ,
            CROSSOVER_Q_MID,
            FilterType::Bandpass,
            sr,
        );
        self.sc_high_pass.set_svf_q(
            CROSSOVER_HIGH_FREQ,
            CROSSOVER_Q_BUTTERWORTH,
            FilterType::Highpass,
            sr,
        );
        self.attack_coeff = crate::fast_math::fast_exp(-1.0 / (ENVELOPE_ATTACK_MS * 0.001 * sr));
        self.release_coeff = crate::fast_math::fast_exp(-1.0 / (ENVELOPE_RELEASE_MS * 0.001 * sr));
        self.smooth_coeff = crate::fast_math::fast_exp(-1.0 / (ENVELOPE_SMOOTH_MS * 0.001 * sr));
        let inv_sr = 1.0 / sr;
        self.g_low = crate::fast_math::trig::fast_tan_for_filter(CROSSOVER_LOW_FREQ, inv_sr);
        self.g_mid = crate::fast_math::trig::fast_tan_for_filter(CROSSOVER_MID_FREQ, inv_sr);
        self.g_high = crate::fast_math::trig::fast_tan_for_filter(CROSSOVER_HIGH_FREQ, inv_sr);
        self.unity_low = compute_unity_svf_coeffs(self.g_low);
        self.unity_mid = compute_unity_svf_coeffs(self.g_mid);
        self.unity_high = compute_unity_svf_coeffs(self.g_high);
    }

    #[inline]
    pub const fn reset(&mut self) {
        self.env_low = 0.0;
        self.env_mid = 0.0;
        self.env_high = 0.0;
        self.smooth_low = 0.0;
        self.smooth_mid = 0.0;
        self.smooth_high = 0.0;
        self.sc_low_pass.reset();
        self.sc_band_pass.reset();
        self.sc_high_pass.reset();
        self.main_low_cut.reset();
        self.main_mid_cut.reset();
        self.main_high_cut.reset();
    }

    #[inline]
    pub fn process(&mut self, main_in: f32, sidechain_in: f32, amount: f32) -> f32 {
        let attack = self.attack_coeff;
        let release = self.release_coeff;
        let smooth = self.smooth_coeff;
        let one_minus_smooth = 1.0 - smooth;

        let sc_l = self.sc_low_pass.process(sidechain_in).abs();
        let sc_m = self.sc_band_pass.process(sidechain_in).abs();
        let sc_h = self.sc_high_pass.process(sidechain_in).abs();

        self.env_low = if sc_l > self.env_low {
            attack * self.env_low + (1.0 - attack) * sc_l
        } else {
            release * self.env_low + (1.0 - release) * sc_l
        };
        self.env_mid = if sc_m > self.env_mid {
            attack * self.env_mid + (1.0 - attack) * sc_m
        } else {
            release * self.env_mid + (1.0 - release) * sc_m
        };
        self.env_high = if sc_h > self.env_high {
            attack * self.env_high + (1.0 - attack) * sc_h
        } else {
            release * self.env_high + (1.0 - release) * sc_h
        };
        self.smooth_low = smooth.fast_mul_add(self.smooth_low, one_minus_smooth * self.env_low);
        self.smooth_mid = smooth.fast_mul_add(self.smooth_mid, one_minus_smooth * self.env_mid);
        self.smooth_high = smooth.fast_mul_add(self.smooth_high, one_minus_smooth * self.env_high);

        let amt = amount.clamp(0.0, 1.0);
        let cut_l = (-self.smooth_low * MAX_CUT_DEPTH_DB * amt).clamp(MIN_CUT_FLOOR_DB, 0.0);
        let cut_m = (-self.smooth_mid * MAX_CUT_DEPTH_DB * amt).clamp(MIN_CUT_FLOOR_DB, 0.0);
        let cut_h = (-self.smooth_high * MAX_CUT_DEPTH_DB * amt).clamp(MIN_CUT_FLOOR_DB, 0.0);

        let mut out = main_in;
        out = self
            .main_low_cut
            .process(out, self.g_low, self.unity_low, cut_l);
        out = self
            .main_mid_cut
            .process(out, self.g_mid, self.unity_mid, cut_m);
        out = self
            .main_high_cut
            .process(out, self.g_high, self.unity_high, cut_h);

        out
    }

    /// Processes a block of samples in-place, applying spectral demasking.
    ///
    /// This is more efficient than calling `process()` per sample as it
    /// avoids repeated function-call overhead.
    ///
    /// # Arguments
    /// * `main` — Main signal buffer (modified in place).
    /// * `sidechain` — Sidechain signal buffer (read only, same length).
    /// * `amount` — Demasking amount (0.0 = bypass, 1.0 = full).
    #[inline]
    pub fn process_block(&mut self, main: &mut [f32], sidechain: &[f32], amount: f32) {
        let len = main.len().min(sidechain.len());
        for i in 0..len {
            main[i] = self.process(main[i], sidechain[i], amount);
        }
    }

    /// Returns the current per-band ducking depths as `(low, mid, high)`.
    ///
    /// Values are in the range `[0.0, 1.0]`, where 0.0 means no ducking
    /// and 1.0 means maximum envelope activity. Useful for UI metering.
    #[inline]
    #[must_use]
    pub const fn ducking_depths(&self) -> (f32, f32, f32) {
        (self.env_low, self.env_mid, self.env_high)
    }

    /// True once every band envelope has decayed below `IDLE_ENVELOPE_FLOOR`, so the
    /// processor applies no audible cut and may be skipped.
    #[inline]
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.env_low < IDLE_ENVELOPE_FLOOR
            && self.env_mid < IDLE_ENVELOPE_FLOOR
            && self.env_high < IDLE_ENVELOPE_FLOOR
            && self.smooth_low < IDLE_ENVELOPE_FLOOR
            && self.smooth_mid < IDLE_ENVELOPE_FLOOR
            && self.smooth_high < IDLE_ENVELOPE_FLOOR
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate alloc;
    use alloc::vec::Vec;

    /// With amount=0, output should equal input (no ducking applied).
    #[test]
    fn test_spectral_demask_passthrough_at_zero_amount() {
        let mut demask = SpectralDemask::new();
        demask.set_sample_rate(44100.0);

        // Let filters settle
        for _ in 0..512 {
            demask.process(0.0, 0.0, 0.0);
        }

        // With amount=0, the peaking EQ gain should be 0 dB → output ≈ input
        let mut max_diff = 0.0f32;
        for i in 0..1024 {
            let input = (i as f32 * 0.1).sin() * 0.5;
            let sidechain = (i as f32 * 0.3).sin() * 0.8;
            let out = demask.process(input, sidechain, 0.0);
            max_diff = max_diff.max((out - input).abs());
        }
        assert!(
            max_diff < 0.01,
            "At amount=0 output should match input, max_diff={max_diff}"
        );
    }

    /// With sidechain activity and amount>0, the output should be attenuated.
    #[test]
    fn test_spectral_demask_ducks_with_sidechain() {
        let mut demask = SpectralDemask::new();
        demask.set_sample_rate(44100.0);

        // Warm up the envelope followers with a loud sidechain
        for _ in 0..2048 {
            demask.process(0.5, 0.9, 1.0);
        }

        // Now measure steady-state: output energy should be lower than input
        let mut input_energy = 0.0f32;
        let mut output_energy = 0.0f32;
        for i in 0..1024 {
            let input = (i as f32 * 0.05).sin() * 0.5;
            let sidechain = 0.9; // Constant loud sidechain
            let out = demask.process(input, sidechain, 1.0);
            input_energy += input * input;
            output_energy += out * out;
        }

        assert!(
            output_energy < input_energy,
            "Output should be ducked: input_energy={input_energy}, output_energy={output_energy}"
        );
    }

    /// Reset should zero all envelope states.
    #[test]
    fn test_spectral_demask_reset() {
        let mut demask = SpectralDemask::new();
        demask.set_sample_rate(44100.0);

        // Build up envelope
        for _ in 0..1024 {
            demask.process(0.5, 0.8, 1.0);
        }
        assert!(demask.env_low > 0.0 || demask.env_mid > 0.0 || demask.env_high > 0.0);

        demask.reset();
        assert_eq!(demask.env_low, 0.0);
        assert_eq!(demask.env_mid, 0.0);
        assert_eq!(demask.env_high, 0.0);
    }

    /// Output should always be finite.
    #[test]
    fn test_spectral_demask_finite_output() {
        let mut demask = SpectralDemask::new();
        demask.set_sample_rate(44100.0);

        for i in 0..4096 {
            let input = (i as f32 * 0.1).sin();
            let sidechain = (i as f32 * 0.2).cos();
            let out = demask.process(input, sidechain, 0.5);
            assert!(out.is_finite(), "Output must be finite at sample {i}");
        }
    }

    #[test]
    fn test_process_block_matches_per_sample() {
        let mut demask_block = SpectralDemask::new();
        demask_block.set_sample_rate(44100.0);
        let mut demask_sample = SpectralDemask::new();
        demask_sample.set_sample_rate(44100.0);

        let sidechain: Vec<f32> = (0..256).map(|i| (i as f32 * 0.1).sin()).collect();
        let mut main_block: Vec<f32> = (0..256).map(|i| (i as f32 * 0.05).cos()).collect();
        let main_copy = main_block.clone();

        demask_block.process_block(&mut main_block, &sidechain, 0.7);

        for (i, &sample) in main_copy.iter().enumerate() {
            let expected = demask_sample.process(sample, sidechain[i], 0.7);
            assert!(
                (main_block[i] - expected).abs() < 1e-6,
                "Block and per-sample disagree at {i}: block={}, sample={expected}",
                main_block[i]
            );
        }
    }

    #[test]
    fn test_is_idle_after_sidechain_decays() {
        let mut demask = SpectralDemask::new();
        demask.set_sample_rate(44100.0);
        assert!(demask.is_idle());
        for _ in 0..2048 {
            demask.process(0.5, 0.9, 1.0);
        }
        assert!(!demask.is_idle());
        for _ in 0..44_100 {
            demask.process(0.5, 0.0, 1.0);
        }
        assert!(
            demask.is_idle(),
            "envelopes must decay to idle without sidechain"
        );
    }

    #[test]
    fn test_ducking_depths_start_at_zero() {
        let demask = SpectralDemask::new();
        let (low, mid, high) = demask.ducking_depths();
        assert_eq!(low, 0.0);
        assert_eq!(mid, 0.0);
        assert_eq!(high, 0.0);
    }

    #[test]
    fn test_ducking_depths_increase_with_sidechain() {
        let mut demask = SpectralDemask::new();
        demask.set_sample_rate(44100.0);

        // Warm up with loud sidechain
        for _ in 0..2048 {
            demask.process(0.5, 0.9, 1.0);
        }

        let (low, mid, high) = demask.ducking_depths();
        // At least one band should have some envelope activity
        assert!(
            low > 0.0 || mid > 0.0 || high > 0.0,
            "At least one band should show ducking after sidechain: ({low}, {mid}, {high})"
        );
    }
}
