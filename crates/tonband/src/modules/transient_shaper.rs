use audio_engine_macros::audio_node;

use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

/// `TransientShaperNode` struct.
#[audio_node]
#[node(name = "TransientShaper", doc = "docs/modules/transient_shaper.md")]
#[inputs(
    in_signal(Audio, required, doc = "Input"),
    attack(Control, min = -24.0, max = 24.0, default = 0.0, label = "Attack", unit = "dB", doc = "Attack amount (dB)"),

    sustain(Control, min = -24.0, max = 24.0, default = 0.0, label = "Sustain", unit = "dB", doc = "Sustain amount (dB)")
)]
#[outputs(out(Audio, required, doc = "Output"))]
#[derive(Debug)]
pub struct TransientShaperNode {
    /// The `attack`.
    pub attack: f32,
    /// The `sustain`.
    pub sustain: f32,
    /// The `fast_env`.
    pub fast_env: f32,
    /// The `slow_env`.
    pub slow_env: f32,
    /// The `sample_rate`.
    pub sample_rate: f32,
    pub smoothed_attack: f32,
    pub smoothed_sustain: f32,
    pub smoother_initialized: bool,
}
impl Default for TransientShaperNode {
    fn default() -> Self {
        Self {
            attack: 0.0,
            sustain: 0.0,
            fast_env: 0.0,
            slow_env: 0.0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            smoothed_attack: 0.0,
            smoothed_sustain: 0.0,
            smoother_initialized: false,
        }
    }
}

impl TransientShaperNode {
    /// Clears the fast/slow envelope detectors so no transient memory survives a transport reset.
    pub const fn reset_impl(&mut self) {
        self.fast_env = 0.0;
        self.slow_env = 0.0;
        self.smoother_initialized = false;
    }

    pub(crate) fn process(
        &mut self,
        inputs: TransientShaperNodeInputs,
        outputs: &mut TransientShaperNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        self.sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);

        let mut inp_signal = inputs.in_signal.unwrap_or_zeroed(frames, channels, pool);

        // Resolve Modulation
        self.attack = inputs.attack.base();
        self.sustain = inputs.sustain.base();
        let target_attack = self.attack;
        let target_sustain = self.sustain;
        if !self.smoother_initialized {
            self.smoothed_attack = target_attack;
            self.smoothed_sustain = target_sustain;
            self.smoother_initialized = true;
        }
        let smooth_alpha = 0.025_f32;

        // Typical transient shaper response times
        let fast_attack_ms = 1.0;
        let fast_release_ms = 20.0;
        let slow_attack_ms = 15.0;
        let slow_release_ms = 100.0;

        let fast_att =
            crate::fast_math::fast_exp(-1.0 / (fast_attack_ms * 0.001 * self.sample_rate));
        let fast_rel =
            crate::fast_math::fast_exp(-1.0 / (fast_release_ms * 0.001 * self.sample_rate));
        let slow_att =
            crate::fast_math::fast_exp(-1.0 / (slow_attack_ms * 0.001 * self.sample_rate));
        let slow_rel =
            crate::fast_math::fast_exp(-1.0 / (slow_release_ms * 0.001 * self.sample_rate));

        for frame in inp_signal.frames_iter_mut() {
            self.smoothed_attack += smooth_alpha * (target_attack - self.smoothed_attack);
            self.smoothed_sustain += smooth_alpha * (target_sustain - self.smoothed_sustain);
            // Peak detection (branchless via SSE maxss)
            let mut det_in = 0.0f32;
            for &s in frame.iter() {
                det_in = det_in.max(s.abs());
            }

            // Fast envelope (branchless coefficient selection)
            let fast_coeff = if det_in > self.fast_env {
                fast_att
            } else {
                fast_rel
            };
            self.fast_env = fast_coeff * self.fast_env + (1.0 - fast_coeff) * det_in;

            // Slow envelope (branchless coefficient selection)
            let slow_coeff = if det_in > self.slow_env {
                slow_att
            } else {
                slow_rel
            };
            self.slow_env = slow_coeff * self.slow_env + (1.0 - slow_coeff) * det_in;

            // Convert to dB to find difference
            let fast_db = if self.fast_env > 1e-6 {
                20.0 * self.fast_env.fast_log10()
            } else {
                -120.0
            };
            let slow_db = if self.slow_env > 1e-6 {
                20.0 * self.slow_env.fast_log10()
            } else {
                -120.0
            };

            let diff_db = fast_db - slow_db;

            // Scale gain based on the difference (branchless: compute both, select via sign)
            let attack_amount = (diff_db / 15.0_f32).clamp(0.0, 1.0);
            let sustain_amount = (-diff_db / 15.0_f32).clamp(0.0, 1.0);
            let apply_db =
                self.smoothed_attack * attack_amount + self.smoothed_sustain * sustain_amount;

            let apply_gain = crate::fast_math::db_to_linear(apply_db);

            for s in frame.iter_mut() {
                *s *= apply_gain;
            }
        }

        outputs.set_out(inp_signal, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_transient_shaper_basic() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut node = TransientShaperNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        let mut input_buf = pool.get_audio_buffer(128, 1);
        // Create an impulse-like signal
        input_buf.as_raw_mut()[0] = 1.0;

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(input_buf));

        let output = node.process_buffer(inputs, 128, &mut pool, &context);
        assert_eq!(output.len(), 1);
        if let DataValue::Audio(buf) = &output[0] {
            assert_eq!(buf.frames(), 128);
        } else {
            panic!("Expected audio output");
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_sustain_boost_increases_gain_on_sustained_signal() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let converge_frames = 4000;
        let measure_frames = 4000;

        // Steady 0.8 to converge envelopes, then drop to 0.1 (sustain region).
        let converge_signal = vec![0.8_f32; converge_frames];
        let measure_signal = vec![0.1_f32; measure_frames];

        // --- Baseline (sustain=0) ---
        let mut node_baseline = TransientShaperNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        // Phase 1: converge envelopes on loud signal.
        let mut buf1 = pool.get_audio_buffer(converge_frames, 1);
        buf1.as_raw_mut().copy_from_slice(&converge_signal);
        let mut inp1 = DataBatch::default();
        inp1.push(DataValue::Audio(buf1));
        let _discard = node_baseline.process_buffer(inp1, converge_frames, &mut pool, &context);

        // Phase 2: measure with low signal.
        let mut buf2 = pool.get_audio_buffer(measure_frames, 1);
        buf2.as_raw_mut().copy_from_slice(&measure_signal);
        let mut inp2 = DataBatch::default();
        inp2.push(DataValue::Audio(buf2));
        let baseline_output =
            node_baseline.process_buffer(inp2, measure_frames, &mut pool, &context);
        let baseline_data = if let DataValue::Audio(buf) = &baseline_output[0] {
            buf.as_raw().to_vec()
        } else {
            panic!("Expected audio output from baseline");
        };

        // --- Boosted (sustain=12dB) ---
        let mut node_boosted = TransientShaperNode::default();

        // Phase 1: converge envelopes on loud signal (no sustain param yet).
        let mut buf3 = pool.get_audio_buffer(converge_frames, 1);
        buf3.as_raw_mut().copy_from_slice(&converge_signal);
        let mut inp3 = DataBatch::default();
        inp3.push(DataValue::Audio(buf3));
        let _discard2 = node_boosted.process_buffer(inp3, converge_frames, &mut pool, &context);

        // Phase 2: measure with low signal + sustain=12dB.
        let mut buf4 = pool.get_audio_buffer(measure_frames, 1);
        buf4.as_raw_mut().copy_from_slice(&measure_signal);
        let mut inp4 = DataBatch::default();
        inp4.push(DataValue::Audio(buf4));
        inp4.push(DataValue::Control(0.0)); // attack = 0dB
        inp4.push(DataValue::Control(12.0)); // sustain = 12dB
        let boosted_output = node_boosted.process_buffer(inp4, measure_frames, &mut pool, &context);
        let boosted_data = if let DataValue::Audio(buf) = &boosted_output[0] {
            buf.as_raw().to_vec()
        } else {
            panic!("Expected audio output from boosted");
        };

        // Check RMS where slow_env >> fast_env (sustain region).
        let check_start = 10; // skip first few to avoid transient
        let check_end = 500;
        let baseline_rms: f32 = (baseline_data[check_start..check_end]
            .iter()
            .map(|s| s * s)
            .sum::<f32>()
            / (check_end - check_start) as f32)
            .sqrt();
        let boosted_rms: f32 = (boosted_data[check_start..check_end]
            .iter()
            .map(|s| s * s)
            .sum::<f32>()
            / (check_end - check_start) as f32)
            .sqrt();

        assert!(
            boosted_rms > baseline_rms,
            "Sustain=12dB should boost gain in the sustain region (slow_env > fast_env): \
             boosted_rms={boosted_rms}, baseline_rms={baseline_rms}"
        );
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_silence_passthrough_produces_zeros_no_nan() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let frames = 256;

        let mut node = TransientShaperNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        let mut input_buf = pool.get_audio_buffer(frames, 1);
        // All zeros — silence.
        input_buf.as_raw_mut().fill(0.0);

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(input_buf));
        inputs.push(DataValue::Control(12.0)); // attack = 12dB
        inputs.push(DataValue::Control(12.0)); // sustain = 12dB

        let output = node.process_buffer(inputs, frames, &mut pool, &context);
        if let DataValue::Audio(buf) = &output[0] {
            for (i, &sample) in buf.as_raw().iter().enumerate() {
                assert!(
                    sample.is_finite(),
                    "Output sample at index {i} should be finite (no NaN/Inf), got {sample}"
                );
                assert!(
                    sample.abs() < f32::EPSILON,
                    "Silence input should produce silence output at index {i}, got {sample}"
                );
            }
        } else {
            panic!("Expected audio output");
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_parameter_extremes_within_valid_range() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let frames = 512;

        // Test with attack=+24dB, sustain=+24dB (maximum boost).
        let mut node_max = TransientShaperNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        // Create a signal with both transient and sustained portions.
        let mut input_data = vec![0.3_f32; frames];
        input_data[0] = 1.0; // transient

        let mut input_buf = pool.get_audio_buffer(frames, 1);
        input_buf.as_raw_mut().copy_from_slice(&input_data);

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(input_buf));
        inputs.push(DataValue::Control(24.0)); // attack = +24dB
        inputs.push(DataValue::Control(24.0)); // sustain = +24dB

        let output = node_max.process_buffer(inputs, frames, &mut pool, &context);
        if let DataValue::Audio(buf) = &output[0] {
            for (i, &sample) in buf.as_raw().iter().enumerate() {
                assert!(
                    sample.is_finite(),
                    "Max-boost output at index {i} should be finite, got {sample}"
                );
            }
        } else {
            panic!("Expected audio output for max-boost");
        }

        // Test with attack=-24dB, sustain=-24dB (maximum cut).
        let mut node_min = TransientShaperNode::default();

        let mut input_buf2 = pool.get_audio_buffer(frames, 1);
        input_buf2.as_raw_mut().copy_from_slice(&input_data);

        let mut inputs2 = DataBatch::default();
        inputs2.push(DataValue::Audio(input_buf2));
        inputs2.push(DataValue::Control(-24.0)); // attack = -24dB
        inputs2.push(DataValue::Control(-24.0)); // sustain = -24dB

        let output2 = node_min.process_buffer(inputs2, frames, &mut pool, &context);
        if let DataValue::Audio(buf) = &output2[0] {
            for (i, &sample) in buf.as_raw().iter().enumerate() {
                assert!(
                    sample.is_finite(),
                    "Max-cut output at index {i} should be finite, got {sample}"
                );
            }
            // With -24dB cut on both attack and sustain, at least some samples
            // should be attenuated below the original level.
            let attenuated = buf
                .as_raw()
                .iter()
                .zip(input_data.iter())
                .any(|(&out, &inp)| inp > 0.01 && out < inp);
            assert!(
                attenuated,
                "Max-cut parameters should attenuate at least some non-zero samples"
            );
        } else {
            panic!("Expected audio output for max-cut");
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    /// Runs one mono block of `signal` through `node` with the given attack/sustain and returns it.
    fn process_mono_block(
        node: &mut TransientShaperNode,
        pool: &mut AudioBufferPool,
        signal: &[f32],
        attack_db: f32,
        sustain_db: f32,
    ) -> Vec<f32> {
        let context = ProcessContext::default();
        let mut buf = pool.get_audio_buffer(signal.len(), 1);
        buf.as_raw_mut().copy_from_slice(signal);
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(buf));
        inputs.push(DataValue::Control(attack_db));
        inputs.push(DataValue::Control(sustain_db));
        let output = node.process_buffer(inputs, signal.len(), pool, &context);
        output[0]
            .as_audio()
            .expect("transient shaper must emit audio")
            .as_raw()
            .to_vec()
    }

    #[test]
    fn test_reset_clears_envelopes_and_matches_fresh_instance() {
        const RESET_FRAMES: usize = 1024;
        const LOUD_LEVEL: f32 = 0.9;
        const PROBE_LEVEL: f32 = 0.2;
        const ATTACK_DB: f32 = 12.0;
        const SUSTAIN_DB: f32 = -12.0;
        const TOLERANCE: f32 = 1e-6;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let loud = vec![LOUD_LEVEL; RESET_FRAMES];
        let probe = vec![PROBE_LEVEL; RESET_FRAMES];

        let mut used = TransientShaperNode::default();
        let _warmup = process_mono_block(&mut used, &mut pool, &loud, ATTACK_DB, SUSTAIN_DB);
        assert!(used.fast_env > 0.0 && used.slow_env > 0.0);
        used.reset();
        assert_eq!(used.fast_env, 0.0);
        assert_eq!(used.slow_env, 0.0);
        let after_reset = process_mono_block(&mut used, &mut pool, &probe, ATTACK_DB, SUSTAIN_DB);

        let mut fresh = TransientShaperNode::default();
        let expected = process_mono_block(&mut fresh, &mut pool, &probe, ATTACK_DB, SUSTAIN_DB);

        for (i, (got, want)) in after_reset.iter().zip(&expected).enumerate() {
            assert!(
                (got - want).abs() <= TOLERANCE,
                "frame {i}: reset output {got} != fresh output {want}"
            );
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_attack_boost_increases_transient_gain() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let frames = 512;
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        // Create a signal: silence then sudden impulse (transient)
        let mut input_data = vec![0.0_f32; frames];
        // Insert transient at frame 256
        for val in input_data.iter_mut().take(270).skip(256) {
            *val = 0.9;
        }

        // Baseline (attack=0)
        let mut node_base = TransientShaperNode::default();
        let mut buf_base = pool.get_audio_buffer(frames, 1);
        buf_base.as_raw_mut().copy_from_slice(&input_data);
        let mut inp_base = DataBatch::default();
        inp_base.push(DataValue::Audio(buf_base));
        let out_base = node_base.process_buffer(inp_base, frames, &mut pool, &context);
        let base_peak: f32 = out_base[0].as_audio().unwrap().as_raw()[256..270]
            .iter()
            .map(|s| s.abs())
            .fold(0.0_f32, f32::max);

        // Boosted (attack=12dB)
        let mut node_boost = TransientShaperNode::default();
        let mut buf_boost = pool.get_audio_buffer(frames, 1);
        buf_boost.as_raw_mut().copy_from_slice(&input_data);
        let mut inp_boost = DataBatch::default();
        inp_boost.push(DataValue::Audio(buf_boost));
        inp_boost.push(DataValue::Control(12.0)); // attack = 12dB
        inp_boost.push(DataValue::Control(0.0)); // sustain = 0dB
        let out_boost = node_boost.process_buffer(inp_boost, frames, &mut pool, &context);
        let boost_peak: f32 = out_boost[0].as_audio().unwrap().as_raw()[256..270]
            .iter()
            .map(|s| s.abs())
            .fold(0.0_f32, f32::max);

        assert!(
            boost_peak >= base_peak,
            "Attack=12dB should boost transient peak: boost_peak={boost_peak}, base_peak={base_peak}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
