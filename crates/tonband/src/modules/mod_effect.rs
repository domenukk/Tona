use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    fast_math::{FastMathExt, ext::MissingFloatExt},
    graph::{AudioBufferPool, ProcessContext},
};

const DELAY_PADDING_MS: f32 = 10.0;
const MIN_DELAY_FRAMES: usize = 8;
const MAX_TIME_MS: f32 = 100.0;
const MAX_DEPTH_MS: f32 = 50.0;
const DEFAULT_SAMPLE_RATE: f32 = 44100.0;
const MAX_CHANNELS: usize = 16;

/// Compute the required delay-line length for a given sample rate.
fn delay_buf_len(sample_rate: f32) -> usize {
    let sr = if sample_rate <= 0.0 {
        DEFAULT_SAMPLE_RATE
    } else {
        sample_rate
    };
    let max_ms = MAX_TIME_MS + MAX_DEPTH_MS + DELAY_PADDING_MS;
    ((max_ms * 0.001 * sr).fast_ceil() as usize).max(MIN_DELAY_FRAMES)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum ModEffectMode {
    Chorus = 0,
    Flanger = 1,
    Vibrato = 2,
    Tremolo = 3,
    AutoPan = 4,
}

impl From<f32> for ModEffectMode {
    fn from(v: f32) -> Self {
        match v as i32 {
            1 => Self::Flanger,
            2 => Self::Vibrato,
            3 => Self::Tremolo,
            4 => Self::AutoPan,
            _ => Self::Chorus,
        }
    }
}

/// An audio node that applies modulation effects like chorus or flanger.
#[audio_node]
#[node(name = "ModEffect", doc = "docs/modules/mod_effect.md")]
#[inputs(r#in(Audio, required, doc = "Audio In"))]
#[outputs(out(Audio, required, doc = "Audio Out"))]
#[derive(Debug)]
pub struct ModEffectNode {
    #[parameter(
        default = 0.0,
        min = 0.0,
        max = 4.0,
        label = "Mode",
        integer,
        enum_labels = "Chorus,Flanger,Vibrato,Tremolo,AutoPan"
    )]
    pub mode: f32,
    #[parameter(
        default = 10.0,
        min = 0.0,
        max = 100.0,
        unit = "ms",
        label = "Delay Time"
    )]
    pub time: f32,
    #[parameter(default = 2.0, min = 0.0, max = 50.0, unit = "ms", label = "Depth")]
    pub depth: f32,
    #[parameter(default = 0.5, min = 0.01, max = 20.0, unit = "Hz", label = "Rate")]
    pub rate: f32,
    #[parameter(default = 0.0, min = -0.99, max = 0.99, label = "Feedback")]
    pub feedback: f32,
    #[parameter(default = 0.5, min = 0.0, max = 1.0, label = "Mix")]
    pub mix: f32,
    #[parameter(default = 2.0, min = 1.0, max = 4.0, label = "Voices", integer)]
    pub voices: f32,
    #[parameter(default = 0.5, min = 0.0, max = 1.0, label = "Spread")]
    pub spread: f32,
    // State
    delay_lines: Vec<Vec<f32>>,
    write_pos: usize,
    last_processed_abs_sample: Option<i64>,
    lfo_phase: f32,
    smoothed_time: f32,
    smoothed_depth: f32,
    smoothed_feedback: f32,
    smoothed_mix: f32,
    smoothed_spread: f32,
    smoother_initialized: bool,
    /// Current sample rate.
    pub sample_rate: f32,
}
impl Default for ModEffectNode {
    fn default() -> Self {
        let buf_len = delay_buf_len(DEFAULT_SAMPLE_RATE);
        Self {
            mode: 0.0,
            time: 10.0,
            depth: 2.0,
            rate: 0.5,
            feedback: 0.0,
            mix: 0.5,
            voices: 2.0,
            spread: 0.5,
            delay_lines: (0..MAX_CHANNELS).map(|_| vec![0.0; buf_len]).collect(),
            write_pos: 0,
            last_processed_abs_sample: None,
            lfo_phase: 0.0,
            smoothed_time: 10.0,
            smoothed_depth: 2.0,
            smoothed_feedback: 0.0,
            smoothed_mix: 0.5,
            smoothed_spread: 0.5,
            smoother_initialized: false,
            sample_rate: DEFAULT_SAMPLE_RATE,
        }
    }
}
impl ModEffectNode {
    /// Clears the delay lines, write cursor and transport memory while keeping
    /// parameters and the allocated delay-line capacity.
    pub fn reset_impl(&mut self) {
        for line in &mut self.delay_lines {
            line.fill(0.0);
        }
        self.write_pos = 0;
        self.last_processed_abs_sample = None;
        self.lfo_phase = 0.0;
        self.smoothed_time = self.time;
        self.smoothed_depth = self.depth;
        self.smoothed_feedback = self.feedback;
        self.smoothed_mix = self.mix;
        self.smoothed_spread = self.spread;
        self.smoother_initialized = false;
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        self.sample_rate = if crate::fast_math::f64_is_finite_bits(sample_rate)
            && crate::fast_math::f64_is_pos_bits(sample_rate)
        {
            crate::fast_math::sample_rate_f32(sample_rate).max(1.0)
        } else {
            DEFAULT_SAMPLE_RATE
        };
        let buf_len = delay_buf_len(self.sample_rate);
        let channels = self.delay_lines.len().max(MAX_CHANNELS);
        if self.delay_lines.len() < channels {
            self.delay_lines
                .resize_with(channels, || vec![0.0; buf_len]);
        }
        for line in &mut self.delay_lines {
            if line.len() == buf_len {
                line.fill(0.0);
            } else {
                line.resize(buf_len, 0.0);
            }
        }
        self.write_pos = 0;
    }

    fn get_delay_sample(buffer: &[f32], write_pos: usize, delay_samples: f32) -> f32 {
        let len = buffer.len();
        if len < 4 || !delay_samples.is_finite() {
            return 0.0;
        }
        let clamped_delay = delay_samples.clamp(1.0, (len.saturating_sub(3)) as f32);
        let delay_int = clamped_delay.fast_floor() as usize;
        let frac = clamped_delay - (delay_int as f32);

        let y_m1 = buffer[(write_pos + len - delay_int.saturating_sub(1)) % len];
        let y0 = buffer[(write_pos + len - delay_int) % len];
        let y1 = buffer[(write_pos + len - (delay_int + 1)) % len];
        let y2 = buffer[(write_pos + len - (delay_int + 2)) % len];

        let c0 = y0;
        let c1 = 0.5 * (y1 - y_m1);
        let c2 = y_m1 - 2.5 * y0 + 2.0 * y1 - 0.5 * y2;
        let c3 = 0.5 * (y2 - y_m1) + 1.5 * (y0 - y1);
        let out = ((c3 * frac + c2) * frac + c1) * frac + c0;
        if out.is_finite() { out } else { 0.0 }
    }

    pub(crate) fn process(
        &mut self,
        inputs: ModEffectNodeInputs,
        outputs: &mut ModEffectNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let ctx_sr = crate::fast_math::positive_f64_to_f32(context.sample_rate);
        self.sample_rate = if ctx_sr <= 0.0 {
            DEFAULT_SAMPLE_RATE
        } else {
            ctx_sr.max(1.0)
        };
        self.mode = context.param(Self::PARAM_IDX_MODE, 0, self.mode);
        self.time = context.param(Self::PARAM_IDX_TIME, 0, self.time);
        self.depth = context.param(Self::PARAM_IDX_DEPTH, 0, self.depth);
        self.rate = context.param(Self::PARAM_IDX_RATE, 0, self.rate);
        self.feedback = context.param(Self::PARAM_IDX_FEEDBACK, 0, self.feedback);
        self.mix = context.param(Self::PARAM_IDX_MIX, 0, self.mix);
        self.voices = context.param(Self::PARAM_IDX_VOICES, 0, self.voices);
        self.spread = context.param(Self::PARAM_IDX_SPREAD, 0, self.spread);

        if !self.smoother_initialized {
            self.smoothed_time = self.time;
            self.smoothed_depth = self.depth;
            self.smoothed_feedback = self.feedback;
            self.smoothed_mix = self.mix;
            self.smoothed_spread = self.spread;
            self.smoother_initialized = true;
        }

        let mut audio_in = if let Some(mut b) = inputs.r#in {
            b.bake_gain();
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, channels)
        };

        if audio_in.frames() != frames || audio_in.channels() != channels {
            audio_in.resize(frames, channels, 0.0);
        }

        // Clamp voices and bound channels strictly to pre-allocated delay lines (0 RT allocs).
        let voices_count = (self.voices as usize).clamp(1, 4);
        let safe_channels = channels.min(self.delay_lines.len());
        let buf_len = self.delay_lines.first().map_or(1, |line| line.len().max(1));
        self.write_pos %= buf_len;
        let transport_pos = context.transport.position_samples;
        let mut current_abs_sample = if context.transport.playing {
            transport_pos
        } else if let Some(last) = self.last_processed_abs_sample {
            last
        } else {
            transport_pos
        };
        let raw = audio_in.as_raw_mut();
        let selected_mode = ModEffectMode::from(self.mode);
        let sr_clamped = self.sample_rate.max(1.0);
        let smooth_alpha = (1.0 - libm::expf(-1.0 / (0.005 * sr_clamped))).clamp(1e-5, 1.0);
        let delay_smooth_alpha = (1.0 - libm::expf(-1.0 / (0.060 * sr_clamped))).clamp(1e-6, 1.0);
        let max_time_slew_ms = 350.0 / sr_clamped;
        let phase_inc = core::f32::consts::TAU * self.rate.max(0.0) / sr_clamped;

        for i in 0..frames {
            let time_step = (delay_smooth_alpha * (self.time - self.smoothed_time))
                .clamp(-max_time_slew_ms, max_time_slew_ms);
            self.smoothed_time += time_step;
            self.smoothed_depth += delay_smooth_alpha * (self.depth - self.smoothed_depth);
            self.smoothed_feedback += smooth_alpha * (self.feedback - self.smoothed_feedback);
            self.smoothed_mix += smooth_alpha * (self.mix - self.smoothed_mix);
            self.smoothed_spread += smooth_alpha * (self.spread - self.smoothed_spread);

            let time_ms = self.smoothed_time;
            let depth_ms = self.smoothed_depth;
            let feedback = self.smoothed_feedback;
            let mix = self.smoothed_mix;
            let spread = self.smoothed_spread;
            let base_lfo_phase = self.lfo_phase;

            for ch in 0..safe_channels {
                let idx = i * channels + ch;
                let raw_in = raw[idx];
                let input_sample = if raw_in.is_finite() { raw_in } else { 0.0 };
                let delay_line = &mut self.delay_lines[ch];

                match selected_mode {
                    ModEffectMode::Chorus | ModEffectMode::Flanger => {
                        use wide::f32x8;
                        let mut phase_arr = [0.0f32; 8];
                        for (v, phase) in phase_arr.iter_mut().enumerate().take(voices_count) {
                            let voice_phase_offset = if voices_count > 1 {
                                (v as f32 / voices_count as f32)
                                    * core::f32::consts::PI
                                    * 2.0
                                    * spread
                            } else {
                                0.0
                            };
                            let stereo_offset = if channels > 1 && ch == 1 {
                                core::f32::consts::PI * 0.5 * spread // 90 degree offset for right
                            } else {
                                0.0
                            };
                            *phase = base_lfo_phase + voice_phase_offset + stereo_offset;
                        }
                        let lfo_vec: [f32; 8] =
                            crate::fast_math::fast_sin_f32x8(f32x8::from_array(phase_arr)).into();

                        // Process Voices
                        let mut wet_sum = 0.0;
                        let mut feedback_injection = 0.0;
                        for (v, &current_lfo) in lfo_vec.iter().enumerate().take(voices_count) {
                            // Modulated delay for this voice.
                            let d_ms = (time_ms + depth_ms * current_lfo).max(0.1);
                            let delay_samples = d_ms * 0.001 * self.sample_rate;
                            let delayed =
                                Self::get_delay_sample(delay_line, self.write_pos, delay_samples);
                            wet_sum += delayed;
                            if v == 0 {
                                feedback_injection += delayed;
                            }
                        }
                        wet_sum /= voices_count as f32;

                        // Write back
                        let to_write = input_sample + feedback_injection * feedback * 0.95;
                        delay_line[self.write_pos] =
                            if to_write.is_finite() { to_write } else { 0.0 };

                        // Output
                        let out = input_sample * (1.0 - mix) + wet_sum * mix;
                        raw[idx] = if out.is_finite() { out } else { 0.0 };
                    }
                    ModEffectMode::Vibrato => {
                        let current_lfo = crate::fast_math::fast_sin(base_lfo_phase);
                        let d_ms = (time_ms + depth_ms * current_lfo).max(0.1);
                        let delay_samples = d_ms * 0.001 * self.sample_rate;
                        let delayed =
                            Self::get_delay_sample(delay_line, self.write_pos, delay_samples);

                        // Write back
                        delay_line[self.write_pos] = input_sample;

                        // Output
                        let out = input_sample * (1.0 - mix) + delayed * mix;
                        raw[idx] = if out.is_finite() { out } else { 0.0 };
                    }
                    ModEffectMode::Tremolo => {
                        let scaled_depth = (depth_ms / 50.0).clamp(0.0, 1.0);
                        let lfo = f32::midpoint(crate::fast_math::fast_sin(base_lfo_phase), 1.0);
                        let gain = 1.0 - (lfo * scaled_depth);
                        let wet = input_sample * gain;
                        let out = input_sample * (1.0 - mix) + wet * mix;
                        raw[idx] = if out.is_finite() { out } else { 0.0 };
                    }
                    ModEffectMode::AutoPan => {
                        let scaled_depth = (depth_ms / 50.0).clamp(0.0, 1.0);
                        let lfo = crate::fast_math::fast_sin(base_lfo_phase);
                        let pan = lfo * scaled_depth;
                        let pan_angle = (pan + 1.0) * core::f32::consts::FRAC_PI_4;
                        let left_gain = crate::fast_math::fast_cos(pan_angle);
                        let right_gain = crate::fast_math::fast_sin(pan_angle);
                        let wet = if channels == 2 {
                            if ch == 0 {
                                input_sample * left_gain
                            } else {
                                input_sample * right_gain
                            }
                        } else {
                            input_sample * (1.0 - scaled_depth * 0.5 * (1.0 - lfo))
                        };
                        let out = input_sample * (1.0 - mix) + wet * mix;
                        raw[idx] = if out.is_finite() { out } else { 0.0 };
                    }
                }
            }
            self.write_pos = (self.write_pos + 1) % buf_len;
            self.lfo_phase =
                MissingFloatExt::rem_euclid(self.lfo_phase + phase_inc, core::f32::consts::TAU);
            current_abs_sample += 1;
        }
        self.last_processed_abs_sample = Some(current_abs_sample);
        outputs.set_out(audio_in, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    /// Block size used by the reset regression test.
    const RESET_TEST_FRAMES: usize = 512;
    /// Blocks rendered before reset so the delay lines fill up.
    const RESET_WARMUP_BLOCKS: usize = 6;
    /// Sample rate matching the default delay-line allocation.
    const RESET_TEST_SAMPLE_RATE: f32 = 44100.0;
    /// Stereo processing.
    const RESET_TEST_CHANNELS: usize = 2;
    /// Angular step of the sine fed into the effect.
    const RESET_TEST_INPUT_STEP: f32 = 0.07;
    /// Feedback amount so the delay lines recirculate.
    const RESET_TEST_FEEDBACK: f32 = 0.6;

    fn render_mod_effect_block(
        node: &mut ModEffectNode,
        pool: &mut AudioBufferPool,
        silent: bool,
    ) -> Vec<f32> {
        let context = ProcessContext::new(RESET_TEST_SAMPLE_RATE, RESET_TEST_CHANNELS, 0);
        let mut input = pool.get_audio_buffer_zeroed(RESET_TEST_FRAMES, RESET_TEST_CHANNELS);
        if !silent {
            let (frames, _) = input.as_raw_mut().as_chunks_mut::<RESET_TEST_CHANNELS>();
            for (i, frame) in frames.iter_mut().enumerate() {
                frame.fill((i as f32 * RESET_TEST_INPUT_STEP).sin());
            }
        }
        let batch = DataBatch::new(vec![DataValue::Audio(input)]);
        let outputs = node.process_buffer(batch, RESET_TEST_FRAMES, pool, &context);
        let Some(audio) = outputs[0].as_audio() else {
            panic!("ModEffect output was not audio: {:?}", outputs[0]);
        };
        audio.as_raw().to_vec()
    }

    #[test]
    fn test_mod_effect_reset_matches_fresh_instance() {
        let mut pool = AudioBufferPool::new();
        pool.set_expansion_policy(true);

        let mut used = ModEffectNode {
            feedback: RESET_TEST_FEEDBACK,
            ..ModEffectNode::default()
        };
        for _ in 0..RESET_WARMUP_BLOCKS {
            render_mod_effect_block(&mut used, &mut pool, false);
        }
        let tail = render_mod_effect_block(&mut used, &mut pool, true);
        assert!(
            tail.iter().any(|s| *s != 0.0),
            "warm-up must leave a delay tail"
        );

        used.reset();

        let mut fresh = ModEffectNode {
            feedback: RESET_TEST_FEEDBACK,
            ..ModEffectNode::default()
        };
        for silent in [true, false] {
            let after_reset = render_mod_effect_block(&mut used, &mut pool, silent);
            let expected = render_mod_effect_block(&mut fresh, &mut pool, silent);
            assert_eq!(
                after_reset, expected,
                "reset ModEffect must match a fresh one"
            );
        }
    }

    #[test]
    fn test_mod_effect_default_parameters() {
        let node = ModEffectNode::default();
        assert_eq!(node.time, 10.0);
        assert_eq!(node.depth, 2.0);
        assert_eq!(node.rate, 0.5);
        assert_eq!(node.feedback, 0.0);
        assert_eq!(node.mix, 0.5);
        assert_eq!(node.voices, 2.0);
        assert_eq!(node.spread, 0.5);
    }

    #[test]
    fn test_delay_buf_len_scales_with_sample_rate() {
        let len_44100 = delay_buf_len(44100.0);
        let len_96000 = delay_buf_len(96000.0);
        assert!(
            len_96000 > len_44100,
            "Higher sample rate should need larger buffer"
        );
    }

    #[test]
    fn test_delay_buf_len_minimum() {
        let len = delay_buf_len(1.0); // very low sample rate
        assert!(
            len >= MIN_DELAY_FRAMES,
            "Buffer should be at least MIN_DELAY_FRAMES"
        );
    }

    #[test]
    fn test_get_delay_sample_empty_buffer() {
        let result = ModEffectNode::get_delay_sample(&[], 0, 1.0);
        assert_eq!(result, 0.0, "Empty buffer should return 0");
    }

    #[test]
    fn test_get_delay_sample_basic_interpolation() {
        let buffer = vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
        let write_pos = 7; // most recently written position
        // Reading 1 sample delay (integer) = position 6 = 6.0
        let sample = ModEffectNode::get_delay_sample(&buffer, write_pos, 1.0);
        assert!(
            (sample - 6.0).abs() < 0.1,
            "Expected ~6.0 for 1-sample delay, got {sample}"
        );
    }

    #[test]
    fn test_mod_effect_activate_adjusts_sample_rate() {
        let mut node = ModEffectNode::default();
        node.activate_impl(96000.0, 512);
        assert_eq!(node.sample_rate, 96000.0);
        let expected_len = delay_buf_len(96000.0);
        for line in &node.delay_lines {
            assert_eq!(line.len(), expected_len);
        }
    }
}
