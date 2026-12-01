use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferPool, ProcessContext};

/// An audio node that applies a ring modulation effect.
#[audio_node]
#[node(
    name = "Ring Modulator",
    doc = "docs/modules/ring_modulator.md",
    bypassable
)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    frequency(
        Control,
        Audio,
        min = 20.0,
        max = 2000.0,
        default = 440.0,
        unit = "Hz",
        doc = "Modulator frequency"
    ),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Dry/Wet mix"
    )
)]
#[outputs(out(Audio, required, doc = "Ring modulated output"))]
#[derive(Debug, Clone)]
pub struct RingModulatorNode {
    pub phase: f32,
    pub phase_u64: u64,
    pub last_synced_phase: f32,
    pub sample_rate: f32,
    pub frequency: f32,
    pub mix: f32,
    pub smoothed_freq: f32,
    pub smoothed_mix: f32,
    pub smoother_initialized: bool,
}

impl Default for RingModulatorNode {
    fn default() -> Self {
        Self {
            phase: 0.0,
            phase_u64: 0,
            last_synced_phase: 0.0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            frequency: 440.0,
            mix: 0.5,
            smoothed_freq: 440.0,
            smoothed_mix: 0.5,
            smoother_initialized: false,
        }
    }
}

impl RingModulatorNode {
    pub(crate) fn process(
        &mut self,
        inputs: RingModulatorNodeInputs,
        outputs: &mut RingModulatorNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        const INV_TAU: f32 = 1.0 / core::f32::consts::TAU;
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        self.sample_rate = crate::fast_math::positive_f64_to_f32(context.sample_rate);

        let mut audio_buf = if let Some(mut in_buf) = inputs.input {
            in_buf.bake_gain();
            in_buf
        } else {
            pool.get_audio_buffer_zeroed(frames, context.channels)
        };

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        audio_buf.ensure_size(frames, context.channels);

        self.frequency = inputs.frequency.base();
        self.mix = inputs.mix.base();

        let channels = context.channels;
        let out_raw = audio_buf.as_raw_mut();

        let sr = self.sample_rate.max(1000.0);
        let sr_scale = crate::fast_math::SampleRatePhaseScale::from_sample_rate(sr);
        let smooth_alpha = (1.0 - crate::fast_math::fast_exp(-1.0 / (0.005 * sr))).clamp(0.0, 1.0);

        if !self.smoother_initialized {
            self.smoothed_freq = inputs.frequency.at(0);
            self.smoothed_mix = inputs.mix.at(0);
            self.smoother_initialized = true;
        }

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

        for i in 0..frames {
            let target_f = inputs.frequency.at(i);
            let target_mix = inputs.mix.at(i);
            self.smoothed_freq += smooth_alpha * (target_f - self.smoothed_freq);
            if (target_f - self.smoothed_freq).abs() <= 2.0e-4 * target_f.abs().max(1.0) {
                self.smoothed_freq = target_f;
            }
            self.smoothed_mix += smooth_alpha * (target_mix - self.smoothed_mix);
            if (target_mix - self.smoothed_mix).abs() <= 1.0e-6 {
                self.smoothed_mix = target_mix;
            }

            let cur_mix = self.smoothed_mix;
            let norm_p = crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64);
            let lfo = crate::fast_math::fast_sin_norm(norm_p);
            cur_phase_u64 = cur_phase_u64.wrapping_add(sr_scale.hz_to_inc_u64(self.smoothed_freq));

            for ch in 0..channels {
                let idx = i * channels + ch;
                if idx >= out_raw.len() {
                    break;
                }
                let input_sample = out_raw[idx];
                let modulated = input_sample * lfo;
                out_raw[idx] = input_sample * (1.0 - cur_mix) + modulated * cur_mix;
            }
        }

        self.phase_u64 = cur_phase_u64;
        self.phase =
            crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64) * core::f32::consts::TAU;
        self.last_synced_phase = self.phase;

        outputs.set_out(audio_buf, pool);
    }

    /// Resets the internal modulator oscillator phase while preserving user parameters.
    pub const fn reset_impl(&mut self) {
        self.phase = 0.0;
        self.phase_u64 = 0;
        self.last_synced_phase = 0.0;
        self.smoother_initialized = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_ring_modulator_produces_sidebands() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = RingModulatorNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        // Generate a 500 Hz sine wave input
        let num_frames = 2048;
        let mut in_buf = pool.get_audio_buffer(num_frames, 1);
        for i in 0..num_frames {
            let t = i as f32 / 44100.0;
            in_buf.as_raw_mut()[i] = (2.0 * core::f32::consts::PI * 500.0 * t).sin();
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(440.0), // modulator freq
            DataValue::Control(1.0),   // full wet
        ]);

        let out = node.process_buffer(input_batch, num_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        let raw = out_buf.as_raw();
        // Ring mod of 500Hz * 440Hz should produce 940Hz and 60Hz sidebands.
        // Output should be non-zero and bounded.
        let max_val = raw.iter().copied().fold(0.0_f32, |a, b| a.max(b.abs()));
        assert!(
            max_val > 0.01,
            "Ring modulator should produce non-zero output, got max {max_val}"
        );
        assert!(
            max_val <= 1.01,
            "Ring modulator output should stay bounded, got max {max_val}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_ring_modulator_zero_mix_passthrough() {
        let mut node = RingModulatorNode::default();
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
            DataValue::Control(440.0), // freq
            DataValue::Control(0.0),   // mix = 0 (dry)
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        let raw = out_buf.as_raw();
        assert!(
            (raw[0] - 0.7).abs() < 0.001,
            "Mix=0 should pass signal through, got {}",
            raw[0]
        );
    }

    #[test]
    fn test_ring_modulator_zero_frames_no_panic() {
        let mut node = RingModulatorNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(0, 1);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(440.0),
            DataValue::Control(0.5),
        ]);

        let _out = node.process_buffer(input_batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_ring_modulator_full_wet_dc_modulates_with_sine() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = RingModulatorNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        // DC input of 1.0, full wet, 440 Hz modulator
        let num_frames = 256;
        let mut in_buf = pool.get_audio_buffer(num_frames, 1);
        in_buf.as_raw_mut().fill(1.0);

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(440.0),
            DataValue::Control(1.0), // full wet
        ]);

        let out = node.process_buffer(input_batch, num_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        let raw = out_buf.as_raw();
        // With full wet and DC input, output = 1.0 * sin(phase) for each sample.
        // Some samples should be positive, some negative (sine oscillation).
        let has_positive = raw.iter().any(|&s| s > 0.1);
        let has_negative = raw.iter().any(|&s| s < -0.1);
        assert!(
            has_positive && has_negative,
            "Full-wet ring mod of DC should oscillate between positive and negative"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_ring_modulator_phase_wraps() {
        // Process enough samples that the phase should wrap past TAU
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = RingModulatorNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        // At 440 Hz, one period = 44100/440 ≈ 100.2 samples.
        // Processing 256 frames should cause >2 wraps.
        let num_frames = 256;
        let mut in_buf = pool.get_audio_buffer(num_frames, 1);
        in_buf.as_raw_mut().fill(1.0);

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(440.0),
            DataValue::Control(1.0),
        ]);

        let _out = node.process_buffer(input_batch, num_frames, &mut pool, &ctx);

        // Phase should have wrapped and be within [0, TAU)
        assert!(
            node.phase >= 0.0 && node.phase < core::f32::consts::TAU,
            "Phase should be wrapped within [0, TAU), got {}",
            node.phase
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_ring_modulator_reset_clears_phase_and_restores_fresh_output() {
        const FRAMES: usize = 37;
        const CHANNELS: usize = 1;
        const SAMPLE_RATE: f64 = 44100.0;
        const MOD_FREQ_HZ: f32 = 330.0;
        const MIX_VAL: f32 = 1.0;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            sample_rate: SAMPLE_RATE,
            ..ProcessContext::default()
        };

        let mut node = RingModulatorNode::default();
        let mut dirty_in = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        dirty_in.as_raw_mut().fill(1.0);
        let dirty_out = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(dirty_in),
                DataValue::Control(MOD_FREQ_HZ),
                DataValue::Control(MIX_VAL),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(dirty_out.len(), 0);
        assert!(node.phase > 0.01);

        node.reset();

        assert!(node.phase.abs() < f32::EPSILON);
        assert!((node.frequency - MOD_FREQ_HZ).abs() < f32::EPSILON);
        assert!((node.mix - MIX_VAL).abs() < f32::EPSILON);

        let mut fresh = RingModulatorNode::default();
        let mut in_reset = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_reset.as_raw_mut().fill(1.0);
        let mut in_fresh = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_fresh.as_raw_mut().fill(1.0);

        let out_reset = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_reset),
                DataValue::Control(MOD_FREQ_HZ),
                DataValue::Control(MIX_VAL),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let out_fresh = fresh.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_fresh),
                DataValue::Control(MOD_FREQ_HZ),
                DataValue::Control(MIX_VAL),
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
                "RingModulator mismatch after reset: {a} vs {b}"
            );
        }
    }

    #[test]
    fn test_ring_modulator_stereo_audio_rate_freq_modulation_strides_by_channel() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let frames = 128;
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 48_000.0,
            ..Default::default()
        };

        let mut node = RingModulatorNode::default();
        let mut audio_in = pool.get_audio_buffer(frames, 2);
        audio_in.as_raw_mut().fill(1.0);

        let mut freq_buf = pool.get_audio_buffer(frames, 2);
        for f in 0..frames {
            freq_buf
                .set(f, 0, 500.0)
                .expect("freq_buf ch0 set in bounds");
            freq_buf.set(f, 1, 0.0).expect("freq_buf ch1 set in bounds");
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(audio_in),
            DataValue::Audio(freq_buf),
            DataValue::Control(1.0),
        ]);
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
        assert!(
            (node.smoothed_freq - 500.0).abs() < 50.0,
            "Stereo audio-rate freq buffer with L=500Hz, R=0Hz must read frame channel 0 (500Hz), got {}",
            node.smoothed_freq
        );
    }
}
