use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

/// Default buffer size: 48000 samples × 2 seconds of max delay.
const DEFAULT_BUFFER_SIZE: usize = 48000 * 2;
/// Speed of sound in air at ~20°C (meters per second).
const SPEED_OF_SOUND: f32 = 343.0;
/// Stereo-to-mono downmix coefficient.
const STEREO_MIX_COEFF: f32 = 0.5;
/// Minimum distance clamped to avoid division-by-zero in attenuation.
const MIN_ATTENUATION_DISTANCE: f32 = 0.1;
/// Minimum Y position to prevent degeneracy (source on speaker line).
const MIN_Y: f32 = 0.01;

/// A Wavefield Synthesis (WFS) rendering node.
/// Simulates a virtual sound source positioned in 2D space and renders it
/// to a linear array of speakers.
#[derive(Debug)]
#[audio_node]
#[node(name = "Wfs", doc = "docs/modules/wfs.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio input (Mono or Stereo)."),
    x(Control, Audio, min = -20.0, max = 20.0, default = 0.0, doc = "Virtual X position."),
    y(Control, Audio, min = 0.1, max = 20.0, default = 2.0, doc = "Virtual Y position."),
    spacing(Control, min = 0.05, max = 1.0, default = 0.2, doc = "Speaker spacing in meters.")
)]
#[outputs(out(Audio, required, doc = "N-channel Wavefield Synthesized output."))]
pub struct WavefieldSynthesisNode {
    /// Delay buffer for all channels.
    pub buffer: Vec<f32>,
    /// Current write cursor in the delay buffer.
    pub write_cursor: usize,
    /// The sample rate for which the buffer was allocated.
    pub buffer_sample_rate: usize,
    /// Exact active sample rate in Hz for geometric PDC calculation.
    sample_rate_hz: f32,
    /// Most recent speaker channel count (`>= 1`, defaults to stereo `2`).
    last_channels: usize,

    pub x: f32,
    pub y: f32,
    pub spacing: f32,
}

impl Default for WavefieldSynthesisNode {
    fn default() -> Self {
        Self::new()
    }
}

impl WavefieldSynthesisNode {
    /// Clear the delay line buffer and reset the write cursor.
    pub fn reset_impl(&mut self) {
        self.buffer.fill(0.0);
        self.write_cursor = 0;
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let valid_sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        };
        let sr_usize = (valid_sr as usize).max(1);
        self.sample_rate_hz = valid_sr as f32;
        self.buffer_sample_rate = sr_usize;
        self.buffer.resize(sr_usize * 2, 0.0);
        self.buffer.fill(0.0);
        self.write_cursor = 0;
    }

    /// Returns the minimum geometric acoustic propagation delay in samples across speakers.
    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        let speakers = self.last_channels.max(1);
        let cur_x = if self.x.is_finite() { self.x } else { 0.0 };
        let cur_y = if self.y.is_finite() {
            self.y.max(MIN_Y)
        } else {
            2.0
        };
        let spacing = if self.spacing.is_finite() {
            self.spacing
        } else {
            0.2
        };
        let mut min_dist = f32::INFINITY;
        for c in 0..speakers {
            let speaker_x = (c as f32 - (speakers.saturating_sub(1) as f32) * 0.5) * spacing;
            let dx = cur_x - speaker_x;
            let dist = (dx * dx + cur_y * cur_y).fast_sqrt();
            if dist < min_dist {
                min_dist = dist;
            }
        }
        if !min_dist.is_finite() {
            return 0;
        }
        ((min_dist / SPEED_OF_SOUND) * self.sample_rate_hz) as u32
    }

    /// `new()` function.
    #[must_use]
    pub fn new() -> Self {
        Self {
            buffer: vec![0.0; DEFAULT_BUFFER_SIZE], // 2 seconds max delay
            write_cursor: 0,
            buffer_sample_rate: 48000,
            sample_rate_hz: 48_000.0,
            last_channels: 2,
            x: 0.0,
            y: 2.0,
            spacing: 0.2, // 20cm spacing
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: WavefieldSynthesisNodeInputs,
        outputs: &mut WavefieldSynthesisNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        // Resize buffer only when not on a real-time callback and sample rate changed beyond
        // the pre-allocated `activate_impl` capacity.
        let needed_rate = (context.sample_rate as usize).max(1);
        self.sample_rate_hz = crate::fast_math::sample_rate_f32(context.sample_rate);
        if needed_rate != self.buffer_sample_rate {
            let new_len = needed_rate.saturating_mul(2);
            if new_len <= self.buffer.capacity() {
                self.buffer.resize(new_len, 0.0);
                self.buffer.fill(0.0);
                self.write_cursor = 0;
                self.buffer_sample_rate = needed_rate;
            } else {
                #[cfg(feature = "std")]
                let in_rt = crate::safety::is_in_real_time_context();
                #[cfg(not(feature = "std"))]
                let in_rt = false;
                if !in_rt {
                    self.buffer.resize(new_len, 0.0);
                    self.buffer.fill(0.0);
                    self.write_cursor = 0;
                    self.buffer_sample_rate = needed_rate;
                }
            }
        }
        if context.channels > 0 {
            self.last_channels = context.channels;
        }

        let mut audio_buf = if let Some(b) = inputs.r#in {
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, 1)
        };
        audio_buf.bake_gain();

        let out_channels = context.channels;
        let mut out_buf = pool.get_audio_buffer(frames, out_channels);

        let in_channels = audio_buf.channels();
        let in_raw = audio_buf.as_raw();
        let out_raw = out_buf.as_raw_mut();

        let buf_len = self.buffer.len();
        let sample_rate = context.sample_rate as f32;

        for i in 0..frames {
            // Downmix input to mono if stereo
            let mut mono_sample = 0.0;
            if in_channels > 0 {
                if in_channels == 1 {
                    if i < in_raw.len() {
                        mono_sample = in_raw[i];
                    }
                } else if in_channels == 2 {
                    if i * 2 + 1 < in_raw.len() {
                        mono_sample = (in_raw[i * 2] + in_raw[i * 2 + 1]) * STEREO_MIX_COEFF;
                    }
                } else if i * in_channels < in_raw.len() {
                    mono_sample = in_raw[i * in_channels];
                }
            }

            // Write to delay line
            self.buffer[self.write_cursor] = mono_sample;

            let cur_x = inputs.x.at(i);
            let cur_y = inputs.y.at(i).max(MIN_Y);
            let spacing_base = inputs.spacing.base();

            // Render to each speaker
            for c in 0..out_channels {
                // Determine physical position of speaker c
                // Assuming linear array centered at x=0
                let speaker_x =
                    (c as f32 - (out_channels.saturating_sub(1) as f32) / 2.0) * spacing_base;
                let speaker_y = 0.0; // All on the same linear line

                // Distance from virtual source to speaker
                let dx = cur_x - speaker_x;
                let dy = cur_y - speaker_y;
                let distance = (dx * dx + dy * dy).fast_sqrt();

                let delay_sec = distance / SPEED_OF_SOUND;
                let delay_samples = delay_sec * sample_rate;

                // Read from delay line
                let read_frame_float = self.write_cursor as f32 - delay_samples;
                let read_frame_float_wrapped =
                    crate::dsp::rem_euclid_f32(read_frame_float, buf_len as f32);

                let floor_frame = read_frame_float_wrapped.fast_floor() as usize;
                let frac = read_frame_float_wrapped - floor_frame as f32;

                let idx_a = floor_frame % buf_len;
                let idx_b = (idx_a + 1) % buf_len;

                let delayed = self.buffer[idx_a] + frac * (self.buffer[idx_b] - self.buffer[idx_a]);

                // Attenuation (inverse distance law)
                let attenuation = 1.0 / distance.max(MIN_ATTENUATION_DISTANCE);

                out_raw[i * out_channels + c] = delayed * attenuation;
            }

            self.write_cursor = (self.write_cursor + 1) % buf_len;
        }

        pool.return_audio_buffer(audio_buf);
        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        GraphNode,
        graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext},
    };

    #[test]
    fn test_wfs_basic() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut node = WavefieldSynthesisNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        let input_buf = pool.get_audio_buffer(128, 1);
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(input_buf));

        let output = node.process_buffer(inputs, 128, &mut pool, &context);
        assert_eq!(output.len(), 1);
        if let DataValue::Audio(buf) = &output[0] {
            assert_eq!(buf.frames(), 128);
            // Default WFS might have many channels
            assert!(buf.channels() > 0);
        } else {
            panic!("Expected audio output");
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_wfs_impulse_produces_delayed_output() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = WavefieldSynthesisNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..Default::default()
        };

        // Send an impulse
        let frames = 1024;
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        in_buf.as_raw_mut()[0] = 1.0;

        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));

        let output = node.process_buffer(batch, frames, &mut pool, &context);
        let out_buf = output[0].as_audio().unwrap();
        let out_raw = out_buf.as_raw();

        // The impulse should appear somewhere in the output (delayed by distance)
        let peak = out_raw.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(
            peak > 0.0,
            "Impulse should produce non-zero output, got peak={peak}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_wfs_position_change_affects_output() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let frames = 1024;
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..Default::default()
        };

        // Source at x=0, y=2
        let mut node_center = WavefieldSynthesisNode::default();
        let mut in_buf1 = pool.get_audio_buffer(frames, 1);
        for i in 0..frames {
            let t = i as f32 / 44100.0;
            in_buf1.as_raw_mut()[i] = (2.0 * core::f32::consts::PI * 440.0 * t).sin();
        }
        let mut batch1 = DataBatch::default();
        batch1.push(DataValue::Audio(in_buf1));
        batch1.push(DataValue::Control(0.0)); // x=0
        batch1.push(DataValue::Control(2.0)); // y=2
        let out1 = node_center.process_buffer(batch1, frames, &mut pool, &context);
        let raw1: Vec<f32> = out1[0].as_audio().unwrap().as_raw().to_vec();

        // Source at x=5, y=2
        let mut node_right = WavefieldSynthesisNode::default();
        let mut in_buf2 = pool.get_audio_buffer(frames, 1);
        for i in 0..frames {
            let t = i as f32 / 44100.0;
            in_buf2.as_raw_mut()[i] = (2.0 * core::f32::consts::PI * 440.0 * t).sin();
        }
        let mut batch2 = DataBatch::default();
        batch2.push(DataValue::Audio(in_buf2));
        batch2.push(DataValue::Control(5.0)); // x=5
        batch2.push(DataValue::Control(2.0)); // y=2
        let out2 = node_right.process_buffer(batch2, frames, &mut pool, &context);
        let raw2: Vec<f32> = out2[0].as_audio().unwrap().as_raw().to_vec();

        let mut any_different = false;
        for i in 0..raw1.len().min(raw2.len()) {
            if (raw1[i] - raw2[i]).abs() > 1e-6 {
                any_different = true;
                break;
            }
        }
        assert!(
            any_different,
            "Different source positions should produce different output"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_wfs_default_state() {
        let state = WavefieldSynthesisState::default();
        assert!((state.x - 0.0).abs() < f32::EPSILON);
        assert!((state.y - 2.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_wfs_zero_input_produces_zero_output() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = WavefieldSynthesisNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        let frames = 128;
        let in_buf = pool.get_audio_buffer_zeroed(frames, 1);
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));

        let output = node.process_buffer(batch, frames, &mut pool, &context);
        let out_buf = output[0].as_audio().unwrap();
        let max_val = out_buf
            .as_raw()
            .iter()
            .map(|s| s.abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_val < 1e-6,
            "Zero input should produce zero output, got max_val={max_val}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_wfs_reset_clears_delay_buffer_and_cursor() {
        const TEST_SAMPLE_RATE: f64 = 48_000.0;
        const TEST_CHANNELS: usize = 2;
        const TEST_FRAMES: usize = 256;
        const TEST_INPUT_SAMPLE: f32 = 0.75;
        const MIN_EXPECTED_BUFFER_VAL: f32 = 0.5;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = WavefieldSynthesisNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: TEST_CHANNELS,
            sample_rate: TEST_SAMPLE_RATE,
            ..Default::default()
        };

        let mut in_buf = pool.get_audio_buffer_zeroed(TEST_FRAMES, 1);
        in_buf.as_raw_mut().fill(TEST_INPUT_SAMPLE);
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));

        let output = node.process_buffer(batch, TEST_FRAMES, &mut pool, &context);
        assert_eq!(output.len(), 1);
        assert_eq!(node.write_cursor, TEST_FRAMES);
        assert!(
            node.buffer
                .iter()
                .any(|&s| s.abs() > MIN_EXPECTED_BUFFER_VAL)
        );

        node.reset();

        assert_eq!(node.write_cursor, 0);
        assert!(node.buffer.iter().all(|&s| s == 0.0));

        let silent_in = pool.get_audio_buffer_zeroed(TEST_FRAMES, 1);
        let mut silent_batch = DataBatch::default();
        silent_batch.push(DataValue::Audio(silent_in));
        let post_reset_out = node.process_buffer(silent_batch, TEST_FRAMES, &mut pool, &context);
        let out_buf = post_reset_out[0].as_audio().unwrap();
        assert!(
            out_buf.as_raw().iter().all(|&s| s.abs() < f32::EPSILON),
            "WFS output must be silent after reset when given zero input"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
