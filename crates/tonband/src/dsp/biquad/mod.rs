#[cfg(feature = "simd")]
use wide::f32x8;

/// Internal coefficient scalar type: `f64` on host platforms (preserving sub-mHz pole accuracy
/// at `20 Hz @ 192 kHz`) and `f32` on bare-metal MCUs (`target_os = "none"`, eliminating all
/// multi-hundred-cycle `__aeabi_d*` software float routines on Cortex-M33 `FPv5-SP-D16`).
#[cfg(not(target_os = "none"))]
type BiquadReal = f64;
#[cfg(target_os = "none")]
type BiquadReal = f32;

/// Minimum valid sample rate for filter coefficient calculation (Hz).
const MIN_SAMPLE_RATE_REAL: BiquadReal = 1.0;
/// Default fallback sample rate for `ParameterSmoothedBiquad` (Hz).
const DEFAULT_BIQUAD_SAMPLE_RATE_HZ: f32 = 44_100.0;
/// Threshold below which filter state values are flushed to zero to prevent denormals.
#[cfg(target_os = "none")]
const DENORMAL_THRESHOLD_F32: f32 = 1e-20;
/// Threshold below which `f64` filter state values are flushed to zero to prevent denormals.
#[cfg(not(target_os = "none"))]
const DENORMAL_THRESHOLD_F64: f64 = 1e-30;
/// Maximum absolute magnitude for DF2T internal delay state registers.
#[cfg(target_os = "none")]
const STATE_CLAMP_F32: f32 = 1e4;
/// Maximum absolute magnitude for `f64` DF2T internal delay state registers.
#[cfg(not(target_os = "none"))]
const STATE_CLAMP_F64: f64 = 1e4;
/// Minimum Q factor to prevent division by zero in filter calculations.
const MIN_Q_REAL: BiquadReal = 0.0001;
/// Maximum frequency as a fraction of sample rate (just below Nyquist).
const NYQUIST_RATIO_REAL: BiquadReal = 0.495;
/// Decibel divisor converting `gain_db` to RBJ amplitude `A = 10^(gain_db / 40)`.
const RBJ_DB_TO_AMP_DIVISOR: BiquadReal = 40.0;
/// Strict unit-circle pole stability margin (`1e-12` in `f64` on host for `20 Hz @ 192 kHz`;
/// `1e-6` in `f32` on bare-metal `44.1 / 48 kHz` MCUs).
#[cfg(not(target_os = "none"))]
const STABILITY_EPS_REAL: BiquadReal = 1e-12;
#[cfg(target_os = "none")]
const STABILITY_EPS_REAL: BiquadReal = 1e-6;
#[cfg(not(target_os = "none"))]
const BIQUAD_PI_REAL: BiquadReal = core::f64::consts::PI;
#[cfg(target_os = "none")]
const BIQUAD_PI_REAL: BiquadReal = core::f32::consts::PI;

#[cfg(not(target_os = "none"))]
#[inline(always)]
const fn biquad_from_f32(x: f32) -> BiquadReal {
    x as f64
}

#[cfg(target_os = "none")]
#[inline(always)]
const fn biquad_from_f32(x: f32) -> BiquadReal {
    x
}

#[cfg(not(target_os = "none"))]
#[inline(always)]
fn biquad_sincos(rad: BiquadReal) -> (BiquadReal, BiquadReal) {
    (libm::sin(rad), libm::cos(rad))
}

#[cfg(target_os = "none")]
#[inline(always)]
fn biquad_sincos(rad: BiquadReal) -> (BiquadReal, BiquadReal) {
    crate::fast_math::sincos_exact_f32(rad)
}

#[cfg(not(target_os = "none"))]
#[inline(always)]
fn biquad_pow10(exp: BiquadReal) -> BiquadReal {
    libm::pow(10.0, exp)
}

#[cfg(target_os = "none")]
#[inline(always)]
fn biquad_pow10(exp: BiquadReal) -> BiquadReal {
    libm::powf(10.0, exp)
}

#[cfg(not(target_os = "none"))]
#[inline(always)]
fn biquad_sqrt(x: BiquadReal) -> BiquadReal {
    libm::sqrt(x)
}

#[cfg(target_os = "none")]
#[inline(always)]
fn biquad_sqrt(x: BiquadReal) -> BiquadReal {
    libm::sqrtf(x)
}

/// Precomputed trigonometric and half-angle terms for RBJ biquad design.
#[derive(Clone, Copy)]
struct BiquadTrig {
    cos_w: BiquadReal,
    one_minus_cos: BiquadReal,
    one_plus_cos: BiquadReal,
    alpha: BiquadReal,
}

impl BiquadTrig {
    #[inline]
    fn compute(sample_rate: f32, frequency: f32, q: f32) -> Self {
        let sr = biquad_from_f32(sample_rate);
        let clean_sr = if sr.is_finite() && sr > 0.0 {
            sr
        } else {
            MIN_SAMPLE_RATE_REAL
        };
        let max_freq = clean_sr * NYQUIST_RATIO_REAL;
        let freq = biquad_from_f32(frequency);
        let clean_freq = if freq.is_finite() {
            freq.clamp(0.0, max_freq)
        } else {
            max_freq
        };
        let q_real = biquad_from_f32(q);
        let clean_q = if q_real.is_finite() && q_real > MIN_Q_REAL {
            q_real
        } else {
            MIN_Q_REAL
        };

        let half_omega = BIQUAD_PI_REAL * clean_freq / clean_sr;
        let (sin_half, cos_half) = biquad_sincos(half_omega);
        let one_minus_cos = 2.0 * sin_half * sin_half;
        let one_plus_cos = 2.0 * cos_half * cos_half;
        let sin_w = 2.0 * sin_half * cos_half;
        let cos_w = (cos_half - sin_half) * (cos_half + sin_half);
        let alpha = sin_w / (2.0 * clean_q);

        Self {
            cos_w,
            one_minus_cos,
            one_plus_cos,
            alpha,
        }
    }
}

/// Converts a decibel gain into RBJ amplitude `A = 10^(gain_db / 40)`.
#[inline]
fn rbj_amplitude(gain_db: f32) -> BiquadReal {
    let db = biquad_from_f32(gain_db);
    if !db.is_finite() {
        return 1.0;
    }
    let amp = biquad_pow10(db / RBJ_DB_TO_AMP_DIVISOR);
    if amp.is_finite() && amp > 0.0 {
        amp
    } else {
        1.0
    }
}

/// Normalized 2nd-order IIR biquad transfer-function coefficients (`f64` on host, `f32` on bare-metal).
#[derive(Debug, Clone, Copy)]
pub struct BiquadCoeffs {
    pub a1: BiquadReal,
    pub a2: BiquadReal,
    pub b0: BiquadReal,
    pub b1: BiquadReal,
    pub b2: BiquadReal,
}

impl Default for BiquadCoeffs {
    fn default() -> Self {
        Self {
            a1: 0.0,
            a2: 0.0,
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
        }
    }
}

impl BiquadCoeffs {
    /// Validates strict unit-circle stability and returns normalized coefficients,
    /// falling back to identity passthrough if unstable or non-finite.
    #[inline]
    fn from_normalized(
        b0: BiquadReal,
        b1: BiquadReal,
        b2: BiquadReal,
        a1: BiquadReal,
        a2: BiquadReal,
    ) -> Self {
        Self { a1, a2, b0, b1, b2 }.stability_guard()
    }

    /// Validate that the filter poles remain strictly inside the unit circle.
    #[must_use]
    pub fn stability_guard(self) -> Self {
        let finite = self.a1.is_finite()
            && self.a2.is_finite()
            && self.b0.is_finite()
            && self.b1.is_finite()
            && self.b2.is_finite();
        if !finite {
            return Self::default();
        }
        let stable = self.a2.abs() < 1.0 - STABILITY_EPS_REAL
            && self.a1.abs() < 1.0 + self.a2 - STABILITY_EPS_REAL;
        if stable { self } else { Self::default() }
    }

    /// Designs a 2nd-order RBJ low-pass filter using half-angle trigonometry.
    #[must_use]
    pub fn lowpass(sample_rate: f32, frequency: f32, q: f32) -> Self {
        let t = BiquadTrig::compute(sample_rate, frequency, q);
        let a0_inv = 1.0 / (1.0 + t.alpha);
        let b1 = t.one_minus_cos * a0_inv;
        let b0 = 0.5 * b1;
        Self::from_normalized(
            b0,
            b1,
            b0,
            -2.0 * t.cos_w * a0_inv,
            (1.0 - t.alpha) * a0_inv,
        )
    }

    /// Designs a 2nd-order RBJ high-pass filter using half-angle trigonometry.
    #[must_use]
    pub fn highpass(sample_rate: f32, frequency: f32, q: f32) -> Self {
        let t = BiquadTrig::compute(sample_rate, frequency, q);
        let a0_inv = 1.0 / (1.0 + t.alpha);
        let half_opc = 0.5 * t.one_plus_cos * a0_inv;
        Self::from_normalized(
            half_opc,
            -t.one_plus_cos * a0_inv,
            half_opc,
            -2.0 * t.cos_w * a0_inv,
            (1.0 - t.alpha) * a0_inv,
        )
    }

    /// Designs a constant-0-dB-peak RBJ band-pass filter.
    #[must_use]
    pub fn bandpass(sample_rate: f32, frequency: f32, q: f32) -> Self {
        let t = BiquadTrig::compute(sample_rate, frequency, q);
        let a0_inv = 1.0 / (1.0 + t.alpha);
        let b0 = t.alpha * a0_inv;
        Self::from_normalized(
            b0,
            0.0,
            -b0,
            -2.0 * t.cos_w * a0_inv,
            (1.0 - t.alpha) * a0_inv,
        )
    }

    /// Designs a 2nd-order RBJ band-reject (notch) filter.
    #[must_use]
    pub fn notch(sample_rate: f32, frequency: f32, q: f32) -> Self {
        let t = BiquadTrig::compute(sample_rate, frequency, q);
        let a0_inv = 1.0 / (1.0 + t.alpha);
        let b1 = -2.0 * t.cos_w * a0_inv;
        Self::from_normalized(a0_inv, b1, a0_inv, b1, (1.0 - t.alpha) * a0_inv)
    }

    /// Designs a 2nd-order unit-magnitude RBJ all-pass filter.
    #[must_use]
    pub fn allpass(sample_rate: f32, frequency: f32, q: f32) -> Self {
        let t = BiquadTrig::compute(sample_rate, frequency, q);
        let a0_inv = 1.0 / (1.0 + t.alpha);
        let b0 = (1.0 - t.alpha) * a0_inv;
        let b1 = -2.0 * t.cos_w * a0_inv;
        Self::from_normalized(b0, b1, 1.0, b1, b0)
    }

    /// Designs a 2nd-order RBJ peaking EQ filter.
    #[must_use]
    pub fn peaking(sample_rate: f32, frequency: f32, q: f32, gain_db: f32) -> Self {
        let t = BiquadTrig::compute(sample_rate, frequency, q);
        let a = rbj_amplitude(gain_db);
        let alpha_div_a = t.alpha / a;
        let alpha_mul_a = t.alpha * a;
        let a0_inv = 1.0 / (1.0 + alpha_div_a);
        let b1 = -2.0 * t.cos_w * a0_inv;
        Self::from_normalized(
            (1.0 + alpha_mul_a) * a0_inv,
            b1,
            (1.0 - alpha_mul_a) * a0_inv,
            b1,
            (1.0 - alpha_div_a) * a0_inv,
        )
    }

    /// Designs a 2nd-order RBJ low-shelf filter using cancellation-free half-angle terms.
    #[must_use]
    pub fn low_shelf(sample_rate: f32, frequency: f32, q: f32, gain_db: f32) -> Self {
        let t = BiquadTrig::compute(sample_rate, frequency, q);
        let a = rbj_amplitude(gain_db);
        let two_sqrt_a_alpha = 2.0 * biquad_sqrt(a) * t.alpha;
        let ap1_plus = 2.0 + (a - 1.0) * t.one_plus_cos;
        let ap1_minus = 2.0 + (a - 1.0) * t.one_minus_cos;
        let am1_minus = -2.0 + (a + 1.0) * t.one_minus_cos;
        let am1_plus = -2.0 + (a + 1.0) * t.one_plus_cos;

        let a0_inv = 1.0 / (ap1_plus + two_sqrt_a_alpha);
        Self::from_normalized(
            a * (ap1_minus + two_sqrt_a_alpha) * a0_inv,
            2.0 * a * am1_minus * a0_inv,
            a * (ap1_minus - two_sqrt_a_alpha) * a0_inv,
            -2.0 * am1_plus * a0_inv,
            (ap1_plus - two_sqrt_a_alpha) * a0_inv,
        )
    }

    /// Designs a 2nd-order RBJ high-shelf filter using cancellation-free half-angle terms.
    #[must_use]
    pub fn high_shelf(sample_rate: f32, frequency: f32, q: f32, gain_db: f32) -> Self {
        let t = BiquadTrig::compute(sample_rate, frequency, q);
        let a = rbj_amplitude(gain_db);
        let two_sqrt_a_alpha = 2.0 * biquad_sqrt(a) * t.alpha;
        let ap1_plus = 2.0 + (a - 1.0) * t.one_plus_cos;
        let ap1_minus = 2.0 + (a - 1.0) * t.one_minus_cos;
        let am1_minus = -2.0 + (a + 1.0) * t.one_minus_cos;
        let am1_plus = -2.0 + (a + 1.0) * t.one_plus_cos;

        let a0_inv = 1.0 / (ap1_minus + two_sqrt_a_alpha);
        Self::from_normalized(
            a * (ap1_plus + two_sqrt_a_alpha) * a0_inv,
            -2.0 * a * am1_plus * a0_inv,
            a * (ap1_plus - two_sqrt_a_alpha) * a0_inv,
            2.0 * am1_minus * a0_inv,
            (ap1_minus - two_sqrt_a_alpha) * a0_inv,
        )
    }

    /// Calculate stable biquad coefficients directly from physical filter parameters.
    #[must_use]
    pub fn from_params(
        filter_type: BiquadFilterType,
        sample_rate: f32,
        frequency: f32,
        q: f32,
        gain_db: f32,
    ) -> Self {
        match filter_type {
            BiquadFilterType::Lowpass => Self::lowpass(sample_rate, frequency, q),
            BiquadFilterType::Highpass => Self::highpass(sample_rate, frequency, q),
            BiquadFilterType::Bandpass => Self::bandpass(sample_rate, frequency, q),
            BiquadFilterType::Notch => Self::notch(sample_rate, frequency, q),
            BiquadFilterType::Allpass => Self::allpass(sample_rate, frequency, q),
            BiquadFilterType::Peaking => Self::peaking(sample_rate, frequency, q, gain_db),
            BiquadFilterType::LowShelf => Self::low_shelf(sample_rate, frequency, q, gain_db),
            BiquadFilterType::HighShelf => Self::high_shelf(sample_rate, frequency, q, gain_db),
        }
    }
}

/// Supported biquad filter modes for parameter-domain smoothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BiquadFilterType {
    #[default]
    Lowpass,
    Highpass,
    Bandpass,
    Notch,
    Allpass,
    Peaking,
    LowShelf,
    HighShelf,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Df2tBiquadState {
    #[cfg(not(target_os = "none"))]
    pub s1: f64,
    #[cfg(not(target_os = "none"))]
    pub s2: f64,
    #[cfg(target_os = "none")]
    pub s1: f32,
    #[cfg(target_os = "none")]
    pub s2: f32,
}

impl Df2tBiquadState {
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self { s1: 0.0, s2: 0.0 }
    }

    #[cfg(not(target_os = "none"))]
    #[inline]
    pub fn process(&mut self, input: f32, coeffs: &BiquadCoeffs) -> f32 {
        let x = if input.is_finite() {
            f64::from(input)
        } else {
            0.0
        };
        let y = x * coeffs.b0 + self.s1;
        let clean_y = if y.is_finite() { y } else { 0.0 };
        let s1 = x * coeffs.b1 - clean_y * coeffs.a1 + self.s2;
        let s2 = x * coeffs.b2 - clean_y * coeffs.a2;
        self.s1 = if s1.is_finite() {
            s1.clamp(-STATE_CLAMP_F64, STATE_CLAMP_F64)
        } else {
            0.0
        };
        self.s2 = if s2.is_finite() {
            s2.clamp(-STATE_CLAMP_F64, STATE_CLAMP_F64)
        } else {
            0.0
        };
        self.flush_denormals();
        let out = clean_y as f32;
        if out.is_finite() { out } else { 0.0 }
    }

    #[cfg(target_os = "none")]
    #[inline]
    pub fn process(&mut self, input: f32, coeffs: &BiquadCoeffs) -> f32 {
        let input = if input.is_finite() { input } else { 0.0 };
        let b0 = coeffs.b0;
        let b1 = coeffs.b1;
        let b2 = coeffs.b2;
        let a1 = coeffs.a1;
        let a2 = coeffs.a2;
        let out = input * b0 + self.s1;
        let out = if out.is_finite() { out } else { 0.0 };
        let s1 = input * b1 - out * a1 + self.s2;
        let s2 = input * b2 - out * a2;
        self.s1 = if s1.is_finite() {
            s1.clamp(-STATE_CLAMP_F32, STATE_CLAMP_F32)
        } else {
            0.0
        };
        self.s2 = if s2.is_finite() {
            s2.clamp(-STATE_CLAMP_F32, STATE_CLAMP_F32)
        } else {
            0.0
        };
        self.flush_denormals();
        out
    }

    /// Optimized in-place batch processing of audio buffers using local register state.
    #[cfg(not(target_os = "none"))]
    #[inline]
    pub fn process_buffer_in_place(&mut self, buffer: &mut [f32], coeffs: &BiquadCoeffs) {
        let b0 = coeffs.b0;
        let b1 = coeffs.b1;
        let b2 = coeffs.b2;
        let a1 = coeffs.a1;
        let a2 = coeffs.a2;
        let mut s1 = self.s1;
        let mut s2 = self.s2;

        for sample in buffer.iter_mut() {
            let x = if sample.is_finite() {
                f64::from(*sample)
            } else {
                0.0
            };
            let y = x * b0 + s1;
            let clean_y = if y.is_finite() { y } else { 0.0 };
            let next_s1 = x * b1 - clean_y * a1 + s2;
            let next_s2 = x * b2 - clean_y * a2;
            s1 = if next_s1.is_finite() {
                next_s1.clamp(-STATE_CLAMP_F64, STATE_CLAMP_F64)
            } else {
                0.0
            };
            s2 = if next_s2.is_finite() {
                next_s2.clamp(-STATE_CLAMP_F64, STATE_CLAMP_F64)
            } else {
                0.0
            };
            let out = clean_y as f32;
            *sample = if out.is_finite() { out } else { 0.0 };
        }

        if s1.abs() < DENORMAL_THRESHOLD_F64 {
            s1 = 0.0;
        }
        if s2.abs() < DENORMAL_THRESHOLD_F64 {
            s2 = 0.0;
        }
        self.s1 = s1;
        self.s2 = s2;
    }

    /// Optimized in-place batch processing of audio buffers using hardware single-precision state.
    #[cfg(target_os = "none")]
    #[inline]
    pub fn process_buffer_in_place(&mut self, buffer: &mut [f32], coeffs: &BiquadCoeffs) {
        let b0 = coeffs.b0;
        let b1 = coeffs.b1;
        let b2 = coeffs.b2;
        let a1 = coeffs.a1;
        let a2 = coeffs.a2;
        let mut s1 = self.s1;
        let mut s2 = self.s2;

        for sample in buffer.iter_mut() {
            let input = if sample.is_finite() { *sample } else { 0.0 };
            let out = input * b0 + s1;
            let out = if out.is_finite() { out } else { 0.0 };
            let next_s1 = input * b1 - out * a1 + s2;
            let next_s2 = input * b2 - out * a2;
            s1 = if next_s1.is_finite() {
                next_s1.clamp(-STATE_CLAMP_F32, STATE_CLAMP_F32)
            } else {
                0.0
            };
            s2 = if next_s2.is_finite() {
                next_s2.clamp(-STATE_CLAMP_F32, STATE_CLAMP_F32)
            } else {
                0.0
            };
            *sample = out;
        }

        if s1.abs() < DENORMAL_THRESHOLD_F32 {
            s1 = 0.0;
        }
        if s2.abs() < DENORMAL_THRESHOLD_F32 {
            s2 = 0.0;
        }
        self.s1 = s1;
        self.s2 = s2;
    }

    /// Flushes state values to zero if they are below the denormal threshold.
    #[cfg(not(target_os = "none"))]
    #[inline]
    pub fn flush_denormals(&mut self) {
        if self.s1.abs() < DENORMAL_THRESHOLD_F64 {
            self.s1 = 0.0;
        }
        if self.s2.abs() < DENORMAL_THRESHOLD_F64 {
            self.s2 = 0.0;
        }
    }

    /// Flushes state values to zero if they are below the denormal threshold.
    #[cfg(target_os = "none")]
    #[inline]
    pub fn flush_denormals(&mut self) {
        if self.s1.abs() < DENORMAL_THRESHOLD_F32 {
            self.s1 = 0.0;
        }
        if self.s2.abs() < DENORMAL_THRESHOLD_F32 {
            self.s2 = 0.0;
        }
    }
}

/// SIMD-accelerated 8-lane parallel biquad state for processing 8 voice or audio channels simultaneously.
#[cfg(feature = "simd")]
#[derive(Debug, Clone, Copy, Default)]
pub struct BiquadState8 {
    pub s1: f32x8,
    pub s2: f32x8,
}

#[cfg(feature = "simd")]
impl BiquadState8 {
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            s1: f32x8::ZERO,
            s2: f32x8::ZERO,
        }
    }

    #[inline]
    pub fn process(&mut self, input: f32x8, coeffs: &BiquadCoeffs) -> f32x8 {
        let b0 = f32x8::splat(coeffs.b0 as f32);
        let b1 = f32x8::splat(coeffs.b1 as f32);
        let b2 = f32x8::splat(coeffs.b2 as f32);
        let a1 = f32x8::splat(coeffs.a1 as f32);
        let a2 = f32x8::splat(coeffs.a2 as f32);

        let out = input * b0 + self.s1;
        self.s1 = input * b1 - out * a1 + self.s2;
        self.s2 = input * b2 - out * a2;
        out
    }
}

/// A biquad filter with parameter-domain smoothing to prevent IIR pole blowups.
///
/// Smooths physical parameters (frequency, Q, `gain_db`) rather than raw transfer-function
/// coefficients. Evaluates closed-form biquad equations to ensure that intermediate poles
/// never migrate outside the unit circle or produce phantom resonance bursts.
#[derive(Debug, Clone, Copy)]
pub struct ParameterSmoothedBiquad {
    pub state: Df2tBiquadState,
    pub filter_type: BiquadFilterType,
    pub sample_rate: f32,
    pub current_freq: f32,
    pub target_freq: f32,
    pub current_q: f32,
    pub target_q: f32,
    pub current_gain_db: f32,
    pub target_gain_db: f32,
    pub alpha: f32,
    pub current_coeffs: BiquadCoeffs,
}

impl ParameterSmoothedBiquad {
    #[must_use]
    pub fn new(
        filter_type: BiquadFilterType,
        sample_rate: f32,
        frequency: f32,
        q: f32,
        gain_db: f32,
        alpha: f32,
    ) -> Self {
        let initial_coeffs =
            BiquadCoeffs::from_params(filter_type, sample_rate, frequency, q, gain_db);
        Self {
            state: Df2tBiquadState::new(),
            filter_type,
            sample_rate: if sample_rate.is_finite() && sample_rate > 0.0 {
                sample_rate
            } else {
                DEFAULT_BIQUAD_SAMPLE_RATE_HZ
            },
            current_freq: frequency,
            target_freq: frequency,
            current_q: q,
            target_q: q,
            current_gain_db: gain_db,
            target_gain_db: gain_db,
            alpha: alpha.clamp(0.0001, 1.0),
            current_coeffs: initial_coeffs,
        }
    }

    #[inline]
    pub const fn set_target_frequency(&mut self, target_freq: f32) {
        self.target_freq = target_freq;
    }

    #[inline]
    pub const fn set_target_q(&mut self, target_q: f32) {
        self.target_q = target_q;
    }

    #[inline]
    pub const fn set_target_gain_db(&mut self, target_gain_db: f32) {
        self.target_gain_db = target_gain_db;
    }

    #[inline]
    pub const fn set_target_params(
        &mut self,
        target_freq: f32,
        target_q: f32,
        target_gain_db: f32,
    ) {
        self.target_freq = target_freq;
        self.target_q = target_q;
        self.target_gain_db = target_gain_db;
    }

    #[inline]
    pub const fn reset(&mut self) {
        self.state = Df2tBiquadState::new();
    }

    #[inline]
    pub fn process(&mut self, input: f32) -> f32 {
        let freq_diff = (self.target_freq - self.current_freq).abs();
        let q_diff = (self.target_q - self.current_q).abs();
        let gain_diff = (self.target_gain_db - self.current_gain_db).abs();

        if freq_diff > 1e-4 || q_diff > 1e-4 || gain_diff > 1e-4 {
            self.current_freq += (self.target_freq - self.current_freq) * self.alpha;
            self.current_q += (self.target_q - self.current_q) * self.alpha;
            self.current_gain_db += (self.target_gain_db - self.current_gain_db) * self.alpha;

            self.current_coeffs = BiquadCoeffs::from_params(
                self.filter_type,
                self.sample_rate,
                self.current_freq,
                self.current_q,
                self.current_gain_db,
            );
        }

        self.state.process(input, &self.current_coeffs)
    }

    #[inline]
    pub fn process_buffer_in_place(&mut self, buffer: &mut [f32]) {
        let freq_diff = (self.target_freq - self.current_freq).abs();
        let q_diff = (self.target_q - self.current_q).abs();
        let gain_diff = (self.target_gain_db - self.current_gain_db).abs();

        if freq_diff <= 1e-4 && q_diff <= 1e-4 && gain_diff <= 1e-4 {
            self.current_freq = self.target_freq;
            self.current_q = self.target_q;
            self.current_gain_db = self.target_gain_db;
            self.state
                .process_buffer_in_place(buffer, &self.current_coeffs);
        } else {
            for sample in buffer.iter_mut() {
                *sample = self.process(*sample);
            }
        }
    }
}

/// A biquad filter with coefficient smoothing, strictly protected against pole blowups.
#[derive(Debug, Clone, Copy)]
pub struct SmoothedBiquad {
    /// The underlying filter state.
    pub state: Df2tBiquadState,
    /// The current smoothed coefficients.
    pub current_coeffs: BiquadCoeffs,
    /// The target coefficients to smooth towards.
    pub target_coeffs: BiquadCoeffs,
    /// The smoothing factor (0.0 to 1.0).
    pub alpha: f32,
}

impl SmoothedBiquad {
    /// Creates a new smoothed biquad filter with initial coefficients and smoothing factor.
    #[inline]
    #[must_use]
    pub const fn new(initial_coeffs: BiquadCoeffs, alpha: f32) -> Self {
        Self {
            state: Df2tBiquadState::new(),
            current_coeffs: initial_coeffs,
            target_coeffs: initial_coeffs,
            alpha,
        }
    }

    /// Sets a new target for the coefficients.
    #[inline]
    pub const fn set_target(&mut self, target: BiquadCoeffs) {
        self.target_coeffs = target;
    }

    /// Processes a single sample, smoothing coefficients towards the target with strict stability guarding.
    #[inline]
    pub fn process(&mut self, input: f32) -> f32 {
        let diff = (self.current_coeffs.b0 - self.target_coeffs.b0).abs()
            + (self.current_coeffs.b1 - self.target_coeffs.b1).abs()
            + (self.current_coeffs.b2 - self.target_coeffs.b2).abs()
            + (self.current_coeffs.a1 - self.target_coeffs.a1).abs()
            + (self.current_coeffs.a2 - self.target_coeffs.a2).abs();

        if diff > 1e-6 {
            let alpha = biquad_from_f32(self.alpha);
            let inv_alpha = 1.0 - alpha;
            let next_a1 = self.current_coeffs.a1 * inv_alpha + self.target_coeffs.a1 * alpha;
            let next_a2 = self.current_coeffs.a2 * inv_alpha + self.target_coeffs.a2 * alpha;
            let next_b0 = self.current_coeffs.b0 * inv_alpha + self.target_coeffs.b0 * alpha;
            let next_b1 = self.current_coeffs.b1 * inv_alpha + self.target_coeffs.b1 * alpha;
            let next_b2 = self.current_coeffs.b2 * inv_alpha + self.target_coeffs.b2 * alpha;

            // Strict per-step stability guard on interpolated coefficients
            self.current_coeffs = BiquadCoeffs {
                a1: next_a1,
                a2: next_a2,
                b0: next_b0,
                b1: next_b1,
                b2: next_b2,
            }
            .stability_guard();
        } else {
            self.current_coeffs = self.target_coeffs;
        }

        self.state.process(input, &self.current_coeffs)
    }

    /// Batch process an audio buffer in-place.
    #[inline]
    pub fn process_buffer_in_place(&mut self, buffer: &mut [f32]) {
        let diff = (self.current_coeffs.b0 - self.target_coeffs.b0).abs()
            + (self.current_coeffs.b1 - self.target_coeffs.b1).abs()
            + (self.current_coeffs.b2 - self.target_coeffs.b2).abs()
            + (self.current_coeffs.a1 - self.target_coeffs.a1).abs()
            + (self.current_coeffs.a2 - self.target_coeffs.a2).abs();

        if diff < 1e-6 {
            self.current_coeffs = self.target_coeffs;
            self.state
                .process_buffer_in_place(buffer, &self.current_coeffs);
        } else {
            for sample in buffer.iter_mut() {
                *sample = self.process(*sample);
            }
        }
    }
}

#[cfg(test)]
mod tests;
