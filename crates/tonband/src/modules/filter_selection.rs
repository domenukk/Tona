use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use super::{eq::EqNode, ladder_filter::LadderFilterNode};
use crate::graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext};

/// Available filter types for the `FilterSelectionNode` wrapper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum SelectedFilterType {
    Ladder = 0,
    Eq = 1,
}

impl From<f32> for SelectedFilterType {
    fn from(v: f32) -> Self {
        match v as i32 {
            1 => Self::Eq,
            _ => Self::Ladder,
        }
    }
}

/// A wrapper node that allows selecting between different filter implementations.
/// Currently supports Ladder Filter and Parametric EQ.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "FilterSelection",
    doc = "docs/modules/filter_selection.md",
    bypassable,
    manual_state
)]
#[inputs(
    r#in(Audio, required, doc = "Audio Input"),
    filter_type(
        Control,
        min = 0.0,
        max = 4.0,
        default = 0.0,
        doc = "Filter Mode (0=LP24, 1=HP24, 2=BP24, 3=Notch)"
    ),
    cutoff(
        Audio,
        Control,
        min = 20.0,
        max = 20000.0,
        default = 20000.0,
        doc = "Cutoff / Low Freq"
    ),
    res(
        Audio,
        Control,
        min = 0.0,
        max = 10.0,
        default = 0.0,
        doc = "Resonance / Q"
    ),
    drive(
        Audio,
        Control,
        min = 0.0,
        max = 10.0,
        default = 0.0,
        doc = "Drive (Ladder only)"
    ),
    gain(
        Control,
        min = -24.0,
        max = 24.0,
        default = 0.0,
        unit = "dB",
        doc = "Gain (EQ only)"
    )
)]
#[outputs(out(Audio, required, doc = "Filtered Output"))]
pub struct FilterSelectionNode {
    #[parameter(label = "Filter Type", min = 0.0, max = 5.0, default = 0.0, integer)]
    pub filter_type: f32,
    pub selected_type: SelectedFilterType,
    #[parameter(label = "Oversample", min = 0.0, max = 1.0, default = 1.0, integer)]
    pub oversample: f32,
    #[parameter(
        label = "Cutoff",
        min = 20.0,
        max = 20000.0,
        default = 20000.0,
        unit = "Hz"
    )]
    pub cutoff: f32,
    #[parameter(label = "Resonance", min = 0.0, max = 10.0, default = 0.0)]
    pub res: f32,
    #[parameter(label = "Drive", min = 0.0, max = 10.0, default = 0.0)]
    pub drive: f32,
    #[parameter(label = "Gain", min = -24.0, max = 24.0, default = 0.0, unit = "dB")]
    pub gain: f32,
    pub bypassed: bool,
    pub ladder: LadderFilterNode,
    pub eq: EqNode,
}

impl Default for FilterSelectionNode {
    fn default() -> Self {
        Self {
            filter_type: 0.0,
            selected_type: SelectedFilterType::Ladder,
            oversample: if cfg!(not(feature = "embedded-dsp")) {
                1.0
            } else {
                0.0
            },
            cutoff: 20000.0,
            res: 0.0,
            drive: 0.0,
            gain: 0.0,
            bypassed: false,
            ladder: LadderFilterNode::default(),
            eq: EqNode::default(),
        }
    }
}

const PARAM_BYPASS: &str = "bypass";
const PARAM_CUTOFF: &str = "cutoff";
const PARAM_FREQ: &str = "freq";
const PARAM_RES: &str = "res";
const PARAM_RESONANCE: &str = "resonance";
const PARAM_DRIVE: &str = "drive";
const PARAM_GAIN: &str = "gain";
const PARAM_FILTER_TYPE: &str = "filter_type";
const PARAM_LADDER_MODE: &str = "ladder_mode";
const PARAM_MODE: &str = "mode";
const PARAM_TYPE: &str = "type";
const PARAM_SELECTED_TYPE: &str = "selected_type";
const PARAM_OVERSAMPLE: &str = "oversample";
const PARAM_LOW_FREQ: &str = "low_freq";
const PARAM_PEAK1_FREQ: &str = "peak1_freq";
const PARAM_PEAK2_FREQ: &str = "peak2_freq";
const PARAM_HIGH_FREQ: &str = "high_freq";
const PARAM_PEAK1_Q: &str = "peak1_q";
const PARAM_PEAK2_Q: &str = "peak2_q";
const PARAM_LOW_GAIN: &str = "low_gain";
const PARAM_PEAK1_GAIN: &str = "peak1_gain";
const PARAM_PEAK2_GAIN: &str = "peak2_gain";
const PARAM_HIGH_GAIN: &str = "high_gain";
const MIN_POSITIVE_SR_HZ: f32 = 1.0;

pub(crate) use crate::fast_math::sample_rate_f32_or as sample_rate_f32;

impl FilterSelectionNode {
    const PARAM_BYPASS: &'static str = PARAM_BYPASS;
    const BYPASS_ON_THRESHOLD: f32 = 0.5;

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.bypassed = bypass;
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        let val = match name {
            Self::PARAM_BYPASS => {
                if self.bypassed {
                    1.0
                } else {
                    0.0
                }
            }
            PARAM_CUTOFF | PARAM_FREQ => self.cutoff,
            PARAM_RES | PARAM_RESONANCE => self.res,
            PARAM_DRIVE => self.drive,
            PARAM_GAIN => self.gain,
            PARAM_FILTER_TYPE | PARAM_LADDER_MODE | PARAM_MODE | PARAM_TYPE => self.filter_type,
            PARAM_SELECTED_TYPE => self.selected_type as i32 as f32,
            PARAM_OVERSAMPLE => self.oversample,
            _ => return None,
        };
        Some(DataValue::Control(val))
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                Self::PARAM_BYPASS => {
                    self.bypassed = v >= Self::BYPASS_ON_THRESHOLD;
                }
                PARAM_CUTOFF | PARAM_FREQ => {
                    self.cutoff = v;
                    self.ladder
                        .set_parameter(PARAM_CUTOFF, DataValue::Control(v));
                    self.eq.set_parameter(PARAM_LOW_FREQ, DataValue::Control(v));
                    self.eq
                        .set_parameter(PARAM_PEAK1_FREQ, DataValue::Control(v));
                    self.eq
                        .set_parameter(PARAM_PEAK2_FREQ, DataValue::Control(v));
                    self.eq
                        .set_parameter(PARAM_HIGH_FREQ, DataValue::Control(v));
                }
                PARAM_RES | PARAM_RESONANCE => {
                    self.res = v;
                    self.ladder.set_parameter(PARAM_RES, DataValue::Control(v));
                    self.eq.set_parameter(PARAM_PEAK1_Q, DataValue::Control(v));
                    self.eq.set_parameter(PARAM_PEAK2_Q, DataValue::Control(v));
                }
                PARAM_DRIVE => {
                    self.drive = v;
                    self.ladder
                        .set_parameter(PARAM_DRIVE, DataValue::Control(v));
                }
                PARAM_GAIN => {
                    self.gain = v;
                    self.eq.set_parameter(PARAM_LOW_GAIN, DataValue::Control(v));
                    self.eq
                        .set_parameter(PARAM_PEAK1_GAIN, DataValue::Control(v));
                    self.eq
                        .set_parameter(PARAM_PEAK2_GAIN, DataValue::Control(v));
                    self.eq
                        .set_parameter(PARAM_HIGH_GAIN, DataValue::Control(v));
                }
                PARAM_FILTER_TYPE | PARAM_LADDER_MODE | PARAM_MODE => {
                    self.filter_type = v;
                    self.selected_type = SelectedFilterType::Ladder;
                    self.ladder
                        .set_parameter(PARAM_FILTER_TYPE, DataValue::Control(v));
                }
                PARAM_TYPE | PARAM_SELECTED_TYPE => {
                    self.selected_type = SelectedFilterType::from(v);
                    self.filter_type = v;
                    self.ladder
                        .set_parameter(PARAM_FILTER_TYPE, DataValue::Control(v));
                }
                PARAM_OVERSAMPLE => {
                    self.oversample = v.clamp(0.0, 1.0);
                    self.ladder
                        .set_parameter(PARAM_OVERSAMPLE, DataValue::Control(self.oversample));
                }
                _ => {}
            }
        }
    }

    pub fn set_parameter(&mut self, name: &str, value: DataValue) {
        self.set_parameter_impl(name, value);
    }

    pub(crate) fn process(
        &mut self,
        inputs: FilterSelectionNodeInputs,
        outputs: &mut FilterSelectionNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        self.filter_type = inputs.filter_type.base();
        if inputs.cutoff.is_constant() {
            self.cutoff = inputs.cutoff.base();
        }
        if inputs.res.is_constant() {
            self.res = inputs.res.base();
        }
        if inputs.drive.is_constant() {
            self.drive = inputs.drive.base();
        }
        self.gain = inputs.gain.base();

        let mut audio_in = if let Some(inp) = inputs.r#in {
            inp
        } else {
            pool.get_audio_buffer_zeroed(frames, context.channels)
        };

        if self.bypassed {
            outputs.set_out(audio_in, pool);
            return;
        }

        let mut inner_ctx = *context;
        inner_ctx.param_slices = &crate::graph::context::EMPTY_PARAM_SLICES;
        inner_ctx.parameters = &[];

        let selected = self.selected_type;

        match selected {
            SelectedFilterType::Ladder => {
                if inputs.cutoff.is_constant()
                    && inputs.res.is_constant()
                    && inputs.drive.is_constant()
                {
                    self.ladder
                        .set_parameter("cutoff", DataValue::Control(self.cutoff));
                    self.ladder
                        .set_parameter("res", DataValue::Control(self.res));
                    self.ladder
                        .set_parameter("drive", DataValue::Control(self.drive));
                    self.ladder
                        .set_parameter("filter_type", DataValue::Control(self.filter_type));
                    self.ladder.oversample = self.oversample.clamp(0.0, 1.0);
                    if self.ladder.try_fast_passthrough(
                        &mut audio_in,
                        frames,
                        context.channels,
                        sample_rate_f32(context.sample_rate, MIN_POSITIVE_SR_HZ),
                    ) {
                        outputs.set_out(audio_in, pool);
                        return;
                    }
                }

                // Ladder expects: in (0), sidechain (1), cutoff (2), res (3), drive (4), oversample (5), filter_type (6)
                let mut ladder_inputs = pool.get_data_batch(7);
                ladder_inputs.push(DataValue::Audio(audio_in));
                ladder_inputs.push(DataValue::None);
                ladder_inputs.push(DataValue::Control(self.cutoff));
                ladder_inputs.push(DataValue::Control(self.res));
                ladder_inputs.push(DataValue::Control(self.drive));
                ladder_inputs.push(DataValue::Control(self.oversample));
                ladder_inputs.push(DataValue::Control(self.filter_type));

                // Add audio-rate modulations if present
                if let Some(mod_buf) = inputs.cutoff.as_option_slice() {
                    let mod_ch = (mod_buf.len() / frames.max(1)).max(1);
                    let mut b = pool.get_audio_buffer(frames, mod_ch);
                    let copy_len = b.as_raw().len().min(mod_buf.len());
                    b.as_raw_mut()[..copy_len].copy_from_slice(&mod_buf[..copy_len]);
                    ladder_inputs.set(2, DataValue::Audio(b), pool);
                }
                if let Some(mod_buf) = inputs.res.as_option_slice() {
                    let mod_ch = (mod_buf.len() / frames.max(1)).max(1);
                    let mut b = pool.get_audio_buffer(frames, mod_ch);
                    let copy_len = b.as_raw().len().min(mod_buf.len());
                    b.as_raw_mut()[..copy_len].copy_from_slice(&mod_buf[..copy_len]);
                    ladder_inputs.set(3, DataValue::Audio(b), pool);
                }
                if let Some(mod_buf) = inputs.drive.as_option_slice() {
                    let mod_ch = (mod_buf.len() / frames.max(1)).max(1);
                    let mut b = pool.get_audio_buffer(frames, mod_ch);
                    let copy_len = b.as_raw().len().min(mod_buf.len());
                    b.as_raw_mut()[..copy_len].copy_from_slice(&mod_buf[..copy_len]);
                    ladder_inputs.set(4, DataValue::Audio(b), pool);
                }

                let mut ladder_outputs =
                    self.ladder
                        .process_buffer(ladder_inputs, frames, pool, &inner_ctx);
                if !ladder_outputs.is_empty()
                    && let DataValue::Audio(mut out_buf) = ladder_outputs.remove(0)
                {
                    let raw = out_buf.as_raw_mut();
                    let mut has_nan = false;
                    for s in raw.iter_mut() {
                        if s.is_nan() {
                            has_nan = true;
                            *s = 0.0; // Recover to silence, not DC offset
                        }
                    }
                    if has_nan {
                        crate::logging::warn!("Ladder outputs NaN!");
                        self.ladder.reset(); // Reset filter state to prevent NaN cascade
                    }
                    outputs.set_out(out_buf, pool);
                }
                ladder_outputs.return_to_pool(pool);
            }
            SelectedFilterType::Eq => {
                if (audio_in.is_silent() || audio_in.gain() == 0.0)
                    && self.eq.is_silent_settled(context.channels)
                    && self.eq.initialized
                    && (self.eq.low_gain - self.gain).abs() <= 1.0e-4
                {
                    if !audio_in.is_silent() {
                        audio_in.make_silent();
                    }
                    audio_in.ensure_size(frames, context.channels);
                    outputs.set_out(audio_in, pool);
                    return;
                }
                // Eq currently only supports audio input and control parameters via process_buffer.
                self.eq
                    .set_parameter("low_freq", DataValue::Control(self.cutoff));
                self.eq
                    .set_parameter("peak1_freq", DataValue::Control(self.cutoff));
                self.eq
                    .set_parameter("peak2_freq", DataValue::Control(self.cutoff));
                self.eq
                    .set_parameter("high_freq", DataValue::Control(self.cutoff));

                self.eq
                    .set_parameter("peak1_q", DataValue::Control(self.res));
                self.eq
                    .set_parameter("peak2_q", DataValue::Control(self.res));

                self.eq
                    .set_parameter("low_gain", DataValue::Control(self.gain));
                self.eq
                    .set_parameter("peak1_gain", DataValue::Control(self.gain));
                self.eq
                    .set_parameter("peak2_gain", DataValue::Control(self.gain));
                self.eq
                    .set_parameter("high_gain", DataValue::Control(self.gain));

                let mut eq_inputs = pool.get_data_batch(1);
                eq_inputs.push(DataValue::Audio(audio_in));

                let mut eq_outputs = self.eq.process_buffer(eq_inputs, frames, pool, &inner_ctx);
                if !eq_outputs.is_empty()
                    && let DataValue::Audio(out_buf) = eq_outputs.remove(0)
                {
                    outputs.set_out(out_buf, pool);
                }
                eq_outputs.return_to_pool(pool);
            }
        }
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::SetBypass(b) = message {
            self.bypassed = b;
            return;
        }
        self.ladder.handle_message(message.clone());
        self.eq.handle_message(message);
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        if let Some(status) = self.ladder.poll_status() {
            return Some(status);
        }
        self.eq.poll_status()
    }

    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        match self.selected_type {
            SelectedFilterType::Ladder => self.ladder.latency_samples(),
            SelectedFilterType::Eq => self.eq.latency_samples(),
        }
    }

    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        match self.selected_type {
            SelectedFilterType::Ladder => self.ladder.tail_samples(),
            SelectedFilterType::Eq => self.eq.tail_samples(),
        }
    }

    /// Forwards activation to both inner filter nodes so they can
    /// allocate working buffers for the given sample rate and block size.
    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        self.ladder.activate(sample_rate, max_frames);
        self.eq.activate(sample_rate, max_frames);
    }

    /// Forwards deactivation to both inner filter nodes so they can
    /// release working buffers.
    pub fn deactivate_impl(&mut self) {
        self.ladder.deactivate();
        self.eq.deactivate();
    }

    /// Resets both inner filter nodes, clearing all transient DSP state
    /// (filter history, etc.) without changing parameter values.
    pub fn reset_impl(&mut self) {
        self.ladder.reset();
        self.eq.reset();
    }
}

/// Serialized state for the `FilterSelectionNode`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterSelectionState {
    /// Active wrapper backend (`Ladder` vs parametric `Eq`), kept backwards-compatible with presets.
    pub filter_type: SelectedFilterType,
    /// Ladder filter response mode (`0=LP24, 1=HP24, 2=BP24, 3=Notch, 4=Peak, 5=LP12`).
    pub ladder_mode: f32,
    /// The `cutoff`.
    pub cutoff: f32,
    /// The `resonance`.
    pub resonance: f32,
    /// The `drive`.
    pub drive: f32,
    /// The `gain`.
    pub gain: f32,
    /// Ladder 2x oversampling toggle (`0.0` = off, `1.0` = on).
    pub oversample: f32,
}

impl Default for FilterSelectionState {
    fn default() -> Self {
        Self {
            filter_type: SelectedFilterType::Ladder,
            ladder_mode: 0.0,
            cutoff: 1000.0,
            resonance: 0.707,
            drive: 0.0,
            gain: 0.0,
            oversample: if cfg!(not(feature = "embedded-dsp")) {
                1.0
            } else {
                0.0
            },
        }
    }
}

crate::impl_node_state!(FilterSelectionState, "Filter Selection", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "filter_type" | "ladder_mode" | "mode" => Some(0),
            "cutoff" | "freq" => Some(1),
            "res" | "resonance" => Some(2),
            "drive" => Some(3),
            "gain" => Some(4),
            "selected_type" | "type" => Some(5),
            "oversample" => Some(6),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            0 => {
                self.ladder_mode = value.clamp(0.0, 5.0);
                self.filter_type = SelectedFilterType::Ladder;
            }
            1 => self.cutoff = value,
            2 => self.resonance = value,
            3 => self.drive = value,
            4 => self.gain = value,
            5 => self.filter_type = SelectedFilterType::from(value),
            6 => self.oversample = value.clamp(0.0, 1.0),
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            0 => Some(self.ladder_mode),
            1 => Some(self.cutoff),
            2 => Some(self.resonance),
            3 => Some(self.drive),
            4 => Some(self.gain),
            5 => Some(self.filter_type as i32 as f32),
            6 => Some(self.oversample),
            _ => None,
        }
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control()
            && let Some(idx) = self.parameter_index(name)
        {
            self.set_parameter_fast(idx, v);
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        self.parameter_index(name)
            .and_then(|idx| self.get_parameter_fast(idx))
            .map(DataValue::Control)
    }
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

    const SAMPLE_RATE: f64 = 44100.0;
    const FRAMES: usize = 256;

    #[test]
    fn test_selected_filter_type_from_f32() {
        assert_eq!(SelectedFilterType::from(0.0), SelectedFilterType::Ladder);
        assert_eq!(SelectedFilterType::from(1.0), SelectedFilterType::Eq);
        assert_eq!(SelectedFilterType::from(0.5), SelectedFilterType::Ladder);
        assert_eq!(SelectedFilterType::from(-1.0), SelectedFilterType::Ladder);
    }

    #[test]
    fn test_default_filter_selection_node() {
        let node = FilterSelectionNode::default();
        assert_eq!(node.filter_type, 0.0);
        assert_eq!(node.cutoff, 20000.0);
        assert_eq!(node.res, 0.0);
        assert_eq!(node.drive, 0.0);
        assert_eq!(node.gain, 0.0);
    }

    #[test]
    fn test_set_parameter_impl_cutoff() {
        let mut node = FilterSelectionNode::default();
        node.set_parameter_impl("cutoff", DataValue::Control(2000.0));
        assert_eq!(node.cutoff, 2000.0);
    }

    #[test]
    fn test_set_parameter_impl_filter_type() {
        let mut node = FilterSelectionNode::default();
        node.set_parameter_impl("filter_type", DataValue::Control(1.0));
        assert_eq!(node.filter_type, 1.0);
    }

    #[test]
    fn test_set_parameter_impl_res_drive_gain() {
        let mut node = FilterSelectionNode::default();
        node.set_parameter_impl("res", DataValue::Control(3.0));
        assert_eq!(node.res, 3.0);

        node.set_parameter_impl("drive", DataValue::Control(0.5));
        assert_eq!(node.drive, 0.5);

        node.set_parameter_impl("gain", DataValue::Control(6.0));
        assert_eq!(node.gain, 6.0);
    }

    #[test]
    fn test_set_parameter_impl_unknown_is_noop() {
        let mut node = FilterSelectionNode::default();
        node.set_parameter_impl("nonexistent", DataValue::Control(999.0));
        // Should not change any field
        assert_eq!(node.cutoff, 20000.0);
    }

    #[test]
    fn test_ladder_filter_produces_finite_output() {
        let mut node = FilterSelectionNode::default();
        node.activate_impl(SAMPLE_RATE, FRAMES);
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Warm up
        for _ in 0..5 {
            let in_buf =
                crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.5, FRAMES, 1, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.0),    // filter_type = Ladder
                DataValue::Control(1000.0), // cutoff
                DataValue::Control(0.707),  // res
                DataValue::Control(0.0),    // drive
                DataValue::Control(0.0),    // gain
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let in_buf =
            crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.5, FRAMES, 1, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0),
            DataValue::Control(1000.0),
            DataValue::Control(0.707),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        assert!(
            out_buf.as_raw().iter().all(|s| s.is_finite()),
            "All output samples should be finite"
        );
    }

    #[test]
    fn test_eq_filter_produces_finite_output() {
        let mut node = FilterSelectionNode::default();
        node.activate_impl(SAMPLE_RATE, FRAMES);
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        for _ in 0..5 {
            let in_buf =
                crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.5, FRAMES, 1, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(1.0),    // filter_type = Eq
                DataValue::Control(1000.0), // cutoff
                DataValue::Control(0.707),  // res
                DataValue::Control(0.0),    // drive
                DataValue::Control(0.0),    // gain
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let in_buf =
            crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.5, FRAMES, 1, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(1000.0),
            DataValue::Control(0.707),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        assert!(
            out_buf.as_raw().iter().all(|s| s.is_finite()),
            "EQ output should be finite"
        );
    }

    #[test]
    fn test_filter_selection_state_default() {
        let state = FilterSelectionState::default();
        assert_eq!(state.filter_type, SelectedFilterType::Ladder);
        assert_eq!(state.cutoff, 1000.0);
        assert!((state.resonance - 0.707).abs() < 0.001);
        assert_eq!(state.drive, 0.0);
        assert_eq!(state.gain, 0.0);
    }

    #[test]
    fn test_reset_impl_does_not_panic() {
        let mut node = FilterSelectionNode::default();
        node.activate_impl(SAMPLE_RATE, FRAMES);
        node.reset_impl();
        // Verify that processing still works after reset
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);
        let in_buf =
            crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.5, FRAMES, 1, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0),
            DataValue::Control(1000.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        assert!(!out.is_empty(), "Expected output batch after reset");
    }

    #[test]
    fn test_silence_produces_near_silence() {
        let mut node = FilterSelectionNode::default();
        node.activate_impl(SAMPLE_RATE, FRAMES);
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0), // Ladder
            DataValue::Control(1000.0),
            DataValue::Control(0.707),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let max_abs = out_buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            max_abs < 0.01,
            "Silence in should give near-silence out, max_abs={max_abs}"
        );
    }

    #[test]
    fn test_filter_selection_hp24_mode_attenuates_low_bass() {
        let mut node = FilterSelectionNode::default();
        node.activate_impl(SAMPLE_RATE, FRAMES);
        node.set_parameter("filter_type", DataValue::Control(1.0)); // HP24
        node.set_parameter("cutoff", DataValue::Control(2500.0));
        node.set_parameter("oversample", DataValue::Control(0.0));

        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

        let mut low_rms = 0.0_f32;
        for _ in 0..8 {
            let in_buf =
                crate::test_utils::sine_buffer_with(&mut pool, 100.0, 0.8, FRAMES, 2, SAMPLE_RATE);
            let out = node.process_buffer(
                DataBatch::new(alloc::vec![DataValue::Audio(in_buf)]),
                FRAMES,
                &mut pool,
                &ctx,
            );
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected audio output");
            };
            let sum_sq: f32 = buf.as_raw().iter().map(|s| s * s).sum();
            low_rms = libm::sqrtf(sum_sq / buf.as_raw().len() as f32);
            out.return_to_pool(&mut pool);
        }
        assert!(
            low_rms < 0.02,
            "FilterSelectionNode with filter_type=1.0 must run real HP24 instead of flat EQ bypass, got rms={low_rms}"
        );
    }

    #[test]
    fn test_filter_selection_isolates_inner_context_and_preserves_cutoff_under_cv_mod() {
        let mut node = FilterSelectionNode::default();
        node.activate_impl(SAMPLE_RATE, FRAMES);
        node.set_parameter("cutoff", DataValue::Control(1500.0));
        node.set_parameter("oversample", DataValue::Control(0.0));

        let mut pool = AudioBufferPool::new();
        let outer_slice = [0.0_f32; FRAMES];
        let mut slices = crate::graph::context::EMPTY_PARAM_SLICES;
        slices[0] = Some(&outer_slice);
        let mut ctx = crate::test_utils::make_context(2, SAMPLE_RATE);
        ctx.param_slices = &slices;

        let in_buf =
            crate::test_utils::sine_buffer_with(&mut pool, 400.0, 0.5, FRAMES, 2, SAMPLE_RATE);
        let mut cv_mod = pool.get_audio_buffer(FRAMES, 1);
        cv_mod.as_raw_mut().fill(0.25);

        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0),
            DataValue::Audio(cv_mod),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        assert!(
            (node.cutoff - 1500.0).abs() < 1e-4,
            "Audio-rate CV cutoff modulation must not overwrite FilterSelectionNode::cutoff (1500 Hz), got {}",
            node.cutoff
        );
        out.return_to_pool(&mut pool);
    }

    #[test]
    fn test_filter_selection_wide_open_passthrough_and_click_free_sweep_to_1khz() {
        let mut node = FilterSelectionNode::default();
        node.activate_impl(48_000.0, FRAMES);
        node.set_parameter("oversample", DataValue::Control(0.0));
        node.set_parameter("cutoff", DataValue::Control(20_000.0));
        node.set_parameter("res", DataValue::Control(0.0));
        node.set_parameter("drive", DataValue::Control(0.0));

        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, 48_000.0);

        // 1. Multi-block wide-open 20 kHz passthrough must stay bit-exact across blocks
        let mut phase = 0.0_f32;
        let phase_inc = core::f32::consts::TAU * 220.0 / 48_000.0;
        let mut prev_sample = 0.0_f32;
        for blk in 0..4 {
            let mut in_buf = pool.get_audio_buffer(FRAMES, 2);
            for frame in in_buf.frames_iter_mut() {
                let s = 0.8 * libm::cosf(phase);
                frame[0] = s;
                frame[1] = -s;
                phase += phase_inc;
            }
            let expected = in_buf.as_raw().to_vec();
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.0),
                DataValue::Control(20_000.0),
                DataValue::Control(0.0),
                DataValue::Control(0.0),
                DataValue::Control(0.0),
            ]);
            let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio output at wide-open block {blk}");
            };
            assert_eq!(
                out_buf.as_raw(),
                expected.as_slice(),
                "Wide-open 20 kHz FilterSelectionNode must be bit-exact passthrough on block {blk}"
            );
            prev_sample = out_buf.as_raw()[(FRAMES - 1) * 2];
            out.return_to_pool(&mut pool);
        }

        // 2. Sudden cutoff sweep down from 20 kHz -> 1 kHz must transition click-free without step discontinuity
        node.set_parameter(PARAM_CUTOFF, DataValue::Control(1_000.0));
        let mut max_step = 0.0_f32;
        for _ in 0..8 {
            let mut in_buf = pool.get_audio_buffer(FRAMES, 2);
            for frame in in_buf.frames_iter_mut() {
                let s = 0.8 * libm::cosf(phase);
                frame[0] = s;
                frame[1] = -s;
                phase += phase_inc;
            }
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.0),
                DataValue::Control(1_000.0),
                DataValue::Control(0.0),
                DataValue::Control(0.0),
                DataValue::Control(0.0),
            ]);
            let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio output during 20 kHz -> 1 kHz sweep");
            };
            for frame in out_buf.frames_iter() {
                let s = frame[0];
                max_step = max_step.max((s - prev_sample).abs());
                prev_sample = s;
            }
            out.return_to_pool(&mut pool);
        }
        assert!(
            max_step < 0.08,
            "Sweep from wide-open 20 kHz down to 1 kHz clicked! max_step={max_step:.4}"
        );
    }

    #[test]
    fn test_filter_selection_get_parameter_all_fields_and_oversample() {
        let mut node = FilterSelectionNode::default();
        node.set_parameter(PARAM_BYPASS, DataValue::Control(1.0));
        node.set_parameter(PARAM_CUTOFF, DataValue::Control(1_250.0));
        node.set_parameter(PARAM_RES, DataValue::Control(2.2));
        node.set_parameter(PARAM_DRIVE, DataValue::Control(3.5));
        node.set_parameter(PARAM_GAIN, DataValue::Control(-6.0));
        node.set_parameter(PARAM_FILTER_TYPE, DataValue::Control(2.0));
        node.set_parameter(PARAM_OVERSAMPLE, DataValue::Control(0.0));

        assert_eq!(
            node.get_parameter(PARAM_BYPASS),
            Some(DataValue::Control(1.0))
        );
        assert_eq!(
            node.get_parameter_impl(PARAM_CUTOFF),
            Some(DataValue::Control(1_250.0))
        );
        assert_eq!(
            node.get_parameter_impl(PARAM_RES),
            Some(DataValue::Control(2.2))
        );
        assert_eq!(
            node.get_parameter_impl(PARAM_DRIVE),
            Some(DataValue::Control(3.5))
        );
        assert_eq!(
            node.get_parameter_impl(PARAM_GAIN),
            Some(DataValue::Control(-6.0))
        );
        assert_eq!(
            node.get_parameter_impl(PARAM_FILTER_TYPE),
            Some(DataValue::Control(2.0))
        );
        assert_eq!(
            node.get_parameter(PARAM_OVERSAMPLE),
            Some(DataValue::Control(0.0))
        );
        assert_eq!(
            node.get_parameter(PARAM_SELECTED_TYPE),
            Some(DataValue::Control(0.0))
        );
    }
}
