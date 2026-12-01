use alloc::{vec, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::{
    dsp::ParameterSmoother,
    fast_math::{FastMathExt, ext::MissingFloatExt},
    graph::{AudioBufferPool, ProcessContext},
};

mod crossover;

use crossover::{SplitHistory, SplitKernels};

#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
const DEFAULT_MAX_CHANNELS: usize = 2;
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const DEFAULT_MAX_CHANNELS: usize = 8;
const DEFAULT_SAMPLE_RATE: f32 = 48_000.0;
const DEFAULT_CHANNELS: usize = 2;

pub const PARAM_CROSSOVER1: &str = "crossover1";
pub const PARAM_LOW_CROSSOVER: &str = "low_crossover";
pub const PARAM_XOVER1: &str = "xover1";
pub const PARAM_LOW_MID_CROSSOVER: &str = "low_mid_crossover";
pub const PARAM_CROSSOVER2: &str = "crossover2";
pub const PARAM_HIGH_CROSSOVER: &str = "high_crossover";
pub const PARAM_XOVER2: &str = "xover2";
pub const PARAM_MID_HIGH_CROSSOVER: &str = "mid_high_crossover";

pub const PARAM_L_THRESH: &str = "l_thresh";
pub const PARAM_L_THRESHOLD: &str = "l_threshold";
pub const PARAM_LOW_THRESH: &str = "low_thresh";
pub const PARAM_LOW_THRESHOLD: &str = "low_threshold";
pub const PARAM_BAND1_THRESH: &str = "band1_thresh";
pub const PARAM_BAND1_THRESHOLD: &str = "band1_threshold";
pub const PARAM_L_RATIO: &str = "l_ratio";
pub const PARAM_LOW_RATIO: &str = "low_ratio";
pub const PARAM_BAND1_RATIO: &str = "band1_ratio";
pub const PARAM_L_ATTACK: &str = "l_attack";
pub const PARAM_LOW_ATTACK: &str = "low_attack";
pub const PARAM_BAND1_ATTACK: &str = "band1_attack";
pub const PARAM_L_RELEASE: &str = "l_release";
pub const PARAM_LOW_RELEASE: &str = "low_release";
pub const PARAM_BAND1_RELEASE: &str = "band1_release";
pub const PARAM_L_MAKEUP: &str = "l_makeup";
pub const PARAM_L_GAIN: &str = "l_gain";
pub const PARAM_LOW_MAKEUP: &str = "low_makeup";
pub const PARAM_LOW_GAIN: &str = "low_gain";
pub const PARAM_BAND1_MAKEUP: &str = "band1_makeup";
pub const PARAM_BAND1_GAIN: &str = "band1_gain";
pub const PARAM_L_KNEE: &str = "l_knee";
pub const PARAM_LOW_KNEE: &str = "low_knee";
pub const PARAM_BAND1_KNEE: &str = "band1_knee";

pub const PARAM_M_THRESH: &str = "m_thresh";
pub const PARAM_M_THRESHOLD: &str = "m_threshold";
pub const PARAM_MID_THRESH: &str = "mid_thresh";
pub const PARAM_MID_THRESHOLD: &str = "mid_threshold";
pub const PARAM_BAND2_THRESH: &str = "band2_thresh";
pub const PARAM_BAND2_THRESHOLD: &str = "band2_threshold";
pub const PARAM_M_RATIO: &str = "m_ratio";
pub const PARAM_MID_RATIO: &str = "mid_ratio";
pub const PARAM_BAND2_RATIO: &str = "band2_ratio";
pub const PARAM_M_ATTACK: &str = "m_attack";
pub const PARAM_MID_ATTACK: &str = "mid_attack";
pub const PARAM_BAND2_ATTACK: &str = "band2_attack";
pub const PARAM_M_RELEASE: &str = "m_release";
pub const PARAM_MID_RELEASE: &str = "mid_release";
pub const PARAM_BAND2_RELEASE: &str = "band2_release";
pub const PARAM_M_MAKEUP: &str = "m_makeup";
pub const PARAM_M_GAIN: &str = "m_gain";
pub const PARAM_MID_MAKEUP: &str = "mid_makeup";
pub const PARAM_MID_GAIN: &str = "mid_gain";
pub const PARAM_BAND2_MAKEUP: &str = "band2_makeup";
pub const PARAM_BAND2_GAIN: &str = "band2_gain";
pub const PARAM_M_KNEE: &str = "m_knee";
pub const PARAM_MID_KNEE: &str = "mid_knee";
pub const PARAM_BAND2_KNEE: &str = "band2_knee";

pub const PARAM_H_THRESH: &str = "h_thresh";
pub const PARAM_H_THRESHOLD: &str = "h_threshold";
pub const PARAM_HIGH_THRESH: &str = "high_thresh";
pub const PARAM_HIGH_THRESHOLD: &str = "high_threshold";
pub const PARAM_BAND3_THRESH: &str = "band3_thresh";
pub const PARAM_BAND3_THRESHOLD: &str = "band3_threshold";
pub const PARAM_H_RATIO: &str = "h_ratio";
pub const PARAM_HIGH_RATIO: &str = "high_ratio";
pub const PARAM_BAND3_RATIO: &str = "band3_ratio";
pub const PARAM_H_ATTACK: &str = "h_attack";
pub const PARAM_HIGH_ATTACK: &str = "high_attack";
pub const PARAM_BAND3_ATTACK: &str = "band3_attack";
pub const PARAM_H_RELEASE: &str = "h_release";
pub const PARAM_HIGH_RELEASE: &str = "high_release";
pub const PARAM_BAND3_RELEASE: &str = "band3_release";
pub const PARAM_H_MAKEUP: &str = "h_makeup";
pub const PARAM_H_GAIN: &str = "h_gain";
pub const PARAM_HIGH_MAKEUP: &str = "high_makeup";
pub const PARAM_HIGH_GAIN: &str = "high_gain";
pub const PARAM_BAND3_MAKEUP: &str = "band3_makeup";
pub const PARAM_BAND3_GAIN: &str = "band3_gain";
pub const PARAM_H_KNEE: &str = "h_knee";
pub const PARAM_HIGH_KNEE: &str = "high_knee";
pub const PARAM_BAND3_KNEE: &str = "band3_knee";

pub const PARAM_LOOKAHEAD: &str = "lookahead";
pub const PARAM_LOOKAHEAD_MS: &str = "lookahead_ms";
pub const PARAM_BYPASS: &str = "bypass";
pub const PARAM_MIX: &str = "mix";

/// Serialized state for the Multi-band Compressor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MultibandCompressorState {
    pub crossover1: f32,
    pub crossover2: f32,
    pub l_thresh: f32,
    pub l_ratio: f32,
    pub l_attack: f32,
    pub l_release: f32,
    pub l_makeup: f32,
    pub l_knee: f32,
    pub m_thresh: f32,
    pub m_ratio: f32,
    pub m_attack: f32,
    pub m_release: f32,
    pub m_makeup: f32,
    pub m_knee: f32,
    pub h_thresh: f32,
    pub h_ratio: f32,
    pub h_attack: f32,
    pub h_release: f32,
    pub h_makeup: f32,
    pub h_knee: f32,
    pub lookahead: f32,
    pub bypass: f32,
}

impl Default for MultibandCompressorState {
    fn default() -> Self {
        Self {
            crossover1: 200.0,
            crossover2: 2000.0,
            l_thresh: 0.0,
            l_ratio: 1.0,
            l_attack: 20.0,
            l_release: 200.0,
            l_makeup: 0.0,
            l_knee: 0.0,
            m_thresh: 0.0,
            m_ratio: 1.0,
            m_attack: 20.0,
            m_release: 200.0,
            m_makeup: 0.0,
            m_knee: 0.0,
            h_thresh: 0.0,
            h_ratio: 1.0,
            h_attack: 20.0,
            h_release: 200.0,
            h_makeup: 0.0,
            h_knee: 0.0,
            lookahead: 0.0,
            bypass: 0.0,
        }
    }
}

#[cfg(test)]
const DEFAULT_RMS_ALPHA: f32 = 0.15;
const RMS_DETECTOR_TAU_MS: f32 = 0.15;
const MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;
const MS_TO_SECONDS: f32 = 0.001;
const PEAK_BLEND_WEIGHT: f32 = 0.7;
const RMS_BLEND_WEIGHT: f32 = 0.3;
const UPWARD_FLOOR_DB: f32 = -72.0;
const MAX_UPWARD_SLOPE: f32 = 0.9;
const MAX_UPWARD_BOOST_DB: f32 = 18.0;
/// Largest look-ahead the `lookahead` port accepts.
const MAX_LOOKAHEAD_MS: f32 = 5.0;
/// Control values above this switch `bypass` on.
const BYPASS_THRESHOLD: f32 = 0.5;
/// Time constant of the processed ↔ bypassed crossfade.
const BYPASS_CROSSFADE_SECONDS: f32 = 0.005;
/// Crossfade position while compressing.
const PROCESSED_MIX: f32 = 1.0;
/// Crossfade position while bypassed (delayed, unprocessed bands).
const BYPASSED_MIX: f32 = 0.0;
/// Maximum deviation from `1.0` ratio considered neutral (excludes both downward `> 1` and upward `< 1` compression).
const NEUTRAL_RATIO_EPSILON: f32 = 1.0e-4;
/// Maximum makeup gain (`|dB|`) or gain-reduction envelope (`|dB|`) considered neutral unity.
const NEUTRAL_DB_EPSILON: f32 = 1.0e-4;
/// Maximum crossfade residual (`|wet_mix - target|`) considered settled.
const SETTLED_WET_EPSILON: f32 = 1.0e-6;

/// Power-of-two look-ahead ring length holding [`MAX_LOOKAHEAD_MS`] at `sample_rate`.
fn lookahead_capacity(sample_rate: f32) -> usize {
    (MissingFloatExt::ceil(MAX_LOOKAHEAD_MS * MS_TO_SECONDS * sample_rate.max(MIN_SAMPLE_RATE_HZ))
        as usize
        + 1)
    .next_power_of_two()
}

#[derive(Debug, Clone)]
struct CompressorBand {
    envelope: f32,
    rms_state: f32,
    smoothed_makeup_db: f32,
    smoother_initialized: bool,
    /// Look-ahead ring (power-of-two length).
    history: Vec<f32>,
    write_idx: usize,
}

impl Default for CompressorBand {
    fn default() -> Self {
        Self::with_lookahead_capacity(lookahead_capacity(DEFAULT_SAMPLE_RATE))
    }
}

struct CompressorParams {
    threshold_db: f32,
    ratio: f32,
    attack_coeff: f32,
    release_coeff: f32,
    makeup_db: f32,
    knee_db: f32,
    lookahead_samples: usize,
    auto_makeup: f32,
}

impl CompressorBand {
    fn with_lookahead_capacity(capacity: usize) -> Self {
        Self {
            envelope: 0.0,
            rms_state: 0.0,
            smoothed_makeup_db: 0.0,
            smoother_initialized: false,
            history: vec![0.0; capacity.next_power_of_two()],
            write_idx: 0,
        }
    }

    fn reset(&mut self) {
        self.envelope = 0.0;
        self.rms_state = 0.0;
        self.smoother_initialized = false;
        self.history.fill(0.0);
        self.write_idx = 0;
    }

    #[inline(always)]
    fn compute_gain_with_bounds(
        &mut self,
        abs_in: f32,
        params: &CompressorParams,
        alpha_rms: f32,
        thresh_linear: f32,
        settled_makeup_linear: f32,
    ) -> f32 {
        self.rms_state = self.rms_state * (1.0 - alpha_rms) + (abs_in * abs_in) * alpha_rms;
        if !self.rms_state.is_finite() {
            self.rms_state = 0.0;
        }
        let rms_val = self.rms_state.fast_sqrt();

        // Blend RMS leveling with peak follower for transparent dynamics without pumping
        let env_in = PEAK_BLEND_WEIGHT * abs_in + RMS_BLEND_WEIGHT * rms_val;
        let comp_ratio = params.ratio.max(1.0);
        let target_gr = if params.ratio >= 1.0 && env_in <= thresh_linear {
            0.0_f32
        } else {
            let det_in_db = if env_in > 1e-6 {
                20.0 * env_in.fast_log10()
            } else {
                -120.0
            };

            let overshoot = det_in_db - params.threshold_db;
            let mut gr = 0.0_f32;
            if params.ratio > 0.0
                && params.ratio < 1.0
                && overshoot < 0.0
                && det_in_db > UPWARD_FLOOR_DB
            {
                let upward_slope = (1.0 - params.ratio).clamp(0.0, MAX_UPWARD_SLOPE);
                gr = (overshoot * upward_slope).max(-MAX_UPWARD_BOOST_DB);
            } else if params.knee_db > 0.001 {
                let half_knee = params.knee_db * 0.5;
                let slope = 1.0 - 1.0 / comp_ratio;
                if overshoot > half_knee {
                    gr = overshoot * slope;
                } else if overshoot > -half_knee {
                    let diff = overshoot + half_knee;
                    gr = slope * ((diff * diff) / (2.0 * params.knee_db));
                }
            } else if overshoot > 0.0 {
                gr = overshoot * (1.0 - 1.0 / comp_ratio);
            }
            gr
        };

        if target_gr.abs() > self.envelope.abs() {
            self.envelope =
                params.attack_coeff * self.envelope + (1.0 - params.attack_coeff) * target_gr;
        } else {
            self.envelope =
                params.release_coeff * self.envelope + (1.0 - params.release_coeff) * target_gr;
        }
        if !self.envelope.is_finite() {
            self.envelope = 0.0;
        }

        if self.smoother_initialized {
            self.smoothed_makeup_db += 0.025 * (params.makeup_db - self.smoothed_makeup_db);
        } else {
            self.smoothed_makeup_db = params.makeup_db;
            self.smoother_initialized = true;
        }
        if params.auto_makeup <= 0.5
            && self.envelope.abs() <= 1e-6
            && (self.smoothed_makeup_db - params.makeup_db).abs() <= 1e-6
        {
            return settled_makeup_linear;
        }
        let mut final_gain_db = self.smoothed_makeup_db - self.envelope;
        if params.auto_makeup > 0.5 {
            let auto_makeup_db = -params.threshold_db * (1.0 - 1.0 / comp_ratio);
            final_gain_db += auto_makeup_db;
        }
        crate::fast_math::db_to_linear(final_gain_db)
    }

    /// Delays `input` by `lookahead_samples` (< history length) and returns the delayed
    /// sample and the delayed sample times `final_gain`.
    #[inline(always)]
    fn apply_gain(&mut self, input: f32, final_gain: f32, lookahead_samples: usize) -> (f32, f32) {
        if lookahead_samples == 0 {
            return (input, input * final_gain);
        }
        let len = self.history.len();
        self.history[self.write_idx] = input;
        let delayed = self.history[(self.write_idx + len - lookahead_samples) & (len - 1)];
        self.write_idx = (self.write_idx + 1) & (len - 1);
        (delayed, delayed * final_gain)
    }

    #[cfg(test)]
    fn process_sample(&mut self, input: f32, params: &CompressorParams) -> f32 {
        let thresh_lin = crate::fast_math::db_to_linear(params.threshold_db - 0.5 * params.knee_db);
        let makeup_lin = crate::fast_math::db_to_linear(params.makeup_db);
        let final_gain = self.compute_gain_with_bounds(
            input.abs(),
            params,
            DEFAULT_RMS_ALPHA,
            thresh_lin,
            makeup_lin,
        );
        self.apply_gain(input, final_gain, params.lookahead_samples)
            .1
    }
}

use audio_engine_macros::audio_node;

/// A three-band compressor with adjustable crossovers and lookahead.
///
/// Linear-phase FIR splits make the band sum reconstruct the input exactly, so neutral
/// settings are transparent apart from the reported latency. Bypass crossfades to the
/// delayed, unprocessed bands, so latency never changes.
#[audio_node]
#[node(
    name = "Multiband Compressor",
    doc = "docs/modules/multiband_compressor.md",
    manual_state
)]
#[inputs(
    r#in(Audio, required, doc = "Stereo Input"),
    crossover1(Control, default = 200.0, min = 20.0, max = 1000.0, unit = "Hz", doc = "Low-Mid Crossover"),
    crossover2(Control, default = 2000.0, min = 500.0, max = 15000.0, unit = "Hz", doc = "Mid-High Crossover"),

    l_thresh(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "Low Threshold"),
    l_ratio(Control, default = 1.0, min = 0.1, max = 20.0, doc = "Low Ratio"),
    l_attack(Control, default = 20.0, min = 0.1, max = 200.0, unit = "ms", doc = "Low Attack"),
    l_release(Control, default = 200.0, min = 10.0, max = 1000.0, unit = "ms", doc = "Low Release"),
    l_makeup(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "Low Makeup"),
    l_knee(Control, default = 0.0, min = 0.0, max = 12.0, unit = "dB", doc = "Low Knee"),

    m_thresh(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "Mid Threshold"),
    m_ratio(Control, default = 1.0, min = 0.1, max = 20.0, doc = "Mid Ratio"),
    m_attack(Control, default = 20.0, min = 0.1, max = 200.0, unit = "ms", doc = "Mid Attack"),
    m_release(Control, default = 200.0, min = 10.0, max = 1000.0, unit = "ms", doc = "Mid Release"),
    m_makeup(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "Mid Makeup"),
    m_knee(Control, default = 0.0, min = 0.0, max = 12.0, unit = "dB", doc = "Mid Knee"),

    h_thresh(Control, default = 0.0, min = -60.0, max = 0.0, unit = "dB", doc = "High Threshold"),
    h_ratio(Control, default = 1.0, min = 0.1, max = 20.0, doc = "High Ratio"),
    h_attack(Control, default = 20.0, min = 0.1, max = 200.0, unit = "ms", doc = "High Attack"),
    h_release(Control, default = 200.0, min = 10.0, max = 1000.0, unit = "ms", doc = "High Release"),
    h_makeup(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB", doc = "High Makeup"),
    h_knee(Control, default = 0.0, min = 0.0, max = 12.0, unit = "dB", doc = "High Knee"),

    lookahead(Control, default = 0.0, min = 0.0, max = 5.0, unit = "ms", doc = "Lookahead"),
    bypass(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Bypass Compressor (0=Active, 1=Bypassed)")
)]
#[outputs(
    out(Audio, required, doc = "Combined Output (sum of all bands)"),
    low(Audio, doc = "Low Band Output"),
    mid(Audio, doc = "Mid Band Output"),
    high(Audio, doc = "High Band Output")
)]
#[derive(Debug)]
pub struct MultibandCompressorNode {
    pub crossover1: f32,
    pub crossover2: f32,
    pub l_thresh: f32,
    pub l_ratio: f32,
    pub l_attack: f32,
    pub l_release: f32,
    pub l_makeup: f32,
    pub l_knee: f32,
    pub m_thresh: f32,
    pub m_ratio: f32,
    pub m_attack: f32,
    pub m_release: f32,
    pub m_makeup: f32,
    pub m_knee: f32,
    pub h_thresh: f32,
    pub h_ratio: f32,
    pub h_attack: f32,
    pub h_release: f32,
    pub h_makeup: f32,
    pub h_knee: f32,
    pub lookahead: f32,
    pub bypass: f32,

    split_kernels: SplitKernels,
    split_histories: Vec<SplitHistory>,
    last_crossover1: f32,
    last_crossover2: f32,
    last_sr: f32,
    bands: Vec<[CompressorBand; 3]>,
    /// 1 = compressed bands, 0 = delayed unprocessed bands (bypass).
    wet_mix: ParameterSmoother,
    /// Set after construction/reset so the first block starts the crossfade on target.
    fresh: bool,
    /// Lowest linear gain reduction per band (`[low, mid, high]`, `1.0` = 0 dB reduction) in the latest block.
    min_band_gr: [f32; 3],
    /// Cached sample rate for `wet_mix` crossfade coefficient updates.
    last_smoother_sr: f32,
    /// Previous block's lookahead length in frames (used to clear ring on `> 0 -> 0` transition).
    last_lookahead_samples: usize,
    /// Non-silent frames processed on the algebraic neutral fast-path for warm RMS seeding on wake.
    fast_path_active_frames: usize,
    /// Uses a compact 255-tap (~2.65 ms) linear-phase crossover for live low-latency instruments.
    pub low_latency: bool,
    /// Forces full 3-band FIR evaluation even when neutral/bypassed (used for parity verification).
    pub force_band_split: bool,
}

impl Default for MultibandCompressorNode {
    fn default() -> Self {
        Self::with_latency_mode(cfg!(any(target_os = "none", feature = "embedded-dsp")))
    }
}

impl MultibandCompressorNode {
    /// Constructs a low-latency (`~2.65 ms` linear-phase FIR) multiband compressor for live hardware/groovebox chains.
    #[must_use]
    pub fn new_low_latency() -> Self {
        Self::with_latency_mode(true)
    }

    fn with_latency_mode(low_latency: bool) -> Self {
        let mut node = Self {
            crossover1: 200.0,
            crossover2: 2000.0,
            l_thresh: 0.0,
            l_ratio: 1.0,
            l_attack: 20.0,
            l_release: 200.0,
            l_makeup: 0.0,
            l_knee: 0.0,
            m_thresh: 0.0,
            m_ratio: 1.0,
            m_attack: 20.0,
            m_release: 200.0,
            m_makeup: 0.0,
            m_knee: 0.0,
            h_thresh: 0.0,
            h_ratio: 1.0,
            h_attack: 20.0,
            h_release: 200.0,
            h_makeup: 0.0,
            h_knee: 0.0,
            lookahead: 0.0,
            bypass: 0.0,
            split_kernels: SplitKernels::new_with_mode(DEFAULT_SAMPLE_RATE, low_latency),
            split_histories: Vec::with_capacity(DEFAULT_MAX_CHANNELS),
            last_crossover1: 0.0,
            last_crossover2: 0.0,
            last_sr: 0.0,
            bands: Vec::with_capacity(DEFAULT_MAX_CHANNELS),
            wet_mix: ParameterSmoother::new_with_time_constant_f32(
                PROCESSED_MIX,
                BYPASS_CROSSFADE_SECONDS,
                DEFAULT_SAMPLE_RATE,
            ),
            fresh: true,
            min_band_gr: [1.0; 3],
            last_smoother_sr: DEFAULT_SAMPLE_RATE,
            last_lookahead_samples: 0,
            fast_path_active_frames: 0,
            low_latency,
            force_band_split: false,
        };
        node.configure(DEFAULT_SAMPLE_RATE, DEFAULT_CHANNELS);
        node
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate).max(MIN_SAMPLE_RATE_HZ);
        let channels = self.split_histories.len().max(DEFAULT_CHANNELS);
        self.configure(sr, channels);
        self.reset_impl();
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        const ACTIVE_GR_EPSILON: f32 = 0.001;
        const UNTOUCHED_LIMITER_SLOT: f32 = 1.0;
        let [low_gr, mid_gr, high_gr] = self.min_band_gr;
        if (1.0 - low_gr) > ACTIVE_GR_EPSILON
            || (1.0 - mid_gr) > ACTIVE_GR_EPSILON
            || (1.0 - high_gr) > ACTIVE_GR_EPSILON
        {
            Some(crate::status::StatusUpdate::CompressorMeters([
                low_gr,
                mid_gr,
                high_gr,
                UNTOUCHED_LIMITER_SLOT,
            ]))
        } else {
            None
        }
    }
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }
    /// Band-split delay plus look-ahead, in samples. Bypass runs through the same delay,
    /// so the value holds in every state.
    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        let sr = if self.last_sr > 0.0 {
            self.last_sr
        } else {
            DEFAULT_SAMPLE_RATE
        };
        (self.split_kernels.center() + self.lookahead_frames(sr)) as u32
    }

    /// Look-ahead in frames, limited to the band rings (shared by processing and latency).
    fn lookahead_frames(&self, sr: f32) -> usize {
        let requested = (self.lookahead.clamp(0.0, MAX_LOOKAHEAD_MS) * MS_TO_SECONDS * sr)
            .fast_round()
            .max(0.0) as usize;
        let capacity = self.bands.first().map_or(1, |bands| bands[0].history.len());
        requested.min(capacity - 1)
    }
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::SetBypass(b) = message {
            self.bypass = if b { 1.0 } else { 0.0 };
        }
    }
    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    /// Sets a parameter on `MultibandCompressorNode` using canonical or alias names.
    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        let Some(v) = value.as_control().filter(|v| v.is_finite()) else {
            return;
        };
        match name {
            PARAM_CROSSOVER1 | PARAM_LOW_CROSSOVER | PARAM_XOVER1 | PARAM_LOW_MID_CROSSOVER => {
                self.crossover1 = v.clamp(20.0, 1000.0);
            }
            PARAM_CROSSOVER2 | PARAM_HIGH_CROSSOVER | PARAM_XOVER2 | PARAM_MID_HIGH_CROSSOVER => {
                self.crossover2 = v.clamp(500.0, 15000.0);
            }
            PARAM_L_THRESH
            | PARAM_L_THRESHOLD
            | PARAM_LOW_THRESH
            | PARAM_LOW_THRESHOLD
            | PARAM_BAND1_THRESH
            | PARAM_BAND1_THRESHOLD => self.l_thresh = v.clamp(-60.0, 0.0),
            PARAM_L_RATIO | PARAM_LOW_RATIO | PARAM_BAND1_RATIO => {
                self.l_ratio = v.clamp(0.1, 20.0);
            }
            PARAM_L_ATTACK | PARAM_LOW_ATTACK | PARAM_BAND1_ATTACK => {
                self.l_attack = v.clamp(0.1, 200.0);
            }
            PARAM_L_RELEASE | PARAM_LOW_RELEASE | PARAM_BAND1_RELEASE => {
                self.l_release = v.clamp(10.0, 1000.0);
            }
            PARAM_L_MAKEUP | PARAM_L_GAIN | PARAM_LOW_MAKEUP | PARAM_LOW_GAIN
            | PARAM_BAND1_MAKEUP | PARAM_BAND1_GAIN => self.l_makeup = v.clamp(-24.0, 24.0),
            PARAM_L_KNEE | PARAM_LOW_KNEE | PARAM_BAND1_KNEE => self.l_knee = v.clamp(0.0, 12.0),
            PARAM_M_THRESH
            | PARAM_M_THRESHOLD
            | PARAM_MID_THRESH
            | PARAM_MID_THRESHOLD
            | PARAM_BAND2_THRESH
            | PARAM_BAND2_THRESHOLD => self.m_thresh = v.clamp(-60.0, 0.0),
            PARAM_M_RATIO | PARAM_MID_RATIO | PARAM_BAND2_RATIO => {
                self.m_ratio = v.clamp(0.1, 20.0);
            }
            PARAM_M_ATTACK | PARAM_MID_ATTACK | PARAM_BAND2_ATTACK => {
                self.m_attack = v.clamp(0.1, 200.0);
            }
            PARAM_M_RELEASE | PARAM_MID_RELEASE | PARAM_BAND2_RELEASE => {
                self.m_release = v.clamp(10.0, 1000.0);
            }
            PARAM_M_MAKEUP | PARAM_M_GAIN | PARAM_MID_MAKEUP | PARAM_MID_GAIN
            | PARAM_BAND2_MAKEUP | PARAM_BAND2_GAIN => self.m_makeup = v.clamp(-24.0, 24.0),
            PARAM_M_KNEE | PARAM_MID_KNEE | PARAM_BAND2_KNEE => self.m_knee = v.clamp(0.0, 12.0),
            PARAM_H_THRESH
            | PARAM_H_THRESHOLD
            | PARAM_HIGH_THRESH
            | PARAM_HIGH_THRESHOLD
            | PARAM_BAND3_THRESH
            | PARAM_BAND3_THRESHOLD => self.h_thresh = v.clamp(-60.0, 0.0),
            PARAM_H_RATIO | PARAM_HIGH_RATIO | PARAM_BAND3_RATIO => {
                self.h_ratio = v.clamp(0.1, 20.0);
            }
            PARAM_H_ATTACK | PARAM_HIGH_ATTACK | PARAM_BAND3_ATTACK => {
                self.h_attack = v.clamp(0.1, 200.0);
            }
            PARAM_H_RELEASE | PARAM_HIGH_RELEASE | PARAM_BAND3_RELEASE => {
                self.h_release = v.clamp(10.0, 1000.0);
            }
            PARAM_H_MAKEUP | PARAM_H_GAIN | PARAM_HIGH_MAKEUP | PARAM_HIGH_GAIN
            | PARAM_BAND3_MAKEUP | PARAM_BAND3_GAIN => self.h_makeup = v.clamp(-24.0, 24.0),
            PARAM_H_KNEE | PARAM_HIGH_KNEE | PARAM_BAND3_KNEE => self.h_knee = v.clamp(0.0, 12.0),
            PARAM_LOOKAHEAD | PARAM_LOOKAHEAD_MS => {
                self.lookahead = v.clamp(0.0, MAX_LOOKAHEAD_MS);
            }
            PARAM_BYPASS => self.bypass = v.clamp(0.0, 1.0),
            PARAM_MIX => self.bypass = if v <= 0.0 { 1.0 } else { 0.0 },
            other => crate::logging::warn!(
                "Unknown parameter in MultibandCompressorNode::set_parameter_impl: {other}"
            ),
        }
    }

    /// Gets a parameter value from `MultibandCompressorNode` using canonical or alias names.
    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        let v = match name {
            PARAM_CROSSOVER1 | PARAM_LOW_CROSSOVER | PARAM_XOVER1 | PARAM_LOW_MID_CROSSOVER => {
                Some(self.crossover1)
            }
            PARAM_CROSSOVER2 | PARAM_HIGH_CROSSOVER | PARAM_XOVER2 | PARAM_MID_HIGH_CROSSOVER => {
                Some(self.crossover2)
            }
            PARAM_L_THRESH
            | PARAM_L_THRESHOLD
            | PARAM_LOW_THRESH
            | PARAM_LOW_THRESHOLD
            | PARAM_BAND1_THRESH
            | PARAM_BAND1_THRESHOLD => Some(self.l_thresh),
            PARAM_L_RATIO | PARAM_LOW_RATIO | PARAM_BAND1_RATIO => Some(self.l_ratio),
            PARAM_L_ATTACK | PARAM_LOW_ATTACK | PARAM_BAND1_ATTACK => Some(self.l_attack),
            PARAM_L_RELEASE | PARAM_LOW_RELEASE | PARAM_BAND1_RELEASE => Some(self.l_release),
            PARAM_L_MAKEUP | PARAM_L_GAIN | PARAM_LOW_MAKEUP | PARAM_LOW_GAIN
            | PARAM_BAND1_MAKEUP | PARAM_BAND1_GAIN => Some(self.l_makeup),
            PARAM_L_KNEE | PARAM_LOW_KNEE | PARAM_BAND1_KNEE => Some(self.l_knee),
            PARAM_M_THRESH
            | PARAM_M_THRESHOLD
            | PARAM_MID_THRESH
            | PARAM_MID_THRESHOLD
            | PARAM_BAND2_THRESH
            | PARAM_BAND2_THRESHOLD => Some(self.m_thresh),
            PARAM_M_RATIO | PARAM_MID_RATIO | PARAM_BAND2_RATIO => Some(self.m_ratio),
            PARAM_M_ATTACK | PARAM_MID_ATTACK | PARAM_BAND2_ATTACK => Some(self.m_attack),
            PARAM_M_RELEASE | PARAM_MID_RELEASE | PARAM_BAND2_RELEASE => Some(self.m_release),
            PARAM_M_MAKEUP | PARAM_M_GAIN | PARAM_MID_MAKEUP | PARAM_MID_GAIN
            | PARAM_BAND2_MAKEUP | PARAM_BAND2_GAIN => Some(self.m_makeup),
            PARAM_M_KNEE | PARAM_MID_KNEE | PARAM_BAND2_KNEE => Some(self.m_knee),
            PARAM_H_THRESH
            | PARAM_H_THRESHOLD
            | PARAM_HIGH_THRESH
            | PARAM_HIGH_THRESHOLD
            | PARAM_BAND3_THRESH
            | PARAM_BAND3_THRESHOLD => Some(self.h_thresh),
            PARAM_H_RATIO | PARAM_HIGH_RATIO | PARAM_BAND3_RATIO => Some(self.h_ratio),
            PARAM_H_ATTACK | PARAM_HIGH_ATTACK | PARAM_BAND3_ATTACK => Some(self.h_attack),
            PARAM_H_RELEASE | PARAM_HIGH_RELEASE | PARAM_BAND3_RELEASE => Some(self.h_release),
            PARAM_H_MAKEUP | PARAM_H_GAIN | PARAM_HIGH_MAKEUP | PARAM_HIGH_GAIN
            | PARAM_BAND3_MAKEUP | PARAM_BAND3_GAIN => Some(self.h_makeup),
            PARAM_H_KNEE | PARAM_HIGH_KNEE | PARAM_BAND3_KNEE => Some(self.h_knee),
            PARAM_LOOKAHEAD | PARAM_LOOKAHEAD_MS => Some(self.lookahead),
            PARAM_BYPASS => Some(self.bypass),
            PARAM_MIX => Some(if self.bypass > 0.5 { 0.0 } else { 1.0 }),
            _ => None,
        };
        v.map(crate::graph::DataValue::Control)
    }

    pub fn reset_impl(&mut self) {
        for history in &mut self.split_histories {
            history.reset();
        }
        for band in self.bands.iter_mut().flatten() {
            band.reset();
        }
        self.min_band_gr = [1.0; 3];
        self.last_lookahead_samples = 0;
        self.fast_path_active_frames = 0;
        self.fresh = true;
    }

    #[inline]
    fn can_use_algebraic_delay_fast_path(&self, channels: usize, lookahead_samples: usize) -> bool {
        if self.force_band_split
            || !self.low_latency
            || lookahead_samples != 0
            || !self.wet_mix.is_settled()
        {
            return false;
        }
        if self.bypass > BYPASS_THRESHOLD {
            return self.wet_mix.current <= SETTLED_WET_EPSILON;
        }
        (self.wet_mix.current - PROCESSED_MIX).abs() <= SETTLED_WET_EPSILON
            && (self.l_ratio - 1.0).abs() <= NEUTRAL_RATIO_EPSILON
            && (self.m_ratio - 1.0).abs() <= NEUTRAL_RATIO_EPSILON
            && (self.h_ratio - 1.0).abs() <= NEUTRAL_RATIO_EPSILON
            && self.l_makeup.abs() <= NEUTRAL_DB_EPSILON
            && self.m_makeup.abs() <= NEUTRAL_DB_EPSILON
            && self.h_makeup.abs() <= NEUTRAL_DB_EPSILON
            && self.bands.iter().take(channels).flatten().all(|b| {
                b.envelope.abs() <= NEUTRAL_DB_EPSILON
                    && (!b.smoother_initialized || b.smoothed_makeup_db.abs() <= NEUTRAL_DB_EPSILON)
            })
    }

    pub fn process(
        &mut self,
        inputs: MultibandCompressorNodeInputs,
        outputs: &mut MultibandCompressorNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.sync_inputs(&inputs);
        self.min_band_gr = [1.0; 3];

        let sr = crate::fast_math::sample_rate_f32(context.sample_rate).max(MIN_SAMPLE_RATE_HZ);
        let channels = context.channels;
        self.configure(sr, channels);
        self.begin_crossfade(sr);

        let lookahead_samples = self.lookahead_frames(sr);
        if self.last_lookahead_samples != 0 && lookahead_samples == 0 {
            for band in self.bands.iter_mut().flatten() {
                band.history.fill(0.0);
                band.write_idx = 0;
            }
        }
        self.last_lookahead_samples = lookahead_samples;

        if self.can_use_algebraic_delay_fast_path(channels, lookahead_samples) {
            let mut out_combined = if let Some(mut inp) = inputs.r#in {
                let in_is_silent = inp.is_silent() || inp.gain() == 0.0;
                if in_is_silent {
                    self.fast_path_active_frames = 0;
                } else {
                    self.fast_path_active_frames =
                        self.fast_path_active_frames.saturating_add(frames);
                }
                if in_is_silent
                    && self
                        .split_histories
                        .iter()
                        .take(channels)
                        .all(SplitHistory::is_silent)
                {
                    if !inp.is_silent() {
                        inp.make_silent();
                    }
                    inp.ensure_size(frames, channels);
                    inp
                } else {
                    inp.bake_gain();
                    inp.ensure_size(frames, channels);
                    let mut delayed = pool.get_audio_buffer_zeroed(frames, channels);
                    let in_raw = inp.as_raw();
                    let out_raw = delayed.as_raw_mut();
                    for ch in 0..channels.min(self.split_histories.len()) {
                        self.split_histories[ch].push_delay_only_strided(
                            in_raw,
                            in_is_silent,
                            ch,
                            channels,
                            frames,
                            out_raw,
                        );
                    }
                    pool.return_audio_buffer(inp);
                    delayed
                }
            } else {
                self.fast_path_active_frames = 0;
                let mut silent_out = pool.get_audio_buffer_zeroed(frames, channels);
                if !self
                    .split_histories
                    .iter()
                    .take(channels)
                    .all(SplitHistory::is_silent)
                {
                    let out_raw = silent_out.as_raw_mut();
                    for ch in 0..channels.min(self.split_histories.len()) {
                        self.split_histories[ch].push_delay_only_strided(
                            &[],
                            true,
                            ch,
                            channels,
                            frames,
                            out_raw,
                        );
                    }
                }
                silent_out
            };
            if out_combined.frames() != frames || out_combined.channels() != channels {
                out_combined.ensure_size(frames, channels);
            }
            outputs.set_out(out_combined, pool);
            outputs.set_low(crate::graph::DataValue::Control(0.0), pool);
            outputs.set_mid(crate::graph::DataValue::Control(0.0), pool);
            outputs.set_high(crate::graph::DataValue::Control(0.0), pool);
            return;
        }

        let params = self.build_band_params(sr);

        let mut out_low = pool.get_audio_buffer_zeroed(frames, channels);
        let mut out_mid = pool.get_audio_buffer_zeroed(frames, channels);
        let mut out_high = pool.get_audio_buffer_zeroed(frames, channels);

        if let Some(mut inp) = inputs.r#in {
            inp.bake_gain();
            inp.ensure_size(frames, channels);
            self.process_channels(
                &inp,
                (&mut out_low, &mut out_mid, &mut out_high),
                &params,
                (frames, channels),
                sr,
            );
            pool.return_audio_buffer(inp);
        }

        let mut out_combined = pool.get_audio_buffer_zeroed(frames, channels);
        {
            let combined_raw = out_combined.as_raw_mut();
            let low_raw_read = out_low.as_raw();
            let mid_raw_read = out_mid.as_raw();
            let high_raw_read = out_high.as_raw();
            for i in 0..combined_raw.len() {
                combined_raw[i] = low_raw_read[i] + mid_raw_read[i] + high_raw_read[i];
            }
        }

        outputs.set_out(out_combined, pool);
        outputs.set_low(out_low, pool);
        outputs.set_mid(out_mid, pool);
        outputs.set_high(out_high, pool);
    }

    /// Sizes the band splits, look-ahead rings and per-channel state for `sr` and
    /// `channels` (allocating only when either changes) and redesigns the crossover
    /// kernels in place when a crossover or the sample rate moved.
    fn configure(&mut self, sr: f32, channels: usize) {
        let taps = crossover::low_split_taps_for_mode(sr, self.low_latency);
        let ring = lookahead_capacity(sr);
        let resized = self.split_kernels.taps() != taps
            || self.split_histories.len() != channels
            || self
                .split_histories
                .first()
                .is_some_and(|h| h.taps() != taps)
            || self.bands.len() != channels
            || self
                .bands
                .first()
                .is_some_and(|b| b[0].history.len() != ring);
        if resized {
            self.split_kernels = SplitKernels::new_with_mode(sr, self.low_latency);
            self.split_histories.clear();
            self.split_histories
                .resize_with(channels, || SplitHistory::new(taps));
            self.bands.clear();
            self.bands.resize_with(channels, || {
                core::array::from_fn(|_| CompressorBand::with_lookahead_capacity(ring))
            });
        }
        let crossover_changed = (self.crossover1 - self.last_crossover1).abs() > 1.0
            || (self.crossover2 - self.last_crossover2).abs() > 1.0
            || (sr - self.last_sr).abs() > 1.0;
        if resized || crossover_changed {
            self.last_crossover1 = self.crossover1;
            self.last_crossover2 = self.crossover2;
            self.last_sr = sr;
            self.split_kernels
                .design(self.crossover1, self.crossover2, sr);
        }
    }

    /// Points the processed/bypassed crossfade at the `bypass` control.
    fn begin_crossfade(&mut self, sr: f32) {
        let target = if self.bypass > BYPASS_THRESHOLD {
            BYPASSED_MIX
        } else {
            PROCESSED_MIX
        };
        if (sr - self.last_smoother_sr).abs() > 1.0 {
            let alpha =
                1.0 - libm::expf(-1.0 / (BYPASS_CROSSFADE_SECONDS * sr.max(MIN_SAMPLE_RATE_HZ)));
            let (cur, tgt) = (self.wet_mix.current, self.wet_mix.target);
            self.wet_mix = ParameterSmoother::new(cur, alpha);
            self.wet_mix.set_target(tgt);
            self.last_smoother_sr = sr;
        }
        if self.fresh {
            self.wet_mix.set_immediate(target);
            self.fresh = false;
        } else {
            self.wet_mix.set_target(target);
        }
    }

    /// Reads all parameter inputs into the internal state.
    const fn sync_inputs(&mut self, inputs: &MultibandCompressorNodeInputs) {
        self.crossover1 = inputs.crossover1.base();
        self.crossover2 = inputs.crossover2.base();
        self.l_thresh = inputs.l_thresh.base();
        self.l_ratio = inputs.l_ratio.base();
        self.l_attack = inputs.l_attack.base();
        self.l_release = inputs.l_release.base();
        self.l_makeup = inputs.l_makeup.base();
        self.l_knee = inputs.l_knee.base();
        self.m_thresh = inputs.m_thresh.base();
        self.m_ratio = inputs.m_ratio.base();
        self.m_attack = inputs.m_attack.base();
        self.m_release = inputs.m_release.base();
        self.m_makeup = inputs.m_makeup.base();
        self.m_knee = inputs.m_knee.base();
        self.h_thresh = inputs.h_thresh.base();
        self.h_ratio = inputs.h_ratio.base();
        self.h_attack = inputs.h_attack.base();
        self.h_release = inputs.h_release.base();
        self.h_makeup = inputs.h_makeup.base();
        self.h_knee = inputs.h_knee.base();
        self.lookahead = inputs.lookahead.base();
        self.bypass = inputs.bypass.base();
    }

    /// Builds compressor parameters for all three bands from current state.
    #[must_use]
    fn build_band_params(&self, sr: f32) -> [CompressorParams; 3] {
        let lookahead_samples = self.lookahead_frames(sr);
        [
            CompressorParams {
                threshold_db: self.l_thresh,
                ratio: self.l_ratio,
                attack_coeff: (-1.0 / (self.l_attack * MS_TO_SECONDS * sr)).fast_exp(),
                release_coeff: (-1.0 / (self.l_release * MS_TO_SECONDS * sr)).fast_exp(),
                makeup_db: self.l_makeup,
                knee_db: self.l_knee,
                lookahead_samples,
                auto_makeup: 0.0,
            },
            CompressorParams {
                threshold_db: self.m_thresh,
                ratio: self.m_ratio,
                attack_coeff: (-1.0 / (self.m_attack * MS_TO_SECONDS * sr)).fast_exp(),
                release_coeff: (-1.0 / (self.m_release * MS_TO_SECONDS * sr)).fast_exp(),
                makeup_db: self.m_makeup,
                knee_db: self.m_knee,
                lookahead_samples,
                auto_makeup: 0.0,
            },
            CompressorParams {
                threshold_db: self.h_thresh,
                ratio: self.h_ratio,
                attack_coeff: (-1.0 / (self.h_attack * MS_TO_SECONDS * sr)).fast_exp(),
                release_coeff: (-1.0 / (self.h_release * MS_TO_SECONDS * sr)).fast_exp(),
                makeup_db: self.h_makeup,
                knee_db: self.h_knee,
                lookahead_samples,
                auto_makeup: 0.0,
            },
        ]
    }

    /// Processes audio through the band splits and stereo-linked per-band compression,
    /// crossfading each band between its compressed and unprocessed (delayed) version.
    fn process_channels(
        &mut self,
        inp: &crate::graph::AudioBuffer,
        band_outputs: (
            &mut crate::graph::AudioBuffer,
            &mut crate::graph::AudioBuffer,
            &mut crate::graph::AudioBuffer,
        ),
        params: &[CompressorParams; 3],
        sizing: (usize, usize),
        sr: f32,
    ) {
        let (out_low, out_mid, out_high) = band_outputs;
        let (frames, channels) = sizing;
        if channels == 0 || self.bands.len() < channels || self.split_histories.len() < channels {
            return;
        }
        let in_raw = inp.as_raw();
        let mut band_raws = [
            out_low.as_raw_mut(),
            out_mid.as_raw_mut(),
            out_high.as_raw_mut(),
        ];
        let alpha_rms = (1.0
            - (-1.0 / (RMS_DETECTOR_TAU_MS * MS_TO_SECONDS * sr.max(MIN_SAMPLE_RATE_HZ)))
                .fast_exp())
        .clamp(0.001, 1.0);
        let thresh_lin: [f32; 3] = core::array::from_fn(|band| {
            crate::fast_math::db_to_linear(params[band].threshold_db - 0.5 * params[band].knee_db)
        });
        let makeup_lin: [f32; 3] =
            core::array::from_fn(|band| crate::fast_math::db_to_linear(params[band].makeup_db));

        let mut offset = 0usize;
        let mut peaks_chunk = [[0.0_f32; 3]; crossover::FIR_CHUNK_FRAMES];
        let mut max_band_gr_db = [0.0_f32; 3];
        while offset < frames {
            let chunk_frames = (frames - offset).min(crossover::FIR_CHUNK_FRAMES);
            for pk in &mut peaks_chunk[..chunk_frames] {
                *pk = [0.0; 3];
            }
            let sample_start = offset * channels;
            let sample_end = (offset + chunk_frames) * channels;
            let [raw_low, raw_mid, raw_high] = &mut band_raws;
            for ch in 0..channels {
                self.split_histories[ch].process_channel_strided(
                    &self.split_kernels,
                    &in_raw[sample_start..sample_end],
                    ch,
                    channels,
                    chunk_frames,
                    crossover::StridedBandOutputs {
                        low: &mut raw_low[sample_start..sample_end],
                        mid: &mut raw_mid[sample_start..sample_end],
                        high: &mut raw_high[sample_start..sample_end],
                        peaks: &mut peaks_chunk[..chunk_frames],
                    },
                );
            }
            if offset == 0 && self.fast_path_active_frames > 0 && chunk_frames > 0 {
                let warm_weight =
                    1.0 - (-(self.fast_path_active_frames as f32) * alpha_rms).fast_exp();
                let inv_n = 1.0 / (chunk_frames as f32);
                for band in 0..3 {
                    let sum_sq: f32 = peaks_chunk[..chunk_frames]
                        .iter()
                        .map(|pk| pk[band] * pk[band])
                        .sum();
                    self.bands[0][band].rms_state = sum_sq * inv_n * warm_weight;
                }
                self.fast_path_active_frames = 0;
            }

            for (f, &peaks) in peaks_chunk[..chunk_frames].iter().enumerate() {
                let gains: [f32; 3] = core::array::from_fn(|band| {
                    self.bands[0][band].compute_gain_with_bounds(
                        peaks[band],
                        &params[band],
                        alpha_rms,
                        thresh_lin[band],
                        makeup_lin[band],
                    )
                });
                let wet = self.wet_mix.process();
                for (band, max_gr) in max_band_gr_db.iter_mut().enumerate() {
                    let gr_db = self.bands[0][band].envelope.max(0.0) * wet;
                    *max_gr = max_gr.max(gr_db);
                }
                let base = (offset + f) * channels;
                for (ch, ch_bands) in self.bands.iter_mut().enumerate().take(channels) {
                    let idx = base + ch;
                    for (band, raw) in band_raws.iter_mut().enumerate() {
                        let (delayed, compressed) = ch_bands[band].apply_gain(
                            raw[idx],
                            gains[band],
                            params[band].lookahead_samples,
                        );
                        raw[idx] = delayed + (compressed - delayed) * wet;
                    }
                }
            }
            offset += chunk_frames;
        }
        if frames > 0 {
            for (band, &max_gr_db) in max_band_gr_db.iter().enumerate() {
                let gr_lin = if max_gr_db <= 0.0 {
                    1.0
                } else {
                    crate::fast_math::db_to_linear(-max_gr_db).clamp(0.0, 1.0)
                };
                self.min_band_gr[band] = self.min_band_gr[band].min(gr_lin);
            }
        }
    }
}

crate::impl_node_state!(
    MultibandCompressorState,
    "Multiband Compressor",
    params {
        crossover1,
        crossover2,
        l_thresh,
        l_ratio,
        l_attack,
        l_release,
        l_makeup,
        l_knee,
        m_thresh,
        m_ratio,
        m_attack,
        m_release,
        m_makeup,
        m_knee,
        h_thresh,
        h_ratio,
        h_attack,
        h_release,
        h_makeup,
        h_knee,
        lookahead,
        bypass
    }
);

#[cfg(test)]
mod tests;
