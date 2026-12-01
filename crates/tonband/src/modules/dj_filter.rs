use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::{
    dsp::dj_filter::DjFilter,
    fast_math::ext::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

#[audio_node]
#[node(name = "DJ Filter", doc = "docs/modules/dj_filter.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio In"),
    filter_color(
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        label = "Color",
        doc = "Bipolar Filter Color (0.0 = LP, 0.5 = Bypass, 1.0 = HP)"
    ),
    tilt_x(
        Control,
        default = 0.0,
        min = -1.0,
        max = 1.0,
        label = "Tilt X",
        doc = "Tilt X"
    ),
    tilt_y(
        Control,
        default = 0.0,
        min = -1.0,
        max = 1.0,
        label = "Tilt Y",
        doc = "Tilt Y"
    )
)]
#[outputs(out(Audio, required, doc = "Audio Out"))]
#[derive(Debug)]
pub struct DjFilterNode {
    pub filters: Vec<DjFilter>,
    pub filter_color: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub smoothed_color: f32,
    pub smoother_initialized: bool,
}

/// Declared `filter_color` default: the neutral position between low-pass and high-pass.
const BYPASS_FILTER_COLOR: f32 = 0.5;

impl Default for DjFilterNode {
    fn default() -> Self {
        Self {
            filters: Vec::new(),
            filter_color: BYPASS_FILTER_COLOR,
            tilt_x: 0.0,
            tilt_y: 0.0,
            smoothed_color: BYPASS_FILTER_COLOR,
            smoother_initialized: false,
        }
    }
}

const PREALLOC_DJ_FILTER_CHANNELS: usize = 8;

impl DjFilterNode {
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate).max(8000.0);
        if self.filters.len() < PREALLOC_DJ_FILTER_CHANNELS {
            self.filters
                .resize(PREALLOC_DJ_FILTER_CHANNELS, DjFilter::new());
        }
        for filter in &mut self.filters {
            filter.set_params(self.filter_color, sr);
        }
    }

    pub fn reset_impl(&mut self) {
        for filter in &mut self.filters {
            filter.reset();
        }
        self.smoother_initialized = false;
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    pub(crate) fn process(
        &mut self,
        inputs: DjFilterNodeInputs,
        outputs: &mut DjFilterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let channels = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);

        let _guard = crate::dsp::ScopedFlushDenormal::new();

        if self.filters.len() < channels {
            self.filters.resize(channels, DjFilter::new());
        }

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);

        if audio_in.frames() != frames || audio_in.channels() != channels {
            audio_in.resize(frames, channels, 0.0);
        }

        let raw = audio_in.as_raw_mut();

        self.filter_color = inputs.filter_color.base();
        self.tilt_x = inputs.tilt_x.base();
        self.tilt_y = inputs.tilt_y.base();

        let is_constant = inputs.filter_color.is_constant()
            && inputs.tilt_x.is_constant()
            && inputs.tilt_y.is_constant();

        let sr = sample_rate.max(8000.0);
        let smooth_alpha = 1.0 - (-1.0 / (0.001 * sr)).fast_exp();
        if !self.smoother_initialized {
            let init_color = (inputs.filter_color.at(0)
                + f32::midpoint(inputs.tilt_x.at(0), inputs.tilt_y.at(0)))
            .clamp(0.0, 1.0);
            self.smoothed_color = init_color;
            self.smoother_initialized = true;
        }

        for i in 0..frames {
            let base_color = if is_constant {
                inputs.filter_color.base()
            } else {
                inputs.filter_color.at(i)
            };
            let tilt = if is_constant {
                inputs.tilt_x.base() + inputs.tilt_y.base()
            } else {
                inputs.tilt_x.at(i) + inputs.tilt_y.at(i)
            };
            let target_color = (base_color + tilt * 0.5).clamp(0.0, 1.0);
            self.smoothed_color += smooth_alpha * (target_color - self.smoothed_color);
            let color = self.smoothed_color;
            for ch in self.filters.iter_mut().take(channels) {
                ch.set_params(color, sample_rate);
            }
            for (ch, filter) in self.filters.iter_mut().enumerate().take(channels) {
                let idx = i * channels + ch;
                raw[idx] = filter.process(raw[idx], color);
            }
        }

        outputs.set_out(audio_in, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dj_filter_node_default() {
        let node = DjFilterNode::default();
        assert_eq!(node.filters.len(), 0);
        assert_eq!(node.filter_color, BYPASS_FILTER_COLOR);
    }

    #[test]
    fn test_dj_filter_node_active_voices() {
        let node = DjFilterNode::default();
        assert_eq!(node.active_voices_impl(), 0);
    }

    #[test]
    fn test_dj_filter_node_poll_status() {
        let mut node = DjFilterNode::default();
        assert!(node.poll_status_impl().is_none());
    }

    #[test]
    fn test_dj_filter_reset_clears_state() {
        let mut node = DjFilterNode::default();
        // Ensure filters resize
        node.filters.resize(2, DjFilter::new());
        assert_eq!(node.filters.len(), 2);

        node.reset_impl();
        // Filters should still have the same length but be reset
        assert_eq!(node.filters.len(), 2);
    }

    #[test]
    fn test_dj_filter_bypass_at_center() {
        use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

        let mut node = DjFilterNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let mut in_buf = pool.get_audio_buffer(64, 1);
        in_buf.as_raw_mut().fill(0.75);

        // filter_color=0.5 => bypass, tilt_x=0.0, tilt_y=0.0
        let inputs = alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ];

        let out = node.process_buffer(DataBatch::new(inputs), 64, &mut pool, &ctx);
        let out_buf = out[0].as_audio().unwrap();

        // At center (0.5), filter should bypass — output should equal input
        for &sample in out_buf.as_raw() {
            assert!(
                (sample - 0.75).abs() < 0.01,
                "Bypass at center should pass through, got {sample}"
            );
        }
    }
}
