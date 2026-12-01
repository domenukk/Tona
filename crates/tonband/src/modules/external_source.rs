use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferPool, DataValue, ProcessContext, SendConsumer};

/// Parameter name for input gain level (`0.0..=1.0`).
pub const PARAM_INPUT_LEVEL: &str = "input_level";
/// Parameter name for global input trim (`0.0..=1.0`, `0.5` = unity, or direct multiplier).
pub const PARAM_INPUT_TRIM: &str = "input_trim";
/// Parameter name for input limiter (`> 0.5` = enabled).
pub const PARAM_INPUT_LIMITER: &str = "input_limiter";
/// Parameter name for input auto-gain (`> 0.5` = enabled).
pub const PARAM_AUTO_GAIN: &str = "auto_gain";
/// Parameter name for live input monitoring (`> 0.5` = enabled).
pub const PARAM_INPUT_MONITORING: &str = "input_monitoring";
/// Parameter name for input high-pass filter cutoff in Hz (`0.0..=500.0`).
pub const PARAM_LOW_CUT: &str = "low_cut";
/// Parameter name for input low-pass filter cutoff in Hz (`0.0..=20000.0`).
pub const PARAM_HIGH_CUT: &str = "high_cut";

/// Default sample rate fallback (Hz) when `ProcessContext::sample_rate` is unset.
const DEFAULT_SAMPLE_RATE_HZ: f32 = 44_100.0;
/// Soft-ceiling threshold when the input limiter is enabled.
const INPUT_LIMITER_CEILING: f32 = 0.95;
/// Target peak level for input auto-gain normalization.
const AUTO_GAIN_TARGET_PEAK: f32 = 0.707;
/// Minimum peak floor below which auto-gain does not boost noise.
const AUTO_GAIN_NOISE_FLOOR: f32 = 0.01;
/// Maximum boost factor applied by auto-gain.
const AUTO_GAIN_MAX_BOOST: f32 = 4.0;
/// Maximum number of channels tracked by the per-channel input filter state.
const MAX_FILTER_CHANNELS: usize = 4;

#[doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/modules/external_source.md"))]
#[audio_node]
#[node(
    name = "ExternalAudioSource",
    doc = "docs/modules/external_source.md",
    source,
    manual_default
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
#[derive(Debug)]
pub struct ExternalAudioSourceNode {
    /// The `consumer`.
    pub consumer: SendConsumer<f32>,
    channels: usize,
    /// Input level multiplier (`0.0..=1.0`, default `1.0`).
    pub input_level: f32,
    /// Input trim multiplier (`0.0..=2.0`, default `1.0`).
    pub input_trim: f32,
    /// Whether the input brickwall limiter is active.
    pub input_limiter: bool,
    /// Whether automatic input gain normalization is active.
    pub auto_gain: bool,
    /// Whether live input monitoring to the mixer is active.
    pub input_monitoring: bool,
    /// Low-cut (high-pass) cutoff frequency in Hz (`0.0` = off).
    pub low_cut_hz: f32,
    /// High-cut (low-pass) cutoff frequency in Hz (`0.0` = off).
    pub high_cut_hz: f32,
    hpf_prev_in: [f32; MAX_FILTER_CHANNELS],
    hpf_prev_out: [f32; MAX_FILTER_CHANNELS],
    lpf_state: [f32; MAX_FILTER_CHANNELS],
}

// SAFETY: consumer mutated only via &mut self in process(); no interior mutability exposed.
unsafe impl Sync for ExternalAudioSourceNode {}

impl ExternalAudioSourceNode {
    /// `new(consumer` function.
    #[must_use]
    pub const fn new(consumer: SendConsumer<f32>, channels: usize) -> Self {
        Self {
            consumer,
            channels,
            input_level: 1.0,
            input_trim: 1.0,
            input_limiter: false,
            auto_gain: false,
            input_monitoring: false,
            low_cut_hz: 0.0,
            high_cut_hz: 0.0,
            hpf_prev_in: [0.0; MAX_FILTER_CHANNELS],
            hpf_prev_out: [0.0; MAX_FILTER_CHANNELS],
            lpf_state: [0.0; MAX_FILTER_CHANNELS],
        }
    }

    /// Apply configured input gain, trim, auto-gain, low-cut HPF, high-cut LPF,
    /// and limiter in-place to an interleaved audio buffer.
    pub fn process_input_slice(&mut self, raw: &mut [f32], sample_rate: f32) {
        let sr = if sample_rate > 0.0 {
            sample_rate
        } else {
            DEFAULT_SAMPLE_RATE_HZ
        };
        let ch_count = self.channels.clamp(1, MAX_FILTER_CHANNELS);

        let mut gain = self.input_level * self.input_trim;
        if self.auto_gain {
            let mut peak = 0.0f32;
            for &s in raw.iter() {
                let abs_s = s.abs();
                if abs_s > peak {
                    peak = abs_s;
                }
            }
            if peak > AUTO_GAIN_NOISE_FLOOR {
                let boost = (AUTO_GAIN_TARGET_PEAK / peak).clamp(0.25, AUTO_GAIN_MAX_BOOST);
                gain *= boost;
            }
        }

        let hpf_active = self.low_cut_hz > 1.0;
        let hpf_alpha = if hpf_active {
            let rc = 1.0 / (core::f32::consts::TAU * self.low_cut_hz);
            let dt = 1.0 / sr;
            rc / (rc + dt)
        } else {
            1.0
        };

        let lpf_active = self.high_cut_hz > 1.0 && self.high_cut_hz < sr * 0.49;
        let lpf_alpha = if lpf_active {
            let rc = 1.0 / (core::f32::consts::TAU * self.high_cut_hz);
            let dt = 1.0 / sr;
            dt / (rc + dt)
        } else {
            1.0
        };

        for (idx, sample) in raw.iter_mut().enumerate() {
            let ch = idx % ch_count;
            let mut val = *sample * gain;

            if hpf_active {
                let out = hpf_alpha * (self.hpf_prev_out[ch] + val - self.hpf_prev_in[ch]);
                self.hpf_prev_in[ch] = val;
                self.hpf_prev_out[ch] = out;
                val = out;
            } else {
                self.hpf_prev_in[ch] = val;
                self.hpf_prev_out[ch] = val;
            }

            if lpf_active {
                let out = self.lpf_state[ch] + lpf_alpha * (val - self.lpf_state[ch]);
                self.lpf_state[ch] = out;
                val = out;
            } else {
                self.lpf_state[ch] = val;
            }

            if self.input_limiter {
                val = val.clamp(-INPUT_LIMITER_CEILING, INPUT_LIMITER_CEILING);
            }

            *sample = val;
        }
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                PARAM_INPUT_LEVEL => self.input_level = v.clamp(0.0, 2.0),
                PARAM_INPUT_TRIM => self.input_trim = v.clamp(0.0, 2.0),
                PARAM_INPUT_LIMITER => self.input_limiter = v > 0.5,
                PARAM_AUTO_GAIN => self.auto_gain = v > 0.5,
                PARAM_INPUT_MONITORING => self.input_monitoring = v > 0.5,
                PARAM_LOW_CUT => self.low_cut_hz = v.clamp(0.0, 500.0),
                PARAM_HIGH_CUT => self.high_cut_hz = v.clamp(0.0, 20_000.0),
                _ => {
                    crate::logging::warn!("ExternalAudioSourceNode: unknown parameter '{name}'");
                }
            }
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        match name {
            PARAM_INPUT_LEVEL => Some(DataValue::Control(self.input_level)),
            PARAM_INPUT_TRIM => Some(DataValue::Control(self.input_trim)),
            PARAM_INPUT_LIMITER => Some(DataValue::Control(if self.input_limiter {
                1.0
            } else {
                0.0
            })),
            PARAM_AUTO_GAIN => Some(DataValue::Control(if self.auto_gain { 1.0 } else { 0.0 })),
            PARAM_INPUT_MONITORING => Some(DataValue::Control(if self.input_monitoring {
                1.0
            } else {
                0.0
            })),
            PARAM_LOW_CUT => Some(DataValue::Control(self.low_cut_hz)),
            PARAM_HIGH_CUT => Some(DataValue::Control(self.high_cut_hz)),
            _ => None,
        }
    }

    pub fn process(
        &mut self,
        _inputs: ExternalAudioSourceNodeInputs,
        outputs: &mut ExternalAudioSourceNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let mut out_buf = pool.get_audio_buffer(frames, self.channels);

        {
            let raw = out_buf.as_raw_mut();
            let total_samples = raw.len();

            if let Some(hw_in) = context.hardware_input {
                let hw_raw = hw_in.as_raw();
                let copy_n = total_samples.min(hw_raw.len());
                raw[..copy_n].copy_from_slice(&hw_raw[..copy_n]);
                if copy_n < total_samples {
                    raw[copy_n..].fill(0.0);
                }
            } else {
                let available = self.consumer.0.slots();
                let to_read = total_samples.min(available);
                if to_read > 0
                    && let Ok(chunk) = self.consumer.0.read_chunk(to_read)
                {
                    let (slice1, slice2) = chunk.as_slices();
                    let first_len = slice1.len();
                    raw[..first_len].copy_from_slice(slice1);
                    if !slice2.is_empty() {
                        raw[first_len..first_len + slice2.len()].copy_from_slice(slice2);
                    }
                    chunk.commit_all();
                }
                if to_read < total_samples {
                    raw[to_read..].fill(0.0);
                }
            }

            let sr = crate::fast_math::sample_rate_f32(context.sample_rate);
            self.process_input_slice(raw, sr);
        }

        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_external_audio_source_node() {
        let (mut producer, consumer) = rtrb::RingBuffer::new(4);
        producer.push(1.0).unwrap();
        producer.push(2.0).unwrap();
        producer.push(3.0).unwrap();
        producer.push(4.0).unwrap();
        let mut node = ExternalAudioSourceNode::new(SendConsumer(consumer), 2);

        let mut pool = AudioBufferPool::new();
        let inputs = DataBatch::new(Vec::default());
        let context = ProcessContext::default();

        let mut batch = node.process_buffer(inputs, 2, &mut pool, &context);

        let out_val = batch.pop().unwrap();
        if let DataValue::Audio(buf) = out_val {
            assert_eq!(buf.frames(), 2);
            assert_eq!(buf.channels(), 2);
            let raw = buf.as_raw();
            assert!((raw[0] - 1.0).abs() < f32::EPSILON);
            assert!((raw[1] - 2.0).abs() < f32::EPSILON);
            assert!((raw[2] - 3.0).abs() < f32::EPSILON);
            assert!((raw[3] - 4.0).abs() < f32::EPSILON);
        } else {
            panic!("Expected Audio output");
        }
    }

    #[test]
    fn test_external_source_input_level_halves_rms() {
        let (mut prod_full, cons_full) = rtrb::RingBuffer::new(8);
        let (mut prod_half, cons_half) = rtrb::RingBuffer::new(8);
        for &s in &[0.8f32, -0.8, 0.6, -0.6, 0.4, -0.4, 0.2, -0.2] {
            prod_full.push(s).unwrap();
            prod_half.push(s).unwrap();
        }

        let mut node_full = ExternalAudioSourceNode::new(SendConsumer(cons_full), 2);
        let mut node_half = ExternalAudioSourceNode::new(SendConsumer(cons_half), 2);
        node_half.set_parameter(PARAM_INPUT_LEVEL, DataValue::Control(0.5));

        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();
        let mut batch_full =
            node_full.process_buffer(DataBatch::new(Vec::default()), 4, &mut pool, &context);
        let mut batch_half =
            node_half.process_buffer(DataBatch::new(Vec::default()), 4, &mut pool, &context);

        let Some(DataValue::Audio(buf_full)) = batch_full.pop() else {
            panic!("Expected full Audio output");
        };
        let Some(DataValue::Audio(buf_half)) = batch_half.pop() else {
            panic!("Expected half Audio output");
        };

        let rms_full: f32 = (buf_full.as_raw().iter().map(|x| x * x).sum::<f32>()
            / buf_full.as_raw().len() as f32)
            .sqrt();
        let rms_half: f32 = (buf_half.as_raw().iter().map(|x| x * x).sum::<f32>()
            / buf_half.as_raw().len() as f32)
            .sqrt();
        assert!(
            (rms_half - rms_full * 0.5).abs() < 1e-5,
            "Setting input_level=0.5 must halve RMS: full={rms_full}, half={rms_half}"
        );
    }

    #[test]
    fn test_partial_buffer_fills_remainder_with_zeros() {
        let (mut producer, consumer) = rtrb::RingBuffer::new(8);
        producer.push(0.5).unwrap();
        producer.push(0.75).unwrap();
        let mut node = ExternalAudioSourceNode::new(SendConsumer(consumer), 2);

        let mut pool = AudioBufferPool::new();
        let inputs = DataBatch::new(Vec::default());
        let context = ProcessContext::default();

        let mut batch = node.process_buffer(inputs, 2, &mut pool, &context);

        let out_val = batch.pop().unwrap();
        if let DataValue::Audio(buf) = out_val {
            assert!(
                buf.frames() == 2,
                "Output should have 2 frames, got {}",
                buf.frames()
            );
            let raw = buf.as_raw();
            assert!((raw[0] - 0.5).abs() < f32::EPSILON);
            assert!((raw[1] - 0.75).abs() < f32::EPSILON);
            assert!(raw[2].abs() < f32::EPSILON);
            assert!(raw[3].abs() < f32::EPSILON);
        } else {
            panic!("Expected Audio output for partial buffer test");
        }
    }

    #[test]
    fn test_empty_buffer_produces_all_zeros() {
        let (_producer, consumer) = rtrb::RingBuffer::new(8);
        let mut node = ExternalAudioSourceNode::new(SendConsumer(consumer), 1);

        let mut pool = AudioBufferPool::new();
        let inputs = DataBatch::new(Vec::default());
        let context = ProcessContext::default();

        let frames = 4;
        let mut batch = node.process_buffer(inputs, frames, &mut pool, &context);

        let out_val = batch.pop().unwrap();
        if let DataValue::Audio(buf) = out_val {
            assert_eq!(buf.frames(), frames);
            for (i, &sample) in buf.as_raw().iter().enumerate() {
                assert!(
                    sample.abs() < f32::EPSILON,
                    "Empty buffer should produce zero at index {i}, got {sample}"
                );
            }
        } else {
            panic!("Expected Audio output for empty buffer test");
        }
    }

    #[test]
    fn test_external_source_channels() {
        let (_producer, consumer) = rtrb::RingBuffer::new(8);
        let node = ExternalAudioSourceNode::new(SendConsumer(consumer), 4);
        assert_eq!(node.channels, 4);
    }

    #[test]
    fn test_external_source_is_generator() {
        let (_producer, consumer) = rtrb::RingBuffer::new(8);
        let node = ExternalAudioSourceNode::new(SendConsumer(consumer), 2);
        assert!(
            node.is_generator(),
            "External source should be a generator node"
        );
    }
}
