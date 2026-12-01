use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

use crate::graph::{AudioBufferPool, ProcessContext};

#[derive(Debug, Clone, Serialize, Deserialize)]
/// Message to update the number of input ports for a `VoiceCombinerNode`.
pub struct UpdateCombinerCount {
    /// The new input port count.
    pub count: usize,
}

/// Smoothing factor for gain compensation (exponential moving average).
/// Lower values = smoother transitions; 0.05 gives ~20-sample settling.
const GAIN_SMOOTH_ALPHA: f32 = 0.05;

/// Minimum configurable voice lane count.
const MIN_VOICE_COUNT: f32 = 1.0;
/// Maximum configurable voice lane count.
const MAX_VOICE_COUNT: f32 = 128.0;
/// Default voice lane count when `input_count` is uninitialized or non-finite.
const DEFAULT_VOICE_COUNT: f32 = 8.0;

#[derive(Debug)]
#[audio_engine_macros::audio_node]
#[node(
    name = "VoiceCombiner",
    doc = "docs/modules/voice_combiner.md",
    cannot_cluster
)]
#[group(name = "voice", count = "self.sanitized_input_count()")]
#[group_ports(audio(Audio, prefix = "in", doc = "Voice Input"))]
#[outputs(out(Audio, required, doc = "Mixed Output Bus"))]
/// Sums multiple audio inputs into a single stereo output bus.
///
/// Inputs may be e.g. parallel polyphonic voice subgraphs. Supports unison
/// detuning spread, stereo width panning, and smooth gain compensation when
/// voice count changes.
pub struct VoiceCombinerNode {
    #[parameter(label = "Input Count", min = 1.0, max = 128.0, default = 8.0, integer)]
    pub input_count: f32,
    #[parameter(label = "Stereo Width", min = 0.0, max = 1.0, default = 0.0)]
    pub stereo_width: f32,
    /// Current smoothed gain compensation value.
    smoothed_gain: f32,
    /// Number of active voices from the last process call (for gain compensation).
    last_voice_count: usize,
    /// Pre-allocated buffer for collecting active voice inputs each process call.
    /// Cleared and reused to avoid per-block heap allocation.
    voice_buffers: Vec<crate::AudioBuffer>,
}

impl Default for VoiceCombinerNode {
    fn default() -> Self {
        Self {
            input_count: DEFAULT_VOICE_COUNT,
            stereo_width: 0.0,
            smoothed_gain: 1.0,
            last_voice_count: 0,
            voice_buffers: Vec::with_capacity(DEFAULT_VOICE_COUNT as usize),
        }
    }
}

/// Computes a per-voice stereo pan position for unison stereo width spreading.
///
/// Distributes `voice_count` voices evenly across `[-width, +width]`.
/// A single voice always stays centered (pan = 0.0).
///
/// Returns a pan value in `[-1.0, 1.0]`.
#[must_use]
pub fn compute_voice_pan(voice_index: usize, voice_count: usize, stereo_width: f32) -> f32 {
    if voice_count <= 1 {
        return 0.0;
    }
    let width = if stereo_width.is_finite() {
        stereo_width.clamp(0.0, 1.0)
    } else {
        0.0
    };
    // Spread voices from -width to +width
    let t = voice_index as f32 / (voice_count - 1) as f32; // 0.0 to 1.0
    (2.0 * t - 1.0) * width
}

/// Computes gain compensation for summing `voice_count` voices.
///
/// Uses `1 / sqrt(n)` scaling, which preserves perceived loudness for
/// uncorrelated signals (equal-power summing). Returns 1.0 for 0 or 1 voices.
fn gain_compensation(voice_count: usize) -> f32 {
    if voice_count <= 1 {
        return 1.0;
    }
    crate::fast_math::ieee754::fast_reciprocal(libm::sqrtf(voice_count as f32))
}

/// Computes a unison detune offset in semitones for a given voice.
///
/// Distributes voices symmetrically around 0 with total spread in cents.
/// `spread` is in cents (100 cents = 1 semitone). Returns the offset in semitones.
///
/// This is a utility for upstream voice allocation — the combiner itself processes
/// already-rendered audio and cannot apply detuning.
#[must_use]
pub fn compute_detune_offset(voice_index: usize, voice_count: usize, spread_cents: f32) -> f32 {
    if voice_count <= 1 {
        return 0.0;
    }
    let spread_semitones = spread_cents / 100.0;
    let t = voice_index as f32 / (voice_count - 1) as f32; // 0.0 to 1.0
    (2.0 * t - 1.0) * spread_semitones * 0.5 // symmetric around 0
}

/// Converts a pan value in `[-1.0, 1.0]` to left and right gain factors
/// using constant-power (equal-power) panning ($L^2 + R^2 \equiv 1.0$).
///
/// Pan = -1.0 → (1.0, 0.0), Pan = 0.0 → (sqrt(2)/2, sqrt(2)/2), Pan = 1.0 → (0.0, 1.0).
#[inline]
fn pan_to_lr_gains(pan: f32) -> (f32, f32) {
    let p = if pan.is_finite() {
        pan.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let angle = (p + 1.0) * core::f32::consts::FRAC_PI_4;
    let left = crate::fast_math::fast_cos(angle);
    let right = crate::fast_math::fast_sin(angle);
    (left, right)
}

impl VoiceCombinerNode {
    /// Returns a bounded, finite input lane count in `1..=128`.
    #[inline]
    #[must_use]
    pub const fn sanitized_input_count(&self) -> usize {
        if self.input_count.is_finite() {
            self.input_count.clamp(MIN_VOICE_COUNT, MAX_VOICE_COUNT) as usize
        } else {
            DEFAULT_VOICE_COUNT as usize
        }
    }

    /// Resets smoothed gain compensation, active voice tracking, and temporary voice buffers.
    pub fn reset_impl(&mut self) {
        self.smoothed_gain = 1.0;
        self.last_voice_count = 0;
        self.voice_buffers.clear();
    }

    /// Handles dynamic voice lane count updates (`UpdateCombinerCount`) and state updates.
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::Custom(custom) = message {
            if let Some(update) = custom.as_any().downcast_ref::<UpdateCombinerCount>() {
                let clamped = update.count.clamp(1, 128);
                self.input_count = clamped as f32;
                if self.voice_buffers.capacity() < clamped {
                    self.voice_buffers
                        .reserve(clamped - self.voice_buffers.capacity());
                }
            } else if let Some(state) = custom.as_any().downcast_ref::<VoiceCombinerState>() {
                self.input_count = if state.input_count.is_finite() {
                    state.input_count.clamp(MIN_VOICE_COUNT, MAX_VOICE_COUNT)
                } else {
                    DEFAULT_VOICE_COUNT
                };
                self.stereo_width = if state.stereo_width.is_finite() {
                    state.stereo_width.clamp(0.0, 1.0)
                } else {
                    0.0
                };
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: VoiceCombinerNodeInputs,
        outputs: &mut VoiceCombinerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        if !self.input_count.is_finite() {
            self.input_count = DEFAULT_VOICE_COUNT;
        }
        self.stereo_width = if self.stereo_width.is_finite() {
            self.stereo_width.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if !self.smoothed_gain.is_finite() {
            self.smoothed_gain = 1.0;
        }
        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, context.channels);
        let channels = context.channels;
        let use_stereo_pan = channels >= 2 && self.stereo_width > 0.001;

        // First pass: count active voices (reuse pre-allocated Vec)
        self.voice_buffers.clear();
        for voice in inputs.voice {
            if let Some(buf) = voice.audio {
                self.voice_buffers.push(buf);
            }
        }
        let active_voices = self.voice_buffers.len();

        if use_stereo_pan && active_voices > 1 {
            // Per-voice stereo panning: mix each voice with its own L/R gain
            let out_raw = out_buffer.as_raw_mut();
            for (voice_idx, buf) in self.voice_buffers.iter().enumerate() {
                let pan = compute_voice_pan(voice_idx, active_voices, self.stereo_width);
                let (l_gain, r_gain) = pan_to_lr_gains(pan);
                let in_raw = buf.as_raw();
                for frame_idx in 0..frames {
                    let in_offset = frame_idx * buf.channels();
                    let out_offset = frame_idx * channels;
                    if in_offset < in_raw.len() && out_offset + 1 < out_raw.len() {
                        let sample_l = if in_raw[in_offset].is_finite() {
                            in_raw[in_offset]
                        } else {
                            0.0
                        };
                        out_raw[out_offset] += sample_l * l_gain;
                        let raw_r = if buf.channels() >= 2 {
                            in_raw[in_offset + 1]
                        } else {
                            sample_l
                        };
                        let sample_r = if raw_r.is_finite() { raw_r } else { 0.0 };
                        out_raw[out_offset + 1] += sample_r * r_gain;
                        for ch in 2..channels.min(buf.channels()) {
                            if out_offset + ch < out_raw.len() && in_offset + ch < in_raw.len() {
                                let s = in_raw[in_offset + ch];
                                if s.is_finite() {
                                    out_raw[out_offset + ch] += s;
                                }
                            }
                        }
                    }
                }
            }
        } else {
            for buf in &self.voice_buffers {
                if let Err(e) = out_buffer.mix_from(buf, 1.0) {
                    crate::logging::error!("VoiceCombiner: mix_from failed: {e:?}");
                }
            }
            for s in out_buffer.as_raw_mut() {
                if !s.is_finite() {
                    *s = 0.0;
                }
            }
        }

        // Return voice buffers to pool
        for buf in self.voice_buffers.drain(..) {
            pool.return_audio_buffer(buf);
        }

        // Apply smoothed gain compensation based on active voice count
        let target_gain = gain_compensation(active_voices);
        self.smoothed_gain = smooth_value(self.smoothed_gain, target_gain, GAIN_SMOOTH_ALPHA);
        self.last_voice_count = active_voices;

        // Apply the smoothed gain compensation whenever > 1 voice is active OR the smoother is
        // still ramping back toward unity (avoiding a step click on 2 -> 1 voice transitions).
        if active_voices > 1 || (self.smoothed_gain - 1.0).abs() > UNITY_GAIN_EPS {
            out_buffer.apply_gain(self.smoothed_gain);
            out_buffer.bake_gain();
        }

        outputs.set_out(out_buffer, pool);
    }
}

const UNITY_GAIN_EPS: f32 = 1e-5;

/// Exponential smoothing: moves `current` toward `target` by `alpha` fraction per step.
fn smooth_value(current: f32, target: f32, alpha: f32) -> f32 {
    current + alpha * (target - current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_voice_combiner_default_state() {
        let node = VoiceCombinerNode::default();
        assert_eq!(node.input_count, 8.0);
        assert!((node.smoothed_gain - 1.0).abs() < f32::EPSILON);
        assert_eq!(node.last_voice_count, 0);
    }

    #[test]
    fn test_voice_combiner_silent_output_with_no_inputs() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = VoiceCombinerNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 2, 0);
        let frames = 64;

        let batch = DataBatch::default();
        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        let out = outputs[0].as_audio().expect("should have audio output");
        assert_eq!(out.frames(), frames);
        assert_eq!(out.channels(), 2);

        // All samples should be zero when no voices are connected
        for &sample in out.as_raw() {
            assert_eq!(
                sample, 0.0,
                "VoiceCombiner with no inputs should output silence"
            );
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_voice_combiner_sums_two_voices() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = VoiceCombinerNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 32;

        // Create two voice buffers each filled with 0.25
        let mut buf1 = pool.get_audio_buffer(frames, 1);
        buf1.as_raw_mut().fill(0.25);
        let mut buf2 = pool.get_audio_buffer(frames, 1);
        buf2.as_raw_mut().fill(0.25);

        // The group input expects a sequence of DataValue::Audio for each voice
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(buf1));
        batch.push(DataValue::Audio(buf2));

        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        let out = outputs[0].as_audio().expect("should have audio output");

        // Raw sum = 0.5, gain comp ≈ 1/sqrt(2); smoothing won't reach target instantly
        // so output should be positive but ≤ 0.5.
        let first_sample = out.as_raw()[0];
        assert!(
            first_sample > 0.0 && first_sample <= 0.5,
            "Two voices should sum with gain compensation, got {first_sample}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_voice_combiner_output_frame_count_matches() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = VoiceCombinerNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(48000.0, 2, 0);
        let frames = 128;

        let batch = DataBatch::default();
        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        let out = outputs[0].as_audio().expect("should have audio output");

        assert_eq!(out.frames(), frames, "Output frames should match requested");
        assert_eq!(out.channels(), 2, "Output channels should match context");
        assert_eq!(
            out.as_raw().len(),
            frames * 2,
            "Raw length = frames * channels"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_update_combiner_count_serialization() {
        let update = UpdateCombinerCount { count: 16 };
        let json = serde_json::to_string(&update).expect("should serialize");
        let decoded: UpdateCombinerCount = serde_json::from_str(&json).expect("should deserialize");
        assert_eq!(decoded.count, 16);
    }

    #[test]
    fn test_gain_compensation_values() {
        // 0 or 1 voice: no compensation
        assert_eq!(gain_compensation(0), 1.0);
        assert_eq!(gain_compensation(1), 1.0);

        // 4 voices: 1/sqrt(4) = 0.5
        let g4 = gain_compensation(4);
        assert!(
            (g4 - 0.5).abs() < 0.05,
            "gain_compensation(4) should be ~0.5, got {g4}"
        );

        // More voices = lower gain
        assert!(gain_compensation(8) < gain_compensation(4));
        assert!(gain_compensation(16) < gain_compensation(8));
    }

    #[test]
    fn test_stereo_width_pan_positions() {
        // Single voice: always centered
        assert_eq!(compute_voice_pan(0, 1, 1.0), 0.0);

        // Two voices, full width: should be at -1 and +1
        let pan0 = compute_voice_pan(0, 2, 1.0);
        let pan1 = compute_voice_pan(1, 2, 1.0);
        assert!(
            (pan0 - (-1.0)).abs() < f32::EPSILON,
            "First voice pan={pan0}"
        );
        assert!((pan1 - 1.0).abs() < f32::EPSILON, "Second voice pan={pan1}");

        // Two voices, half width
        let pan0 = compute_voice_pan(0, 2, 0.5);
        let pan1 = compute_voice_pan(1, 2, 0.5);
        assert!(
            (pan0 - (-0.5)).abs() < f32::EPSILON,
            "Half width first voice pan={pan0}"
        );
        assert!(
            (pan1 - 0.5).abs() < f32::EPSILON,
            "Half width second voice pan={pan1}"
        );

        // Three voices, full width: -1, 0, +1
        assert!((compute_voice_pan(0, 3, 1.0) - (-1.0)).abs() < f32::EPSILON);
        assert!((compute_voice_pan(1, 3, 1.0) - 0.0).abs() < f32::EPSILON);
        assert!((compute_voice_pan(2, 3, 1.0) - 1.0).abs() < f32::EPSILON);

        // Zero width: all centered
        assert_eq!(compute_voice_pan(0, 4, 0.0), 0.0);
        assert_eq!(compute_voice_pan(3, 4, 0.0), 0.0);
    }

    #[test]
    fn test_detune_offset_calculations() {
        // Single voice: no detune
        assert_eq!(compute_detune_offset(0, 1, 50.0), 0.0);

        // Two voices, 100 cents spread → -0.5 and +0.5 semitones
        let d0 = compute_detune_offset(0, 2, 100.0);
        let d1 = compute_detune_offset(1, 2, 100.0);
        assert!(
            (d0 - (-0.5)).abs() < 0.01,
            "First voice detune should be -0.5 semitones, got {d0}"
        );
        assert!(
            (d1 - 0.5).abs() < 0.01,
            "Second voice detune should be +0.5 semitones, got {d1}"
        );

        // Zero spread: no detune
        assert_eq!(compute_detune_offset(0, 4, 0.0), 0.0);
        assert_eq!(compute_detune_offset(3, 4, 0.0), 0.0);

        // Symmetric: middle voice of odd count is at 0
        let d_mid = compute_detune_offset(2, 5, 200.0);
        assert!(
            d_mid.abs() < 0.01,
            "Middle voice should have ~0 detune, got {d_mid}"
        );
    }

    #[test]
    fn test_smooth_gain_converges() {
        let mut current = 1.0;
        let target = 0.5;

        // Run smoothing for many iterations — should converge
        for _ in 0..200 {
            current = smooth_value(current, target, GAIN_SMOOTH_ALPHA);
        }
        assert!(
            (current - target).abs() < 0.001,
            "Smoothed gain should converge to target, got {current}"
        );
    }

    #[test]
    fn test_voice_combiner_nan_handling() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = VoiceCombinerNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 8;

        // Create a voice with NaN values
        let mut buf = pool.get_audio_buffer(frames, 1);
        buf.as_raw_mut().fill(f32::NAN);

        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(buf));

        // Should not panic
        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        let out = outputs[0].as_audio().expect("should have audio output");
        assert_eq!(
            out.frames(),
            frames,
            "Output should have correct frame count even with NaN input"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_voice_combiner_gain_compensation_with_four_voices() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        // Pre-settle the smoothed gain
        let mut node = VoiceCombinerNode {
            smoothed_gain: gain_compensation(4),
            last_voice_count: 4,
            ..Default::default()
        };

        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 32;

        // Four voices each at 1.0 amplitude
        let mut batch = DataBatch::default();
        for _ in 0..4 {
            let mut buf = pool.get_audio_buffer(frames, 1);
            buf.as_raw_mut().fill(1.0);
            batch.push(DataValue::Audio(buf));
        }

        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        let out = outputs[0].as_audio().expect("should have audio output");

        // Raw sum = 4.0, gain_compensation(4) ≈ 0.5
        // With smoothing already near target, output ≈ 4.0 * 0.5 = 2.0
        let first_sample = out.as_raw()[0];
        assert!(
            (first_sample - 2.0).abs() < 0.2,
            "4 voices at 1.0 with gain comp should be ~2.0, got {first_sample}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_voice_combiner_single_voice_no_compensation() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = VoiceCombinerNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 32;

        let mut buf = pool.get_audio_buffer(frames, 1);
        buf.as_raw_mut().fill(0.7);

        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(buf));

        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        let out = outputs[0].as_audio().expect("should have audio output");

        // Single voice: no gain compensation applied
        for &sample in out.as_raw() {
            assert!(
                (sample - 0.7).abs() < 0.01,
                "Single voice should pass through ~unchanged, got {sample}"
            );
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_pan_to_lr_gains_center() {
        let (l, r) = pan_to_lr_gains(0.0);
        let expected = core::f32::consts::FRAC_1_SQRT_2; // ~0.70710678
        assert!(
            (l - expected).abs() < 1e-3,
            "Center pan: left should be ~0.7071, got {l}"
        );
        assert!(
            (r - expected).abs() < 1e-3,
            "Center pan: right should be ~0.7071, got {r}"
        );
        let power = l * l + r * r;
        assert!(
            (power - 1.0).abs() < 1e-3,
            "Constant-power panning law must satisfy L^2 + R^2 == 1.0, got power: {power}"
        );
    }

    #[test]
    fn test_pan_to_lr_gains_hard_left() {
        let (l, r) = pan_to_lr_gains(-1.0);
        assert!(
            (l - 1.0).abs() < 1e-3,
            "Hard left: left should be 1.0, got {l}"
        );
        assert!(r.abs() < 1e-3, "Hard left: right should be 0.0, got {r}");
        let power = l * l + r * r;
        assert!(
            (power - 1.0).abs() < 1e-3,
            "Power at hard left should be 1.0, got {power}"
        );
    }

    #[test]
    fn test_pan_to_lr_gains_hard_right() {
        let (l, r) = pan_to_lr_gains(1.0);
        assert!(l.abs() < 1e-3, "Hard right: left should be 0.0, got {l}");
        assert!(
            (r - 1.0).abs() < 1e-3,
            "Hard right: right should be 1.0, got {r}"
        );
        let power = l * l + r * r;
        assert!(
            (power - 1.0).abs() < 1e-3,
            "Power at hard right should be 1.0, got {power}"
        );
    }

    #[test]
    fn test_stereo_width_panning_with_process() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        // Full stereo spread, pre-settle gain compensation for 2 voices
        let mut node = VoiceCombinerNode {
            stereo_width: 1.0,
            smoothed_gain: gain_compensation(2),
            last_voice_count: 2,
            ..Default::default()
        };

        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 2, 0); // Stereo output
        let frames = 16;

        // Voice 0 at 0.5, Voice 1 at 0.5
        let mut batch = DataBatch::default();
        for _ in 0..2 {
            let mut buf = pool.get_audio_buffer(frames, 1); // Mono input voices
            buf.as_raw_mut().fill(0.5);
            batch.push(DataValue::Audio(buf));
        }

        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        let out = outputs[0].as_audio().expect("should have audio output");
        let out_raw = out.as_raw();

        // Full width: voice 0 hard-left, voice 1 hard-right, with gain compensation.
        let l = out_raw[0];
        let r = out_raw[1];

        // Each voice contributes 0.5 to one channel; after gain comp (~0.707) ≈ 0.354.
        assert!(
            l > 0.0 && l < 0.6,
            "Left channel with stereo width should be moderate, got {l}"
        );
        assert!(
            r > 0.0 && r < 0.6,
            "Right channel with stereo width should be moderate, got {r}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_voice_combiner_reset_clears_state() {
        const TEST_SAMPLE_RATE: f32 = 44_100.0;
        const TEST_CHANNELS: usize = 2;
        const TEST_FRAMES: usize = 16;
        const TEST_VOICE_COUNT: usize = 4;
        const TEST_VOICE_SAMPLE: f32 = 0.5;
        const DEFAULT_GAIN: f32 = 1.0;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = VoiceCombinerNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(TEST_SAMPLE_RATE, TEST_CHANNELS, 0);

        let mut batch = DataBatch::default();
        for _ in 0..TEST_VOICE_COUNT {
            let mut buf = pool.get_audio_buffer(TEST_FRAMES, 1);
            buf.as_raw_mut().fill(TEST_VOICE_SAMPLE);
            batch.push(DataValue::Audio(buf));
        }

        let outputs = node.process_buffer(batch, TEST_FRAMES, &mut pool, &context);
        assert_eq!(outputs.len(), 1);
        assert_eq!(node.last_voice_count, TEST_VOICE_COUNT);
        assert!(node.smoothed_gain < DEFAULT_GAIN);

        node.reset();

        assert!((node.smoothed_gain - DEFAULT_GAIN).abs() < f32::EPSILON);
        assert_eq!(node.last_voice_count, 0);
        assert!(node.voice_buffers.is_empty());

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_voice_combiner_survives_non_finite_input_count_and_width() {
        let mut node = VoiceCombinerNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(48_000.0, 2, 0);
        for name in ["input_count", "stereo_width"] {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                node.set_parameter(name, DataValue::Control(bad));
                let mut out = node.process_buffer(DataBatch::default(), 16, &mut pool, &context);
                if let Some(buf) = out.take_audio(0, &mut pool) {
                    assert!(buf.as_raw().iter().all(|s| s.is_finite()));
                    pool.return_audio_buffer(buf);
                }
                pool.return_data_batch(out);
            }
        }
    }
}
