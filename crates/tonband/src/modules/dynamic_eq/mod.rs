#[cfg(test)]
mod tests;

use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{
    fast_math::ext::{FastMathExt, MissingFloatExt},
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

/// Number of EQ bands in the dynamic EQ.
const NUM_BANDS: usize = 8;
const UNITY_GAIN_EPS_DB: f32 = 1.0e-4;
const EFFECTIVE_GAIN_SKIP_DB: f32 = 1.0e-5;
const COEFF_GAIN_DELTA_DB: f32 = 1.0e-3;
const BP_PEAK_L1_SAFETY: f32 = 1.20;
const MAX_SAFE_UNITY_BYPASS_Q: f32 = 1.25;
const BAND_PARAM_SETTLE_REL_EPS: f32 = 1.0e-3;

/// Filter type for each dynamic EQ band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BandType {
    /// Low shelf filter — boosts or cuts frequencies below the center frequency.
    LowShelf,
    /// High shelf filter — boosts or cuts frequencies above the center frequency.
    HighShelf,
    /// Bell (peaking) filter — boosts or cuts a narrow band around the center frequency.
    #[default]
    Bell,
    /// Low-pass filter — passes frequencies below the cutoff.
    LowPass,
    /// High-pass filter — passes frequencies above the cutoff.
    HighPass,
    /// Notch filter — removes a narrow band around the center frequency.
    Notch,
}

/// Configuration for a single dynamic EQ band.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DynEqBandConfig {
    /// Center frequency in Hz.
    pub frequency: f32,
    /// Static gain in dB.
    pub gain: f32,
    /// Q factor (bandwidth).
    pub q: f32,
    /// Filter type for this band.
    pub filter_type: BandType,
    /// Threshold in dB — when the band's signal exceeds this, dynamic gain reduction begins.
    pub threshold: f32,
    /// Compression ratio for dynamic behavior (e.g., 4.0 for 4:1).
    pub ratio: f32,
    /// Attack time in seconds for the envelope follower.
    pub attack: f32,
    /// Release time in seconds for the envelope follower.
    pub release: f32,
    /// Whether this band is enabled.
    pub enabled: bool,
}

impl Default for DynEqBandConfig {
    fn default() -> Self {
        Self {
            frequency: 1000.0,
            gain: 0.0,
            q: 1.0,
            filter_type: BandType::Bell,
            threshold: 0.0,
            ratio: 4.0,
            attack: 0.01,
            release: 0.1,
            enabled: true,
        }
    }
}

/// SVF (State Variable Filter) state per channel per band.
#[derive(Debug, Default, Clone, Copy)]
struct BandSvfState {
    ic1eq: f64,
    ic2eq: f64,
}

/// SVF coefficients for a single band.
#[derive(Clone, Copy, Default)]
struct BandSvfCoeffs {
    a1: f64,
    a2: f64,
    a3: f64,
    k: f64,
    m0: f64,
    m1: f64,
    m2: f64,
}

/// Per-band envelope follower state (one per band, mono detection).
#[derive(Debug, Default, Clone, Copy)]
struct BandEnvelope {
    /// Current envelope level in linear amplitude.
    level: f32,
}

/// Precision 8-band dynamic parametric EQ node with external sidechain support.
///
/// Each band combines a standard biquad (SVF) EQ filter with a per-band
/// envelope follower. When the signal energy in that frequency range exceeds
/// the band's threshold, the band's gain is dynamically attenuated based on
/// the compression ratio, attack, and release settings.
#[audio_node]
#[node(name = "DynamicEq", doc = "docs/modules/dynamic_eq.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio Input"),
    sidechain(Audio, doc = "Optional external sidechain for detection"),
    freq(Control, default = 1000.0, min = 20.0, max = 20000.0, unit = "Hz", doc = "Center frequency (Band 4)"),
    gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "Static gain (Band 4)"),
    q(Control, default = 1.0, min = 0.1, max = 10.0, doc = "Q factor / bandwidth (Band 4)"),
    threshold(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "Dynamic threshold (Band 4)"),
    ratio(Control, default = 4.0, min = 1.0, max = 20.0, doc = "Dynamic compression ratio (Band 4)"),
    attack(Control, default = 0.01, min = 0.001, max = 1.0, unit = "s", doc = "Attack time (s)"),
    release(Control, default = 0.1, min = 0.01, max = 2.0, unit = "s", doc = "Release time (s)"),
    b1_freq(Control, default = 60.0, min = 20.0, max = 20000.0, unit = "Hz", doc = "Band 1 Low Shelf Freq"),
    b1_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "Band 1 Static Gain"),
    b1_thresh(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "Band 1 Dynamic Threshold"),
    b1_ratio(Control, default = 4.0, min = 1.0, max = 20.0, doc = "Band 1 Compression Ratio"),
    b1_q(Control, default = 1.0, min = 0.1, max = 10.0, doc = "Band 1 Q factor"),
    b2_freq(Control, default = 150.0, min = 20.0, max = 20000.0, unit = "Hz", doc = "Band 2 Bass Freq"),
    b2_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "Band 2 Static Gain"),
    b2_thresh(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "Band 2 Dynamic Threshold"),
    b2_ratio(Control, default = 4.0, min = 1.0, max = 20.0, doc = "Band 2 Compression Ratio"),
    b2_q(Control, default = 1.0, min = 0.1, max = 10.0, doc = "Band 2 Q factor"),
    b3_freq(Control, default = 400.0, min = 20.0, max = 20000.0, unit = "Hz", doc = "Band 3 Low-Mid/Mud Freq"),
    b3_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "Band 3 Static Gain"),
    b3_thresh(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "Band 3 Dynamic Threshold"),
    b3_ratio(Control, default = 4.0, min = 1.0, max = 20.0, doc = "Band 3 Compression Ratio"),
    b3_q(Control, default = 1.0, min = 0.1, max = 10.0, doc = "Band 3 Q factor"),
    b4_freq(Control, default = 1000.0, min = 20.0, max = 20000.0, unit = "Hz", doc = "Band 4 Mid Freq"),
    b4_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "Band 4 Static Gain"),
    b4_thresh(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "Band 4 Dynamic Threshold"),
    b4_ratio(Control, default = 4.0, min = 1.0, max = 20.0, doc = "Band 4 Compression Ratio"),
    b4_q(Control, default = 1.0, min = 0.1, max = 10.0, doc = "Band 4 Q factor"),
    b5_freq(Control, default = 2500.0, min = 20.0, max = 20000.0, unit = "Hz", doc = "Band 5 Upper Mid Freq"),
    b5_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "Band 5 Static Gain"),
    b5_thresh(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "Band 5 Dynamic Threshold"),
    b5_ratio(Control, default = 4.0, min = 1.0, max = 20.0, doc = "Band 5 Compression Ratio"),
    b5_q(Control, default = 1.0, min = 0.1, max = 10.0, doc = "Band 5 Q factor"),
    b6_freq(Control, default = 6000.0, min = 20.0, max = 20000.0, unit = "Hz", doc = "Band 6 Presence Freq"),
    b6_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "Band 6 Static Gain"),
    b6_thresh(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "Band 6 Dynamic Threshold"),
    b6_ratio(Control, default = 4.0, min = 1.0, max = 20.0, doc = "Band 6 Compression Ratio"),
    b6_q(Control, default = 1.0, min = 0.1, max = 10.0, doc = "Band 6 Q factor"),
    b7_freq(Control, default = 12000.0, min = 20.0, max = 20000.0, unit = "Hz", doc = "Band 7 Treble Freq"),
    b7_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "Band 7 Static Gain"),
    b7_thresh(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "Band 7 Dynamic Threshold"),
    b7_ratio(Control, default = 4.0, min = 1.0, max = 20.0, doc = "Band 7 Compression Ratio"),
    b7_q(Control, default = 1.0, min = 0.1, max = 10.0, doc = "Band 7 Q factor"),
    b8_freq(Control, default = 16000.0, min = 20.0, max = 20000.0, unit = "Hz", doc = "Band 8 High Shelf Freq"),
    b8_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "Band 8 Static Gain"),
    b8_thresh(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "Band 8 Dynamic Threshold"),
    b8_ratio(Control, default = 4.0, min = 1.0, max = 20.0, doc = "Band 8 Compression Ratio"),
    b8_q(Control, default = 1.0, min = 0.1, max = 10.0, doc = "Band 8 Q factor")
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
#[derive(Debug)]
pub struct DynamicEqNode {
    pub freq: f32,
    pub gain: f32,
    pub q: f32,
    pub threshold: f32,
    pub ratio: f32,
    pub attack: f32,
    pub release: f32,

    pub b1_freq: f32,
    pub b1_gain: f32,
    pub b1_thresh: f32,
    pub b1_ratio: f32,
    pub b1_q: f32,

    pub b2_freq: f32,
    pub b2_gain: f32,
    pub b2_thresh: f32,
    pub b2_ratio: f32,
    pub b2_q: f32,

    pub b3_freq: f32,
    pub b3_gain: f32,
    pub b3_thresh: f32,
    pub b3_ratio: f32,
    pub b3_q: f32,

    pub b4_freq: f32,
    pub b4_gain: f32,
    pub b4_thresh: f32,
    pub b4_ratio: f32,
    pub b4_q: f32,

    pub b5_freq: f32,
    pub b5_gain: f32,
    pub b5_thresh: f32,
    pub b5_ratio: f32,
    pub b5_q: f32,

    pub b6_freq: f32,
    pub b6_gain: f32,
    pub b6_thresh: f32,
    pub b6_ratio: f32,
    pub b6_q: f32,

    pub b7_freq: f32,
    pub b7_gain: f32,
    pub b7_thresh: f32,
    pub b7_ratio: f32,
    pub b7_q: f32,

    pub b8_freq: f32,
    pub b8_gain: f32,
    pub b8_thresh: f32,
    pub b8_ratio: f32,
    pub b8_q: f32,

    /// Band configurations (8 bands).
    pub bands: [DynEqBandConfig; NUM_BANDS],

    /// Per-band, per-channel SVF filter state.
    /// Layout: `[band0_ch0, band0_ch1, band1_ch0, band1_ch1, ...]`
    svf_states: Vec<BandSvfState>,

    /// Per-band envelope followers (mono detection from max across channels).
    envelopes: [BandEnvelope; NUM_BANDS],

    /// Current sample rate.
    pub sample_rate: f32,

    /// Number of channels from the last process call.
    channel_count: usize,

    /// Last synced `(freq, gain, thresh, ratio, q)` port values per band.
    last_synced: [(f32, f32, f32, f32, f32); NUM_BANDS],
    last_global_b4: (f32, f32, f32, f32, f32),
    last_global_attack: f32,
    last_global_release: f32,
    smoothed_band_freqs: [f32; NUM_BANDS],
    smoothed_band_gains: [f32; NUM_BANDS],
    smoothed_band_qs: [f32; NUM_BANDS],
    smoothed_band_threshs: [f32; NUM_BANDS],
    smoothed_band_ratios: [f32; NUM_BANDS],
    smoothed_gain_reduction_db: [f32; NUM_BANDS],
    smoother_initialized: bool,
}

impl Default for DynamicEqNode {
    fn default() -> Self {
        let default_bands = [
            DynEqBandConfig {
                frequency: 60.0,
                filter_type: BandType::LowShelf,
                ..DynEqBandConfig::default()
            },
            DynEqBandConfig {
                frequency: 150.0,
                ..DynEqBandConfig::default()
            },
            DynEqBandConfig {
                frequency: 400.0,
                ..DynEqBandConfig::default()
            },
            DynEqBandConfig {
                frequency: 1000.0,
                ..DynEqBandConfig::default()
            },
            DynEqBandConfig {
                frequency: 2500.0,
                ..DynEqBandConfig::default()
            },
            DynEqBandConfig {
                frequency: 6000.0,
                ..DynEqBandConfig::default()
            },
            DynEqBandConfig {
                frequency: 12000.0,
                ..DynEqBandConfig::default()
            },
            DynEqBandConfig {
                frequency: 16000.0,
                filter_type: BandType::HighShelf,
                ..DynEqBandConfig::default()
            },
        ];

        Self {
            freq: 1000.0,
            gain: 0.0,
            q: 1.0,
            threshold: 0.0,
            ratio: 4.0,
            attack: 0.01,
            release: 0.1,

            b1_freq: 60.0,
            b1_gain: 0.0,
            b1_thresh: 0.0,
            b1_ratio: 4.0,
            b1_q: 1.0,

            b2_freq: 150.0,
            b2_gain: 0.0,
            b2_thresh: 0.0,
            b2_ratio: 4.0,
            b2_q: 1.0,

            b3_freq: 400.0,
            b3_gain: 0.0,
            b3_thresh: 0.0,
            b3_ratio: 4.0,
            b3_q: 1.0,

            b4_freq: 1000.0,
            b4_gain: 0.0,
            b4_thresh: 0.0,
            b4_ratio: 4.0,
            b4_q: 1.0,

            b5_freq: 2500.0,
            b5_gain: 0.0,
            b5_thresh: 0.0,
            b5_ratio: 4.0,
            b5_q: 1.0,

            b6_freq: 6000.0,
            b6_gain: 0.0,
            b6_thresh: 0.0,
            b6_ratio: 4.0,
            b6_q: 1.0,

            b7_freq: 12000.0,
            b7_gain: 0.0,
            b7_thresh: 0.0,
            b7_ratio: 4.0,
            b7_q: 1.0,

            b8_freq: 16000.0,
            b8_gain: 0.0,
            b8_thresh: 0.0,
            b8_ratio: 4.0,
            b8_q: 1.0,

            bands: default_bands,
            svf_states: vec![BandSvfState::default(); NUM_BANDS * 8 * 2],
            envelopes: [BandEnvelope::default(); NUM_BANDS],
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            channel_count: 2,
            last_synced: [
                (60.0, 0.0, 0.0, 4.0, 1.0),
                (150.0, 0.0, 0.0, 4.0, 1.0),
                (400.0, 0.0, 0.0, 4.0, 1.0),
                (1000.0, 0.0, 0.0, 4.0, 1.0),
                (2500.0, 0.0, 0.0, 4.0, 1.0),
                (6000.0, 0.0, 0.0, 4.0, 1.0),
                (12000.0, 0.0, 0.0, 4.0, 1.0),
                (16000.0, 0.0, 0.0, 4.0, 1.0),
            ],
            last_global_b4: (1000.0, 0.0, 0.0, 4.0, 1.0),
            last_global_attack: 0.01,
            last_global_release: 0.1,
            smoothed_band_freqs: [60.0, 150.0, 400.0, 1000.0, 2500.0, 6000.0, 12000.0, 16000.0],
            smoothed_band_gains: [0.0; NUM_BANDS],
            smoothed_band_qs: [1.0; NUM_BANDS],
            smoothed_band_threshs: [0.0; NUM_BANDS],
            smoothed_band_ratios: [4.0; NUM_BANDS],
            smoothed_gain_reduction_db: [0.0; NUM_BANDS],
            smoother_initialized: false,
        }
    }
}

impl DynamicEqNode {
    /// Returns the number of active voices (always 0 for an EQ).
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    /// Resets all filter states, envelope followers, and parameter smoothers.
    pub fn reset_impl(&mut self) {
        for s in &mut self.svf_states {
            *s = BandSvfState::default();
        }
        for e in &mut self.envelopes {
            e.level = 0.0;
        }
        for b_idx in 0..NUM_BANDS {
            self.smoothed_band_freqs[b_idx] = self.bands[b_idx].frequency;
            self.smoothed_band_gains[b_idx] = self.bands[b_idx].gain;
            self.smoothed_band_qs[b_idx] = self.bands[b_idx].q;
            self.smoothed_band_threshs[b_idx] = self.bands[b_idx].threshold;
            self.smoothed_band_ratios[b_idx] = self.bands[b_idx].ratio;
            self.smoothed_gain_reduction_db[b_idx] = 0.0;
        }
        self.last_synced = [(-1.0, 0.0, 0.0, 0.0, 0.0); NUM_BANDS];
        self.last_global_b4 = (-1.0, 0.0, 0.0, 0.0, 0.0);
        self.last_global_attack = self.attack;
        self.last_global_release = self.release;
        self.smoother_initialized = false;
    }

    /// Synchronizes band configuration immediately when `set_parameter` is called.
    pub fn set_parameter_impl(&mut self, name: &str, _value: crate::graph::DataValue) {
        match name {
            "attack" => {
                for b in &mut self.bands {
                    b.attack = self.attack;
                }
                self.last_global_attack = self.attack;
            }
            "release" => {
                for b in &mut self.bands {
                    b.release = self.release;
                }
                self.last_global_release = self.release;
            }
            _ => {}
        }
    }

    /// Polls for status updates (none for this node).
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    /// Handles incoming graph messages.
    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    /// Computes SVF coefficients for a given band configuration.
    #[inline]
    fn calc_band_coeffs(
        freq: f32,
        gain_db: f32,
        q: f32,
        band_type: BandType,
        sample_rate: f32,
    ) -> BandSvfCoeffs {
        let max_freq = (sample_rate * 0.49).max(20.0);
        let finite_freq = if freq.is_finite() { freq } else { max_freq };
        let freq = finite_freq.clamp(1.0, max_freq);
        let gain_lin = f64::from(crate::fast_math::db_to_linear(gain_db)).max(1e-12);
        let a = MissingFloatExt::sqrt(gain_lin);
        let inv_sr = 1.0 / f64::from(sample_rate.max(1.0));
        let g_base = crate::fast_math::fast_tan_for_filter_f64(f64::from(freq), inv_sr);
        let g_max = crate::fast_math::fast_tan_for_filter_f64(f64::from(max_freq), inv_sr);
        let q_clamped = f64::from(q.max(0.001));

        let (g, k, m0, m1, m2) = match band_type {
            BandType::LowShelf => {
                let g = (g_base / a.sqrt()).min(g_max);
                let k = 1.0 / q_clamped;
                (g, k, 1.0, k * (a - 1.0), gain_lin - 1.0)
            }
            BandType::Bell => {
                let g = g_base.min(g_max);
                let k = 1.0 / (q_clamped * a);
                (g, k, 1.0, k * (gain_lin - 1.0), 0.0)
            }
            BandType::HighShelf => {
                let g = (g_base * a.sqrt()).min(g_max);
                let k = 1.0 / q_clamped;
                (g, k, gain_lin, k * a * (1.0 - a), 1.0 - gain_lin)
            }
            BandType::LowPass => {
                let g = g_base.min(g_max);
                let k = 1.0 / q_clamped;
                (g, k, 0.0, 0.0, 1.0)
            }
            BandType::HighPass => {
                let g = g_base.min(g_max);
                let k = 1.0 / q_clamped;
                (g, k, 1.0, -k, -1.0)
            }
            BandType::Notch => {
                let g = g_base.min(g_max);
                let k = 1.0 / q_clamped;
                (g, k, 1.0, -k, 0.0)
            }
        };
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;

        BandSvfCoeffs {
            a1,
            a2,
            a3,
            k,
            m0,
            m1,
            m2,
        }
    }

    /// Processes a single sample through a single SVF band.
    #[inline]
    fn process_sample_svf(s: f32, state: &mut BandSvfState, c: &BandSvfCoeffs) -> f32 {
        let s_f64 = if s.is_finite() { f64::from(s) } else { 0.0 };
        let v3 = s_f64 - state.ic2eq;
        let v1 = c.a1 * state.ic1eq + c.a2 * v3;
        let v2 = state.ic2eq + c.a2 * state.ic1eq + c.a3 * v3;
        let ic1 = 2.0 * v1 - state.ic1eq;
        state.ic1eq = if !ic1.is_finite() || ic1.abs() < 1e-25 {
            0.0
        } else {
            ic1
        };
        let ic2 = 2.0 * v2 - state.ic2eq;
        state.ic2eq = if !ic2.is_finite() || ic2.abs() < 1e-25 {
            0.0
        } else {
            ic2
        };

        let out = c.m0 * s_f64 + c.m1 * v1 + c.m2 * v2;
        if out.is_finite() { out as f32 } else { 0.0 }
    }

    /// Extracts per-band energy from the sidechain (or main input) using the SVF bandpass response.
    ///
    /// Returns the peak absolute level across channels for a single sample at a single band.
    #[inline]
    fn detect_band_level(sample: f32, state: &mut BandSvfState, coeffs: &BandSvfCoeffs) -> f32 {
        let s_f64 = if sample.is_finite() {
            f64::from(sample)
        } else {
            0.0
        };
        let v3 = s_f64 - state.ic2eq;
        let v1 = coeffs.a1 * state.ic1eq + coeffs.a2 * v3;
        let v2 = state.ic2eq + coeffs.a2 * state.ic1eq + coeffs.a3 * v3;
        let ic1 = 2.0 * v1 - state.ic1eq;
        state.ic1eq = if !ic1.is_finite() || ic1.abs() < 1e-25 {
            0.0
        } else {
            ic1
        };
        let ic2 = 2.0 * v2 - state.ic2eq;
        state.ic2eq = if !ic2.is_finite() || ic2.abs() < 1e-25 {
            0.0
        } else {
            ic2
        };

        let lvl = (coeffs.k * v1).abs();
        if lvl.is_finite() { lvl as f32 } else { 0.0 }
    }

    /// Ensures internal state vectors are allocated for the current channel count.
    #[inline]
    fn sync_band_fields(
        band: &mut DynEqBandConfig,
        last: &mut (f32, f32, f32, f32, f32),
        freq: f32,
        gain: f32,
        thresh: f32,
        ratio: f32,
        q: f32,
    ) {
        if (freq - last.0).abs() > 1e-6 {
            band.frequency = freq;
            last.0 = freq;
        }
        if (gain - last.1).abs() > 1e-6 {
            band.gain = gain;
            last.1 = gain;
        }
        if (thresh - last.2).abs() > 1e-6 {
            band.threshold = thresh;
            last.2 = thresh;
        }
        if (ratio - last.3).abs() > 1e-6 {
            band.ratio = ratio;
            last.3 = ratio;
        }
        if (q - last.4).abs() > 1e-6 {
            band.q = q;
            last.4 = q;
        }
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        if sample_rate > 0.0 {
            self.sample_rate = sample_rate as f32;
        }
        self.ensure_state_capacity(self.channel_count.max(2));
    }

    fn ensure_state_capacity(&mut self, channels: usize) {
        // We need NUM_BANDS * channels states for the EQ filters,
        // plus NUM_BANDS * channels states for the sidechain/detection filters.
        let required = NUM_BANDS * channels * 2;
        if self.svf_states.len() < required {
            self.svf_states.resize(required, BandSvfState::default());
        }
        if self.channel_count != channels {
            for s in &mut self.svf_states[..required] {
                *s = BandSvfState::default();
            }
            self.channel_count = channels;
        }
    }

    pub(crate) fn process(
        &mut self,
        mut inputs: DynamicEqNodeInputs,
        outputs: &mut DynamicEqNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        self.sample_rate = context.sample_rate as f32;
        self.ensure_state_capacity(channels);

        self.freq = inputs.freq.base();
        self.gain = inputs.gain.base();
        self.q = inputs.q.base();
        self.threshold = inputs.threshold.base();
        self.ratio = inputs.ratio.base();
        self.attack = inputs.attack.base();
        self.release = inputs.release.base();

        self.b1_freq = inputs.b1_freq.base();
        self.b1_gain = inputs.b1_gain.base();
        self.b1_thresh = inputs.b1_thresh.base();
        self.b1_ratio = inputs.b1_ratio.base();
        self.b1_q = inputs.b1_q.base();

        self.b2_freq = inputs.b2_freq.base();
        self.b2_gain = inputs.b2_gain.base();
        self.b2_thresh = inputs.b2_thresh.base();
        self.b2_ratio = inputs.b2_ratio.base();
        self.b2_q = inputs.b2_q.base();

        self.b3_freq = inputs.b3_freq.base();
        self.b3_gain = inputs.b3_gain.base();
        self.b3_thresh = inputs.b3_thresh.base();
        self.b3_ratio = inputs.b3_ratio.base();
        self.b3_q = inputs.b3_q.base();

        self.b4_freq = inputs.b4_freq.base();
        self.b4_gain = inputs.b4_gain.base();
        self.b4_thresh = inputs.b4_thresh.base();
        self.b4_ratio = inputs.b4_ratio.base();
        self.b4_q = inputs.b4_q.base();

        self.b5_freq = inputs.b5_freq.base();
        self.b5_gain = inputs.b5_gain.base();
        self.b5_thresh = inputs.b5_thresh.base();
        self.b5_ratio = inputs.b5_ratio.base();
        self.b5_q = inputs.b5_q.base();

        self.b6_freq = inputs.b6_freq.base();
        self.b6_gain = inputs.b6_gain.base();
        self.b6_thresh = inputs.b6_thresh.base();
        self.b6_ratio = inputs.b6_ratio.base();
        self.b6_q = inputs.b6_q.base();

        self.b7_freq = inputs.b7_freq.base();
        self.b7_gain = inputs.b7_gain.base();
        self.b7_thresh = inputs.b7_thresh.base();
        self.b7_ratio = inputs.b7_ratio.base();
        self.b7_q = inputs.b7_q.base();

        self.b8_freq = inputs.b8_freq.base();
        self.b8_gain = inputs.b8_gain.base();
        self.b8_thresh = inputs.b8_thresh.base();
        self.b8_ratio = inputs.b8_ratio.base();
        self.b8_q = inputs.b8_q.base();

        Self::sync_band_fields(
            &mut self.bands[0],
            &mut self.last_synced[0],
            self.b1_freq,
            self.b1_gain,
            self.b1_thresh,
            self.b1_ratio,
            self.b1_q,
        );
        Self::sync_band_fields(
            &mut self.bands[1],
            &mut self.last_synced[1],
            self.b2_freq,
            self.b2_gain,
            self.b2_thresh,
            self.b2_ratio,
            self.b2_q,
        );
        Self::sync_band_fields(
            &mut self.bands[2],
            &mut self.last_synced[2],
            self.b3_freq,
            self.b3_gain,
            self.b3_thresh,
            self.b3_ratio,
            self.b3_q,
        );

        let b4_freq = if (self.freq - self.last_global_b4.0).abs() > 1e-6 {
            self.last_global_b4.0 = self.freq;
            self.b4_freq = self.freq;
            self.freq
        } else {
            self.b4_freq
        };
        let b4_gain = if (self.gain - self.last_global_b4.1).abs() > 1e-6 {
            self.last_global_b4.1 = self.gain;
            self.b4_gain = self.gain;
            self.gain
        } else {
            self.b4_gain
        };
        let b4_thresh = if (self.threshold - self.last_global_b4.2).abs() > 1e-6 {
            self.last_global_b4.2 = self.threshold;
            self.b4_thresh = self.threshold;
            self.threshold
        } else {
            self.b4_thresh
        };
        let b4_ratio = if (self.ratio - self.last_global_b4.3).abs() > 1e-6 {
            self.last_global_b4.3 = self.ratio;
            self.b4_ratio = self.ratio;
            self.ratio
        } else {
            self.b4_ratio
        };
        let b4_q = if (self.q - self.last_global_b4.4).abs() > 1e-6 {
            self.last_global_b4.4 = self.q;
            self.b4_q = self.q;
            self.q
        } else {
            self.b4_q
        };
        Self::sync_band_fields(
            &mut self.bands[3],
            &mut self.last_synced[3],
            b4_freq,
            b4_gain,
            b4_thresh,
            b4_ratio,
            b4_q,
        );

        Self::sync_band_fields(
            &mut self.bands[4],
            &mut self.last_synced[4],
            self.b5_freq,
            self.b5_gain,
            self.b5_thresh,
            self.b5_ratio,
            self.b5_q,
        );
        Self::sync_band_fields(
            &mut self.bands[5],
            &mut self.last_synced[5],
            self.b6_freq,
            self.b6_gain,
            self.b6_thresh,
            self.b6_ratio,
            self.b6_q,
        );
        Self::sync_band_fields(
            &mut self.bands[6],
            &mut self.last_synced[6],
            self.b7_freq,
            self.b7_gain,
            self.b7_thresh,
            self.b7_ratio,
            self.b7_q,
        );
        Self::sync_band_fields(
            &mut self.bands[7],
            &mut self.last_synced[7],
            self.b8_freq,
            self.b8_gain,
            self.b8_thresh,
            self.b8_ratio,
            self.b8_q,
        );

        if (self.attack - self.last_global_attack).abs() > 1e-6 {
            for b in &mut self.bands {
                b.attack = self.attack;
            }
            self.last_global_attack = self.attack;
        }
        if (self.release - self.last_global_release).abs() > 1e-6 {
            for b in &mut self.bands {
                b.release = self.release;
            }
            self.last_global_release = self.release;
        }

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);
        if let Some(ref mut sc) = inputs.sidechain {
            sc.bake_gain();
        }
        let has_sidechain = inputs.sidechain.is_some();
        let sc_buf = inputs.sidechain.as_ref();

        let raw = audio_in.as_raw_mut();
        if !self.smoother_initialized {
            for b_idx in 0..NUM_BANDS {
                self.smoothed_band_freqs[b_idx] = self.bands[b_idx].frequency;
                self.smoothed_band_gains[b_idx] = self.bands[b_idx].gain;
                self.smoothed_band_qs[b_idx] = self.bands[b_idx].q;
                self.smoothed_band_threshs[b_idx] = self.bands[b_idx].threshold;
                self.smoothed_band_ratios[b_idx] = self.bands[b_idx].ratio;
                self.smoothed_gain_reduction_db[b_idx] = 0.0;
            }
            self.smoother_initialized = true;
        }
        let sr = self.sample_rate.max(1000.0);
        let smooth_alpha = 1.0 - crate::fast_math::fast_exp(-1.0 / (0.008 * sr));

        if frames == 0 || channels == 0 || raw.is_empty() {
            if let Some(sc) = inputs.sidechain {
                pool.return_audio_buffer(sc);
            }
            outputs.set_out(audio_in, pool);
            return;
        }

        let total_samples = (frames * channels).min(raw.len());
        let mut all_finite = true;
        let max_det_abs = if let Some(sc) = sc_buf {
            sc.as_raw()
                .iter()
                .take(frames * sc.channels())
                .fold(0.0_f32, |acc, &x| {
                    if x.is_finite() {
                        acc.max(x.abs())
                    } else {
                        all_finite = false;
                        acc
                    }
                })
        } else {
            raw[..total_samples].iter().fold(0.0_f32, |acc, &x| {
                if x.is_finite() {
                    acc.max(x.abs())
                } else {
                    all_finite = false;
                    acc
                }
            })
        };

        // Band-outer loop: keeps each band's filter states & coefficients register-resident
        // across all `frames` and bypasses passive 0 dB unity bands cleanly.
        for band_idx in 0..NUM_BANDS {
            let band = &self.bands[band_idx];
            if !band.enabled {
                continue;
            }
            let filter_type = band.filter_type;
            let target_freq = band.frequency;
            let target_gain = band.gain;
            let target_q = band.q;
            let target_thresh = band.threshold;
            let target_ratio = band.ratio;
            let attack_coeff = if band.attack > 0.0 && self.sample_rate > 0.0 {
                crate::fast_math::fast_exp(-1.0 / (band.attack * self.sample_rate))
            } else {
                0.0
            };
            let release_coeff = if band.release > 0.0 && self.sample_rate > 0.0 {
                crate::fast_math::fast_exp(-1.0 / (band.release * self.sample_rate))
            } else {
                0.0
            };

            let params_settled = (target_freq - self.smoothed_band_freqs[band_idx]).abs()
                <= BAND_PARAM_SETTLE_REL_EPS * target_freq.abs().max(1.0)
                && (target_gain - self.smoothed_band_gains[band_idx]).abs()
                    <= BAND_PARAM_SETTLE_REL_EPS
                && (target_q - self.smoothed_band_qs[band_idx]).abs() <= BAND_PARAM_SETTLE_REL_EPS
                && (target_thresh - self.smoothed_band_threshs[band_idx]).abs()
                    <= BAND_PARAM_SETTLE_REL_EPS * target_thresh.abs().max(1.0)
                && (target_ratio - self.smoothed_band_ratios[band_idx]).abs()
                    <= BAND_PARAM_SETTLE_REL_EPS;

            if params_settled {
                self.smoothed_band_freqs[band_idx] = target_freq;
                self.smoothed_band_gains[band_idx] = target_gain;
                self.smoothed_band_qs[band_idx] = target_q;
                self.smoothed_band_threshs[band_idx] = target_thresh;
                self.smoothed_band_ratios[band_idx] = target_ratio;
            }

            let is_unity_type = matches!(
                filter_type,
                BandType::Bell | BandType::LowShelf | BandType::HighShelf
            );
            let thresh_lin = crate::fast_math::db_to_linear(self.smoothed_band_threshs[band_idx]);

            // Fast-path: settled 0 dB peaking/shelf band guaranteed to remain below threshold.
            if is_unity_type
                && params_settled
                && target_gain.abs() < UNITY_GAIN_EPS_DB
                && self.smoothed_gain_reduction_db[band_idx] < EFFECTIVE_GAIN_SKIP_DB
                && (target_ratio <= 1.0001
                    || (target_q <= MAX_SAFE_UNITY_BYPASS_Q
                        && max_det_abs * BP_PEAK_L1_SAFETY <= thresh_lin
                        && self.envelopes[band_idx].level <= thresh_lin))
            {
                self.smoothed_gain_reduction_db[band_idx] = 0.0;
                if max_det_abs == 0.0 && self.envelopes[band_idx].level > 0.0 {
                    let decay = crate::fast_math::fast_exp(
                        -(frames as f32) / (band.release.max(1e-4) * self.sample_rate.max(1.0)),
                    );
                    self.envelopes[band_idx].level *= decay;
                    if self.envelopes[band_idx].level < 1e-12 {
                        self.envelopes[band_idx].level = 0.0;
                    }
                }
                continue;
            }

            let mut det_coeffs = Self::calc_band_coeffs(
                self.smoothed_band_freqs[band_idx],
                0.0,
                self.smoothed_band_qs[band_idx],
                BandType::Bell,
                self.sample_rate,
            );
            let mut flat_coeffs = Self::calc_band_coeffs(
                self.smoothed_band_freqs[band_idx],
                0.0,
                self.smoothed_band_qs[band_idx],
                filter_type,
                self.sample_rate,
            );

            // Stereo no-sidechain settled-parameter register-resident fast path.
            if channels == 2
                && !has_sidechain
                && params_settled
                && all_finite
                && raw.len() >= frames * 2
            {
                let det_base = NUM_BANDS * 2 + band_idx * 2;
                let eq_base = band_idx * 2;
                let mut dl_ic1 = self.svf_states[det_base].ic1eq as f32;
                let mut dl_ic2 = self.svf_states[det_base].ic2eq as f32;
                let mut dr_ic1 = self.svf_states[det_base + 1].ic1eq as f32;
                let mut dr_ic2 = self.svf_states[det_base + 1].ic2eq as f32;
                let da1 = det_coeffs.a1 as f32;
                let da2 = det_coeffs.a2 as f32;
                let da3 = det_coeffs.a3 as f32;
                let dk = det_coeffs.k as f32;
                let mut eq_l = self.svf_states[eq_base];
                let mut eq_r = self.svf_states[eq_base + 1];
                let mut env_level = self.envelopes[band_idx].level;
                let mut sm_gr_db = self.smoothed_gain_reduction_db[band_idx];
                let inv_ratio_slope = 1.0 - 1.0 / target_ratio.max(1.0);
                let mut cached_gain_db = f32::NAN;
                let mut active_coeffs = flat_coeffs;

                for pair in raw[..frames * 2].as_chunks_mut::<2>().0 {
                    let s_l = pair[0];
                    let s_r = pair[1];
                    let v3_l = s_l - dl_ic2;
                    let v1_l = da1 * dl_ic1 + da2 * v3_l;
                    let v2_l = dl_ic2 + da2 * dl_ic1 + da3 * v3_l;
                    dl_ic1 = 2.0 * v1_l - dl_ic1;
                    dl_ic2 = 2.0 * v2_l - dl_ic2;

                    let v3_r = s_r - dr_ic2;
                    let v1_r = da1 * dr_ic1 + da2 * v3_r;
                    let v2_r = dr_ic2 + da2 * dr_ic1 + da3 * v3_r;
                    dr_ic1 = 2.0 * v1_r - dr_ic1;
                    dr_ic2 = 2.0 * v2_r - dr_ic2;

                    let det_peak = (dk * v1_l).abs().max((dk * v1_r).abs());
                    if det_peak > env_level {
                        env_level = attack_coeff * env_level + (1.0 - attack_coeff) * det_peak;
                    } else {
                        env_level = release_coeff * env_level + (1.0 - release_coeff) * det_peak;
                    }

                    let target_gr_db = if env_level > thresh_lin && inv_ratio_slope > 0.0 {
                        let env_db = 20.0 * env_level.fast_log10();
                        let overshoot = env_db - target_thresh;
                        if overshoot > 0.0 {
                            overshoot * inv_ratio_slope
                        } else {
                            0.0
                        }
                    } else {
                        0.0
                    };

                    sm_gr_db += smooth_alpha * (target_gr_db - sm_gr_db);
                    if sm_gr_db.abs() < 1e-12 {
                        sm_gr_db = 0.0;
                    }

                    let effective_gain_db = target_gain - sm_gr_db;
                    if is_unity_type && effective_gain_db.abs() <= EFFECTIVE_GAIN_SKIP_DB {
                        continue;
                    }
                    let coeffs = if effective_gain_db.abs() <= EFFECTIVE_GAIN_SKIP_DB {
                        &flat_coeffs
                    } else {
                        if !cached_gain_db.is_finite()
                            || (effective_gain_db - cached_gain_db).abs() > COEFF_GAIN_DELTA_DB
                        {
                            active_coeffs = Self::calc_band_coeffs(
                                target_freq,
                                effective_gain_db,
                                target_q,
                                filter_type,
                                self.sample_rate,
                            );
                            cached_gain_db = effective_gain_db;
                        }
                        &active_coeffs
                    };
                    pair[0] = Self::process_sample_svf(s_l, &mut eq_l, coeffs);
                    pair[1] = Self::process_sample_svf(s_r, &mut eq_r, coeffs);
                }

                self.svf_states[det_base] = BandSvfState {
                    ic1eq: f64::from(crate::dsp::zdf_ladder::flush_denormal(dl_ic1)),
                    ic2eq: f64::from(crate::dsp::zdf_ladder::flush_denormal(dl_ic2)),
                };
                self.svf_states[det_base + 1] = BandSvfState {
                    ic1eq: f64::from(crate::dsp::zdf_ladder::flush_denormal(dr_ic1)),
                    ic2eq: f64::from(crate::dsp::zdf_ladder::flush_denormal(dr_ic2)),
                };
                self.svf_states[eq_base] = eq_l;
                self.svf_states[eq_base + 1] = eq_r;
                self.envelopes[band_idx].level = if env_level.is_finite() {
                    env_level
                } else {
                    0.0
                };
                self.smoothed_gain_reduction_db[band_idx] =
                    if sm_gr_db.is_finite() { sm_gr_db } else { 0.0 };
                continue;
            }

            // General Band-Outer path (multi-channel, sidechain, or actively ramping band parameters).
            let mut cached_f = self.smoothed_band_freqs[band_idx];
            let mut cached_q = self.smoothed_band_qs[band_idx];
            let mut cached_gain_db = f32::NAN;
            let mut active_coeffs = flat_coeffs;

            for i in 0..frames {
                let prev_f = self.smoothed_band_freqs[band_idx];
                let prev_q = self.smoothed_band_qs[band_idx];
                self.smoothed_band_freqs[band_idx] +=
                    smooth_alpha * (target_freq - self.smoothed_band_freqs[band_idx]);
                self.smoothed_band_gains[band_idx] +=
                    smooth_alpha * (target_gain - self.smoothed_band_gains[band_idx]);
                self.smoothed_band_qs[band_idx] +=
                    smooth_alpha * (target_q - self.smoothed_band_qs[band_idx]);
                self.smoothed_band_threshs[band_idx] +=
                    smooth_alpha * (target_thresh - self.smoothed_band_threshs[band_idx]);
                self.smoothed_band_ratios[band_idx] +=
                    smooth_alpha * (target_ratio - self.smoothed_band_ratios[band_idx]);

                let cur_f = self.smoothed_band_freqs[band_idx];
                let cur_q = self.smoothed_band_qs[band_idx];
                if (cur_f - prev_f).abs() > 1e-3 || (cur_q - prev_q).abs() > 1e-4 {
                    det_coeffs =
                        Self::calc_band_coeffs(cur_f, 0.0, cur_q, BandType::Bell, self.sample_rate);
                    flat_coeffs =
                        Self::calc_band_coeffs(cur_f, 0.0, cur_q, filter_type, self.sample_rate);
                    cached_gain_db = f32::NAN;
                    cached_f = cur_f;
                    cached_q = cur_q;
                }

                let mut det_peak: f32 = 0.0;
                for ch in 0..channels {
                    let det_sample = if has_sidechain {
                        sc_buf.and_then(|sc| sc.get(i, ch)).unwrap_or(0.0)
                    } else {
                        let idx = i * channels + ch;
                        if idx < raw.len() { raw[idx] } else { 0.0 }
                    };
                    let det_state_idx = NUM_BANDS * channels + band_idx * channels + ch;
                    let level = Self::detect_band_level(
                        det_sample,
                        &mut self.svf_states[det_state_idx],
                        &det_coeffs,
                    );
                    det_peak = det_peak.max(level);
                }

                let env = &mut self.envelopes[band_idx];
                if det_peak > env.level {
                    env.level = attack_coeff * env.level + (1.0 - attack_coeff) * det_peak;
                } else {
                    env.level = release_coeff * env.level + (1.0 - release_coeff) * det_peak;
                }
                if !env.level.is_finite() {
                    env.level = 0.0;
                }

                let env_db = if env.level > 1e-6 {
                    20.0 * env.level.fast_log10()
                } else {
                    -120.0
                };
                let overshoot = env_db - self.smoothed_band_threshs[band_idx];
                let target_gr_db = if overshoot > 0.0 {
                    let comp_ratio = self.smoothed_band_ratios[band_idx].max(1.0);
                    overshoot * (1.0 - 1.0 / comp_ratio)
                } else {
                    0.0
                };
                self.smoothed_gain_reduction_db[band_idx] +=
                    smooth_alpha * (target_gr_db - self.smoothed_gain_reduction_db[band_idx]);
                if !self.smoothed_gain_reduction_db[band_idx].is_finite() {
                    self.smoothed_gain_reduction_db[band_idx] = 0.0;
                }

                let effective_gain_db =
                    self.smoothed_band_gains[band_idx] - self.smoothed_gain_reduction_db[band_idx];
                if is_unity_type && effective_gain_db.abs() <= EFFECTIVE_GAIN_SKIP_DB {
                    continue;
                }
                let coeffs = if effective_gain_db.abs() <= EFFECTIVE_GAIN_SKIP_DB {
                    &flat_coeffs
                } else {
                    if !cached_gain_db.is_finite()
                        || (effective_gain_db - cached_gain_db).abs() > COEFF_GAIN_DELTA_DB
                        || (cur_f - cached_f).abs() > 1e-3
                        || (cur_q - cached_q).abs() > 1e-4
                    {
                        active_coeffs = Self::calc_band_coeffs(
                            cur_f,
                            effective_gain_db,
                            cur_q,
                            filter_type,
                            self.sample_rate,
                        );
                        cached_gain_db = effective_gain_db;
                        cached_f = cur_f;
                        cached_q = cur_q;
                    }
                    &active_coeffs
                };

                for ch in 0..channels {
                    let idx = i * channels + ch;
                    if idx < raw.len() {
                        let state_idx = band_idx * channels + ch;
                        raw[idx] = Self::process_sample_svf(
                            raw[idx],
                            &mut self.svf_states[state_idx],
                            coeffs,
                        );
                    }
                }
            }
        }

        if let Some(sc) = inputs.sidechain {
            pool.return_audio_buffer(sc);
        }
        outputs.set_out(audio_in, pool);
    }
}
