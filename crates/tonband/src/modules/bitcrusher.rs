use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::{
    fast_math::ext::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

/// An audio node that applies bit depth reduction and sample rate reduction.
///
/// Quantizes the signal to a reduced number of bits and optionally holds
/// samples to simulate lower sample rates, creating lo-fi digital artifacts.
#[audio_node]
#[node(name = "Bitcrusher", doc = "docs/modules/bitcrusher.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    bits(
        Control,
        Audio,
        min = 1.0,
        max = 24.0,
        default = 8.0,
        doc = "Bit depth"
    ),
    downsample(
        Control,
        Audio,
        min = 1.0,
        max = 32.0,
        default = 1.0,
        doc = "Downsample factor"
    ),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 1.0,
        doc = "Dry/Wet mix"
    )
)]
#[outputs(out(Audio, required, doc = "Audio output"))]
#[derive(Debug, Clone)]
pub struct BitcrusherNode {
    pub counter: f32,
    pub held_samples: Vec<f32>,
    pub bits_smoother: crate::dsp::ParameterSmoother,
    pub downsample_smoother: crate::dsp::ParameterSmoother,
    pub mix_smoother: crate::dsp::ParameterSmoother,
    pub sample_rate: f32,
    pub smoother_initialized: bool,
}

impl Default for BitcrusherNode {
    fn default() -> Self {
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        Self {
            counter: 0.0,
            held_samples: Vec::new(),
            bits: DEFAULT_BITS,
            downsample: MIN_DOWNSAMPLE,
            mix: DEFAULT_MIX,
            bits_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_BITS,
                BITCRUSHER_SMOOTH_SECONDS,
                default_sr,
            ),
            downsample_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                MIN_DOWNSAMPLE,
                BITCRUSHER_SMOOTH_SECONDS,
                default_sr,
            ),
            mix_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_MIX,
                BITCRUSHER_SMOOTH_SECONDS,
                default_sr,
            ),
            sample_rate: default_sr,
            smoother_initialized: false,
        }
    }
}

const PREALLOC_BITCRUSHER_CHANNELS: usize = 8;
const MIN_BITS: f32 = 1.0;
const MAX_BITS: f32 = 24.0;
const DEFAULT_BITS: f32 = 8.0;
const MIN_DOWNSAMPLE: f32 = 1.0;
const MAX_DOWNSAMPLE: f32 = 32.0;
const DEFAULT_MIX: f32 = 1.0;
const BITCRUSHER_SMOOTH_SECONDS: f32 = 0.005;
const BITS_CACHE_EPSILON: f32 = 1.0e-5;

#[inline(always)]
const fn sanitize_param(raw: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if raw.is_finite() {
        raw.clamp(min, max)
    } else {
        fallback
    }
}

impl BitcrusherNode {
    fn retune_smoothers_if_needed(&mut self, sr: f32) {
        if (sr - self.sample_rate).abs() > 0.5 {
            self.sample_rate = sr;
            self.bits_smoother
                .set_alpha_from_time_constant_f32(BITCRUSHER_SMOOTH_SECONDS, sr);
            self.downsample_smoother
                .set_alpha_from_time_constant_f32(BITCRUSHER_SMOOTH_SECONDS, sr);
            self.mix_smoother
                .set_alpha_from_time_constant_f32(BITCRUSHER_SMOOTH_SECONDS, sr);
        }
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate).max(1.0);
        self.retune_smoothers_if_needed(sr);
        if self.held_samples.len() < PREALLOC_BITCRUSHER_CHANNELS {
            self.held_samples.resize(PREALLOC_BITCRUSHER_CHANNELS, 0.0);
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: BitcrusherNodeInputs,
        outputs: &mut BitcrusherNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        let sr = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        self.retune_smoothers_if_needed(sr);

        let channels = audio_buf.channels();
        let base_bits = sanitize_param(inputs.bits.base(), DEFAULT_BITS, MIN_BITS, MAX_BITS);
        let base_downsample = sanitize_param(
            inputs.downsample.base(),
            MIN_DOWNSAMPLE,
            MIN_DOWNSAMPLE,
            MAX_DOWNSAMPLE,
        );
        let base_mix = sanitize_param(inputs.mix.base(), DEFAULT_MIX, 0.0, 1.0);
        self.bits = base_bits;
        self.downsample = base_downsample;
        self.mix = base_mix;

        if !self.smoother_initialized {
            self.bits_smoother.set_immediate(sanitize_param(
                inputs.bits.at(0),
                base_bits,
                MIN_BITS,
                MAX_BITS,
            ));
            self.downsample_smoother.set_immediate(sanitize_param(
                inputs.downsample.at(0),
                base_downsample,
                MIN_DOWNSAMPLE,
                MAX_DOWNSAMPLE,
            ));
            self.mix_smoother
                .set_immediate(sanitize_param(inputs.mix.at(0), base_mix, 0.0, 1.0));
            self.smoother_initialized = true;
        }

        let bits_const = inputs.bits.is_constant();
        let ds_const = inputs.downsample.is_constant();
        let mix_const = inputs.mix.is_constant();
        if bits_const {
            self.bits_smoother.set_target(base_bits);
        }
        if ds_const {
            self.downsample_smoother.set_target(base_downsample);
        }
        if mix_const {
            self.mix_smoother.set_target(base_mix);
        }

        if !self.counter.is_finite() {
            self.counter = 0.0;
        }

        if self.held_samples.len() < channels {
            self.held_samples.resize(channels, 0.0);
        }

        let mut cached_bits = -1.0_f32;
        let mut steps = 1.0_f32;

        for (i, frame) in audio_buf.frames_iter_mut().enumerate() {
            if !bits_const {
                self.bits_smoother.set_target(sanitize_param(
                    inputs.bits.at(i),
                    base_bits,
                    MIN_BITS,
                    MAX_BITS,
                ));
            }
            if !ds_const {
                self.downsample_smoother.set_target(sanitize_param(
                    inputs.downsample.at(i),
                    base_downsample,
                    MIN_DOWNSAMPLE,
                    MAX_DOWNSAMPLE,
                ));
            }
            if !mix_const {
                self.mix_smoother
                    .set_target(sanitize_param(inputs.mix.at(i), base_mix, 0.0, 1.0));
            }
            let cur_bits = self.bits_smoother.process();
            let downsample = self.downsample_smoother.process().max(MIN_DOWNSAMPLE);
            let mix = self.mix_smoother.process();
            if (cur_bits - cached_bits).abs() > BITS_CACHE_EPSILON {
                cached_bits = cur_bits;
                steps = crate::fast_math::exp2_exact_f32(cur_bits);
            }

            self.counter += 1.0;
            let do_sample = self.counter >= downsample;
            if do_sample {
                self.counter -= downsample;
                if self.counter >= downsample {
                    self.counter = 0.0;
                }
            }

            for (ch, sample) in frame.iter_mut().enumerate() {
                let dry = if sample.is_finite() { *sample } else { 0.0 };

                if do_sample {
                    let quantized = (dry * steps).fast_round() / steps;
                    self.held_samples[ch] = if quantized.is_finite() {
                        quantized
                    } else {
                        0.0
                    };
                }

                let held = self.held_samples[ch];
                let crushed = if held.is_finite() {
                    held
                } else {
                    self.held_samples[ch] = 0.0;
                    0.0
                };
                let out_sample = dry * (1.0 - mix) + crushed * mix;
                *sample = if out_sample.is_finite() {
                    out_sample
                } else {
                    0.0
                };
            }
        }

        outputs.set_out(audio_buf, pool);
    }

    /// Resets the sample-and-hold counter, held channel samples, and smoothers while preserving parameters.
    pub fn reset_impl(&mut self) {
        self.counter = 0.0;
        self.held_samples.fill(0.0);
        self.smoother_initialized = false;
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_bitcrusher_transforms_audio() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = BitcrusherNode::default();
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
            DataValue::Control(4.0), // low bit depth
            DataValue::Control(4.0), // heavy downsampling
            DataValue::Control(1.0), // full wet
        ]);

        let out = node.process_buffer(input_batch, num_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        let raw = out_buf.as_raw();
        let differs = raw
            .iter()
            .zip(input_copy.iter())
            .any(|(a, b)| (a - b).abs() > 1e-6);
        assert!(differs, "Bitcrusher should modify the signal");

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_bitcrusher_silence_passthrough() {
        let mut node = BitcrusherNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(64, 1);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(8.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        for &s in out_buf.as_raw() {
            assert!(
                s.abs() < f32::EPSILON,
                "Silence in should produce silence out, got {s}"
            );
        }
    }

    #[test]
    fn test_bitcrusher_zero_frames() {
        let mut node = BitcrusherNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(0, 1);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(8.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
        ]);

        node.process_buffer(input_batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_bitcrusher_high_bits_near_passthrough() {
        let mut node = BitcrusherNode::default();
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
            DataValue::Control(24.0), // very high bit depth
            DataValue::Control(1.0),  // no downsampling
            DataValue::Control(1.0),
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        assert!(
            (out_buf.as_raw()[0] - 0.7).abs() < 0.001,
            "24-bit crush should be near-transparent, got {}",
            out_buf.as_raw()[0]
        );
    }

    #[test]
    fn test_bitcrusher_reset_clears_held_samples_and_counter() {
        const FRAMES: usize = 10;
        const CHANNELS: usize = 1;
        const TARGET_BITS: f32 = 4.0;
        const TARGET_DOWNSAMPLE: f32 = 8.0;
        const TARGET_MIX: f32 = 1.0;
        const DIRTY_INPUT: f32 = 0.75;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            ..ProcessContext::default()
        };

        let mut node = BitcrusherNode::default();
        node.set_parameter("bits", DataValue::Control(TARGET_BITS));
        node.set_parameter("downsample", DataValue::Control(TARGET_DOWNSAMPLE));
        node.set_parameter("mix", DataValue::Control(TARGET_MIX));

        let mut dirty_in = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        dirty_in.as_raw_mut().fill(DIRTY_INPUT);
        let dirty_out = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(dirty_in),
                DataValue::Control(TARGET_BITS),
                DataValue::Control(TARGET_DOWNSAMPLE),
                DataValue::Control(TARGET_MIX),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(dirty_out.len(), 0);
        assert!(node.counter > 0.0);
        assert!(node.held_samples[0].abs() > 0.1);

        node.reset();

        assert!(node.counter.abs() < f32::EPSILON);
        assert!(node.held_samples.iter().all(|&s| s.abs() < f32::EPSILON));
        assert!((node.bits - TARGET_BITS).abs() < f32::EPSILON);
        assert!((node.downsample - TARGET_DOWNSAMPLE).abs() < f32::EPSILON);
        assert!((node.mix - TARGET_MIX).abs() < f32::EPSILON);

        let mut fresh = BitcrusherNode::default();
        let mut in_reset = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_reset.as_raw_mut().fill(DIRTY_INPUT);
        let mut in_fresh = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_fresh.as_raw_mut().fill(DIRTY_INPUT);

        let out_reset = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_reset),
                DataValue::Control(TARGET_BITS),
                DataValue::Control(TARGET_DOWNSAMPLE),
                DataValue::Control(TARGET_MIX),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let out_fresh = fresh.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_fresh),
                DataValue::Control(TARGET_BITS),
                DataValue::Control(TARGET_DOWNSAMPLE),
                DataValue::Control(TARGET_MIX),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );

        let Some(DataValue::Audio(buf_reset)) = out_reset.get(0) else {
            panic!("Expected audio buffer after reset");
        };
        let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(0) else {
            panic!("Expected audio buffer from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!((a - b).abs() < 1e-6, "Mismatch after reset: {a} vs {b}");
        }
    }

    #[test]
    fn test_bitcrusher_nan_inf_inputs_never_latch_into_held_samples() {
        const FRAMES: usize = 32;
        const CHANNELS: usize = 2;

        let mut node = BitcrusherNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            sample_rate: 44_100.0,
            ..ProcessContext::default()
        };

        let mut bad_in = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        for (i, s) in bad_in.as_raw_mut().iter_mut().enumerate() {
            *s = match i % 3 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                _ => f32::NEG_INFINITY,
            };
        }
        let bad_out = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(bad_in),
                DataValue::Control(f32::NAN),
                DataValue::Control(8.0),
                DataValue::Control(1.0),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let Some(DataValue::Audio(bad_buf)) = bad_out.get(0) else {
            panic!("Expected audio buffer");
        };
        assert!(
            bad_buf.as_raw().iter().all(|s| s.is_finite()),
            "Bitcrusher must output finite samples on NaN/Inf input"
        );
        assert!(
            node.held_samples.iter().all(|s| s.is_finite()),
            "NaN/Inf must never latch into held_samples: {:?}",
            node.held_samples
        );
        bad_out.return_to_pool(&mut pool);

        let mut clean_in = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        clean_in.as_raw_mut().fill(0.5);
        let clean_out = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(clean_in),
                DataValue::Control(8.0),
                DataValue::Control(8.0),
                DataValue::Control(1.0),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let Some(DataValue::Audio(clean_buf)) = clean_out.get(0) else {
            panic!("Expected clean audio buffer");
        };
        assert!(
            clean_buf.as_raw().iter().all(|s| s.is_finite()),
            "Bitcrusher must recover cleanly after NaN/Inf input"
        );
        assert!(
            clean_buf.as_raw().iter().any(|&s| s.abs() > 0.1),
            "Bitcrusher must resume passing quantized clean audio"
        );
        clean_out.return_to_pool(&mut pool);
    }

    #[test]
    fn test_bitcrusher_parameter_smoother_prevents_stepped_mix_zipper_jump() {
        const FRAMES: usize = 128;
        let mut node = BitcrusherNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 48_000.0,
            ..ProcessContext::default()
        };

        // Prime initial smoothers at dry `mix = 0.0` on DC `0.62`.
        let mut in0 = pool.get_audio_buffer_zeroed(FRAMES, 1);
        in0.as_raw_mut().fill(0.62);
        let out0 = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in0),
                DataValue::Control(16.0),
                DataValue::Control(1.0),
                DataValue::Control(0.0),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        out0.return_to_pool(&mut pool);

        // Step jump to `bits = 1.0`, `mix = 1.0`: sample 0 must smoothly ramp rather than jumping full-scale.
        let mut in1 = pool.get_audio_buffer_zeroed(FRAMES, 1);
        in1.as_raw_mut().fill(0.62);
        let out1 = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in1),
                DataValue::Control(1.0),
                DataValue::Control(1.0),
                DataValue::Control(1.0),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let raw = out1[0].as_audio().expect("audio").as_raw();
        assert!(
            (raw[0] - 0.62).abs() < 0.05,
            "5 ms mix/bits smoother must prevent instantaneous frame-0 jump from 0.62, got {}",
            raw[0]
        );
        out1.return_to_pool(&mut pool);
    }
}
