use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    dsp::key_detection::MusicalKey,
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

const MAX_WINDOW_MS: f32 = 100.0;

#[audio_node]
#[node(name = "PitchShifter", doc = "docs/modules/pitch_shifter.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio In"),
    pitch(Control, default = 0.0, min = -24.0, max = 24.0, label = "Pitch", unit = "st", doc = "Pitch (st)"),
    key_shift(Control, default = 0.0, min = -12.0, max = 12.0, label = "Key Shift", unit = "st", doc = "Key-aware pitch offset in semitones (added to Pitch)"),
    window_size(Control, default = 50.0, min = 10.0, max = 100.0, label = "Window Size", unit = "ms", doc = "Window Size"),
    mix(Control, default = 1.0, min = 0.0, max = 1.0, label = "Mix", doc = "Mix"),
    formant_preserve(Control, default = 0.0, min = 0.0, max = 1.0, label = "Formant Preserve", doc = "Formant Preserve")
)]
#[outputs(out(Audio, required, doc = "Audio Out"))]
#[derive(Debug)]
pub struct PitchShifterNode {
    /// The `formant_preserve`.
    pub formant_preserve: f32,
    /// The `pitch`.
    pub pitch: f32,
    /// Key-aware pitch offset in semitones (added to `pitch`).
    pub key_shift: f32,
    /// The `window_size`.
    pub window_size: f32,
    /// The `mix`.
    pub mix: f32,
    /// Cached sample rate in Hz for latency calculation.
    pub sample_rate: f32,

    delay_buffer: Vec<f32>,
    write_pos: usize,
    phase: f32,
    formant_filter_state: Vec<f32>,
    smoothed_mix: f32,
    smoother_initialized: bool,
}

impl Default for PitchShifterNode {
    fn default() -> Self {
        Self::new()
    }
}

impl PitchShifterNode {
    /// `new()` function.
    #[must_use]
    pub fn new() -> Self {
        // Need to allocate enough delay for max window size at 192kHz stereo
        // 192000 * 2 * 0.1 = 38400 samples
        let max_samples = 40000;
        Self {
            pitch: 0.0,
            key_shift: 0.0,
            window_size: 50.0,
            mix: 1.0,
            formant_preserve: 0.0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            delay_buffer: vec![0.0; max_samples],
            write_pos: 0,
            phase: 0.0,
            formant_filter_state: vec![0.0; 2],
            smoothed_mix: 1.0,
            smoother_initialized: false,
        }
    }

    /// Pre-allocates the interleaved TD-PSOLA delay buffer and per-channel formant state for
    /// `sample_rate` so steady-state `process()` performs zero heap allocations.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        #[cfg(not(target_os = "none"))]
        const PREALLOC_CHANNELS: usize = crate::buffer_pool::MAX_CHANNELS;
        #[cfg(target_os = "none")]
        const PREALLOC_CHANNELS: usize = 2;

        if crate::fast_math::f64_is_finite_bits(sample_rate)
            && crate::fast_math::f64_is_pos_bits(sample_rate)
        {
            self.sample_rate = crate::fast_math::sample_rate_f32(sample_rate);
        }
        let per_ch_frames =
            (libm::ceilf(self.sample_rate * 2.0 * MAX_WINDOW_MS / 1000.0) as usize).max(64);
        let required_len = per_ch_frames.saturating_mul(PREALLOC_CHANNELS);
        if self.delay_buffer.len() < required_len {
            self.delay_buffer.resize(required_len, 0.0);
        }
        if self.formant_filter_state.len() < PREALLOC_CHANNELS {
            self.formant_filter_state.resize(PREALLOC_CHANNELS, 0.0);
        }
        self.reset_impl();
    }

    fn read_delay(&self, delay_samples: f32, channels: usize, c: usize) -> f32 {
        let frames = self.delay_buffer.len() / channels;
        let read_pos = self.write_pos as f32 - delay_samples;
        let mut read_idx = read_pos.fast_floor() as isize;
        let frac = read_pos - read_idx as f32;
        while read_idx < 0 {
            read_idx += frames as isize;
        }
        let read_idx = read_idx as usize;

        let s0 = self.delay_buffer[(read_idx % frames) * channels + c];
        let s1 = self.delay_buffer[((read_idx + 1) % frames) * channels + c];
        s0 + frac * (s1 - s0)
    }

    fn advance_phase(&mut self, pitch_semitones: f32, window_samples: f32) {
        let ratio = crate::fast_math::semitone_ratio(pitch_semitones);
        let phase_inc = (1.0 - ratio) / window_samples;
        self.phase += phase_inc;

        // Wrap the phase into the [0.0, 1.0) range using no_std fast_floor.
        self.phase = self.phase - self.phase.fast_floor();
    }

    pub(crate) fn process(
        &mut self,
        inputs: PitchShifterNodeInputs,
        outputs: &mut PitchShifterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = ctx.channels.max(1);
        let ctx_sr = crate::fast_math::positive_f64_to_f32(ctx.sample_rate);
        if ctx_sr > 0.0 {
            self.sample_rate = ctx_sr;
        }
        self.pitch = inputs.pitch.base();
        self.key_shift = inputs.key_shift.base();
        self.window_size = inputs.window_size.base();
        self.mix = inputs.mix.base();
        let formant_preserve = inputs.formant_preserve.base() > 0.5;

        let mut audio_in = if let Some(mut b) = inputs.r#in {
            b.bake_gain();
            b
        } else {
            let out_buf = pool.get_audio_buffer_zeroed(frames, channels);
            outputs.set_out(out_buf, pool);
            return;
        };

        audio_in.ensure_size(frames, channels);

        let in_raw = audio_in.as_raw();
        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let out_raw = out_buf.as_raw_mut();

        #[cfg(feature = "std")]
        let in_rt = crate::safety::is_in_real_time_context();
        #[cfg(not(feature = "std"))]
        let in_rt = false;

        let required_len = (self.sample_rate * 2.0 * MAX_WINDOW_MS / 1000.0) as usize * channels;
        if self.delay_buffer.len() < required_len && !in_rt {
            self.delay_buffer.resize(required_len, 0.0);
        }
        let delay_buffer_len = self.delay_buffer.len();

        if self.formant_filter_state.len() < channels && !in_rt {
            self.formant_filter_state.resize(channels, 0.0);
        }
        if delay_buffer_len < channels * 2 || self.formant_filter_state.len() < channels {
            pool.return_audio_buffer(audio_in);
            outputs.set_out(out_buf, pool);
            return;
        }

        // Combine manual pitch control with key-aware offset
        let combined_pitch = (self.pitch + self.key_shift).clamp(-24.0, 24.0);
        let shift = combined_pitch.clamp(-12.0, 12.0);
        let alpha = if shift > 0.0 {
            (shift / 24.0).clamp(0.0, 0.8)
        } else {
            (shift / 24.0).clamp(-0.8, 0.0)
        };

        let target_mix = self.mix.clamp(0.0, 1.0);
        if !self.smoother_initialized {
            self.smoothed_mix = target_mix;
            self.smoother_initialized = true;
        }
        let smooth_alpha = 0.025_f32;

        let dry_latency_samples = self.latency_samples_impl() as f32;

        for i in 0..frames {
            self.smoothed_mix += smooth_alpha * (target_mix - self.smoothed_mix);
            let pitch_semitones = combined_pitch;
            let window_ms = self.window_size.clamp(5.0, MAX_WINDOW_MS);
            let mix = self.smoothed_mix;

            let window_samples = (window_ms * 0.001 * self.sample_rate).max(128.0);
            self.advance_phase(pitch_semitones, window_samples);

            let phase_1 = self.phase;
            let phase_2 = (self.phase + 0.5) % 1.0;

            let delay_samples_1 = phase_1 * window_samples;
            let delay_samples_2 = phase_2 * window_samples;

            let cos_val = crate::fast_math::trig::fast_cos(phase_1 * core::f32::consts::TAU);
            let window_1 = 0.5 * (1.0 - cos_val);
            let window_2 = f32::midpoint(1.0, cos_val);

            for c in 0..channels {
                let sample_idx = i * channels + c;
                let current_sample = in_raw[sample_idx];

                self.delay_buffer[self.write_pos * channels + c] = current_sample;

                let delayed_dry = self.read_delay(dry_latency_samples, channels, c);
                let out_1 = self.read_delay(delay_samples_1, channels, c);
                let out_2 = self.read_delay(delay_samples_2, channels, c);

                let mut shifted_sample = out_1 * window_1 + out_2 * window_2;

                if formant_preserve {
                    if alpha > 0.0 {
                        self.formant_filter_state[c] =
                            shifted_sample * (1.0 - alpha) + self.formant_filter_state[c] * alpha;
                        shifted_sample = self.formant_filter_state[c];
                    } else if alpha < 0.0 {
                        let hp_alpha = -alpha;
                        let lp_out = shifted_sample * (1.0 - hp_alpha)
                            + self.formant_filter_state[c] * hp_alpha;
                        self.formant_filter_state[c] = lp_out;
                        shifted_sample -= lp_out;
                    }
                }

                out_raw[sample_idx] = delayed_dry * (1.0 - mix) + shifted_sample * mix;
            }

            self.write_pos = (self.write_pos + 1) % (delay_buffer_len / channels);
        }

        pool.return_audio_buffer(audio_in);
        outputs.set_out(out_buf, pool);
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    /// Clears the grain delay line, write cursor, window phase and formant filter memory.
    pub fn reset_impl(&mut self) {
        self.delay_buffer.fill(0.0);
        self.write_pos = 0;
        self.phase = 0.0;
        self.formant_filter_state.fill(0.0);
        self.smoother_initialized = false;
    }

    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        let sr = self.sample_rate.max(1000.0);
        let window_samples = (self.window_size.clamp(5.0, MAX_WINDOW_MS) * 0.001 * sr)
            .clamp(128.0, sr * 2.0 * MAX_WINDOW_MS * 0.001);
        (window_samples * 0.5) as u32
    }
}

/// Computes the semitone pitch shift needed to transpose audio from
/// `source_key` to `target_key`.
///
/// This function is intended to be used to set the `key_shift` input
/// on a `PitchShifterNode` after running key detection on the source
/// audio and deciding on a target key for harmonic mixing.
///
/// # Example
///
/// ```
/// use tonband::{dsp::key_detection::MusicalKey, modules::pitch_shifter::compute_key_shift};
///
/// let shift = compute_key_shift(MusicalKey::CMajor, MusicalKey::DMajor);
/// assert_eq!(shift, 2.0); // +2 semitones from C to D
/// ```
#[must_use]
pub const fn compute_key_shift(source_key: MusicalKey, target_key: MusicalKey) -> f32 {
    source_key.semitone_distance_to(target_key) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pitch_shifter_default() {
        let node = PitchShifterNode::default();
        assert_eq!(node.pitch, 0.0);
        assert_eq!(node.key_shift, 0.0);
        assert_eq!(node.window_size, 50.0);
        assert_eq!(node.mix, 1.0);
        assert_eq!(node.formant_preserve, 0.0);
    }

    #[test]
    fn test_pitch_shifter_new_equals_default() {
        let a = PitchShifterNode::new();
        let b = PitchShifterNode::default();
        assert_eq!(a.pitch, b.pitch);
        assert_eq!(a.key_shift, b.key_shift);
        assert_eq!(a.window_size, b.window_size);
        assert_eq!(a.mix, b.mix);
    }

    #[test]
    fn test_compute_key_shift_same_key() {
        assert_eq!(
            compute_key_shift(MusicalKey::CMajor, MusicalKey::CMajor),
            0.0
        );
        assert_eq!(
            compute_key_shift(MusicalKey::AMinor, MusicalKey::AMinor),
            0.0
        );
    }

    #[test]
    fn test_compute_key_shift_known_values() {
        // C to D = +2 semitones
        assert_eq!(
            compute_key_shift(MusicalKey::CMajor, MusicalKey::DMajor),
            2.0
        );
        // C to F = +5 semitones
        assert_eq!(
            compute_key_shift(MusicalKey::CMajor, MusicalKey::FMajor),
            5.0
        );
        // C to B = -1 semitone (shortest path)
        assert_eq!(
            compute_key_shift(MusicalKey::CMajor, MusicalKey::BMajor),
            -1.0
        );
        // A minor to C minor = +3 semitones
        assert_eq!(
            compute_key_shift(MusicalKey::AMinor, MusicalKey::CMinor),
            3.0
        );
    }

    #[test]
    fn test_compute_key_shift_range() {
        for src in MusicalKey::ALL {
            for tgt in MusicalKey::ALL {
                let shift = compute_key_shift(src, tgt);
                assert!(
                    (-6.0..=6.0).contains(&shift),
                    "Shift from {src:?} to {tgt:?} should be in [-6, 6], got {shift}"
                );
            }
        }
    }

    #[test]
    fn test_compute_key_shift_symmetry() {
        // distance(A, B) == -distance(B, A)
        for src in MusicalKey::ALL {
            for tgt in MusicalKey::ALL {
                let fwd = compute_key_shift(src, tgt);
                let rev = compute_key_shift(tgt, src);
                // Edge case: distance 6 and -6 are both valid for tritone
                if fwd.abs() == 6.0 {
                    assert_eq!(rev.abs(), 6.0);
                } else {
                    assert_eq!(
                        fwd, -rev,
                        "Shift {src:?}->{tgt:?} ({fwd}) should negate {tgt:?}->{src:?} ({rev})"
                    );
                }
            }
        }
    }

    const RESET_TEST_SAMPLE_RATE: f32 = 48_000.0;
    const RESET_TEST_CHANNELS: usize = 2;
    const RESET_TEST_FRAMES: usize = 512;
    const RESET_TEST_WARMUP_BLOCKS: usize = 4;
    const RESET_TEST_TONE_HZ: f32 = 220.0;
    const RESET_TEST_PITCH_ST: f32 = 7.0;
    const RESET_TEST_WINDOW_MS: f32 = 50.0;
    const RESET_TEST_FORMANT_ON: f32 = 1.0;
    const RESET_TEST_TOLERANCE: f32 = 1e-6;

    fn shifter_block(node: &mut PitchShifterNode, pool: &mut AudioBufferPool) -> Vec<f32> {
        use crate::graph::{DataBatch, DataValue, GraphNode};

        let ctx = ProcessContext::new(RESET_TEST_SAMPLE_RATE, RESET_TEST_CHANNELS, 0);
        let mut in_buf = pool.get_audio_buffer_zeroed(RESET_TEST_FRAMES, RESET_TEST_CHANNELS);
        let (frames, _) = in_buf.as_raw_mut().as_chunks_mut::<RESET_TEST_CHANNELS>();
        for (i, frame) in frames.iter_mut().enumerate() {
            let t = i as f32 / RESET_TEST_SAMPLE_RATE;
            frame.fill((core::f32::consts::TAU * RESET_TEST_TONE_HZ * t).sin());
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(RESET_TEST_PITCH_ST),
            DataValue::Control(0.0), // key_shift
            DataValue::Control(RESET_TEST_WINDOW_MS),
            DataValue::Control(1.0), // mix = fully wet
            DataValue::Control(RESET_TEST_FORMANT_ON),
        ]);
        let out = node.process_buffer(batch, RESET_TEST_FRAMES, pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };
        out_buf.as_raw().to_vec()
    }

    #[test]
    fn test_pitch_shifter_reset_matches_fresh_instance() {
        use crate::graph::GraphNode;

        let mut pool = AudioBufferPool::new();
        let mut fresh = PitchShifterNode::new();
        let expected = shifter_block(&mut fresh, &mut pool);

        let mut node = PitchShifterNode::new();
        for _ in 0..RESET_TEST_WARMUP_BLOCKS {
            shifter_block(&mut node, &mut pool);
        }
        assert!(node.write_pos > 0, "warm-up must advance the write cursor");
        node.reset();
        let actual = shifter_block(&mut node, &mut pool);

        assert_eq!(actual.len(), expected.len());
        for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
            assert!(
                (a - e).abs() <= RESET_TEST_TOLERANCE,
                "sample {i}: reset {a} vs fresh {e}"
            );
        }
    }
}
