use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::graph::{AudioBufferPool, DataValue, ProcessContext};

/// Listed minimum `output_count`.
const MIN_OUTPUT_COUNT: f32 = 1.0;
/// Listed maximum `output_count`.
const MAX_OUTPUT_COUNT: f32 = 16.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultState {
    pub output_count: usize,
}

impl Default for MultState {
    fn default() -> Self {
        Self { output_count: 2 }
    }
}

crate::impl_node_state!(MultState, "Mult", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        if name == "output_count" {
            Some(0)
        } else {
            None
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        if idx == 0 && value.is_finite() {
            self.output_count = value.clamp(MIN_OUTPUT_COUNT, MAX_OUTPUT_COUNT) as usize;
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        if idx == 0 {
            Some(self.output_count as f32)
        } else {
            None
        }
    }
});

/// Message to update the number of output ports for a `MultNode`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdatePortCount {
    pub count: usize,
}

/// A node that splits one signal into multiple outputs.
#[derive(Debug)]
#[audio_node]
#[node(name = "Mult", doc = "docs/modules/mult.md", manual_state)]
#[inputs(r#in(Audio, Control, Midi, required, doc = "Input Signal"))]
#[outputs(out(
    Audio,
    Control,
    Midi,
    count = "self.output_count",
    doc = "Output Signal"
))]
pub struct MultNode {
    pub output_count: usize,
}

impl Default for MultNode {
    fn default() -> Self {
        Self { output_count: 2 }
    }
}

impl MultNode {
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }
    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::Custom(custom) => {
                if let Some(update) = custom.as_any().downcast_ref::<UpdatePortCount>() {
                    self.output_count = update.count;
                } else if let Some(state) = custom.as_any().downcast_ref::<MultState>() {
                    self.output_count = state.output_count;
                }
            }
            _ => {
                crate::logging::debug!("[MultNode] Ignoring unhandled message: {message:?}");
            }
        }
    }

    pub(crate) fn process(
        &self,
        inputs: MultNodeInputs,
        outputs: &mut MultNodeOutputsWriter,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        if let Some(val) = inputs.r#in {
            for i in 0..self.output_count {
                if let Some(buf) = val.as_audio() {
                    outputs.set_out(i, buf.clone_with_pool(pool), pool);
                } else if let Some(ctrl) = val.as_control() {
                    outputs.set_out(i, ctrl, pool);
                } else if let Some(midi) = val.as_midi() {
                    let mut m_buf = pool.get_midi_buffer();
                    m_buf.as_vec_mut().extend_from_slice(midi.as_vec());
                    outputs.set_out(i, m_buf, pool);
                }
            }
            val.recycle(pool);
        }
    }
    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        if name == "output_count"
            && let Some(v) = value.as_control().filter(|v| v.is_finite())
        {
            self.output_count = v.clamp(MIN_OUTPUT_COUNT, MAX_OUTPUT_COUNT) as usize;
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        if name == "output_count" {
            Some(DataValue::Control(self.output_count as f32))
        } else {
            None
        }
    }

    #[must_use]
    pub fn parameters_impl(&self) -> Vec<crate::graph::ParameterDefinition> {
        vec![
            crate::graph::ParameterDefinition::new(
                "output_count",
                "Output Count",
                MIN_OUTPUT_COUNT,
                MAX_OUTPUT_COUNT,
                2.0,
            )
            .with_step(1.0)
            .as_integer(),
        ]
    }

    #[must_use]
    pub fn extra_parameters_impl(&self) -> Vec<crate::graph::ParameterDefinition> {
        self.parameters_impl()
    }
}

#[cfg(test)]
mod tests {
    use alloc::sync::Arc;

    use super::*;
    use crate::graph::DataValue;

    #[test]
    fn test_mult_default_output_count() {
        let node = MultNode::default();
        assert_eq!(node.output_count, 2);
    }

    #[test]
    fn test_mult_state_default() {
        let state = MultState::default();
        assert_eq!(state.output_count, 2);
    }

    #[test]
    fn test_mult_handle_update_port_count() {
        let mut node = MultNode::default();
        assert_eq!(node.output_count, 2);

        let msg = crate::graph::GraphMessage::Custom(Arc::new(UpdatePortCount { count: 4 }));
        node.handle_message_impl(msg);
        assert_eq!(node.output_count, 4);
    }

    #[test]
    fn test_mult_handle_mult_state_message() {
        let mut node = MultNode::default();
        let state = MultState { output_count: 6 };
        let msg = crate::graph::GraphMessage::Custom(Arc::new(state));
        node.handle_message_impl(msg);
        assert_eq!(node.output_count, 6);
    }

    #[test]
    fn test_mult_set_parameter_output_count() {
        let mut node = MultNode::default();
        node.set_parameter_impl("output_count", DataValue::Control(5.0));
        assert_eq!(node.output_count, 5);
    }

    #[test]
    fn test_mult_get_parameter_output_count() {
        let node = MultNode::default();
        let val = node.get_parameter_impl("output_count");
        assert!(val.is_some());
        assert_eq!(val.unwrap().as_control(), Some(2.0));
    }

    #[test]
    fn test_mult_get_parameter_unknown_returns_none() {
        let node = MultNode::default();
        assert!(node.get_parameter_impl("nonexistent").is_none());
    }

    #[test]
    fn test_mult_parameters_list() {
        let node = MultNode::default();
        let params = node.parameters_impl();
        assert_eq!(params.len(), 1);
        assert_eq!(params[0].name, "output_count");
    }

    #[test]
    fn test_mult_recycles_input_and_nodes_report_latency_and_tail_samples() {
        use crate::graph::{DataBatch, GraphNode};
        const MBC_HOST_CROSSOVER_CENTER_SAMPLES: u32 = 511;
        const MBC_EMBEDDED_CROSSOVER_CENTER_SAMPLES: u32 = 127;
        const MBC_LOOKAHEAD_MS: f32 = 2.0;
        const MBC_LOOKAHEAD_SAMPLES_AT_48K: u32 = 96;
        const EXPECTED_MBC_CROSSOVER_CENTER_SAMPLES: u32 =
            if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
                MBC_EMBEDDED_CROSSOVER_CENTER_SAMPLES
            } else {
                MBC_HOST_CROSSOVER_CENTER_SAMPLES
            };

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(48_000.0, 2, 0);
        let mult = MultNode::default();
        let in_buf = pool.get_audio_buffer_zeroed(64, 2);
        let free_before =
            pool.audio_buckets.iter().map(Vec::len).sum::<usize>() + pool.emergency_scratch.len();
        let out = GraphNode::process_buffer(
            &mut MultNode {
                output_count: mult.output_count,
            },
            DataBatch::new(vec![DataValue::Audio(in_buf)]),
            64,
            &mut pool,
            &ctx,
        );
        assert_eq!(out.len(), 2);
        out.return_to_pool(&mut pool);
        let free_after =
            pool.audio_buckets.iter().map(Vec::len).sum::<usize>() + pool.emergency_scratch.len();
        assert_eq!(
            free_after,
            free_before + 1,
            "MultNode must recycle its input AudioBuffer back to the pool"
        );

        let lpeq = crate::modules::linear_phase_eq::LinearPhaseEqNode::default();
        assert_eq!(lpeq.latency_samples(), 1023);

        let mut mbc = crate::modules::multiband_compressor::MultibandCompressorNode::default();
        mbc.lookahead = MBC_LOOKAHEAD_MS;
        assert_eq!(
            mbc.latency_samples(),
            EXPECTED_MBC_CROSSOVER_CENTER_SAMPLES + MBC_LOOKAHEAD_SAMPLES_AT_48K
        );
        let mbc_low_latency =
            crate::modules::multiband_compressor::MultibandCompressorNode::new_low_latency();
        assert_eq!(
            mbc_low_latency.latency_samples(),
            MBC_EMBEDDED_CROSSOVER_CENTER_SAMPLES
        );

        let fshift = crate::modules::frequency_shifter::FrequencyShifterNode::default();
        assert_eq!(fshift.latency_samples(), 95);

        let spec = crate::modules::spectral::SpectralNode::default();
        assert_eq!(spec.latency_samples(), 768);

        let spring = crate::modules::spring_reverb::SpringReverbNode::default();
        assert!(spring.tail_samples() > 0);
        let shimmer = crate::modules::shimmer::ShimmerNode::default();
        assert!(shimmer.tail_samples() > 0);
        let mtd = crate::modules::multitap_delay::MultiTapDelayNode::default();
        assert!(mtd.tail_samples() > 0);
        let gdelay = crate::modules::grain_delay::GrainDelayNode::default();
        assert!(gdelay.tail_samples() > 0);
        let comb = crate::modules::comb::CombNode::default();
        assert!(comb.tail_samples() > 0);

        let mut warp = crate::modules::warp::WarpNode::default();
        warp.sample_rate = 44_100.0;
        let pos_buf = pool.get_audio_buffer_zeroed(64, 1);
        let warp_out = warp.process_buffer(
            DataBatch::new(vec![DataValue::Audio(pos_buf)]),
            64,
            &mut pool,
            &ctx,
        );
        warp_out.return_to_pool(&mut pool);
        assert!(
            (warp.sample_rate - 44_100.0).abs() < 1e-3,
            "WarpNode must preserve source clip sample_rate (44100 Hz) at 48000 Hz host rate"
        );

        let mut mixer = crate::modules::mixer::MixerNode::default();
        let mut aux_buf = pool.get_audio_buffer_zeroed(64, 2);
        aux_buf.as_raw_mut().fill(1.0);
        let mix_out = mixer.process_buffer(
            DataBatch::new(vec![DataValue::Control(0.25), DataValue::Audio(aux_buf)]),
            64,
            &mut pool,
            &ctx,
        );
        let out_sample = mix_out
            .get(0)
            .and_then(DataValue::as_audio)
            .map_or(0.0, |b| b.as_raw()[0]);
        mix_out.return_to_pool(&mut pool);
        assert!(
            (out_sample - 0.25).abs() < 1e-5,
            "MixerNode must respect DataValue::Control on master_gain"
        );
    }
}
