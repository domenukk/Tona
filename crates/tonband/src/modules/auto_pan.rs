use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferExt, AudioBufferPool, ProcessContext};

/// An audio node that applies LFO-driven stereo panning.
///
/// Uses equal-power pan law for smooth stereo movement.
/// Mono signals pass through unchanged since panning requires two channels.
#[audio_node]
#[node(name = "Auto-Pan", doc = "docs/modules/auto_pan.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    rate(
        Control,
        Audio,
        min = 0.1,
        max = 10.0,
        default = 1.0,
        unit = "Hz",
        doc = "LFO rate"
    ),
    depth(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Panning depth"
    )
)]
#[outputs(out(Audio, required, doc = "Audio output"))]
#[derive(Debug, Clone)]
pub struct AutoPanNode {
    pub phase: f32,
    pub phase_u64: u64,
    pub last_synced_phase: f32,
    pub sample_rate: f32,
    pub smoothed_rate: f32,
    pub smoothed_depth: f32,
    pub smoother_initialized: bool,
}

impl Default for AutoPanNode {
    fn default() -> Self {
        Self {
            phase: 0.0,
            phase_u64: 0,
            last_synced_phase: 0.0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            rate: 1.0,
            depth: 0.5,
            smoothed_rate: 1.0,
            smoothed_depth: 0.5,
            smoother_initialized: false,
        }
    }
}

impl AutoPanNode {
    pub const fn reset_impl(&mut self) {
        self.phase = 0.0;
        self.phase_u64 = 0;
        self.last_synced_phase = 0.0;
        self.smoother_initialized = false;
    }

    pub(crate) fn process(
        &mut self,
        inputs: AutoPanNodeInputs,
        outputs: &mut AutoPanNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        const INV_TAU: f32 = 1.0 / core::f32::consts::TAU;
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        self.sample_rate = crate::fast_math::positive_f64_to_f32(context.sample_rate).max(1000.0);

        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        let channels = audio_buf.channels();

        // Panning only makes sense for stereo; pass mono through unchanged.
        if channels < 2 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        self.rate = inputs.rate.base();
        self.depth = inputs.depth.base();

        if !self.smoother_initialized {
            self.smoothed_rate = inputs.rate.at(0).clamp(0.1, 10.0);
            self.smoothed_depth = inputs.depth.at(0).clamp(0.0, 1.0);
            self.smoother_initialized = true;
        }

        let smooth_alpha =
            (1.0 - crate::fast_math::fast_exp(-1.0 / (0.005 * self.sample_rate))).clamp(0.0, 1.0);
        let sr_scale = crate::fast_math::SampleRatePhaseScale::from_sample_rate(self.sample_rate);
        if self.phase.to_bits() != self.last_synced_phase.to_bits() {
            let cyc = self.phase * INV_TAU;
            let frac = if cyc.is_finite() {
                cyc - crate::fast_math::ieee754::fast_floorf(cyc)
            } else {
                0.0
            };
            self.phase_u64 = crate::fast_math::unit_f32_to_phase_u64(frac);
        }
        let mut cur_phase_u64 = self.phase_u64;

        for (i, frame) in audio_buf.frames_iter_mut().enumerate() {
            let r_in = inputs.rate.at(i).clamp(0.1, 10.0);
            let d_in = inputs.depth.at(i).clamp(0.0, 1.0);
            self.smoothed_rate += smooth_alpha * (r_in - self.smoothed_rate);
            if (r_in - self.smoothed_rate).abs() <= 1.0e-4 {
                self.smoothed_rate = r_in;
            }
            self.smoothed_depth += smooth_alpha * (d_in - self.smoothed_depth);
            if (d_in - self.smoothed_depth).abs() <= 1.0e-6 {
                self.smoothed_depth = d_in;
            }

            let norm_p = crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64);
            let pan = crate::fast_math::fast_sin_norm(norm_p) * self.smoothed_depth;
            cur_phase_u64 = cur_phase_u64.wrapping_add(sr_scale.hz_to_inc_u64(self.smoothed_rate));

            // Equal-power pan law: angle maps [-1, 1] -> [0, PI/2]
            let angle = (pan + 1.0) * core::f32::consts::FRAC_PI_4;
            let gain_l = crate::fast_math::fast_cos(angle);
            let gain_r = crate::fast_math::fast_sin(angle);

            frame[0] *= gain_l;
            frame[1] *= gain_r;
        }
        self.phase_u64 = cur_phase_u64;
        self.phase =
            crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64) * core::f32::consts::TAU;
        self.last_synced_phase = self.phase;

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_auto_pan_transforms_audio() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = AutoPanNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let num_frames = 512;
        let mut in_buf = pool.get_audio_buffer(num_frames, 2);
        for i in 0..num_frames {
            let t = i as f32 / 44100.0;
            let val = (core::f32::consts::TAU * 440.0 * t).sin();
            in_buf.as_raw_mut()[i * 2] = val;
            in_buf.as_raw_mut()[i * 2 + 1] = val;
        }

        let input_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0), // rate
            DataValue::Control(1.0), // full depth
        ]);

        let out = node.process_buffer(input_batch, num_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };

        let raw = out_buf.as_raw();
        let differs = raw
            .iter()
            .zip(input_copy.iter())
            .any(|(a, b)| (a - b).abs() > 1e-6);
        assert!(
            differs,
            "Auto-pan with full depth should modify stereo signal"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_auto_pan_silence_passthrough() {
        let mut node = AutoPanNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(64, 2);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(0.5),
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };

        for &s in out_buf.as_raw() {
            assert!(
                s.abs() < f32::EPSILON,
                "Silence in should produce silence out, got {s}"
            );
        }
    }

    #[test]
    fn test_auto_pan_zero_frames() {
        let mut node = AutoPanNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(0, 2);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(0.5),
        ]);

        node.process_buffer(input_batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_auto_pan_mono_passthrough() {
        let mut node = AutoPanNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let mut in_buf = pool.get_audio_buffer(64, 1);
        in_buf.as_raw_mut()[0] = 0.7;

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer")
        };

        assert!(
            (out_buf.as_raw()[0] - 0.7).abs() < 0.001,
            "Mono should pass through unchanged"
        );
    }
}
