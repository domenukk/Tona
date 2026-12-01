//! Calibrated magnetic-tape saturation, hysteresis, HF self-erasure, and playback head bump.
//!
//! All state structs are fixed-size, `Copy`, zero-allocation, `no_std`-compatible, and
//! sample-rate-invariant across standard (`44.1 / 48 kHz`) and high (`96 / 192 kHz`) rates.

/// Maximum canonical user drive setting before smooth asymptotic extension.
pub const MAX_CANONICAL_DRIVE: f32 = 10.0;
/// Linear slope of the continuous $C^1$ drive gain mapping ($g'(0) = 0.65$).
const DRIVE_LINEAR_SLOPE: f32 = 0.65;
/// Quadratic curvature of the continuous $C^1$ drive gain mapping.
const DRIVE_QUAD_SLOPE: f32 = 0.145;
/// Drive gain reached at `raw_drive == MAX_CANONICAL_DRIVE` ($1 + 6.5 + 14.5 = 22.0$).
const DRIVE_AT_MAX_CANONICAL: f32 = 22.0;
/// Slope $g'(10) = 0.65 + 2 \cdot 0.145 \cdot 10 = 3.55$ for $C^1$-continuous ceiling extension.
const DRIVE_SLOPE_AT_MAX: f32 = 3.55;
/// Asymptotic headroom above `DRIVE_AT_MAX_CANONICAL` for out-of-range test inputs.
const DRIVE_OVERFLOW_SPAN: f32 = 10.0;

/// Overall peak-safety ceiling factor keeping `0 dBFS` peaks strictly `< 1.0` across all drives.
const MAKEUP_HEADROOM_SCALE: f32 = 0.90;
/// Power-law auto-gain exponent calibrated around `-18 dBFS` (`RMS = 0.125`) program audio.
const MAKEUP_POWER_ALPHA: f32 = 0.78;
/// Blend weight of the power-law compensation branch.
const MAKEUP_POWER_WEIGHT: f32 = 0.72;
/// Blend weight of the nominal-level inverse-`tanh` compression reference branch.
const MAKEUP_NOMINAL_WEIGHT: f32 = 0.28;
/// Nominal reference amplitude (`~ -16 dBFS` peak / `-18 dBFS` sine neighbourhood).
const MAKEUP_NOMINAL_AMP: f32 = 0.16;
/// Minimum clamped denominator in nominal makeup computation.
const MIN_MAKEUP_DENOM: f32 = 1.0e-4;

/// Maximum safe pre-saturation magnitude (beyond `±32`, `tanh` is saturated to `f32` precision).
const MAX_SAT_DRIVE_INPUT: f32 = 32.0;
/// Even-harmonic bias asymmetry coefficient modelling tape head/bias transfer warmth.
const ASYM_EVEN_COEFF: f32 = 0.20;
/// Coercive magnetic hysteresis feedback gain (`|HYST_FEEDBACK| << 1` ensures instant decay on silence).
const HYST_FEEDBACK: f32 = 0.11;
/// Hysteresis remanence blend weight combined with the instantaneous anhysteretic curve.
const HYST_LAG_MIX: f32 = 0.15;
/// Domain-wall relaxation cutoff frequency (Hz) for the 1-state hysteresis memory.
const HYST_RELAX_CUTOFF_HZ: f32 = 11_000.0;
/// Crossover cutoff frequency (Hz) above which dynamic magnetic HF self-erasure acts.
const ERASURE_SPLIT_CUTOFF_HZ: f32 = 3_200.0;
/// Flux threshold (`drive_gain * |x|`) below which quiet HF air passes without erasure.
const ERASURE_FLUX_ONSET: f32 = 0.35;
/// Soft-knee flux constant controlling smooth onset of HF self-erasure.
const ERASURE_FLUX_KNEE: f32 = 2.2;
/// Maximum pre-saturation HF self-erasure depth on extreme hot HF transients.
const ERASURE_PRE_MAX_DEPTH: f32 = 0.55;
/// Maximum post-saturation recorded-magnetization HF demagnetization depth.
const ERASURE_POST_MAX_DEPTH: f32 = 0.48;
/// Attack time constant (seconds) of the magnetic flux self-erasure detector.
const ERASURE_ATTACK_SECONDS: f32 = 0.000_04;
/// Release time constant (seconds) of the magnetic flux self-erasure detector.
const ERASURE_RELEASE_SECONDS: f32 = 0.000_80;
/// Minimum clamped 1-pole filter coefficient for numerical safety at extreme sample rates.
const MIN_FILTER_ALPHA: f32 = 0.000_5;

/// Playback-head contour ("head bump") resonant center frequency in Hz (classic 15 ips contour).
pub const HEAD_BUMP_FREQ_HZ: f32 = 72.0;
/// Maximum low-frequency resonant bell boost in dB at `head_bump == 1.0`.
pub const HEAD_BUMP_MAX_DB: f32 = 3.5;
/// Quality factor of the playback-head resonant contour.
const HEAD_BUMP_Q: f32 = 1.35;
/// Maximum normalized cutoff fraction of `sample_rate` guarding `tan(pi * fc / fs)`.
const HEAD_BUMP_MAX_SR_RATIO: f32 = 0.42;
/// Decibel-to-bell-amplitude divisor (`A = 10^(dB / 40)`).
const DB_TO_SVF_AMP_DIVISOR: f32 = 40.0;
/// Threshold below which `head_bump` executes an exact `0`-ULP bit-transparent bypass.
pub const HEAD_BUMP_BYPASS_EPSILON: f32 = 1.0e-6;
/// State update gain factor in the trapezoidal TPT SVF integrator.
const SVF_TRAP_SCALE: f32 = 2.0;

/// Maps user `drive` (`[0.0, 10.0]`) to a smooth, continuous, strictly monotonically
/// non-decreasing $C^1$ pre-saturation gain (`map_drive_gain(0.0) == 1.0`).
#[inline]
#[must_use]
pub fn map_drive_gain(raw_drive: f32) -> f32 {
    if !raw_drive.is_finite() || raw_drive <= 0.0 {
        return 1.0;
    }
    if raw_drive <= MAX_CANONICAL_DRIVE {
        1.0 + raw_drive * (DRIVE_LINEAR_SLOPE + DRIVE_QUAD_SLOPE * raw_drive)
    } else {
        let excess = raw_drive - MAX_CANONICAL_DRIVE;
        let norm = excess * (DRIVE_SLOPE_AT_MAX / DRIVE_OVERFLOW_SPAN);
        DRIVE_AT_MAX_CANONICAL + DRIVE_OVERFLOW_SPAN * crate::fast_math::fast_tanh(norm)
    }
}

/// Computes `-18 dBFS`-calibrated auto-gain while keeping `0 dBFS` peaks below `1.0`
/// using pure-`f32` `exp2_exact_f32` / `ln_exact_f32` (zero `libm::powf` calls).
#[inline]
#[must_use]
pub fn compute_drive_makeup(drive_gain: f32) -> f32 {
    let g = if drive_gain.is_finite() {
        drive_gain.max(1.0)
    } else {
        1.0
    };
    let power_comp = crate::fast_math::exp2_exact_f32(
        -MAKEUP_POWER_ALPHA * core::f32::consts::LOG2_E * crate::fast_math::ln_exact_f32(g),
    );
    let sat_nom = crate::fast_math::fast_tanh(g * MAKEUP_NOMINAL_AMP).max(MIN_MAKEUP_DENOM);
    let nom_comp = MAKEUP_NOMINAL_AMP / sat_nom;
    MAKEUP_HEADROOM_SCALE * (MAKEUP_POWER_WEIGHT * power_comp + MAKEUP_NOMINAL_WEIGHT * nom_comp)
}

/// Sample-rate-invariant coefficients for [`TapeMagneticState`].
#[derive(Debug, Clone, Copy)]
pub struct TapeMagneticCoeffs {
    erasure_lp_alpha: f32,
    hyst_relax_alpha: f32,
    flux_attack_alpha: f32,
    flux_release_alpha: f32,
}

impl TapeMagneticCoeffs {
    /// Precomputes block-rate magnetic hysteresis and HF self-erasure coefficients for `sample_rate`.
    #[inline]
    #[must_use]
    pub fn for_sample_rate(sample_rate: f32) -> Self {
        let sr = if sample_rate.is_finite() {
            sample_rate.max(1.0)
        } else {
            1.0
        };
        let inv_sr = 1.0 / sr;
        let erasure_lp_alpha = (1.0
            - libm::expf(-core::f32::consts::TAU * ERASURE_SPLIT_CUTOFF_HZ * inv_sr))
        .clamp(MIN_FILTER_ALPHA, 1.0);
        let hyst_relax_alpha = (1.0
            - libm::expf(-core::f32::consts::TAU * HYST_RELAX_CUTOFF_HZ * inv_sr))
        .clamp(MIN_FILTER_ALPHA, 1.0);
        let flux_attack_alpha =
            (1.0 - libm::expf(-inv_sr / ERASURE_ATTACK_SECONDS)).clamp(MIN_FILTER_ALPHA, 1.0);
        let flux_release_alpha =
            (1.0 - libm::expf(-inv_sr / ERASURE_RELEASE_SECONDS)).clamp(MIN_FILTER_ALPHA, 1.0);
        Self {
            erasure_lp_alpha,
            hyst_relax_alpha,
            flux_attack_alpha,
            flux_release_alpha,
        }
    }
}

/// Per-channel zero-allocation magnetic hysteresis and level-dependent HF self-erasure state.
#[derive(Debug, Clone, Copy, Default)]
pub struct TapeMagneticState {
    /// Pre-saturation `< 3.2 kHz` body tracker isolating HF flux for gap self-erasure.
    pub pre_erasure_lp: f32,
    /// Single-state magnetic remanence / coercive hysteresis memory (`[-1.0, 1.0]`).
    pub hyst_mem: f32,
    /// Post-saturation `< 3.2 kHz` magnetization tracker for hot-HF self-demagnetization.
    pub post_erasure_lp: f32,
    /// Fast-attack, short-release envelope of excess recording flux (`drive_gain * |x|`).
    pub flux_env: f32,
}

impl TapeMagneticState {
    /// Clears all magnetic hysteresis and HF self-erasure state to exact zero.
    #[inline]
    pub const fn reset(&mut self) {
        self.pre_erasure_lp = 0.0;
        self.hyst_mem = 0.0;
        self.post_erasure_lp = 0.0;
        self.flux_env = 0.0;
    }

    /// Sanitizes internal state if any non-finite value ever entered the channel.
    #[inline]
    pub const fn sanitize(&mut self) {
        if !self.pre_erasure_lp.is_finite() {
            self.pre_erasure_lp = 0.0;
        }
        if !self.hyst_mem.is_finite() {
            self.hyst_mem = 0.0;
        }
        if !self.post_erasure_lp.is_finite() {
            self.post_erasure_lp = 0.0;
        }
        if !self.flux_env.is_finite() || self.flux_env < 0.0 {
            self.flux_env = 0.0;
        }
    }

    /// Processes a single drive-scaled sample `u = drive_gain * x` through dynamic HF
    /// self-erasure and 1-state coercive magnetic hysteresis saturation.
    #[inline(always)]
    pub fn process_sample(&mut self, driven_input: f32, coeffs: TapeMagneticCoeffs) -> f32 {
        let u = if driven_input.is_finite() {
            driven_input.clamp(-MAX_SAT_DRIVE_INPUT, MAX_SAT_DRIVE_INPUT)
        } else {
            0.0
        };

        // Isolate short-wavelength HF recording flux (> 3.2 kHz) for gap/wavelength self-erasure
        // so loud low-frequency sub/kick energy never falsely ducks quiet high-frequency air.
        self.pre_erasure_lp += coeffs.erasure_lp_alpha * (u - self.pre_erasure_lp);
        let u_hf = u - self.pre_erasure_lp;
        let flux_excess = (u_hf.abs() - ERASURE_FLUX_ONSET).max(0.0);
        let env_alpha = if flux_excess > self.flux_env {
            coeffs.flux_attack_alpha
        } else {
            coeffs.flux_release_alpha
        };
        self.flux_env += env_alpha * (flux_excess - self.flux_env);
        let erasure_norm = self.flux_env / (ERASURE_FLUX_KNEE + self.flux_env);

        // Pre-saturation HF gap loss rounds hot `> 3 kHz` edges before non-linear clipping.
        let u_erased = u - (ERASURE_PRE_MAX_DEPTH * erasure_norm) * u_hf;

        // Single-state magnetic hysteresis + even/odd anhysteretic saturation.
        let h_eff = u_erased + HYST_FEEDBACK * self.hyst_mem;
        let h_sq = h_eff * h_eff;
        let h_asym = h_eff + ASYM_EVEN_COEFF * (h_sq / (1.0 + h_sq));
        let m_anhyst = crate::fast_math::fast_tanh(h_asym);
        let next_mem = self.hyst_mem + coeffs.hyst_relax_alpha * (m_anhyst - self.hyst_mem);
        self.hyst_mem = if next_mem.is_finite() { next_mem } else { 0.0 };
        let mag = (1.0 - HYST_LAG_MIX) * m_anhyst + HYST_LAG_MIX * self.hyst_mem;

        // Post-saturation self-demagnetization softly rolls off hot HF recorded flux.
        self.post_erasure_lp += coeffs.erasure_lp_alpha * (mag - self.post_erasure_lp);
        let out = mag - (ERASURE_POST_MAX_DEPTH * erasure_norm) * (mag - self.post_erasure_lp);
        if out.is_finite() { out } else { 0.0 }
    }
}

/// Sample-rate-invariant trapezoidal TPT SVF coefficients for the `72 Hz` playback head bump.
#[derive(Debug, Clone, Copy)]
pub struct HeadBumpCoeffs {
    a1: f32,
    a2: f32,
    a3: f32,
    m1: f32,
    active: bool,
}

impl HeadBumpCoeffs {
    /// Computes bell coefficients for normalized `amount` (`0.0..=1.0`, up to `+3.5 dB` at `72 Hz`).
    #[inline]
    #[must_use]
    pub fn from_amount(amount: f32, sample_rate: f32) -> Self {
        let clamped = if amount.is_finite() {
            amount.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if clamped <= HEAD_BUMP_BYPASS_EPSILON {
            return Self {
                a1: 0.0,
                a2: 0.0,
                a3: 0.0,
                m1: 0.0,
                active: false,
            };
        }
        let sr = if sample_rate.is_finite() {
            sample_rate.max(1.0)
        } else {
            1.0
        };
        let fc = HEAD_BUMP_FREQ_HZ.min(sr * HEAD_BUMP_MAX_SR_RATIO);
        let gain_db = clamped * HEAD_BUMP_MAX_DB;
        let amp = libm::powf(10.0, gain_db / DB_TO_SVF_AMP_DIVISOR);
        let g = crate::fast_math::tan_svf_f32(core::f32::consts::PI * fc / sr);
        let k = 1.0 / (HEAD_BUMP_Q * amp);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let m1 = k * (amp * amp - 1.0);
        Self {
            a1,
            a2,
            a3,
            m1,
            active: true,
        }
    }

    /// Returns `true` when the head-bump bell gain is non-zero.
    #[inline]
    #[must_use]
    pub const fn is_active(self) -> bool {
        self.active
    }
}

/// Per-channel zero-allocation trapezoidal TPT SVF state for the `72 Hz` playback head bump.
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadBumpState {
    /// First trapezoidal integrator state.
    pub ic1eq: f32,
    /// Second trapezoidal integrator state.
    pub ic2eq: f32,
}

impl HeadBumpState {
    /// Clears both integrator states to exact zero.
    #[inline]
    pub const fn reset(&mut self) {
        self.ic1eq = 0.0;
        self.ic2eq = 0.0;
    }

    /// Sanitizes integrator states if non-finite values occur.
    #[inline]
    pub const fn sanitize(&mut self) {
        if !self.ic1eq.is_finite() {
            self.ic1eq = 0.0;
        }
        if !self.ic2eq.is_finite() {
            self.ic2eq = 0.0;
        }
    }

    /// Processes a single sample; exact `0`-ULP bit-transparent bypass when `!coeffs.is_active()`.
    #[inline(always)]
    pub fn process_sample(&mut self, input: f32, coeffs: HeadBumpCoeffs) -> f32 {
        if !coeffs.active {
            return input;
        }
        let x = if input.is_finite() { input } else { 0.0 };
        let v3 = x - self.ic2eq;
        let v1 = coeffs.a1 * self.ic1eq + coeffs.a2 * v3;
        let v2 = self.ic2eq + coeffs.a2 * self.ic1eq + coeffs.a3 * v3;
        let next_ic1 = SVF_TRAP_SCALE * v1 - self.ic1eq;
        let next_ic2 = SVF_TRAP_SCALE * v2 - self.ic2eq;
        self.ic1eq = if next_ic1.is_finite() { next_ic1 } else { 0.0 };
        self.ic2eq = if next_ic2.is_finite() { next_ic2 } else { 0.0 };
        let out = x + coeffs.m1 * v1;
        if out.is_finite() { out } else { x }
    }
}
