use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferExt, AudioBufferPool, ProcessContext};

/// An audio node that applies LFO-driven amplitude modulation (tremolo).
#[audio_node]
#[node(name = "Tremolo", doc = "docs/modules/tremolo.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    rate(
        Control,
        Audio,
        min = 0.1,
        max = 20.0,
        default = 4.0,
        unit = "Hz",
        doc = "LFO rate"
    ),
    depth(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Modulation depth"
    )
)]
#[outputs(out(Audio, required, doc = "Audio output"))]
#[derive(Debug, Clone)]
pub struct TremoloNode {
    pub phase: f32,
    pub phase_u64: u64,
    pub last_synced_phase: f32,
    pub sample_rate: f32,
    pub smoothed_rate: f32,
    pub smoothed_depth: f32,
    pub smoother_initialized: bool,
}

impl Default for TremoloNode {
    fn default() -> Self {
        Self {
            phase: 0.0,
            phase_u64: 0,
            last_synced_phase: 0.0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            rate: 4.0,
            depth: 0.5,
            smoothed_rate: 4.0,
            smoothed_depth: 0.5,
            smoother_initialized: false,
        }
    }
}

impl TremoloNode {
    pub(crate) fn process(
        &mut self,
        inputs: TremoloNodeInputs,
        outputs: &mut TremoloNodeOutputsWriter,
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

        let target_rate = inputs.rate.base().clamp(0.1, 20.0);
        let target_depth = inputs.depth.base().clamp(0.0, 1.0);
        self.rate = target_rate;
        self.depth = target_depth;

        if !self.smoother_initialized {
            self.smoothed_rate = inputs.rate.at(0).clamp(0.1, 20.0);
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
            let r_in = inputs.rate.at(i).clamp(0.1, 20.0);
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
            let lfo = f32::midpoint(crate::fast_math::fast_sin_norm(norm_p), 1.0);
            let gain = 1.0 - self.smoothed_depth * lfo;
            cur_phase_u64 = cur_phase_u64.wrapping_add(sr_scale.hz_to_inc_u64(self.smoothed_rate));

            for sample in frame.iter_mut() {
                *sample *= gain;
            }
        }
        self.phase_u64 = cur_phase_u64;
        self.phase =
            crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64) * core::f32::consts::TAU;
        self.last_synced_phase = self.phase;

        outputs.set_out(audio_buf, pool);
    }

    /// Resets the internal LFO phase while preserving user parameters.
    pub const fn reset_impl(&mut self) {
        self.phase = 0.0;
        self.phase_u64 = 0;
        self.last_synced_phase = 0.0;
        self.smoother_initialized = false;
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_tremolo_transforms_audio() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = TremoloNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let num_frames = 512;
        let mut in_buf = pool.get_audio_buffer(num_frames, 1);
        for i in 0..num_frames {
            let t = i as f32 / 44100.0;
            in_buf.as_raw_mut()[i] = (core::f32::consts::TAU * 440.0 * t).sin();
        }

        let input_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(4.0), // rate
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
        assert!(differs, "Tremolo with full depth should modify the signal");

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_tremolo_silence_passthrough() {
        let mut node = TremoloNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(64, 1);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(4.0),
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
    fn test_tremolo_zero_frames() {
        let mut node = TremoloNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(0, 1);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(4.0),
            DataValue::Control(0.5),
        ]);

        node.process_buffer(input_batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_tremolo_reset_clears_phase_and_restores_fresh_output() {
        const FRAMES: usize = 37;
        const CHANNELS: usize = 1;
        const SAMPLE_RATE: f64 = 44100.0;
        const RATE_HZ: f32 = 8.0;
        const DEPTH_VAL: f32 = 0.9;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            sample_rate: SAMPLE_RATE,
            ..ProcessContext::default()
        };

        let mut node = TremoloNode::default();
        node.set_parameter("rate", DataValue::Control(RATE_HZ));
        node.set_parameter("depth", DataValue::Control(DEPTH_VAL));

        let mut dirty_in = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        dirty_in.as_raw_mut().fill(1.0);
        let dirty_out = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(dirty_in),
                DataValue::Control(RATE_HZ),
                DataValue::Control(DEPTH_VAL),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(dirty_out.len(), 0);
        assert!(node.phase > 0.01);

        node.reset();

        assert!(node.phase.abs() < f32::EPSILON);
        assert!((node.rate - RATE_HZ).abs() < f32::EPSILON);
        assert!((node.depth - DEPTH_VAL).abs() < f32::EPSILON);

        let mut fresh = TremoloNode::default();
        let mut in_reset = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_reset.as_raw_mut().fill(1.0);
        let mut in_fresh = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_fresh.as_raw_mut().fill(1.0);

        let out_reset = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_reset),
                DataValue::Control(RATE_HZ),
                DataValue::Control(DEPTH_VAL),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let out_fresh = fresh.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_fresh),
                DataValue::Control(RATE_HZ),
                DataValue::Control(DEPTH_VAL),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );

        let Some(DataValue::Audio(buf_reset)) = out_reset.get(0) else {
            panic!("Expected audio output after reset");
        };
        let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(0) else {
            panic!("Expected audio output from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!(
                (a - b).abs() < 1e-6,
                "Tremolo mismatch after reset: {a} vs {b}"
            );
        }
    }
}
