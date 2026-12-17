//! Real-time 4-band `wide::f32x4` SIMD cascaded RBJ speech spectral envelope & `ARKit` lip-sync
//! analyzer (`#![no_std]`, zero heap allocations).
//!
//! Backed directly by [`crate::dsp::biquad::BiquadCoeffs`] as coefficient Single Source of Truth,
//! decomposing mono speech PCM into low (`80–800 Hz`), mid (`800–2500 Hz`), high (`2500–7500 Hz`),
//! and presence (`2800 Hz`) bands in a single 4-lane SIMD DF2T cascade with asymmetric `12 ms`
//! attack / `75 ms` release RMS envelope following, 8-viseme classification, and `ARKit` mouth-shape
//! projection.

use wide::f32x4;

use crate::{dsp::biquad::BiquadCoeffs, fast_math::fast_exp};

/// Canonical speech analysis sample rate in Hz (`48 kHz`).
pub const SPEECH_ENVELOPE_SAMPLE_RATE_HZ: f32 = 48_000.0;

/// Fast envelope attack time constant in seconds (`12 ms`).
pub const SPEECH_ATTACK_TAU_SECS: f32 = 0.012;

/// Natural envelope release time constant in seconds (`75 ms`).
pub const SPEECH_RELEASE_TAU_SECS: f32 = 0.075;

const MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;
const MAX_SAMPLE_RATE_HZ: f32 = 384_000.0;
const BAND_LOW_CENTER_HZ: f32 = 240.0;
const BAND_LOW_Q: f32 = 0.85;
const BAND_MID_CENTER_HZ: f32 = 1_200.0;
const BAND_MID_Q: f32 = 0.90;
const BAND_HIGH_CENTER_HZ: f32 = 4_330.0;
const BAND_HIGH_Q: f32 = 0.88;
const BAND_PRESENCE_CENTER_HZ: f32 = 2_800.0;
const BAND_PRESENCE_Q: f32 = 0.90;
const BAND_CALIBRATION_GAINS: [f32; 4] = [3.4, 3.6, 4.2, 3.8];
const SOA_ACCUM_CHUNK: usize = 512;
const SPEECH_BIQUAD_STATE_CLAMP: f32 = 1.0e4;
const SPEECH_BIQUAD_DENORMAL_FLOOR: f32 = 1.0e-20;

#[inline]
#[must_use]
const fn sanitize_clamp(x: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    if x.is_finite() {
        x.clamp(lo, hi)
    } else {
        fallback.clamp(lo, hi)
    }
}

#[inline]
#[must_use]
fn sanitize_f32x4(x: f32x4) -> f32x4 {
    x.abs()
        .simd_lt(f32x4::splat(f32::INFINITY))
        .select(x, f32x4::ZERO)
}

#[inline]
#[must_use]
fn fast_exp_neg(x: f32) -> f32 {
    if !x.is_finite() || x <= 0.0 {
        return 1.0;
    }
    if x >= 87.0 {
        return 0.0;
    }
    fast_exp(-x).clamp(0.0, 1.0)
}

/// Canonical 8-variant real-time lip-sync viseme classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum SpeechViseme {
    /// Unvoiced silence below the speech activity floor.
    #[default]
    Silence = 0,
    /// Bilabial stop / closed-lip hum (`M`, `B`, `P`).
    Mbp = 1,
    /// Labiodental fricative / sibilant (`F`, `V`, `S`, `Z`).
    Fv = 2,
    /// Narrow rounded vowel (`Oo`).
    Oo = 3,
    /// Wide rounded vowel (`Oh`).
    Oh = 4,
    /// Open low-formant vowel (`Aa`).
    Aa = 5,
    /// Relaxed mid-front vowel (`Ih`).
    Ih = 6,
    /// Wide bright front vowel (`Ee`).
    Ee = 7,
}

/// ARKit-aligned procedural mouth weight projections derived from 3-band speech energy.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MouthShapeWeights {
    /// Primary jaw opening weight in `[0.0, 1.0]`.
    pub jaw_open: f32,
    /// Rounded vowel funnel weight (`Oo`/`Oh`) in `[0.0, 1.0]`.
    pub mouth_funnel: f32,
    /// Wide vowel stretch weight (`Ee`/`Ih`) in `[0.0, 1.0]`.
    pub mouth_stretch: f32,
    /// Bilabial / fricative closure weight (`Mbp`/`Fv`) in `[0.0, 1.0]`.
    pub mouth_press: f32,
}

/// Real-time 4-band speech spectral envelope and projected lip-sync weights.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SpeechEnvelopeSnapshot {
    /// Normalized low formant band (`80–800 Hz`) energy in `[0.0, 1.0]`.
    pub low: f32,
    /// Normalized mid formant band (`800–2500 Hz`) energy in `[0.0, 1.0]`.
    pub mid: f32,
    /// Normalized high sibilant/fricative band (`2500–7500 Hz`) energy in `[0.0, 1.0]`.
    pub high: f32,
    /// Normalized vocal presence band (`2800 Hz` center) energy in `[0.0, 1.0]`.
    pub presence: f32,
    /// Overall weighted speech energy in `[0.0, 1.0]`.
    pub energy: f32,
    /// Classified dominant [`SpeechViseme`].
    pub dominant_viseme: SpeechViseme,
    /// Derived `ARKit`-aligned mouth blendshape weights.
    pub mouth: MouthShapeWeights,
    /// `true` while speech energy exceeds the voiced silence floor.
    pub active: bool,
    /// Caller-supplied monotonic update sequence identifier.
    pub sequence: u64,
}

#[cfg(not(target_os = "none"))]
#[inline]
#[must_use]
const fn biquad_real_to_f32(x: f64) -> f32 {
    x as f32
}

#[cfg(target_os = "none")]
#[inline]
#[must_use]
const fn biquad_real_to_f32(x: f32) -> f32 {
    x
}

#[derive(Debug, Clone, Copy)]
struct SimdBiquadCoeffs4 {
    b0: f32x4,
    b1: f32x4,
    b2: f32x4,
    a1: f32x4,
    a2: f32x4,
}

impl SimdBiquadCoeffs4 {
    const fn from_biquads(coeffs: [BiquadCoeffs; 4]) -> Self {
        let [c0, c1, c2, c3] = coeffs;
        Self {
            b0: f32x4::from_array([
                biquad_real_to_f32(c0.b0),
                biquad_real_to_f32(c1.b0),
                biquad_real_to_f32(c2.b0),
                biquad_real_to_f32(c3.b0),
            ]),
            b1: f32x4::from_array([
                biquad_real_to_f32(c0.b1),
                biquad_real_to_f32(c1.b1),
                biquad_real_to_f32(c2.b1),
                biquad_real_to_f32(c3.b1),
            ]),
            b2: f32x4::from_array([
                biquad_real_to_f32(c0.b2),
                biquad_real_to_f32(c1.b2),
                biquad_real_to_f32(c2.b2),
                biquad_real_to_f32(c3.b2),
            ]),
            a1: f32x4::from_array([
                biquad_real_to_f32(c0.a1),
                biquad_real_to_f32(c1.a1),
                biquad_real_to_f32(c2.a1),
                biquad_real_to_f32(c3.a1),
            ]),
            a2: f32x4::from_array([
                biquad_real_to_f32(c0.a2),
                biquad_real_to_f32(c1.a2),
                biquad_real_to_f32(c2.a2),
                biquad_real_to_f32(c3.a2),
            ]),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct SimdBiquadState4 {
    s1: f32x4,
    s2: f32x4,
}

impl SimdBiquadState4 {
    const ZERO: Self = Self {
        s1: f32x4::ZERO,
        s2: f32x4::ZERO,
    };

    #[inline]
    fn process_4(&mut self, x: f32x4, c: &SimdBiquadCoeffs4) -> f32x4 {
        let clamp_hi = f32x4::splat(SPEECH_BIQUAD_STATE_CLAMP);
        let clamp_lo = -clamp_hi;
        let floor = f32x4::splat(SPEECH_BIQUAD_DENORMAL_FLOOR);
        let y = sanitize_f32x4(x * c.b0 + self.s1);
        let next_s1 = sanitize_f32x4(x * c.b1 - y * c.a1 + self.s2)
            .max(clamp_lo)
            .min(clamp_hi);
        let next_s2 = sanitize_f32x4(x * c.b2 - y * c.a2)
            .max(clamp_lo)
            .min(clamp_hi);
        self.s1 = next_s1.abs().simd_ge(floor).select(next_s1, f32x4::ZERO);
        self.s2 = next_s2.abs().simd_ge(floor).select(next_s2, f32x4::ZERO);
        y
    }
}

/// Zero-allocation 4-band `wide::f32x4` SIMD cascaded RBJ bandpass filterbank and asymmetric
/// attack/release RMS speech envelope follower backed by [`BiquadCoeffs`] as `SSoT`.
#[derive(Debug, Clone)]
pub struct SpeechBandAnalyzer {
    sample_rate_hz: f32,
    coeffs4: SimdBiquadCoeffs4,
    stage0: SimdBiquadState4,
    stage1: SimdBiquadState4,
    smoothed: [f32; 4],
}

impl Default for SpeechBandAnalyzer {
    fn default() -> Self {
        Self::new(SPEECH_ENVELOPE_SAMPLE_RATE_HZ)
    }
}

impl SpeechBandAnalyzer {
    /// Initializes a 4-band SIMD cascaded filterbank calibrated for `sample_rate_hz`.
    #[must_use]
    pub fn new(sample_rate_hz: f32) -> Self {
        let fs = if sample_rate_hz.is_finite() && sample_rate_hz > 0.0 {
            sample_rate_hz.clamp(MIN_SAMPLE_RATE_HZ, MAX_SAMPLE_RATE_HZ)
        } else {
            SPEECH_ENVELOPE_SAMPLE_RATE_HZ
        };
        let max_fc = fs * 0.45;
        let coeffs = [
            BiquadCoeffs::bandpass(fs, BAND_LOW_CENTER_HZ.clamp(20.0, max_fc), BAND_LOW_Q),
            BiquadCoeffs::bandpass(fs, BAND_MID_CENTER_HZ.clamp(20.0, max_fc), BAND_MID_Q),
            BiquadCoeffs::bandpass(fs, BAND_HIGH_CENTER_HZ.clamp(20.0, max_fc), BAND_HIGH_Q),
            BiquadCoeffs::bandpass(
                fs,
                BAND_PRESENCE_CENTER_HZ.clamp(20.0, max_fc),
                BAND_PRESENCE_Q,
            ),
        ];
        Self {
            sample_rate_hz: fs,
            coeffs4: SimdBiquadCoeffs4::from_biquads(coeffs),
            stage0: SimdBiquadState4::ZERO,
            stage1: SimdBiquadState4::ZERO,
            smoothed: [0.0; 4],
        }
    }

    /// Processes a contiguous block of mono PCM samples (`0` allocs) and returns the updated
    /// [`SpeechEnvelopeSnapshot`].
    #[must_use]
    pub fn analyze_block(&mut self, mono_samples: &[f32], sequence: u64) -> SpeechEnvelopeSnapshot {
        self.analyze_two_slices(mono_samples, &[], sequence)
    }

    /// Zero-allocation 4-band analysis over a split ring-buffer pair `(first, second)`, yielding
    /// results identical to [`Self::analyze_block`] on the concatenated slices.
    #[must_use]
    pub fn analyze_two_slices(
        &mut self,
        first: &[f32],
        second: &[f32],
        sequence: u64,
    ) -> SpeechEnvelopeSnapshot {
        let total_len = first.len() + second.len();
        if total_len == 0 {
            return self.build_snapshot(sequence);
        }
        let mut sq_sums = [0.0_f64; 4];
        self.accumulate_bands_slice(first, &mut sq_sums);
        if !second.is_empty() {
            self.accumulate_bands_slice(second, &mut sq_sums);
        }
        let total_len_f64 = total_len as f64;
        let inv_n = 1.0 / total_len_f64;
        let block_dt = (total_len_f64 / f64::from(self.sample_rate_hz)) as f32;
        let targets = [
            normalize_band_rms(
                libm::sqrt(sq_sums[0] * inv_n) as f32,
                BAND_CALIBRATION_GAINS[0],
            ),
            normalize_band_rms(
                libm::sqrt(sq_sums[1] * inv_n) as f32,
                BAND_CALIBRATION_GAINS[1],
            ),
            normalize_band_rms(
                libm::sqrt(sq_sums[2] * inv_n) as f32,
                BAND_CALIBRATION_GAINS[2],
            ),
            normalize_band_rms(
                libm::sqrt(sq_sums[3] * inv_n) as f32,
                BAND_CALIBRATION_GAINS[3],
            ),
        ];
        self.smooth_toward(targets, block_dt);
        self.build_snapshot(sequence)
    }

    /// Decays all spectral bands smoothly toward silence over `dt_secs` (`0` allocs).
    #[must_use]
    pub fn decay_silence(&mut self, dt_secs: f32, sequence: u64) -> SpeechEnvelopeSnapshot {
        let dt = if dt_secs.is_finite() {
            dt_secs.max(0.0)
        } else {
            0.0
        };
        self.smooth_toward([0.0; 4], dt);
        self.build_snapshot(sequence)
    }

    /// Resets filter delay states and smoothed envelopes cleanly to zero (`0` allocs).
    pub const fn reset(&mut self) {
        self.stage0 = SimdBiquadState4::ZERO;
        self.stage1 = SimdBiquadState4::ZERO;
        self.smoothed = [0.0; 4];
    }

    #[inline]
    fn accumulate_bands_slice(&mut self, slice: &[f32], sq_sums: &mut [f64; 4]) {
        let coeffs = self.coeffs4;
        let mut s0 = self.stage0;
        let mut s1 = self.stage1;
        for chunk in slice.chunks(SOA_ACCUM_CHUNK) {
            let mut acc_sq = f32x4::ZERO;
            for &raw in chunk {
                let x = f32x4::splat(sanitize_clamp(raw, 0.0, -4.0, 4.0));
                let mid = s0.process_4(x, &coeffs);
                let out = s1.process_4(mid, &coeffs);
                acc_sq += out * out;
            }
            let flush = acc_sq.to_array();
            for (dst, val) in sq_sums.iter_mut().zip(flush) {
                if val.is_finite() {
                    *dst += f64::from(val);
                }
            }
        }
        self.stage0 = s0;
        self.stage1 = s1;
    }

    #[inline]
    fn smooth_toward(&mut self, targets: [f32; 4], dt_secs: f32) {
        if dt_secs <= 0.0 {
            return;
        }
        let attack_alpha =
            (1.0 - fast_exp_neg(dt_secs * (1.0 / SPEECH_ATTACK_TAU_SECS))).clamp(0.0, 1.0);
        let release_alpha =
            (1.0 - fast_exp_neg(dt_secs * (1.0 / SPEECH_RELEASE_TAU_SECS))).clamp(0.0, 1.0);
        let alpha_delta = attack_alpha - release_alpha;
        for (cur, tgt) in self.smoothed.iter_mut().zip(targets) {
            let safe_tgt = sanitize_clamp(tgt, 0.0, 0.0, 1.0);
            let safe_cur = sanitize_clamp(*cur, 0.0, 0.0, 1.0);
            let diff = safe_tgt - safe_cur;
            let attack_mask = f32::from(u8::from(diff >= 0.0));
            let alpha = release_alpha + alpha_delta * attack_mask;
            let next = (safe_cur + diff * alpha).clamp(0.0, 1.0);
            let above_floor = f32::from(u8::from(next >= 1.0e-4));
            *cur = next * above_floor;
        }
    }

    fn build_snapshot(&self, sequence: u64) -> SpeechEnvelopeSnapshot {
        let [low, mid, high, presence] = self.smoothed;
        let energy = (0.48 * low + 0.37 * mid + 0.15 * high).clamp(0.0, 1.0);
        let dominant_viseme = classify_speech_viseme(low, mid, high);
        let mouth = project_mouth_shapes(low, mid, high);
        SpeechEnvelopeSnapshot {
            low,
            mid,
            high,
            presence,
            energy,
            dominant_viseme,
            mouth,
            active: energy >= 0.04 && dominant_viseme != SpeechViseme::Silence,
            sequence,
        }
    }
}

#[inline]
#[must_use]
fn normalize_band_rms(rms: f32, calibration_gain: f32) -> f32 {
    let x = if rms.is_finite() { rms.max(0.0) } else { 0.0 } * calibration_gain;
    (x / (1.0 + x * 0.65)).clamp(0.0, 1.0)
}

/// Classifies normalized 3-band speech energies into the canonical 8-variant [`SpeechViseme`].
#[must_use]
pub fn classify_speech_viseme(low: f32, mid: f32, high: f32) -> SpeechViseme {
    let l = sanitize_clamp(low, 0.0, 0.0, 1.0);
    let m = sanitize_clamp(mid, 0.0, 0.0, 1.0);
    let h = sanitize_clamp(high, 0.0, 0.0, 1.0);
    let total = 0.48 * l + 0.37 * m + 0.15 * h;
    if total < 0.04 {
        return SpeechViseme::Silence;
    }
    if h > 0.28 && h >= m * 0.95 && h >= l * 0.85 {
        return SpeechViseme::Fv;
    }
    if m > 0.35 && m > l * 1.15 {
        return if h > 0.18 {
            SpeechViseme::Ee
        } else {
            SpeechViseme::Ih
        };
    }
    if l > 0.42 && m > 0.25 {
        return SpeechViseme::Aa;
    }
    if l > 0.32 && m <= 0.25 {
        return if l > 0.55 {
            SpeechViseme::Oh
        } else {
            SpeechViseme::Oo
        };
    }
    if total < 0.12 {
        SpeechViseme::Mbp
    } else {
        SpeechViseme::Ih
    }
}

/// Projects normalized 3-band speech energies into smooth ARKit-aligned [`MouthShapeWeights`].
#[must_use]
pub fn project_mouth_shapes(low: f32, mid: f32, high: f32) -> MouthShapeWeights {
    let l = sanitize_clamp(low, 0.0, 0.0, 1.0);
    let m = sanitize_clamp(mid, 0.0, 0.0, 1.0);
    let h = sanitize_clamp(high, 0.0, 0.0, 1.0);
    let total = 0.48 * l + 0.37 * m + 0.15 * h;
    if total < 0.03 {
        return MouthShapeWeights::default();
    }
    MouthShapeWeights {
        jaw_open: (0.78 * l + 0.26 * m).clamp(0.0, 1.0),
        mouth_funnel: (l * (1.0 - 0.55 * m) * 0.85).clamp(0.0, 1.0),
        mouth_stretch: (0.72 * m + 0.25 * h).clamp(0.0, 1.0),
        mouth_press: (0.65 * h + (0.18 - total).max(0.0)).clamp(0.0, 1.0),
    }
}
