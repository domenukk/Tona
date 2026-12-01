//! Bucket-brigade `Ensemble`, `Dimension`, and BBD `warmth` DSP stages for [`super::ChorusNode`].

use super::{DEFAULT_STEREO_CHANNELS, read_cubic_hermite};

/// Maximum channel count carrying dedicated zero-allocation BBD warmth filter state.
pub const MAX_CHORUS_CHANNELS: usize = 16;
/// Number of 120°-spaced bucket-brigade delay phases in [`ChorusMode::Ensemble`].
pub const NUM_ENSEMBLE_PHASES: usize = 3;
/// Exact 3-phase cycle offsets (`0°`, `120°`, `240°`) cancelling net pitch lurch.
const ENSEMBLE_PHASE_OFFSETS: [f32; NUM_ENSEMBLE_PHASES] = [0.0, 1.0 / 3.0, 2.0 / 3.0];
/// Base delay (seconds) of the 3-phase string-ensemble BBD network (`7.5 ms`).
pub const ENSEMBLE_BASE_DELAY_SECONDS: f32 = 0.007_5;
/// Slow chorus LFO modulation excursion (seconds) at `depth == 1.0` (`2.4 ms`).
pub const ENSEMBLE_SLOW_MOD_SECONDS: f32 = 0.002_4;
/// Fast vibrato LFO modulation excursion (seconds) at `depth == 1.0` (`0.62 ms`).
pub const ENSEMBLE_FAST_MOD_SECONDS: f32 = 0.000_62;
/// Three-phase BBD string-ensemble fast-vibrato-to-slow-chorus LFO frequency ratio (`~5.8:1`).
pub const ENSEMBLE_FAST_LFO_RATIO: f32 = 5.8;
/// Lower clamp (Hz) on `rate` when deriving the fast ensemble vibrato LFO.
const ENSEMBLE_FAST_RATE_MIN_BASE_HZ: f32 = 0.4;
/// Upper clamp (Hz) on `rate` when deriving the fast ensemble vibrato LFO.
const ENSEMBLE_FAST_RATE_MAX_BASE_HZ: f32 = 1.4;
/// Minimum non-zero LFO rate (Hz) enabling the fast ensemble vibrato oscillator.
const ENSEMBLE_ACTIVE_RATE_EPSILON: f32 = 1.0e-5;
/// Primary same-side ensemble tap weight (`w0^2 + w1^2 + w2^2 == 1.0` equal-power calibrated).
const ENSEMBLE_TAP_PRIMARY: f32 = 0.775_6;
/// Coherent 120° center-anchor ensemble tap weight preserving rich mono fold-down.
const ENSEMBLE_TAP_CENTER: f32 = 0.624_8;
/// Cross-channel 240° ensemble tap weight balancing wide stereo spread (`S/M >= 0.35`)
/// with positive correlation (`>= +0.25`) and low mono fold loss (`< 2.0 dB`).
const ENSEMBLE_TAP_CROSS: f32 = 0.089_6;
/// Equal-power 3-tap sum normalization (`1 / sqrt(3)`) for mono/multichannel ensemble paths.
const INV_SQRT_THREE: f32 = 0.577_350_26;
/// Midpoint scale factor (`0.5`).
const HALF: f32 = 0.5;

/// Base delay (seconds) of the cross-coupled dual-BBD spatial chorus (`6.4 ms`).
pub const DIMENSION_BASE_DELAY_SECONDS: f32 = 0.006_4;
/// Subtle right-channel BBD calibration offset (seconds) for natural spatial depth (`0.45 ms`).
pub const DIMENSION_STEREO_OFFSET_SECONDS: f32 = 0.000_45;
/// Triangle-LFO modulation excursion (seconds) at `depth == 1.0` (`1.85 ms`).
pub const DIMENSION_MOD_DEPTH_SECONDS: f32 = 0.001_85;
/// Slow triangle-LFO rate multiplier (`0.28 * rate`) for motionless, non-warbly spatial widening.
pub const DIMENSION_RATE_RATIO: f32 = 0.28;
/// Cutoff frequency (Hz) of the cross-coupled BBD opposite-channel phase-relief high-pass filter.
const DIMENSION_CROSS_HP_HZ: f32 = 175.0;
/// Primary BBD tap weight in `Dimension` mode (`p^2 + (q - r)^2 == 1.0` above `175 Hz`).
const DIMENSION_PRIMARY_GAIN: f32 = 0.933;
/// Coherent cross-channel BBD weight preserving bass solidity and `corr >= +0.50` mono fold-down.
const DIMENSION_COHERENT_GAIN: f32 = 0.500;
/// High-passed opposite-channel phase-relief subtraction weight widening upper stereo image.
const DIMENSION_RELIEF_GAIN: f32 = 0.140;
/// Quarter-cycle offset aligning bipolar triangle LFO to `0.0` at phase `0.0`.
const TRIANGLE_ZERO_CROSS_OFFSET: f32 = 0.25;
/// Slope constant (`4.0`) of unit-period bipolar triangle wave.
const TRIANGLE_SLOPE: f32 = 4.0;

/// BBD wet-path low-pass cutoff (Hz) at `warmth == 0.0`.
pub const WARMTH_MAX_CUTOFF_HZ: f32 = 20_000.0;
/// BBD wet-path low-pass cutoff (Hz) at `warmth == 1.0`.
pub const WARMTH_MIN_CUTOFF_HZ: f32 = 7_500.0;
/// Natural logarithm `ln(WARMTH_MIN_CUTOFF_HZ / WARMTH_MAX_CUTOFF_HZ)` for exponential sweep.
const WARMTH_LOG_FREQ_RATIO: f32 = -0.980_829_24;
/// Threshold below which `warmth == 0.0` executes a `0`-ULP bit-transparent wet pass.
const WARMTH_BYPASS_EPSILON: f32 = 1.0e-5;
/// Smooth crossfade knee (`0.0..=0.04`) from dry wet-tap into the `20 kHz` 1-pole BBD low-pass.
const WARMTH_ENGAGE_KNEE: f32 = 0.04;
/// Minimum clamped 1-pole BBD low-pass alpha.
const MIN_WARMTH_ALPHA: f32 = 0.001;
/// Maximum normalized cutoff fraction of `sample_rate` for the 1-pole BBD low-pass.
const MAX_WARMTH_NYQUIST_RATIO: f32 = 0.49;
/// Minimum clamped pole for the Dimension high-pass filter.
const MIN_HP_POLE: f32 = 0.5;
/// Maximum clamped pole for the Dimension high-pass filter.
const MAX_HP_POLE: f32 = 0.999_5;

/// Stereo modulation topology selector for [`super::ChorusNode`].
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    serde::Serialize,
    serde::Deserialize,
    audio_engine_macros::ParamEnum,
)]
pub enum ChorusMode {
    /// Classic dual-tap stereo modulated chorus (`#classic`).
    #[default]
    #[param_enum(tag = "classic", aliases = ["normal", "stereo"])]
    Classic = 0,
    /// Three-phase (`0°`/`120°`/`240°`) dual-LFO bucket-brigade string ensemble (`#ensemble`).
    #[param_enum(tag = "ensemble", aliases = ["bbd", "string", "tri_phase"])]
    Ensemble = 1,
    /// Cross-coupled dual-BBD triangle-LFO spatial chorus (`#dimension`).
    #[param_enum(tag = "dimension", aliases = ["spatial", "cross", "wide"])]
    Dimension = 2,
}

impl From<f32> for ChorusMode {
    #[inline]
    fn from(value: f32) -> Self {
        <Self as crate::graph::ParamEnum>::from_param(value)
    }
}

/// Evaluates a zero-centered bipolar triangle LFO (`[-1.0, 1.0]`) for normalized phase `p` (`[0, 1)`).
#[inline(always)]
#[must_use]
pub fn triangle_lfo_norm(norm_phase: f32) -> f32 {
    let shifted = norm_phase + TRIANGLE_ZERO_CROSS_OFFSET;
    let wrapped = shifted - crate::fast_math::floor_f32(shifted);
    1.0 - TRIANGLE_SLOPE * (wrapped - HALF).abs()
}

/// Computes the 3-phase BBD string-ensemble fast vibrato LFO rate (Hz) from the base `rate_hz`.
#[inline(always)]
#[must_use]
pub fn ensemble_fast_rate_hz(rate_hz: f32) -> f32 {
    if !rate_hz.is_finite() || rate_hz <= ENSEMBLE_ACTIVE_RATE_EPSILON {
        0.0
    } else {
        ENSEMBLE_FAST_LFO_RATIO
            * rate_hz.clamp(
                ENSEMBLE_FAST_RATE_MIN_BASE_HZ,
                ENSEMBLE_FAST_RATE_MAX_BASE_HZ,
            )
    }
}

/// Computes the sample-rate-invariant 1-pole BBD low-pass cutoff (Hz) for `warmth` in `[0, 1]`.
#[inline]
#[must_use]
pub fn bbd_warmth_cutoff_hz(warmth: f32) -> f32 {
    let w = if warmth.is_finite() {
        warmth.clamp(0.0, 1.0)
    } else {
        0.0
    };
    WARMTH_MAX_CUTOFF_HZ * libm::expf(WARMTH_LOG_FREQ_RATIO * w)
}

/// Equal-power dry/wet gain pair `(dry_gain, wet_gain)` preserving perceived loudness and stereo width.
#[inline(always)]
#[must_use]
pub fn equal_power_mix_gains(mix: f32) -> (f32, f32) {
    let m = mix.clamp(0.0, 1.0);
    if m <= 0.0 {
        (1.0, 0.0)
    } else if m >= 1.0 {
        (0.0, 1.0)
    } else {
        let angle = m * core::f32::consts::FRAC_PI_2;
        let (s, c) = crate::fast_math::sincos_exact_f32(angle);
        (c, s)
    }
}

/// Precomputed 1-pole BBD warmth coefficient + smooth zero-bypass blend weight.
#[derive(Debug, Clone, Copy)]
pub struct BbdWarmthCoeffs {
    alpha: f32,
    blend: f32,
}

impl BbdWarmthCoeffs {
    /// Computes sample-rate-invariant BBD low-pass coefficients for `warmth` (`0.0..=1.0`).
    #[inline]
    #[must_use]
    pub fn from_warmth(warmth: f32, sample_rate: f32) -> Self {
        let w = if warmth.is_finite() {
            warmth.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if w <= WARMTH_BYPASS_EPSILON {
            return Self {
                alpha: 1.0,
                blend: 0.0,
            };
        }
        let sr = sample_rate.max(1.0);
        let cutoff_hz = bbd_warmth_cutoff_hz(w).min(sr * MAX_WARMTH_NYQUIST_RATIO);
        let alpha = (1.0 - libm::expf(-core::f32::consts::TAU * cutoff_hz / sr))
            .clamp(MIN_WARMTH_ALPHA, 1.0);
        let blend = (w / WARMTH_ENGAGE_KNEE).min(1.0);
        Self { alpha, blend }
    }

    /// Filters a single wet sample and updates `state`; exact passthrough when `blend == 0.0`.
    #[inline(always)]
    pub fn apply(self, wet: f32, state: &mut f32) -> f32 {
        let prev = if state.is_finite() { *state } else { 0.0 };
        if self.blend <= 0.0 {
            *state = if wet.is_finite() { wet } else { 0.0 };
            return wet;
        }
        let lp = prev + self.alpha * (wet - prev);
        let clean_lp = if lp.is_finite() { lp } else { 0.0 };
        *state = clean_lp;
        if self.blend >= 1.0 {
            clean_lp
        } else {
            wet + self.blend * (clean_lp - wet)
        }
    }
}

/// Zero-allocation auxiliary state for `Ensemble`, `Dimension`, and BBD `warmth`.
#[derive(Debug, Clone, Copy, Default)]
pub struct BbdAuxiliaryState {
    /// Fixed-point 0.64 unit-phase accumulator of the fast ensemble vibrato oscillator (`0` `f64`).
    pub fast_phase_u64: u64,
    /// Per-channel zero-allocation 1-pole BBD low-pass filter memory (mono through 16-channel).
    pub warmth_lp: [f32; MAX_CHORUS_CHANNELS],
    /// Previous input samples of `Dimension` cross-feed high-pass filters (`[L, R]`).
    pub dim_hp_prev_in: [f32; DEFAULT_STEREO_CHANNELS],
    /// Previous output samples of `Dimension` cross-feed high-pass filters (`[L, R]`).
    pub dim_hp_prev_out: [f32; DEFAULT_STEREO_CHANNELS],
}

impl BbdAuxiliaryState {
    /// Resets all ensemble LFO, `Dimension` high-pass, and BBD warmth filter state to zero.
    #[inline]
    pub const fn reset(&mut self) {
        self.fast_phase_u64 = 0;
        self.warmth_lp = [0.0; MAX_CHORUS_CHANNELS];
        self.dim_hp_prev_in = [0.0; DEFAULT_STEREO_CHANNELS];
        self.dim_hp_prev_out = [0.0; DEFAULT_STEREO_CHANNELS];
    }

    /// Computes a single stereo wet sample pair for [`ChorusMode::Ensemble`].
    #[inline(always)]
    pub fn step_ensemble_stereo(
        &mut self,
        buffer: &[f32],
        buf_frames: usize,
        write_frame: usize,
        slow_phase: f32,
        fast_phase_inc_u64: u64,
        (base_delay, slow_mod, fast_mod): (f32, f32, f32),
    ) -> (f32, f32) {
        let fast_phase = crate::fast_math::phase_u64_to_unit_f32(self.fast_phase_u64);
        self.fast_phase_u64 = self.fast_phase_u64.wrapping_add(fast_phase_inc_u64);
        let mut delays = [base_delay; NUM_ENSEMBLE_PHASES];
        for (k, &offset) in ENSEMBLE_PHASE_OFFSETS.iter().enumerate() {
            let slow_lfo = crate::fast_math::fast_sin_norm(slow_phase + offset);
            let fast_lfo = crate::fast_math::fast_sin_norm(fast_phase + offset);
            delays[k] = (base_delay + slow_mod * slow_lfo + fast_mod * fast_lfo).max(1.0);
        }
        let tap_0 = read_cubic_hermite(
            buffer,
            buf_frames,
            DEFAULT_STEREO_CHANNELS,
            0,
            write_frame,
            delays[0],
        );
        let tap_1_l = read_cubic_hermite(
            buffer,
            buf_frames,
            DEFAULT_STEREO_CHANNELS,
            0,
            write_frame,
            delays[1],
        );
        let tap_1_r = read_cubic_hermite(
            buffer,
            buf_frames,
            DEFAULT_STEREO_CHANNELS,
            1,
            write_frame,
            delays[1],
        );
        let tap_1 = f32::midpoint(tap_1_l, tap_1_r);
        let tap_2 = read_cubic_hermite(
            buffer,
            buf_frames,
            DEFAULT_STEREO_CHANNELS,
            1,
            write_frame,
            delays[2],
        );
        let wet_l =
            ENSEMBLE_TAP_PRIMARY * tap_0 + ENSEMBLE_TAP_CENTER * tap_1 + ENSEMBLE_TAP_CROSS * tap_2;
        let wet_r =
            ENSEMBLE_TAP_CROSS * tap_0 + ENSEMBLE_TAP_CENTER * tap_1 + ENSEMBLE_TAP_PRIMARY * tap_2;
        (wet_l, wet_r)
    }

    /// Computes a single channel wet sample for [`ChorusMode::Ensemble`] on non-stereo layouts.
    #[inline(always)]
    #[must_use]
    pub fn step_ensemble_channel(
        buffer: &[f32],
        buf_frames: usize,
        channels: usize,
        ch: usize,
        write_frame: usize,
        (slow_phase, fast_phase): (f32, f32),
        (base_delay, slow_mod, fast_mod): (f32, f32, f32),
    ) -> f32 {
        let ch_rot = if (ch & 1) == 0 { 0usize } else { 2usize };
        let mut sum = 0.0_f32;
        for (k, &offset) in ENSEMBLE_PHASE_OFFSETS.iter().enumerate() {
            let slow_lfo = crate::fast_math::fast_sin_norm(slow_phase + offset);
            let fast_lfo = crate::fast_math::fast_sin_norm(fast_phase + offset);
            let delay = (base_delay + slow_mod * slow_lfo + fast_mod * fast_lfo).max(1.0);
            let tap = read_cubic_hermite(buffer, buf_frames, channels, ch, write_frame, delay);
            let weight = if channels == 1 {
                INV_SQRT_THREE
            } else {
                match (k + ch_rot) % NUM_ENSEMBLE_PHASES {
                    0 => ENSEMBLE_TAP_PRIMARY,
                    1 => ENSEMBLE_TAP_CENTER,
                    _ => ENSEMBLE_TAP_CROSS,
                }
            };
            sum += weight * tap;
        }
        sum
    }

    /// Precomputes the cross-coupled dual-BBD phase-relief 1-pole high-pass pole for `sample_rate`.
    #[inline]
    #[must_use]
    pub fn dimension_hp_pole(sample_rate: f32) -> f32 {
        let sr = sample_rate.max(1.0);
        libm::expf(-core::f32::consts::TAU * DIMENSION_CROSS_HP_HZ / sr)
            .clamp(MIN_HP_POLE, MAX_HP_POLE)
    }

    /// Computes a single stereo wet sample pair for [`ChorusMode::Dimension`].
    #[inline(always)]
    pub fn step_dimension_stereo(
        &mut self,
        buffer: &[f32],
        buf_frames: usize,
        write_frame: usize,
        dim_phase: f32,
        (base_delay, r_offset, mod_samples): (f32, f32, f32),
        hp_pole: f32,
    ) -> (f32, f32) {
        let tri = triangle_lfo_norm(dim_phase);
        let mod_offset = tri * mod_samples;
        let delay_l = (base_delay + mod_offset).max(1.0);
        let delay_r = (base_delay + r_offset - mod_offset).max(1.0);
        let bbd_l = read_cubic_hermite(
            buffer,
            buf_frames,
            DEFAULT_STEREO_CHANNELS,
            0,
            write_frame,
            delay_l,
        );
        let bbd_r = read_cubic_hermite(
            buffer,
            buf_frames,
            DEFAULT_STEREO_CHANNELS,
            1,
            write_frame,
            delay_r,
        );
        let hp_l_raw = bbd_l - self.dim_hp_prev_in[0] + hp_pole * self.dim_hp_prev_out[0];
        let hp_r_raw = bbd_r - self.dim_hp_prev_in[1] + hp_pole * self.dim_hp_prev_out[1];
        let hp_l = if hp_l_raw.is_finite() { hp_l_raw } else { 0.0 };
        let hp_r = if hp_r_raw.is_finite() { hp_r_raw } else { 0.0 };
        self.dim_hp_prev_in = [bbd_l, bbd_r];
        self.dim_hp_prev_out = [hp_l, hp_r];

        let wet_l = DIMENSION_PRIMARY_GAIN * bbd_l + DIMENSION_COHERENT_GAIN * bbd_r
            - DIMENSION_RELIEF_GAIN * hp_r;
        let wet_r = DIMENSION_PRIMARY_GAIN * bbd_r + DIMENSION_COHERENT_GAIN * bbd_l
            - DIMENSION_RELIEF_GAIN * hp_l;
        (wet_l, wet_r)
    }
}
