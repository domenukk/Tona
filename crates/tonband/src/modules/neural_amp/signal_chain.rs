//! Host-rate signal conditioning around `NamDspModel`.
//!
//! Includes a 5 Hz first-order DC blocker, 3-band tone stack, input noise gate, calibrated
//! dBu / `-18 dBFS` loudness gain math, and sample-rate boundary resampling
//! (`StreamingLinearResampler`, 0-latency bypass when matched).

use alloc::{vec, vec::Vec};
use core::f32::consts::PI;

use libm::{expf, fabsf, powf, tanf};

use super::schema::NamMetadata;
use crate::{
    dsp::biquad::{BiquadCoeffs, Df2tBiquadState},
    resample::streaming_resampler::StreamingLinearResampler,
};

/// Default target loudness in dB matching `tone3000-plugin` and official NAM plugin.
pub const DEFAULT_TARGET_LOUDNESS_DB: f32 = -18.0;
/// Default interface input calibration level in dBu (`+12.0 dBu`).
pub const DEFAULT_INPUT_CALIBRATION_DBU: f32 = 12.0;
/// First-order DC-blocker highpass cutoff in Hz (matches official NAM & `tone3000-plugin`).
pub const DC_BLOCKER_CUTOFF_HZ: f32 = 5.0;
/// Tone-stack low shelf frequency (Hz).
pub const TONE_BASS_FREQ_HZ: f32 = 150.0;
/// Tone-stack peaking midrange frequency (Hz).
pub const TONE_MID_FREQ_HZ: f32 = 425.0;
/// Tone-stack high shelf frequency (Hz).
pub const TONE_TREBLE_FREQ_HZ: f32 = 1_800.0;
/// Midrange Q when cutting (`mid_db < 0`).
pub const TONE_MID_Q_CUT: f32 = 1.5;
/// Midrange Q when boosting (`mid_db >= 0`).
pub const TONE_MID_Q_BOOST: f32 = 0.7;
/// Shelf slope Q (`1 / sqrt(2)` Butterworth).
pub const TONE_SHELF_Q: f32 = core::f32::consts::FRAC_1_SQRT_2;

const LOUDNESS_VALID_MIN_DB: f32 = -100.0;
const LOUDNESS_VALID_MAX_DB: f32 = 0.0;
const GATE_HYSTERESIS_DB: f32 = 4.0;
const GATE_ATTACK_MS: f32 = 1.5;
const GATE_RELEASE_MS: f32 = 85.0;
const GATE_DISABLED_THRESHOLD_DB: f32 = -99.5;
const SAMPLE_RATE_MATCH_TOLERANCE_HZ: f64 = 0.1;
const RESAMPLER_FIFO_PREFILL_FRAMES: usize = 32;
const RESAMPLER_FIFO_CAP_FRAMES: usize = 16_384;
const MAX_RESAMPLE_RATIO_FACTOR: usize = 8;

/// Converts decibels to linear amplitude gain (`10^(db / 20)`).
#[inline]
#[must_use]
pub fn db_to_linear(db: f32) -> f32 {
    powf(10.0, db * 0.05)
}

/// Computes input calibration linear gain when enabled and `metadata.input_level_dbu` is present.
#[inline]
#[must_use]
pub fn compute_input_calibration_gain(
    calibrate_enabled: bool,
    interface_dbu: f32,
    metadata: &NamMetadata,
) -> f32 {
    if !calibrate_enabled {
        return 1.0;
    }
    let Some(model_dbu) = metadata.input_level_dbu else {
        return 1.0;
    };
    if !model_dbu.is_finite() || !interface_dbu.is_finite() {
        return 1.0;
    }
    db_to_linear((interface_dbu - model_dbu).clamp(-60.0, 60.0))
}

/// Computes loudness-normalization linear gain (`target_db - metadata.loudness_db`).
///
/// Mirrors `tone3000-plugin`'s sanity bounds (`-100.0..=0.0 dB`): invalid/missing metadata yields `1.0`.
#[inline]
#[must_use]
pub fn compute_loudness_normalization_gain(
    normalize_enabled: bool,
    target_loudness_db: f32,
    metadata: &NamMetadata,
) -> f32 {
    if !normalize_enabled {
        return 1.0;
    }
    let Some(model_loudness) = metadata.loudness_db else {
        return 1.0;
    };
    if !model_loudness.is_finite()
        || !(LOUDNESS_VALID_MIN_DB..=LOUDNESS_VALID_MAX_DB).contains(&model_loudness)
    {
        return 1.0;
    }
    db_to_linear((target_loudness_db - model_loudness).clamp(-48.0, 48.0))
}

/// Bilinear-transformed first-order 5 Hz high-pass DC blocker matching JUCE `makeFirstOrderHighPass`.
#[derive(Debug, Clone, Copy)]
pub struct FirstOrderDcBlocker {
    b0: f32,
    b1: f32,
    a1: f32,
    x1: f32,
    y1: f32,
}

impl FirstOrderDcBlocker {
    /// Builds coefficients for `sample_rate` and `cutoff_hz`.
    #[must_use]
    pub fn new(sample_rate: f32, cutoff_hz: f32) -> Self {
        let mut s = Self {
            b0: 1.0,
            b1: 0.0,
            a1: 0.0,
            x1: 0.0,
            y1: 0.0,
        };
        s.set_sample_rate(sample_rate, cutoff_hz);
        s
    }

    /// Recomputes bilinear first-order high-pass coefficients without clearing state.
    pub fn set_sample_rate(&mut self, sample_rate: f32, cutoff_hz: f32) {
        let sr = sample_rate.max(1_000.0);
        let fc = cutoff_hz.clamp(0.5, sr * 0.45);
        let n = tanf(PI * fc / sr);
        let a0 = 1.0 + n;
        self.b0 = 1.0 / a0;
        self.b1 = -1.0 / a0;
        self.a1 = (n - 1.0) / a0;
    }

    /// Clears filter delay state.
    pub const fn reset(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }

    /// Processes one sample.
    #[inline]
    pub fn process_sample(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 - self.a1 * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
}

/// Per-channel 3-band tone stack (`150 Hz` low shelf, `425 Hz` peak, `1800 Hz` high shelf).
#[derive(Debug, Clone, Copy)]
pub struct NamToneStack {
    sample_rate: f32,
    last_bass_db: f32,
    last_mid_db: f32,
    last_treble_db: f32,
    bass_coeffs: BiquadCoeffs,
    mid_coeffs: BiquadCoeffs,
    treble_coeffs: BiquadCoeffs,
    bass_state: Df2tBiquadState,
    mid_state: Df2tBiquadState,
    treble_state: Df2tBiquadState,
}

impl NamToneStack {
    /// Creates a flat (`0 / 0 / 0 dB`) 3-band tone stack at `sample_rate`.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1_000.0);
        Self {
            sample_rate: sr,
            last_bass_db: 0.0,
            last_mid_db: 0.0,
            last_treble_db: 0.0,
            bass_coeffs: BiquadCoeffs::low_shelf(TONE_BASS_FREQ_HZ, TONE_SHELF_Q, 0.0, sr),
            mid_coeffs: BiquadCoeffs::peaking(TONE_MID_FREQ_HZ, TONE_MID_Q_BOOST, 0.0, sr),
            treble_coeffs: BiquadCoeffs::high_shelf(TONE_TREBLE_FREQ_HZ, TONE_SHELF_Q, 0.0, sr),
            bass_state: Df2tBiquadState::default(),
            mid_state: Df2tBiquadState::default(),
            treble_state: Df2tBiquadState::default(),
        }
    }

    /// Updates sample rate and refreshes biquad coefficients.
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = sample_rate.max(1_000.0);
        self.recompute_all();
    }

    /// Updates band gains only when changed beyond `1e-4 dB`.
    pub fn update_gains(&mut self, bass_db: f32, mid_db: f32, treble_db: f32) {
        if (bass_db - self.last_bass_db).abs() > 1.0e-4 {
            self.last_bass_db = bass_db;
            self.bass_coeffs =
                BiquadCoeffs::low_shelf(TONE_BASS_FREQ_HZ, TONE_SHELF_Q, bass_db, self.sample_rate);
        }
        if (mid_db - self.last_mid_db).abs() > 1.0e-4 {
            self.last_mid_db = mid_db;
            let q = if mid_db < 0.0 {
                TONE_MID_Q_CUT
            } else {
                TONE_MID_Q_BOOST
            };
            self.mid_coeffs = BiquadCoeffs::peaking(TONE_MID_FREQ_HZ, q, mid_db, self.sample_rate);
        }
        if (treble_db - self.last_treble_db).abs() > 1.0e-4 {
            self.last_treble_db = treble_db;
            self.treble_coeffs = BiquadCoeffs::high_shelf(
                TONE_TREBLE_FREQ_HZ,
                TONE_SHELF_Q,
                treble_db,
                self.sample_rate,
            );
        }
    }

    /// Returns `true` when all three bands are at unity (`0 dB`).
    #[inline]
    #[must_use]
    pub fn is_flat(&self) -> bool {
        self.last_bass_db.abs() <= 1.0e-4
            && self.last_mid_db.abs() <= 1.0e-4
            && self.last_treble_db.abs() <= 1.0e-4
    }

    /// Clears filter state.
    pub fn reset(&mut self) {
        self.bass_state = Df2tBiquadState::default();
        self.mid_state = Df2tBiquadState::default();
        self.treble_state = Df2tBiquadState::default();
    }

    /// Processes one sample through bass → mid → treble biquads.
    #[inline]
    pub fn process_sample(&mut self, x: f32) -> f32 {
        let y0 = self.bass_state.process(x, &self.bass_coeffs);
        let y1 = self.mid_state.process(y0, &self.mid_coeffs);
        self.treble_state.process(y1, &self.treble_coeffs)
    }

    fn recompute_all(&mut self) {
        self.bass_coeffs = BiquadCoeffs::low_shelf(
            TONE_BASS_FREQ_HZ,
            TONE_SHELF_Q,
            self.last_bass_db,
            self.sample_rate,
        );
        let q = if self.last_mid_db < 0.0 {
            TONE_MID_Q_CUT
        } else {
            TONE_MID_Q_BOOST
        };
        self.mid_coeffs =
            BiquadCoeffs::peaking(TONE_MID_FREQ_HZ, q, self.last_mid_db, self.sample_rate);
        self.treble_coeffs = BiquadCoeffs::high_shelf(
            TONE_TREBLE_FREQ_HZ,
            TONE_SHELF_Q,
            self.last_treble_db,
            self.sample_rate,
        );
    }
}

/// Stereo-linked soft-knee input noise gate with hysteresis (bypassed below `-99.5 dB`).
#[derive(Debug, Clone, Copy)]
pub struct NamInputNoiseGate {
    envelope: f32,
    gain: f32,
    is_open: bool,
    attack_coeff: f32,
    release_coeff: f32,
}

impl NamInputNoiseGate {
    /// Initializes gate coefficients for `sample_rate`.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let mut g = Self {
            envelope: 0.0,
            gain: 1.0,
            is_open: false,
            attack_coeff: 0.0,
            release_coeff: 0.0,
        };
        g.set_sample_rate(sample_rate);
        g
    }

    /// Updates attack/release one-pole coefficients for `sample_rate`.
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(1_000.0);
        self.attack_coeff = expf(-1.0 / (GATE_ATTACK_MS * 0.001 * sr));
        self.release_coeff = expf(-1.0 / (GATE_RELEASE_MS * 0.001 * sr));
    }

    /// Resets detector state.
    pub const fn reset(&mut self) {
        self.envelope = 0.0;
        self.gain = 1.0;
        self.is_open = false;
    }

    /// Computes next smoothed gate multiplier for detector peak `detector_abs`.
    #[inline]
    pub fn next_gain(&mut self, detector_abs: f32, threshold_db: f32) -> f32 {
        if threshold_db <= GATE_DISABLED_THRESHOLD_DB {
            self.gain = 1.0;
            return 1.0;
        }
        let open_lin = db_to_linear(threshold_db);
        let close_lin = db_to_linear(threshold_db - GATE_HYSTERESIS_DB);
        let env_coeff = if detector_abs > self.envelope {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.envelope = env_coeff * self.envelope + (1.0 - env_coeff) * fabsf(detector_abs);
        if self.is_open {
            if self.envelope < close_lin {
                self.is_open = false;
            }
        } else if self.envelope >= open_lin {
            self.is_open = true;
        }
        let target = if self.is_open { 1.0 } else { 0.0 };
        let g_coeff = if target > self.gain {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.gain = g_coeff * self.gain + (1.0 - g_coeff) * target;
        self.gain
    }
}

/// Pre-allocated stereo sample-rate boundary wrapper (`host_sr <-> model_sr`).
///
/// Completely bypassed (0 latency, zero copies) when `|host_sr - model_sr| <= 0.1 Hz`.
#[derive(Debug, Clone)]
pub struct ModelRateBoundary {
    host_sr: f64,
    model_sr: f64,
    in_resampler: StreamingLinearResampler,
    out_resampler: StreamingLinearResampler,
    interleaved_in: Vec<f32>,
    model_in_interleaved: Vec<f32>,
    model_out_interleaved: Vec<f32>,
    host_out_scratch: Vec<f32>,
    fifo_l: Vec<f32>,
    fifo_r: Vec<f32>,
    fifo_read: usize,
    fifo_write: usize,
    fifo_len: usize,
}

impl ModelRateBoundary {
    /// Allocates resampler state and scratch buffers for up to `max_host_frames`.
    #[must_use]
    pub fn new(host_sr: f64, model_sr: f64, max_host_frames: usize) -> Self {
        let host_cap = max_host_frames.max(256);
        let model_cap = host_cap * MAX_RESAMPLE_RATIO_FACTOR;
        let mut s = Self {
            host_sr,
            model_sr,
            in_resampler: StreamingLinearResampler::new(host_sr, model_sr, 2),
            out_resampler: StreamingLinearResampler::new(model_sr, host_sr, 2),
            interleaved_in: vec![0.0_f32; host_cap * 2],
            model_in_interleaved: vec![0.0_f32; model_cap * 2],
            model_out_interleaved: vec![0.0_f32; model_cap * 2],
            host_out_scratch: vec![0.0_f32; model_cap * 2],
            fifo_l: vec![0.0_f32; RESAMPLER_FIFO_CAP_FRAMES],
            fifo_r: vec![0.0_f32; RESAMPLER_FIFO_CAP_FRAMES],
            fifo_read: 0,
            fifo_write: 0,
            fifo_len: 0,
        };
        s.reset();
        s
    }

    /// Returns `true` when resampling is required (`|host_sr - model_sr| > 0.1 Hz`).
    #[inline]
    #[must_use]
    pub fn is_active(&self) -> bool {
        (self.host_sr - self.model_sr).abs() > SAMPLE_RATE_MATCH_TOLERANCE_HZ
    }

    /// Reported latency in host-rate frames (`0` when bypassed).
    #[must_use]
    pub fn latency_frames(&self) -> usize {
        if !self.is_active() {
            return 0;
        }
        let in_lat_host = ((self.in_resampler.latency_samples() as f64)
            * (self.host_sr / self.model_sr)) as usize;
        in_lat_host + self.out_resampler.latency_samples() + RESAMPLER_FIFO_PREFILL_FRAMES
    }

    /// Configures host/model sample rates and ensures scratch sizes (call off-RT / in `activate`).
    pub fn prepare(&mut self, host_sr: f64, model_sr: f64, max_host_frames: usize) {
        let host_cap = max_host_frames.max(256);
        let model_cap = host_cap * MAX_RESAMPLE_RATIO_FACTOR;
        if self.interleaved_in.len() < host_cap * 2 {
            self.interleaved_in.resize(host_cap * 2, 0.0);
        }
        if self.model_in_interleaved.len() < model_cap * 2 {
            self.model_in_interleaved.resize(model_cap * 2, 0.0);
            self.model_out_interleaved.resize(model_cap * 2, 0.0);
            self.host_out_scratch.resize(model_cap * 2, 0.0);
        }
        let rate_changed =
            (self.host_sr - host_sr).abs() > 1.0e-3 || (self.model_sr - model_sr).abs() > 1.0e-3;
        self.host_sr = host_sr;
        self.model_sr = model_sr;
        if rate_changed {
            self.in_resampler.set_rates(host_sr, model_sr);
            self.out_resampler.set_rates(model_sr, host_sr);
            self.reset();
        }
    }

    /// Clears resampler history and prefills fractional-slack silence frames in the output FIFO.
    pub fn reset(&mut self) {
        self.in_resampler.reset();
        self.out_resampler.reset();
        self.fifo_l.fill(0.0);
        self.fifo_r.fill(0.0);
        self.fifo_read = 0;
        self.fifo_write = RESAMPLER_FIFO_PREFILL_FRAMES % RESAMPLER_FIFO_CAP_FRAMES;
        self.fifo_len = RESAMPLER_FIFO_PREFILL_FRAMES;
    }

    /// Runs `model_fn(&mut left, &mut right)` at `model_sr` on resampled stereo planes.
    pub fn process_stereo<F>(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        model_l: &mut [f32],
        model_r: &mut [f32],
        mut model_fn: F,
    ) where
        F: FnMut(&mut [f32], &mut [f32]),
    {
        let frames = left.len().min(right.len());
        if !self.is_active() {
            model_fn(&mut left[..frames], &mut right[..frames]);
            return;
        }
        for i in 0..frames {
            self.interleaved_in[i * 2] = left[i];
            self.interleaved_in[i * 2 + 1] = right[i];
        }
        let max_model_frames = model_l
            .len()
            .min(model_r.len())
            .min(self.model_in_interleaved.len() / 2);
        let (_, produced_model) = self.in_resampler.process(
            &self.interleaved_in[..frames * 2],
            &mut self.model_in_interleaved[..max_model_frames * 2],
        );
        for i in 0..produced_model {
            model_l[i] = self.model_in_interleaved[i * 2];
            model_r[i] = self.model_in_interleaved[i * 2 + 1];
        }
        if produced_model > 0 {
            model_fn(
                &mut model_l[..produced_model],
                &mut model_r[..produced_model],
            );
            for i in 0..produced_model {
                self.model_out_interleaved[i * 2] = model_l[i];
                self.model_out_interleaved[i * 2 + 1] = model_r[i];
            }
            let (_, produced_host) = self.out_resampler.process(
                &self.model_out_interleaved[..produced_model * 2],
                &mut self.host_out_scratch,
            );
            for i in 0..produced_host {
                if self.fifo_len < RESAMPLER_FIFO_CAP_FRAMES {
                    self.fifo_l[self.fifo_write] = self.host_out_scratch[i * 2];
                    self.fifo_r[self.fifo_write] = self.host_out_scratch[i * 2 + 1];
                    self.fifo_write = (self.fifo_write + 1) % RESAMPLER_FIFO_CAP_FRAMES;
                    self.fifo_len += 1;
                }
            }
        }
        for i in 0..frames {
            if self.fifo_len > 0 {
                left[i] = self.fifo_l[self.fifo_read];
                right[i] = self.fifo_r[self.fifo_read];
                self.fifo_read = (self.fifo_read + 1) % RESAMPLER_FIFO_CAP_FRAMES;
                self.fifo_len -= 1;
            } else {
                left[i] = 0.0;
                right[i] = 0.0;
            }
        }
    }
}
