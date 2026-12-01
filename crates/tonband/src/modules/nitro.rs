use alloc::vec::Vec;

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::graph::{AudioBufferExt, AudioBufferPool, ProcessContext};

/// A versatile filter node with two SVF filters and flexible routing.
#[derive(Debug)]
#[audio_node]
#[node(name = "Nitro", doc = "docs/modules/nitro.md", manual_state)]
#[inputs(
    r#in(Audio, required, doc = "Audio Input"),
    cutoff1(
        Control,
        Audio,
        default = 1000.0,
        min = 20.0,
        max = 20000.0,
        unit = "Hz",
        doc = "Filter 1 Cutoff"
    ),
    res1(
        Control,
        default = 0.5,
        min = 0.01,
        max = 1.0,
        doc = "Filter 1 Resonance"
    ),
    type1(
        Control,
        default = 0.0,
        min = 0.0,
        max = 3.0,
        doc = "Filter 1 Type (0=LP, 1=HP, 2=BP, 3=Peak)"
    ),
    cutoff2(
        Control,
        Audio,
        default = 1000.0,
        min = 20.0,
        max = 20000.0,
        unit = "Hz",
        doc = "Filter 2 Cutoff"
    ),
    res2(
        Control,
        default = 0.5,
        min = 0.01,
        max = 1.0,
        doc = "Filter 2 Resonance"
    ),
    type2(
        Control,
        default = 0.0,
        min = 0.0,
        max = 3.0,
        doc = "Filter 2 Type (0=LP, 1=HP, 2=BP, 3=Peak)"
    ),
    routing(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Filter Routing (0=Series, 1=Parallel)"
    )
)]
#[outputs(out(Audio, required, doc = "Filtered Output"))]
pub struct NitroNode {
    pub cutoff1: f32,
    pub res1: f32,
    pub type1: f32,
    pub cutoff2: f32,
    pub res2: f32,
    pub type2: f32,
    pub routing: f32,

    pub state1: Vec<SvfState>,
    pub state2: Vec<SvfState>,
    pub sample_rate: f32,
}

#[derive(Debug, Clone, Default)]
pub struct SvfState {
    pub ic1eq: f32,
    pub ic2eq: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NitroFilterType {
    Lowpass,
    Highpass,
    Bandpass,
    Peak,
}

impl From<f32> for NitroFilterType {
    fn from(f: f32) -> Self {
        match f as i32 {
            1 => Self::Highpass,
            2 => Self::Bandpass,
            3 => Self::Peak,
            _ => Self::Lowpass,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NitroRouting {
    Series,
    Parallel,
}

impl From<f32> for NitroRouting {
    fn from(f: f32) -> Self {
        match f as i32 {
            1 => Self::Parallel,
            _ => Self::Series,
        }
    }
}

impl Default for NitroNode {
    fn default() -> Self {
        Self {
            cutoff1: 1000.0,
            res1: 0.5,
            type1: 0.0,
            cutoff2: 1000.0,
            res2: 0.5,
            type2: 0.0,
            routing: 0.0,
            state1: Vec::new(),
            state2: Vec::new(),
            sample_rate: 44100.0,
        }
    }
}
impl NitroNode {
    /// Clears both filters' per-channel integrators without touching parameters.
    pub fn reset_impl(&mut self) {
        for state in self.state1.iter_mut().chain(self.state2.iter_mut()) {
            *state = SvfState::default();
        }
    }

    pub fn activate_impl(&mut self, _sample_rate: f64, _max_frames: usize) {
        let max_channels = 8;
        if self.state1.len() < max_channels {
            self.state1.resize(max_channels, SvfState::default());
            self.state2.resize(max_channels, SvfState::default());
        }
    }
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub(crate) fn process(
        &mut self,
        inputs: NitroNodeInputs,
        outputs: &mut NitroNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        self.sample_rate = context.sample_rate as f32;
        if inputs.cutoff1.is_constant() {
            self.cutoff1 = inputs.cutoff1.base();
        }
        self.res1 = inputs.res1.base();
        self.type1 = inputs.type1.base();
        if inputs.cutoff2.is_constant() {
            self.cutoff2 = inputs.cutoff2.base();
        }
        self.res2 = inputs.res2.base();
        self.type2 = inputs.type2.base();
        self.routing = inputs.routing.base();

        let type1_enum = NitroFilterType::from(self.type1);
        let type2_enum = NitroFilterType::from(self.type2);
        let routing_enum = NitroRouting::from(self.routing);

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);

        if self.state1.len() < channels {
            self.state1.resize(channels, SvfState::default());
            self.state2.resize(channels, SvfState::default());
        }

        let cutoff1_buf = inputs.cutoff1.as_option_slice();
        let cutoff2_buf = inputs.cutoff2.as_option_slice();

        let raw = audio_in.as_raw_mut();
        let buf_channels = raw.len() / frames;
        let inv_sr = 1.0 / self.sample_rate;
        let max_fc = self.sample_rate * 0.45;

        for i in 0..frames {
            let mut fc1 = self.cutoff1;
            if let Some(b) = cutoff1_buf {
                fc1 += b.get(i).copied().unwrap_or(0.0);
            }
            fc1 = fc1.clamp(20.0, max_fc);

            let mut fc2 = self.cutoff2;
            if let Some(b) = cutoff2_buf {
                fc2 += b.get(i).copied().unwrap_or(0.0);
            }
            fc2 = fc2.clamp(20.0, max_fc);

            let g1 = crate::fast_math::trig::fast_tan_for_filter(fc1, inv_sr);
            let k1 = 1.0 / self.res1.max(0.01);
            let a1_1 = 1.0 / (1.0 + g1 * (g1 + k1));
            let a2_1 = g1 * a1_1;
            let a3_1 = g1 * a2_1;

            let g2 = crate::fast_math::trig::fast_tan_for_filter(fc2, inv_sr);
            let k2 = 1.0 / self.res2.max(0.01);
            let a1_2 = 1.0 / (1.0 + g2 * (g2 + k2));
            let a2_2 = g2 * a1_2;
            let a3_2 = g2 * a2_2;

            for ch in 0..buf_channels {
                let idx = i * buf_channels + ch;
                let in_sample = raw[idx];

                let state1 = &mut self.state1[ch];
                let v3_1 = in_sample - state1.ic2eq;
                let v1_1 = a1_1 * state1.ic1eq + a2_1 * v3_1;
                let v2_1 = state1.ic2eq + a2_1 * state1.ic1eq + a3_1 * v3_1;
                let ic1_1 = 2.0 * v1_1 - state1.ic1eq;
                state1.ic1eq = if ic1_1.is_finite() && ic1_1.abs() > 1e-25 {
                    ic1_1
                } else {
                    0.0
                };
                let ic2_1 = 2.0 * v2_1 - state1.ic2eq;
                state1.ic2eq = if ic2_1.is_finite() && ic2_1.abs() > 1e-25 {
                    ic2_1
                } else {
                    0.0
                };

                let out1 = match type1_enum {
                    NitroFilterType::Lowpass => v2_1,
                    NitroFilterType::Highpass => in_sample - k1 * v1_1 - v2_1,
                    NitroFilterType::Bandpass => v1_1,
                    NitroFilterType::Peak => in_sample - 2.0 * k1 * v1_1,
                };

                // Process Filter 2
                let state2 = &mut self.state2[ch];
                let in2 = if routing_enum == NitroRouting::Series {
                    out1
                } else {
                    in_sample
                };

                let v3_2 = in2 - state2.ic2eq;
                let v1_2 = a1_2 * state2.ic1eq + a2_2 * v3_2;
                let v2_2 = state2.ic2eq + a2_2 * state2.ic1eq + a3_2 * v3_2;
                let ic1_2 = 2.0 * v1_2 - state2.ic1eq;
                state2.ic1eq = if ic1_2.is_finite() && ic1_2.abs() > 1e-25 {
                    ic1_2
                } else {
                    0.0
                };
                let ic2_2 = 2.0 * v2_2 - state2.ic2eq;
                state2.ic2eq = if ic2_2.is_finite() && ic2_2.abs() > 1e-25 {
                    ic2_2
                } else {
                    0.0
                };

                let out2 = match type2_enum {
                    NitroFilterType::Lowpass => v2_2,
                    NitroFilterType::Highpass => in2 - k2 * v1_2 - v2_2,
                    NitroFilterType::Bandpass => v1_2,
                    NitroFilterType::Peak => in2 - 2.0 * k2 * v1_2,
                };

                if routing_enum == NitroRouting::Parallel {
                    raw[idx] = f32::midpoint(out1, out2);
                } else {
                    raw[idx] = out2;
                }
            }
        }
        outputs.set_out(audio_in, pool);
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }
}

/// Serialized state for the `NitroNode`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NitroState {
    pub cutoff1: f32,
    pub res1: f32,
    pub type1: f32,
    pub cutoff2: f32,
    pub res2: f32,
    pub type2: f32,
    pub routing: f32,
}

impl Default for NitroState {
    fn default() -> Self {
        Self {
            cutoff1: 1000.0,
            res1: 0.5,
            type1: 0.0,
            cutoff2: 1000.0,
            res2: 0.5,
            type2: 0.0,
            routing: 0.0,
        }
    }
}

crate::impl_node_state!(
    NitroState,
    "Nitro",
    params {
        cutoff1,
        res1,
        type1,
        cutoff2,
        res2,
        type2,
        routing
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_nitro_filter_type_from_f32() {
        assert_eq!(NitroFilterType::from(0.0), NitroFilterType::Lowpass);
        assert_eq!(NitroFilterType::from(1.0), NitroFilterType::Highpass);
        assert_eq!(NitroFilterType::from(2.0), NitroFilterType::Bandpass);
        assert_eq!(NitroFilterType::from(3.0), NitroFilterType::Peak);
        // Out-of-range values default to Lowpass
        assert_eq!(NitroFilterType::from(-1.0), NitroFilterType::Lowpass);
        assert_eq!(NitroFilterType::from(99.0), NitroFilterType::Lowpass);
    }

    #[test]
    fn test_nitro_routing_from_f32() {
        assert_eq!(NitroRouting::from(0.0), NitroRouting::Series);
        assert_eq!(NitroRouting::from(1.0), NitroRouting::Parallel);
        // Out-of-range defaults to Series
        assert_eq!(NitroRouting::from(-1.0), NitroRouting::Series);
        assert_eq!(NitroRouting::from(2.0), NitroRouting::Series);
    }

    #[test]
    fn test_svf_state_default_is_zeroed() {
        let state = SvfState::default();
        assert_eq!(state.ic1eq, 0.0);
        assert_eq!(state.ic2eq, 0.0);
    }

    #[test]
    fn test_nitro_node_default_values() {
        let node = NitroNode::default();
        assert_eq!(node.cutoff1, 1000.0);
        assert_eq!(node.cutoff2, 1000.0);
        assert_eq!(node.res1, 0.5);
        assert_eq!(node.res2, 0.5);
        assert_eq!(node.type1, 0.0);
        assert_eq!(node.type2, 0.0);
        assert_eq!(node.routing, 0.0);
        assert_eq!(node.sample_rate, 44100.0);
        assert_eq!(node.state1.len(), 0);
        assert_eq!(node.state2.len(), 0);
    }

    #[test]
    fn test_nitro_state_default_matches_node() {
        let state = NitroState::default();
        let node = NitroNode::default();
        assert_eq!(state.cutoff1, node.cutoff1);
        assert_eq!(state.res1, node.res1);
        assert_eq!(state.type1, node.type1);
        assert_eq!(state.cutoff2, node.cutoff2);
        assert_eq!(state.res2, node.res2);
        assert_eq!(state.type2, node.type2);
        assert_eq!(state.routing, node.routing);

        assert_eq!(NitroRouting::from(5.0), NitroRouting::Series); // fallback
    }

    #[test]
    fn test_nitro_lowpass_attenuates_high_frequencies() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..Default::default()
        };

        // Generate a high-frequency signal (10 kHz) and filter with LP at 200 Hz
        let frames = 512;
        let mut node = NitroNode {
            cutoff1: 200.0,
            res1: 0.5,
            type1: 0.0, // Lowpass
            cutoff2: 200.0,
            res2: 0.5,
            type2: 0.0,   // Lowpass
            routing: 0.0, // Series
            ..Default::default()
        };

        let mut in_buf = pool.get_audio_buffer(frames, 1);
        let raw = in_buf.as_raw_mut();
        let mut input_energy = 0.0_f64;
        for (i, val_ref) in raw.iter_mut().enumerate().take(frames) {
            let t = i as f32 / 44100.0;
            let val = (2.0 * core::f32::consts::PI * 10000.0 * t).sin();
            *val_ref = val;
            input_energy += (val as f64) * (val as f64);
        }

        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));

        let output = node.process_buffer(batch, frames, &mut pool, &ctx);
        let out_buf = output[0].as_audio().unwrap();
        let out_raw = out_buf.as_raw();

        let mut output_energy = 0.0_f64;
        for &val in out_raw.iter().take(frames) {
            output_energy += (val as f64) * (val as f64);
        }

        // LP at 200 Hz should strongly attenuate a 10 kHz signal
        assert!(
            output_energy < input_energy * 0.01,
            "LP filter should attenuate 10kHz signal: input_energy={input_energy}, output_energy={output_energy}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_nitro_parallel_vs_series_routing_differs() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 256;
        let make_input = |pool: &mut AudioBufferPool| {
            let mut in_buf = pool.get_audio_buffer(frames, 1);
            let raw = in_buf.as_raw_mut();
            for (i, val_ref) in raw.iter_mut().enumerate().take(frames) {
                let t = i as f32 / 44100.0;
                *val_ref = (2.0 * core::f32::consts::PI * 1000.0 * t).sin();
            }
            in_buf
        };

        // Series
        let mut node_series = NitroNode {
            cutoff1: 500.0,
            type1: 0.0, // LP
            cutoff2: 2000.0,
            type2: 1.0,   // HP
            routing: 0.0, // Series
            ..Default::default()
        };
        let mut batch_s = DataBatch::default();
        batch_s.push(DataValue::Audio(make_input(&mut pool)));
        let out_s = node_series.process_buffer(batch_s, frames, &mut pool, &ctx);
        let raw_s: Vec<f32> = out_s[0].as_audio().unwrap().as_raw().to_vec();

        // Parallel
        let mut node_parallel = NitroNode {
            cutoff1: 500.0,
            type1: 0.0, // LP
            cutoff2: 2000.0,
            type2: 1.0,   // HP
            routing: 1.0, // Parallel
            ..Default::default()
        };
        let mut batch_p = DataBatch::default();
        batch_p.push(DataValue::Audio(make_input(&mut pool)));
        let out_p = node_parallel.process_buffer(batch_p, frames, &mut pool, &ctx);
        let raw_p: Vec<f32> = out_p[0].as_audio().unwrap().as_raw().to_vec();

        let mut any_different = false;
        for i in 0..frames {
            if (raw_s[i] - raw_p[i]).abs() > 1e-6 {
                any_different = true;
                break;
            }
        }
        assert!(
            any_different,
            "Series and parallel routing should produce different output"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    const RESET_TEST_FRAMES: usize = 128;
    const RESET_TEST_SAMPLE_RATE: f64 = 44100.0;
    const RESET_TEST_TONE_HZ: f32 = 440.0;
    const STEREO_CHANNELS: usize = 2;
    const LEFT_CHANNEL: usize = 0;
    const RIGHT_CHANNEL: usize = 1;
    const RESET_TOLERANCE: f32 = 1e-6;

    fn resonant_nitro() -> NitroNode {
        NitroNode {
            cutoff1: 800.0,
            res1: 0.9,
            type1: 0.0,
            cutoff2: 1200.0,
            res2: 0.9,
            type2: 2.0,
            routing: 0.0,
            ..Default::default()
        }
    }

    /// Processes one stereo block; `left`/`right` select which channels carry a sine tone.
    fn process_stereo_block(
        node: &mut NitroNode,
        pool: &mut AudioBufferPool,
        left: bool,
        right: bool,
    ) -> Vec<f32> {
        let ctx = ProcessContext {
            channels: STEREO_CHANNELS,
            sample_rate: RESET_TEST_SAMPLE_RATE,
            ..Default::default()
        };
        let mut in_buf = pool.get_audio_buffer(RESET_TEST_FRAMES, STEREO_CHANNELS);
        for (frame, samples) in in_buf
            .as_raw_mut()
            .as_chunks_mut::<STEREO_CHANNELS>()
            .0
            .iter_mut()
            .enumerate()
        {
            let phase = 2.0 * core::f32::consts::PI * RESET_TEST_TONE_HZ * frame as f32
                / RESET_TEST_SAMPLE_RATE as f32;
            let tone = phase.sin();
            samples[LEFT_CHANNEL] = if left { tone } else { 0.0 };
            samples[RIGHT_CHANNEL] = if right { tone } else { 0.0 };
        }
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));
        let output = node.process_buffer(batch, RESET_TEST_FRAMES, pool, &ctx);
        let raw = output[0]
            .as_audio()
            .expect("Nitro must emit an audio buffer")
            .as_raw()
            .to_vec();
        output.return_to_pool(pool);
        raw
    }

    #[test]
    fn test_nitro_reset_clears_filter_state() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();

        let mut used = resonant_nitro();
        process_stereo_block(&mut used, &mut pool, true, true);
        assert!(
            used.state1.iter().any(|s| s.ic1eq != 0.0 || s.ic2eq != 0.0),
            "Driving the filter must build integrator state"
        );
        used.reset();
        let after_reset = process_stereo_block(&mut used, &mut pool, true, true);

        let mut fresh = resonant_nitro();
        let expected = process_stereo_block(&mut fresh, &mut pool, true, true);

        for (i, (got, want)) in after_reset.iter().zip(&expected).enumerate() {
            assert!(
                (got - want).abs() <= RESET_TOLERANCE,
                "Sample {i} after reset ({got}) must match a fresh node ({want})"
            );
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_nitro_left_only_input_leaves_right_silent() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();

        let mut node = resonant_nitro();
        let out = process_stereo_block(&mut node, &mut pool, true, false);

        let left_energy: f32 = out
            .iter()
            .skip(LEFT_CHANNEL)
            .step_by(STEREO_CHANNELS)
            .map(|s| s * s)
            .sum();
        assert!(left_energy > 0.0, "Left channel must carry filtered signal");
        for (frame, samples) in out.as_chunks::<STEREO_CHANNELS>().0.iter().enumerate() {
            assert_eq!(
                samples[RIGHT_CHANNEL], 0.0,
                "Right channel frame {frame} must stay silent (no shared integrators)"
            );
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_nitro_state_default_values() {
        let state = NitroState::default();
        assert!((state.cutoff1 - 1000.0).abs() < f32::EPSILON);
        assert!((state.res1 - 0.5).abs() < f32::EPSILON);
        assert!((state.type1 - 0.0).abs() < f32::EPSILON);
        assert!((state.cutoff2 - 1000.0).abs() < f32::EPSILON);
        assert!((state.routing - 0.0).abs() < f32::EPSILON);
    }
}
