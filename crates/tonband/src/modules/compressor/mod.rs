//! Dynamic range compressor module.
//!
//! Includes an internal 2-pole Cytomic SVF sidechain high-pass/band-pass
//! detector filter, sidechain audition (`sc_listen`), and dual-stage program-dependent `auto_release`.

use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{
    constants::DEFAULT_SAMPLE_RATE,
    fast_math::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, DataValue, ProcessContext},
};

/// Canonical parameter name constants for `CompressorNode` and `CompressorState`.
pub const PARAM_THRESH: &str = "thresh";
pub const PARAM_THRESHOLD: &str = "threshold";
pub const PARAM_RATIO: &str = "ratio";
pub const PARAM_ATTACK: &str = "attack";
pub const PARAM_RELEASE: &str = "release";
pub const PARAM_MAKEUP: &str = "makeup";
pub const PARAM_GAIN: &str = "gain";
pub const PARAM_KNEE: &str = "knee";
pub const PARAM_DETECTION_MODE: &str = "detection_mode";
pub const PARAM_RMS_WINDOW_MS: &str = "rms_window_ms";
pub const PARAM_AUTO_MAKEUP: &str = "auto_makeup";
pub const PARAM_LOOKAHEAD: &str = "lookahead";
pub const PARAM_SC_HPF_HZ: &str = "sc_hpf_hz";
pub const PARAM_SC_HPF: &str = "sc_hpf";
pub const PARAM_SIDECHAIN_HPF: &str = "sidechain_hpf";
pub const PARAM_SC_LISTEN: &str = "sc_listen";
pub const PARAM_AUTO_RELEASE: &str = "auto_release";
pub const PARAM_SC_FILTER_MODE: &str = "sc_filter_mode";
pub const PARAM_RANGE: &str = "range";

/// Minimum sidechain HPF cutoff frequency in Hz (bypass threshold).
pub const MIN_SC_HPF_HZ: f32 = 20.0;
/// Maximum sidechain HPF cutoff frequency in Hz.
pub const MAX_SC_HPF_HZ: f32 = 600.0;
/// Default sidechain HPF cutoff frequency in Hz (`20.0 Hz` = flat passband).
pub const DEFAULT_SC_HPF_HZ: f32 = 20.0;

/// Fast transient release time constant ($\tau_{\text{fast}} = 40\text{ ms}$) for dual-stage auto-release.
pub const AUTO_RELEASE_FAST_MS: f32 = 40.0;
/// Slow sustained release time constant ($\tau_{\text{slow}} = 450\text{ ms}$) for dual-stage auto-release.
pub const AUTO_RELEASE_SLOW_MS: f32 = 450.0;
/// Slow reservoir charging time constant ($120\text{ ms}$) for dual-stage auto-release.
const AUTO_RELEASE_SLOW_CHARGE_MS: f32 = 120.0;

const DEFAULT_THRESH_DB: f32 = -20.0;
const DEFAULT_RATIO: f32 = 4.0;
const DEFAULT_ATTACK_MS: f32 = 25.0;
const DEFAULT_RELEASE_MS: f32 = 200.0;
const DEFAULT_MAKEUP_DB: f32 = 0.0;
const DEFAULT_KNEE_DB: f32 = 6.0;
/// Process blocks between gain-reduction status reports (~10 Hz at 256 frames).
const GAIN_REDUCTION_STATUS_INTERVAL_BLOCKS: u32 = 16;
const DEFAULT_DETECTION_MODE: f32 = 0.0;
const DEFAULT_RMS_WINDOW_MS: f32 = 10.0;
const DEFAULT_AUTO_MAKEUP: f32 = 0.0;
const DEFAULT_LOOKAHEAD_MS: f32 = 0.0;
const DEFAULT_RANGE_DB: f32 = 0.0;
const MAX_RANGE_DB: f32 = 60.0;
const MAX_CHANNELS: usize = 8;
const MAX_LOOKAHEAD_MS: f32 = 20.0;
const DEFAULT_LOOKAHEAD_BUF_SIZE: usize = 4096;
const LOOKAHEAD_XFADE_TIME_S: f32 = 0.005;

#[derive(Debug, Clone, Copy)]
struct CompressorBallistics {
    attack_coeff: f32,
    release_coeff: f32,
    fast_rel_coeff: f32,
    slow_rel_coeff: f32,
    slow_charge_coeff: f32,
    rms_coeff: f32,
    thresh: f32,
    thresh_linear: f32,
    slope: f32,
    knee: f32,
    max_reduction_db: f32,
    auto_makeup_offset: f32,
    settled_makeup_linear: Option<f32>,
    use_auto_release: bool,
}

/// Sidechain detector SVF topology mode.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SidechainFilterMode {
    /// 2-pole Cytomic SVF high-pass detector filter.
    #[default]
    HighPass = 0,
    /// 2-pole Cytomic SVF band-pass detector filter.
    BandPass = 1,
}

impl SidechainFilterMode {
    /// Converts a control float value (`0.0` or `1.0`) to `SidechainFilterMode`.
    #[must_use]
    pub fn from_control(value: f32) -> Self {
        if value.fast_round() as i32 == 1 {
            Self::BandPass
        } else {
            Self::HighPass
        }
    }
}

/// Internal 2-pole Cytomic TPT State Variable Filter (SVF) for the sidechain detector path.
#[derive(Debug, Clone, Copy, Default)]
pub struct CytomicSvfDetector {
    pub ic1eq_1: f32,
    pub ic2eq_1: f32,
    pub ic1eq_2: f32,
    pub ic2eq_2: f32,
}

impl CytomicSvfDetector {
    /// Resets all SVF integrator states to zero.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Precomputes the Cytomic TPT SVF coefficients `(a1, a2, a3)` once per block.
    #[inline]
    #[must_use]
    pub fn compute_coeffs(cutoff_hz: f32, sample_rate: f32) -> (f32, f32, f32) {
        let sr = sample_rate.max(8000.0);
        let fc = cutoff_hz.clamp(MIN_SC_HPF_HZ, (sr * 0.45).min(MAX_SC_HPF_HZ));
        let g = crate::fast_math::fast_tan_for_filter(fc, 1.0 / sr);
        let k = core::f32::consts::SQRT_2;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        (a1, a2, a3)
    }

    /// Processes a single detector sample using precomputed SVF coefficients `(a1, a2, a3)`.
    #[inline(always)]
    pub fn process_with_coeffs(
        &mut self,
        input: f32,
        a1: f32,
        a2: f32,
        a3: f32,
        mode: SidechainFilterMode,
    ) -> f32 {
        let k = core::f32::consts::SQRT_2;
        let v3_1 = input - self.ic2eq_1;
        let v1_1 = a1 * self.ic1eq_1 + a2 * v3_1;
        let v2_1 = self.ic2eq_1 + a2 * self.ic1eq_1 + a3 * v3_1;
        self.ic1eq_1 = 2.0 * v1_1 - self.ic1eq_1;
        self.ic2eq_1 = 2.0 * v2_1 - self.ic2eq_1;
        if !self.ic1eq_1.is_finite() || !self.ic2eq_1.is_finite() {
            self.ic1eq_1 = 0.0;
            self.ic2eq_1 = 0.0;
        }
        let stage1_out = match mode {
            SidechainFilterMode::HighPass => input - k * v1_1 - v2_1,
            SidechainFilterMode::BandPass => v1_1,
        };

        let v3_2 = stage1_out - self.ic2eq_2;
        let v1_2 = a1 * self.ic1eq_2 + a2 * v3_2;
        let v2_2 = self.ic2eq_2 + a2 * self.ic1eq_2 + a3 * v3_2;
        self.ic1eq_2 = 2.0 * v1_2 - self.ic1eq_2;
        self.ic2eq_2 = 2.0 * v2_2 - self.ic2eq_2;
        if !self.ic1eq_2.is_finite() || !self.ic2eq_2.is_finite() {
            self.ic1eq_2 = 0.0;
            self.ic2eq_2 = 0.0;
        }
        let out = match mode {
            SidechainFilterMode::HighPass => stage1_out - k * v1_2 - v2_2,
            SidechainFilterMode::BandPass => v1_2,
        };
        if out.is_finite() { out } else { 0.0 }
    }

    /// Processes a single detector sample through the Cytomic TPT SVF at cutoff `cutoff_hz`.
    #[inline]
    pub fn process(
        &mut self,
        input: f32,
        cutoff_hz: f32,
        sample_rate: f32,
        mode: SidechainFilterMode,
    ) -> f32 {
        let (a1, a2, a3) = Self::compute_coeffs(cutoff_hz, sample_rate);
        self.process_with_coeffs(input, a1, a2, a3, mode)
    }
}

/// State for the Compressor node, containing all user-adjustable parameters.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CompressorState {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
    pub knee_db: f32,
    pub detection_mode: f32,
    pub rms_window_ms: f32,
    pub auto_makeup: f32,
    pub lookahead_ms: f32,
    pub sidechain_hpf: f32,
    pub sc_hpf_hz: f32,
    pub sc_listen: bool,
    pub auto_release: bool,
    pub sc_filter_mode: SidechainFilterMode,
    pub range_db: f32,
}

impl Default for CompressorState {
    fn default() -> Self {
        Self {
            threshold_db: DEFAULT_THRESH_DB,
            ratio: DEFAULT_RATIO,
            attack_ms: DEFAULT_ATTACK_MS,
            release_ms: DEFAULT_RELEASE_MS,
            makeup_db: DEFAULT_MAKEUP_DB,
            knee_db: DEFAULT_KNEE_DB,
            detection_mode: DEFAULT_DETECTION_MODE,
            rms_window_ms: DEFAULT_RMS_WINDOW_MS,
            auto_makeup: DEFAULT_AUTO_MAKEUP,
            lookahead_ms: DEFAULT_LOOKAHEAD_MS,
            sidechain_hpf: 0.0,
            sc_hpf_hz: DEFAULT_SC_HPF_HZ,
            sc_listen: false,
            auto_release: false,
            sc_filter_mode: SidechainFilterMode::HighPass,
            range_db: DEFAULT_RANGE_DB,
        }
    }
}

crate::impl_node_state!(CompressorState, "Compressor", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        let Some(v) = value.as_control() else {
            return;
        };
        if !v.is_finite() {
            return;
        }
        match name {
            PARAM_THRESH | PARAM_THRESHOLD => self.threshold_db = v,
            PARAM_RATIO => self.ratio = v,
            PARAM_ATTACK => self.attack_ms = v,
            PARAM_RELEASE => self.release_ms = v,
            PARAM_MAKEUP | PARAM_GAIN => self.makeup_db = v,
            PARAM_KNEE => self.knee_db = v,
            PARAM_DETECTION_MODE => self.detection_mode = v,
            PARAM_RMS_WINDOW_MS => self.rms_window_ms = v,
            PARAM_AUTO_MAKEUP => self.auto_makeup = v,
            PARAM_LOOKAHEAD => self.lookahead_ms = v,
            PARAM_SC_HPF_HZ | PARAM_SC_HPF | PARAM_SIDECHAIN_HPF => {
                self.sidechain_hpf = v;
                self.sc_hpf_hz = v.clamp(MIN_SC_HPF_HZ, MAX_SC_HPF_HZ);
            }
            PARAM_SC_LISTEN => self.sc_listen = v > 0.5,
            PARAM_AUTO_RELEASE => self.auto_release = v > 0.5,
            PARAM_SC_FILTER_MODE => self.sc_filter_mode = SidechainFilterMode::from_control(v),
            PARAM_RANGE => self.range_db = v.clamp(DEFAULT_RANGE_DB, MAX_RANGE_DB),
            _ => {
                crate::logging::warn!(
                    "Unknown parameter in CompressorState::set_parameter: {name}"
                );
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        let v = match name {
            PARAM_THRESH | PARAM_THRESHOLD => Some(self.threshold_db),
            PARAM_RATIO => Some(self.ratio),
            PARAM_ATTACK => Some(self.attack_ms),
            PARAM_RELEASE => Some(self.release_ms),
            PARAM_MAKEUP | PARAM_GAIN => Some(self.makeup_db),
            PARAM_KNEE => Some(self.knee_db),
            PARAM_DETECTION_MODE => Some(self.detection_mode),
            PARAM_RMS_WINDOW_MS => Some(self.rms_window_ms),
            PARAM_AUTO_MAKEUP => Some(self.auto_makeup),
            PARAM_LOOKAHEAD => Some(self.lookahead_ms),
            PARAM_SC_HPF | PARAM_SIDECHAIN_HPF => Some(if self.sidechain_hpf > 0.0 {
                self.sidechain_hpf
            } else {
                self.sc_hpf_hz
            }),
            PARAM_SC_HPF_HZ => Some(self.sc_hpf_hz),
            PARAM_SC_LISTEN => Some(if self.sc_listen { 1.0 } else { 0.0 }),
            PARAM_AUTO_RELEASE => Some(if self.auto_release { 1.0 } else { 0.0 }),
            PARAM_SC_FILTER_MODE => Some(self.sc_filter_mode as u8 as f32),
            PARAM_RANGE => Some(self.range_db),
            _ => None,
        };
        v.map(DataValue::Control)
    }
});

const MAKEUP_SMOOTH_TIME_S: f32 = 0.005;
const MIN_SAMPLE_RATE_HZ: f32 = 8000.0;
const MS_TO_SEC: f32 = 0.001;

/// Dynamic range compressor node with soft-knee gain reduction.
///
/// Supports external/internal sidechain SVF filtering, sidechain listen mode,
/// lookahead delay, and dual-stage program-dependent auto-release.
#[audio_node]
#[node(name = "Compressor", doc = "docs/modules/compressor.md", manual_state)]
#[inputs(
    in_signal(Audio, required, doc = "Input"),
    sidechain(Audio, doc = "Sidechain"),
    thresh(Control, min = -60.0, max = 0.0, default = -20.0, label = "Threshold", unit = "dB", doc = "Threshold in decibels above which compression begins."),
    ratio(Control, min = 1.0, max = 20.0, default = 4.0, label = "Ratio", doc = "Compression ratio (e.g., 4.0 for 4:1)."),
    attack(Control, min = 0.1, max = 500.0, default = 25.0, label = "Attack", unit = "ms", doc = "Attack time in milliseconds."),
    release(Control, min = 10.0, max = 2000.0, default = 200.0, label = "Release", unit = "ms", doc = "Release time in milliseconds."),
    makeup(Control, min = 0.0, max = 24.0, default = 0.0, label = "Gain", unit = "dB", doc = "Makeup gain in decibels applied after compression."),
    knee(Control, min = 0.0, max = 24.0, default = 6.0, label = "Knee", unit = "dB", doc = "Knee width in decibels for soft knee compression."),
    auto_makeup(Control, min = 0.0, max = 1.0, default = 0.0, integer, label = "Auto Makeup", doc = "Auto makeup gain toggle (0.0 = off, 1.0 = on)."),
    detection_mode(Control, min = 0.0, max = 1.0, default = 0.0, integer, label = "Detection Mode", doc = "Peak vs RMS Detection mode (0.0 = Peak, 1.0 = RMS)."),
    rms_window_ms(Control, min = 1.0, max = 100.0, default = 10.0, label = "RMS Window", unit = "ms", doc = "Temporal averaging window size for RMS detector."),
    lookahead(Control, min = 0.0, max = 20.0, default = 0.0, label = "Lookahead", unit = "ms", doc = "Lookahead time in milliseconds."),
    sidechain_hpf(Control, min = 0.0, max = 600.0, default = 0.0, label = "Sidechain HPF", unit = "Hz", doc = "Legacy sidechain detector highpass cutoff in Hz."),
    sc_hpf_hz(Control, min = 20.0, max = 600.0, default = 20.0, label = "SC HPF Hz", unit = "Hz", doc = "Cytomic SVF sidechain detector cutoff in Hz (20..600 Hz)."),
    range(Control, min = 0.0, max = 60.0, default = 0.0, label = "Range", unit = "dB", doc = "Maximum gain reduction cap in decibels (0.0 = unlimited).")
)]
#[outputs(out(Audio, required, doc = "Output"))]
#[derive(Debug)]
pub struct CompressorNode {
    pub thresh: f32,
    pub ratio: f32,
    pub attack: f32,
    pub release: f32,
    pub makeup: f32,
    pub knee: f32,
    pub detection_mode: f32,
    pub rms_window_ms: f32,
    pub auto_makeup: f32,
    pub lookahead: f32,
    pub sidechain_hpf: f32,
    pub sc_hpf_hz: f32,
    pub range: f32,
    pub sc_listen: bool,
    pub auto_release: bool,
    pub sc_filter_mode: SidechainFilterMode,
    pub sc_svf: CytomicSvfDetector,
    pub sc_svf_channels: [CytomicSvfDetector; MAX_CHANNELS],
    pub sc_hpf_prev_x: f32,
    pub sc_hpf_prev_y: f32,
    pub envelope: f32,
    pub slow_envelope: f32,
    pub rms_state: f32,
    pub sample_rate: f32,
    pub delay_lines: Vec<f32>,
    pub delay_cursors: Vec<usize>,
    pub delay_buffer_size: usize,
    pub prev_lookahead_samples: usize,
    pub target_lookahead_samples: usize,
    pub lookahead_xfade_pos: usize,
    pub lookahead_xfade_len: usize,
    pub sc_listen_mix: f32,
    pub delay_initialized: bool,
    pub makeup_smoother: crate::dsp::ParameterSmoother,
    /// Blocks left until the next gain-reduction status report.
    pub gain_reduction_status_countdown: u32,
}

impl Default for CompressorNode {
    fn default() -> Self {
        Self {
            thresh: DEFAULT_THRESH_DB,
            ratio: DEFAULT_RATIO,
            attack: DEFAULT_ATTACK_MS,
            release: DEFAULT_RELEASE_MS,
            makeup: DEFAULT_MAKEUP_DB,
            knee: DEFAULT_KNEE_DB,
            detection_mode: DEFAULT_DETECTION_MODE,
            rms_window_ms: DEFAULT_RMS_WINDOW_MS,
            auto_makeup: DEFAULT_AUTO_MAKEUP,
            lookahead: DEFAULT_LOOKAHEAD_MS,
            sidechain_hpf: 0.0,
            sc_hpf_hz: DEFAULT_SC_HPF_HZ,
            range: DEFAULT_RANGE_DB,
            sc_listen: false,
            auto_release: false,
            sc_filter_mode: SidechainFilterMode::HighPass,
            sc_svf: CytomicSvfDetector::default(),
            sc_svf_channels: [CytomicSvfDetector::default(); MAX_CHANNELS],
            sc_hpf_prev_x: 0.0,
            sc_hpf_prev_y: 0.0,
            envelope: 0.0,
            slow_envelope: 0.0,
            rms_state: 0.0,
            sample_rate: DEFAULT_SAMPLE_RATE,
            delay_lines: vec![0.0; MAX_CHANNELS * DEFAULT_LOOKAHEAD_BUF_SIZE],
            delay_cursors: vec![0; MAX_CHANNELS],
            delay_buffer_size: DEFAULT_LOOKAHEAD_BUF_SIZE,
            prev_lookahead_samples: 0,
            target_lookahead_samples: 0,
            lookahead_xfade_pos: 0,
            lookahead_xfade_len: 1,
            sc_listen_mix: 0.0,
            delay_initialized: false,
            makeup_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_MAKEUP_DB,
                MAKEUP_SMOOTH_TIME_S,
                DEFAULT_SAMPLE_RATE,
            ),
            gain_reduction_status_countdown: 0,
        }
    }
}

impl CompressorNode {
    /// Pre-allocates lookahead delay lines and cursors for real-time safety.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        self.sample_rate = crate::fast_math::sample_rate_f32(sample_rate).max(MIN_SAMPLE_RATE_HZ);
        self.makeup_smoother
            .set_alpha_from_time_constant_f32(MAKEUP_SMOOTH_TIME_S, self.sample_rate);
        let max_lookahead_samples =
            (MAX_LOOKAHEAD_MS * MS_TO_SEC * self.sample_rate).fast_round() as usize;
        let required_buffer_size = max_lookahead_samples
            .next_power_of_two()
            .max(DEFAULT_LOOKAHEAD_BUF_SIZE);
        let total_size = MAX_CHANNELS * required_buffer_size;
        if self.delay_lines.len() < total_size {
            self.delay_lines.resize(total_size, 0.0);
        }
        if self.delay_cursors.len() < MAX_CHANNELS {
            self.delay_cursors.resize(MAX_CHANNELS, 0);
        }
        self.delay_buffer_size = required_buffer_size;
        self.reset_impl();
    }

    /// Sets a parameter on `CompressorNode` by canonical name.
    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) -> bool {
        let Some(v) = value.as_control() else {
            return false;
        };
        if !v.is_finite() {
            return false;
        }
        match name {
            PARAM_THRESH | PARAM_THRESHOLD => self.thresh = v.clamp(-60.0, 0.0),
            PARAM_RATIO => self.ratio = v.clamp(1.0, 20.0),
            PARAM_ATTACK => self.attack = v.clamp(0.1, 500.0),
            PARAM_RELEASE => self.release = v.clamp(10.0, 2000.0),
            PARAM_MAKEUP | PARAM_GAIN => {
                self.makeup = v.clamp(0.0, 24.0);
                self.makeup_smoother.set_target(self.makeup);
            }
            PARAM_KNEE => self.knee = v.clamp(0.0, 24.0),
            PARAM_DETECTION_MODE => self.detection_mode = v.clamp(0.0, 1.0),
            PARAM_RMS_WINDOW_MS => self.rms_window_ms = v.clamp(1.0, 100.0),
            PARAM_AUTO_MAKEUP => self.auto_makeup = v.clamp(0.0, 1.0),
            PARAM_LOOKAHEAD => self.lookahead = v.clamp(0.0, MAX_LOOKAHEAD_MS),
            PARAM_SC_HPF_HZ | PARAM_SC_HPF | PARAM_SIDECHAIN_HPF => {
                self.sidechain_hpf = v.clamp(0.0, MAX_SC_HPF_HZ);
                self.sc_hpf_hz = v.clamp(MIN_SC_HPF_HZ, MAX_SC_HPF_HZ);
            }
            PARAM_SC_LISTEN => self.sc_listen = v > 0.5,
            PARAM_AUTO_RELEASE => self.auto_release = v > 0.5,
            PARAM_SC_FILTER_MODE => self.sc_filter_mode = SidechainFilterMode::from_control(v),
            PARAM_RANGE => self.range = v.clamp(DEFAULT_RANGE_DB, MAX_RANGE_DB),
            other => {
                crate::logging::warn!(
                    "Unknown parameter in CompressorNode::set_parameter_impl: {other}"
                );
                return false;
            }
        }
        true
    }

    /// Exposes boolean/enum sidechain and auto-release controls to the UI and state hydration.
    #[must_use]
    pub fn extra_parameters_impl(&self) -> alloc::vec::Vec<crate::graph::ParameterDefinition> {
        use alloc::string::String;

        use crate::graph::ParameterDefinition;
        alloc::vec![
            ParameterDefinition::new_int(PARAM_SC_LISTEN, "SC Listen", 0.0, 1.0, 0.0),
            ParameterDefinition::new_int(PARAM_AUTO_RELEASE, "Auto Release", 0.0, 1.0, 0.0),
            ParameterDefinition::new_enum(
                PARAM_SC_FILTER_MODE,
                "SC Filter",
                alloc::vec![String::from("high_pass"), String::from("band_pass")],
                0,
            ),
        ]
    }

    /// Gets a parameter value from `CompressorNode` by canonical name.
    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        let v = match name {
            PARAM_THRESH | PARAM_THRESHOLD => Some(self.thresh),
            PARAM_RATIO => Some(self.ratio),
            PARAM_ATTACK => Some(self.attack),
            PARAM_RELEASE => Some(self.release),
            PARAM_MAKEUP | PARAM_GAIN => Some(self.makeup),
            PARAM_KNEE => Some(self.knee),
            PARAM_DETECTION_MODE => Some(self.detection_mode),
            PARAM_RMS_WINDOW_MS => Some(self.rms_window_ms),
            PARAM_AUTO_MAKEUP => Some(self.auto_makeup),
            PARAM_LOOKAHEAD => Some(self.lookahead),
            PARAM_SC_HPF_HZ => Some(self.sc_hpf_hz),
            PARAM_SC_HPF | PARAM_SIDECHAIN_HPF => Some(self.effective_sc_hpf_hz()),
            PARAM_SC_LISTEN => Some(if self.sc_listen { 1.0 } else { 0.0 }),
            PARAM_AUTO_RELEASE => Some(if self.auto_release { 1.0 } else { 0.0 }),
            PARAM_SC_FILTER_MODE => Some(self.sc_filter_mode as u8 as f32),
            PARAM_RANGE => Some(self.range),
            _ => None,
        };
        v.map(DataValue::Control)
    }

    /// Returns the effective sidechain HPF cutoff in Hz (`20.0..=600.0`).
    #[must_use]
    #[inline]
    pub const fn effective_sc_hpf_hz(&self) -> f32 {
        self.sc_hpf_hz
            .max(self.sidechain_hpf)
            .clamp(MIN_SC_HPF_HZ, MAX_SC_HPF_HZ)
    }

    /// Reports the current gain reduction at a low rate for UI meters.
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        if self.gain_reduction_status_countdown > 0 {
            self.gain_reduction_status_countdown -= 1;
            return None;
        }
        self.gain_reduction_status_countdown = GAIN_REDUCTION_STATUS_INTERVAL_BLOCKS;
        Some(crate::status::StatusUpdate::GainReduction(
            crate::graph::NodeId(uuid::Uuid::nil()), // Overwritten by engine
            self.envelope,
        ))
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    /// Handles custom state configuration messages.
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::Custom(state_any) => {
                if let Some(state) = state_any.as_any().downcast_ref::<CompressorState>() {
                    self.thresh = state.threshold_db;
                    self.ratio = state.ratio;
                    self.attack = state.attack_ms;
                    self.release = state.release_ms;
                    self.makeup = state.makeup_db;
                    self.knee = state.knee_db;
                    self.detection_mode = state.detection_mode;
                    self.rms_window_ms = state.rms_window_ms;
                    self.auto_makeup = state.auto_makeup;
                    self.lookahead = state.lookahead_ms;
                    self.sidechain_hpf = state.sidechain_hpf;
                    self.sc_hpf_hz = state
                        .sc_hpf_hz
                        .max(state.sidechain_hpf)
                        .clamp(MIN_SC_HPF_HZ, MAX_SC_HPF_HZ);
                    self.sc_listen = state.sc_listen;
                    self.auto_release = state.auto_release;
                    self.sc_filter_mode = state.sc_filter_mode;
                    self.range = state.range_db.clamp(DEFAULT_RANGE_DB, MAX_RANGE_DB);
                    self.makeup_smoother.set_immediate(self.makeup);
                }
            }
            message => crate::logging::error!("[CompressorNode] Unexpected message: {message:?}"),
        }
    }

    /// Resets the compressor's transient DSP state without changing parameter values.
    pub fn reset_impl(&mut self) {
        self.envelope = 0.0;
        self.slow_envelope = 0.0;
        self.rms_state = 0.0;
        self.sc_svf.reset();
        for svf in &mut self.sc_svf_channels {
            svf.reset();
        }
        self.sc_hpf_prev_x = 0.0;
        self.sc_hpf_prev_y = 0.0;
        self.delay_lines.fill(0.0);
        self.delay_cursors.fill(0);
        self.prev_lookahead_samples = 0;
        self.target_lookahead_samples = 0;
        self.lookahead_xfade_pos = 0;
        self.lookahead_xfade_len = 1;
        self.sc_listen_mix = if self.sc_listen { 1.0 } else { 0.0 };
        self.delay_initialized = false;
        self.makeup_smoother.set_immediate(self.makeup);
    }

    #[inline]
    #[must_use]
    fn compute_lookahead_samples(&self, sr: f32) -> usize {
        let lookahead_ms = self.lookahead.clamp(0.0, MAX_LOOKAHEAD_MS);
        if lookahead_ms > 0.0 && self.delay_buffer_size > 0 {
            ((lookahead_ms * MS_TO_SEC * sr).fast_round() as usize)
                .min(self.delay_buffer_size.saturating_sub(1))
        } else {
            0
        }
    }

    /// Reports the latency introduced by the lookahead delay line.
    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        self.compute_lookahead_samples(self.sample_rate) as u32
    }

    /// Returns the tail length in samples (lookahead + release).
    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        let lookahead_samples = self.latency_samples_impl();
        let rel_ms = if self.auto_release {
            AUTO_RELEASE_SLOW_MS
        } else {
            self.release
        };
        let release_samples = (rel_ms * MS_TO_SEC * self.sample_rate).fast_round() as u32;
        lookahead_samples.saturating_add(release_samples)
    }

    #[inline]
    #[must_use]
    fn is_delay_line_silent(&self, delay_a: usize, delay_b: usize, channels: usize) -> bool {
        if self.delay_buffer_size == 0 {
            return true;
        }
        let mask = self.delay_buffer_size - 1;
        let max_ch = channels.min(self.delay_cursors.len()).min(MAX_CHANNELS);
        for ch in 0..max_ch {
            let cursor = self.delay_cursors[ch];
            let buf_offset = ch * self.delay_buffer_size;
            for k in 1..=4 {
                let idx_cur = buf_offset + ((cursor + self.delay_buffer_size - k) & mask);
                let idx_a = buf_offset
                    + ((cursor + self.delay_buffer_size - delay_a.saturating_add(k)) & mask);
                let idx_b = buf_offset
                    + ((cursor + self.delay_buffer_size - delay_b.saturating_add(k)) & mask);
                if self.delay_lines[idx_cur].abs() > 1e-7
                    || self.delay_lines[idx_a].abs() > 1e-7
                    || self.delay_lines[idx_b].abs() > 1e-7
                {
                    return false;
                }
            }
        }
        true
    }

    #[inline]
    fn delay_write_and_read(
        &mut self,
        ch: usize,
        input_sample: f32,
        delay_a: usize,
        delay_b: usize,
        xfade_t: f32,
    ) -> f32 {
        let cursor = self.delay_cursors[ch];
        let buf_offset = ch * self.delay_buffer_size;
        let mask = self.delay_buffer_size - 1;
        self.delay_lines[buf_offset + cursor] = input_sample;
        let read_a = buf_offset + ((cursor + self.delay_buffer_size - delay_a) & mask);
        let sample_a = self.delay_lines[read_a];
        let delayed = if delay_a == delay_b || xfade_t <= 0.0 {
            sample_a
        } else if xfade_t >= 1.0 {
            let read_b = buf_offset + ((cursor + self.delay_buffer_size - delay_b) & mask);
            self.delay_lines[read_b]
        } else {
            let read_b = buf_offset + ((cursor + self.delay_buffer_size - delay_b) & mask);
            let sample_b = self.delay_lines[read_b];
            sample_a + xfade_t * (sample_b - sample_a)
        };
        self.delay_cursors[ch] = (cursor + 1) & mask;
        delayed
    }

    #[inline]
    fn compute_gain_linear(&mut self, det_in: f32, makeup: f32, b: &CompressorBallistics) -> f32 {
        let mode = self.detection_mode.clamp(0.0, 1.0);
        let env_in = if mode > 0.0 {
            self.rms_state = b.rms_coeff * self.rms_state + (1.0 - b.rms_coeff) * (det_in * det_in);
            if !self.rms_state.is_finite() {
                self.rms_state = 0.0;
            }
            let rms_val = self.rms_state.fast_sqrt();
            (1.0 - mode) * det_in + mode * rms_val
        } else {
            det_in
        };

        if env_in <= b.thresh_linear && self.envelope <= 1e-6 && self.slow_envelope <= 1e-6 {
            self.envelope = 0.0;
            self.slow_envelope = 0.0;
            if let Some(lin) = b.settled_makeup_linear {
                return lin;
            }
            let total_db = makeup + b.auto_makeup_offset;
            return if total_db.abs() <= 1e-6 {
                1.0
            } else {
                crate::fast_math::db_to_linear(total_db)
            };
        }

        let mut target_gr = 0.0f32;
        if env_in > b.thresh_linear {
            let det_in_db = if env_in > 1e-6 {
                20.0 * env_in.fast_log10()
            } else {
                -120.0
            };
            let overshoot = det_in_db - b.thresh;
            if b.knee > 0.001 {
                let half_knee = b.knee * 0.5;
                if overshoot > half_knee {
                    target_gr = overshoot * b.slope;
                } else if overshoot > -half_knee {
                    let diff = overshoot + half_knee;
                    target_gr = b.slope * ((diff * diff) / (2.0 * b.knee));
                }
            } else if overshoot > 0.0 {
                target_gr = overshoot * b.slope;
            }
            if b.max_reduction_db > 0.0 && target_gr > 0.0 {
                target_gr = b.max_reduction_db * (target_gr / b.max_reduction_db).fast_tanh();
            }
        }

        if target_gr > self.envelope {
            self.envelope = b.attack_coeff * self.envelope + (1.0 - b.attack_coeff) * target_gr;
            if b.use_auto_release {
                self.slow_envelope = b.slow_charge_coeff * self.slow_envelope
                    + (1.0 - b.slow_charge_coeff) * target_gr;
            }
        } else if b.use_auto_release {
            self.slow_envelope =
                b.slow_rel_coeff * self.slow_envelope + (1.0 - b.slow_rel_coeff) * target_gr;
            let floor_target = target_gr.max(self.slow_envelope);
            self.envelope =
                b.fast_rel_coeff * self.envelope + (1.0 - b.fast_rel_coeff) * floor_target;
        } else {
            self.envelope = b.release_coeff * self.envelope + (1.0 - b.release_coeff) * target_gr;
            self.slow_envelope = self.envelope;
        }

        if !self.envelope.is_finite() {
            self.envelope = 0.0;
        }
        if !self.slow_envelope.is_finite() {
            self.slow_envelope = 0.0;
        }

        let final_gain_db = makeup + b.auto_makeup_offset - self.envelope;
        if final_gain_db.abs() <= 1e-6 {
            1.0
        } else {
            crate::fast_math::db_to_linear(final_gain_db)
        }
    }

    fn sync_block_inputs(&mut self, inputs: &CompressorNodeInputs<'_>, sr: f32) {
        #[inline]
        const fn sync_finite(dst: &mut f32, val: f32) {
            if val.is_finite() {
                *dst = val;
            }
        }

        if (sr - self.sample_rate).abs() > 1.0 {
            self.sample_rate = sr;
            self.makeup_smoother
                .set_alpha_from_time_constant_f32(MAKEUP_SMOOTH_TIME_S, sr);
        } else {
            self.sample_rate = sr;
        }
        sync_finite(&mut self.thresh, inputs.thresh.base());
        sync_finite(&mut self.ratio, inputs.ratio.base());
        sync_finite(&mut self.attack, inputs.attack.base());
        sync_finite(&mut self.release, inputs.release.base());
        sync_finite(&mut self.makeup, inputs.makeup.base());
        sync_finite(&mut self.knee, inputs.knee.base());
        sync_finite(&mut self.auto_makeup, inputs.auto_makeup.base());
        sync_finite(&mut self.detection_mode, inputs.detection_mode.base());
        sync_finite(&mut self.rms_window_ms, inputs.rms_window_ms.base());
        sync_finite(&mut self.lookahead, inputs.lookahead.base());
        sync_finite(&mut self.sidechain_hpf, inputs.sidechain_hpf.base());
        if inputs.sc_hpf_hz.base().is_finite() {
            self.sc_hpf_hz = inputs.sc_hpf_hz.base().clamp(MIN_SC_HPF_HZ, MAX_SC_HPF_HZ);
        }
        if inputs.range.base().is_finite() {
            self.range = inputs.range.base().clamp(DEFAULT_RANGE_DB, MAX_RANGE_DB);
        }
        self.makeup_smoother.set_target(self.makeup);
    }

    #[must_use]
    fn build_ballistics(&self, sr: f32) -> CompressorBallistics {
        let time_coeff = |ms: f32| -> f32 {
            if ms > 0.001 {
                crate::fast_math::fast_exp(-1.0 / (ms * MS_TO_SEC * sr))
            } else {
                0.0
            }
        };
        let slope = 1.0 - 1.0 / self.ratio.max(1.0);
        let thresh_with_knee_db = if self.knee > 0.001 {
            self.thresh - self.knee * 0.5
        } else {
            self.thresh
        };
        let thresh_linear = crate::fast_math::db_to_linear(thresh_with_knee_db);
        let auto_makeup_offset = if self.auto_makeup > 0.5 {
            -self.thresh * slope
        } else {
            0.0
        };
        let settled_makeup_linear = if self.makeup_smoother.is_settled() {
            let total_db = self.makeup_smoother.current + auto_makeup_offset;
            Some(if total_db.abs() <= 1e-6 {
                1.0
            } else {
                crate::fast_math::db_to_linear(total_db)
            })
        } else {
            None
        };
        CompressorBallistics {
            attack_coeff: time_coeff(self.attack),
            release_coeff: time_coeff(self.release),
            fast_rel_coeff: time_coeff(AUTO_RELEASE_FAST_MS),
            slow_rel_coeff: time_coeff(AUTO_RELEASE_SLOW_MS),
            slow_charge_coeff: time_coeff(AUTO_RELEASE_SLOW_CHARGE_MS),
            rms_coeff: time_coeff(self.rms_window_ms),
            thresh: self.thresh,
            thresh_linear,
            slope,
            knee: self.knee,
            max_reduction_db: self.range.clamp(DEFAULT_RANGE_DB, MAX_RANGE_DB),
            auto_makeup_offset,
            settled_makeup_linear,
            use_auto_release: self.auto_release,
        }
    }

    pub(crate) fn process(
        &mut self,
        mut inputs: CompressorNodeInputs,
        outputs: &mut CompressorNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let sr = crate::fast_math::sample_rate_f32(context.sample_rate).max(MIN_SAMPLE_RATE_HZ);
        self.sync_block_inputs(&inputs, sr);

        let lookahead_samples = self.compute_lookahead_samples(sr);
        let max_delay_ch = self.delay_cursors.len().min(MAX_CHANNELS);
        let xfade_len = ((LOOKAHEAD_XFADE_TIME_S * sr).fast_round() as usize).max(1);
        if !self.delay_initialized {
            self.prev_lookahead_samples = lookahead_samples;
            self.target_lookahead_samples = lookahead_samples;
            self.lookahead_xfade_len = xfade_len;
            self.lookahead_xfade_pos = xfade_len;
            self.sc_listen_mix = if self.sc_listen { 1.0 } else { 0.0 };
            self.delay_initialized = true;
        } else if lookahead_samples != self.target_lookahead_samples {
            if self.is_delay_line_silent(self.target_lookahead_samples, lookahead_samples, channels)
            {
                self.prev_lookahead_samples = lookahead_samples;
                self.target_lookahead_samples = lookahead_samples;
                self.lookahead_xfade_len = xfade_len;
                self.lookahead_xfade_pos = xfade_len;
            } else {
                if self.lookahead_xfade_pos >= self.lookahead_xfade_len / 2 {
                    self.prev_lookahead_samples = self.target_lookahead_samples;
                }
                self.target_lookahead_samples = lookahead_samples;
                self.lookahead_xfade_len = xfade_len;
                self.lookahead_xfade_pos = 0;
            }
        }

        if let Some(ref mut sc) = inputs.sidechain {
            sc.bake_gain();
        }
        let sc_signal = inputs.sidechain.as_ref();
        let mut audio_buf = inputs.in_signal.unwrap_or_zeroed(frames, channels, pool);
        self.envelope = self.envelope.max(0.0);
        self.slow_envelope = self.slow_envelope.max(0.0);

        let effective_hpf = self.effective_sc_hpf_hz();
        let filter_active =
            effective_hpf > MIN_SC_HPF_HZ || self.sc_filter_mode == SidechainFilterMode::BandPass;
        let filter_mode = self.sc_filter_mode;
        let (sc_a1, sc_a2, sc_a3) = if filter_active {
            CytomicSvfDetector::compute_coeffs(effective_hpf, sr)
        } else {
            (0.0, 0.0, 0.0)
        };
        let sc_listen = self.sc_listen;
        let ballistics = self.build_ballistics(sr);
        let active_xfade_len = self.lookahead_xfade_len.max(1);
        let sc_listen_target = if sc_listen { 1.0 } else { 0.0 };
        let sc_listen_step = 1.0 / (active_xfade_len as f32);

        for (i, frame) in audio_buf.frames_iter_mut().enumerate().take(frames) {
            let mut det_peak = 0.0f32;
            let mut sc_frame = [0.0f32; MAX_CHANNELS];
            for (ch, slot) in frame.iter().enumerate() {
                let raw_sc = if let Some(sc) = sc_signal {
                    sc.get(i, ch).unwrap_or(0.0)
                } else {
                    *slot
                };
                let filtered_sc = if filter_active {
                    let svf = if ch < MAX_CHANNELS {
                        &mut self.sc_svf_channels[ch]
                    } else {
                        &mut self.sc_svf
                    };
                    svf.process_with_coeffs(raw_sc, sc_a1, sc_a2, sc_a3, filter_mode)
                } else {
                    raw_sc
                };
                if filtered_sc.abs() > det_peak.abs() {
                    det_peak = filtered_sc;
                }
                if ch < MAX_CHANNELS {
                    sc_frame[ch] = filtered_sc;
                }
            }

            let smoothed_makeup = self.makeup_smoother.process();
            let final_gain = self.compute_gain_linear(det_peak.abs(), smoothed_makeup, &ballistics);

            let lookahead_t = if self.lookahead_xfade_pos < active_xfade_len {
                let u = (self.lookahead_xfade_pos as f32) / (active_xfade_len as f32);
                self.lookahead_xfade_pos += 1;
                u * u * (3.0 - 2.0 * u)
            } else {
                self.prev_lookahead_samples = self.target_lookahead_samples;
                1.0
            };

            if (self.sc_listen_mix - sc_listen_target).abs() <= sc_listen_step {
                self.sc_listen_mix = sc_listen_target;
            } else if self.sc_listen_mix < sc_listen_target {
                self.sc_listen_mix += sc_listen_step;
            } else {
                self.sc_listen_mix -= sc_listen_step;
            }
            let m = self.sc_listen_mix.clamp(0.0, 1.0);
            let listen_t = m * m * (3.0 - 2.0 * m);

            let delay_a = self.prev_lookahead_samples;
            let delay_b = self.target_lookahead_samples;
            for (ch, s) in frame.iter_mut().enumerate() {
                let delayed = if ch < max_delay_ch && self.delay_buffer_size > 0 {
                    self.delay_write_and_read(ch, *s, delay_a, delay_b, lookahead_t)
                } else {
                    *s
                };
                let comp_out = delayed * final_gain;
                let sc_val = if let Some(&v) = sc_frame.get(ch) {
                    v
                } else {
                    0.0
                };
                *s = if listen_t <= 0.0 {
                    comp_out
                } else if listen_t >= 1.0 {
                    sc_val
                } else {
                    comp_out + listen_t * (sc_val - comp_out)
                };
            }
        }
        self.sc_svf = self.sc_svf_channels[0];

        if let Some(sc_buf) = inputs.sidechain {
            pool.return_audio_buffer(sc_buf);
        }

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests;
