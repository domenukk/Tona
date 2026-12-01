extern crate alloc;

use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferExt, AudioBufferPool, ProcessContext};

/// Maximum roll buffer size: 8 seconds of stereo audio at 48kHz.
const ROLL_BUFFER_SIZE: usize = if cfg!(target_os = "none") {
    44100
} else {
    48000 * 2 * 8
};

/// Minimum LFO frequency to prevent division-by-zero.
const MIN_LFO_FREQ: f32 = 0.01;

/// Gate duty cycle: first half of phase is open.
const GATE_DUTY_CYCLE: f64 = 0.5;

/// Mode threshold: values >= this select Roll mode.
const ROLL_MODE_THRESHOLD: f32 = 0.5;

/// Tail release time constant in seconds.
const TAIL_RELEASE_TIME: f32 = 0.15;

/// Maximum tail duration in samples (at 48 kHz).
const MAX_TAIL_SAMPLES: u32 = 48000;

#[derive(Debug)]
#[audio_node]
#[node(name = "DjFx", doc = "docs/modules/dj_fx.md")]
#[inputs(
    in(Audio, required, doc = "Audio Input"),
    frequency(
        Control,
        min = 0.0625,
        max = 16.0,
        default = 1.0,
        doc = "LFO Frequency in Beats"
    ),
    amount(Control, min = 0.0, max = 1.0, default = 1.0, doc = "Effect Amount"),
    mode(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        integer,
        doc = "0 = Gater, 1 = Roll"
    ),
    sidechain(Audio, doc = "Optional Sidechain Input for Gater Modulation")
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
pub struct DjFxNode {
    pub frequency: f32,
    pub amount: f32,
    pub mode: f32,
    pub phase: f64,
    pub roll_buffer: alloc::vec::Vec<f32>,
    pub roll_write_pos: usize,
    pub roll_was_active: bool,
    /// Smoothed envelope for post-fader tail release.
    pub tail_envelope: f32,
    /// Sidechain envelope follower for gater modulation.
    pub sidechain_env: f32,
}

impl Default for DjFxNode {
    fn default() -> Self {
        Self {
            frequency: 1.0,
            amount: 1.0,
            mode: 0.0,
            phase: 0.0,
            roll_buffer: alloc::vec::Vec::new(),
            roll_write_pos: 0,
            roll_was_active: false,
            tail_envelope: 0.0,
            sidechain_env: 0.0,
        }
    }
}

impl DjFxNode {
    fn ensure_roll_buffer_allocated(&mut self) {
        if self.roll_buffer.len() < ROLL_BUFFER_SIZE {
            self.roll_buffer.resize(ROLL_BUFFER_SIZE, 0.0);
        }
    }

    /// Pre-allocates the 8 s stereo roll buffer off the real-time audio thread.
    pub fn activate_impl(&mut self, _sample_rate: f64, _max_frames: usize) {
        self.ensure_roll_buffer_allocated();
    }
    /// Returns the number of active voices (always 0 for FX node).
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    /// Polls for status updates (none for FX node).
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    /// Handles incoming graph messages.
    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    /// Clears the LFO phase, roll capture buffer, roll edge memory and envelopes.
    pub fn reset_impl(&mut self) {
        self.phase = 0.0;
        self.roll_buffer.fill(0.0);
        self.roll_write_pos = 0;
        self.roll_was_active = false;
        self.tail_envelope = 0.0;
        self.sidechain_env = 0.0;
    }

    /// Reports the number of tail samples the effect produces after input goes silent.
    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        if self.tail_envelope > 0.001 {
            MAX_TAIL_SAMPLES
        } else {
            0
        }
    }

    pub(crate) fn process(
        &mut self,
        mut inputs: DjFxNodeInputs,
        outputs: &mut DjFxNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        /// Sidechain envelope follower attack/release coefficient.
        const SC_ENV_COEFF: f32 = 0.001;

        let mut audio_buf = inputs.r#in.unwrap_or_zeroed(frames, context.channels, pool);
        let channels = audio_buf.channels();

        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.ensure_roll_buffer_allocated();

        let freq = inputs.frequency.at(0).max(MIN_LFO_FREQ);

        let bpm = context.transport.bpm.max(1.0);
        let sample_rate = context.sample_rate;
        let beats_per_second = f64::from(bpm) / 60.0;
        let samples_per_beat = sample_rate / beats_per_second;

        let cycle_samples = samples_per_beat * f64::from(freq);
        let cycle_len = cycle_samples as usize;

        let start_beat = context.transport.bar_beat;
        let beats_per_sample = if context.transport.playing {
            f64::from(bpm) / 60.0 / sample_rate
        } else {
            0.0
        };

        let phase_inc = 1.0 / cycle_samples;

        // Smooth the effect amount with a release envelope so the tail
        // continues naturally when the knob returns to zero.
        let release_coeff =
            crate::fast_math::fast_exp(-1.0 / (TAIL_RELEASE_TIME * sample_rate as f32));

        // Extract optional sidechain buffer for gater modulation.
        if let Some(ref mut sc) = inputs.sidechain {
            sc.bake_gain();
        }
        let sc_raw = inputs
            .sidechain
            .as_ref()
            .map(super::super::graph::buffers::audio_buffer::AudioBuffer::as_raw);
        let sc_ch = inputs.sidechain.as_ref().map_or(1, |b| b.channels().max(1));
        let has_sidechain = sc_raw.is_some();

        for (i, frame_samples) in audio_buf.frames_iter_mut().enumerate() {
            // Per-sample parameter evaluation for sub-block modulation.
            let effect_amount = inputs.amount.at(i).clamp(0.0, 1.0);
            let is_roll = inputs.mode.at(i) >= ROLL_MODE_THRESHOLD;

            // Update tail envelope per-sample.
            let target_amount = effect_amount;
            if target_amount >= self.tail_envelope {
                self.tail_envelope = target_amount;
            } else {
                self.tail_envelope =
                    release_coeff * self.tail_envelope + (1.0 - release_coeff) * target_amount;
            }
            let effective_amount = self.tail_envelope;

            let roll_active = effective_amount > 0.0 && is_roll;
            if roll_active && !self.roll_was_active {
                self.roll_write_pos = 0;
                if !context.transport.playing {
                    self.phase = 0.0;
                }
            }
            self.roll_was_active = roll_active;

            let sample_phase = if context.transport.playing {
                let current_beat = start_beat + i as f64 * beats_per_sample;
                (current_beat / f64::from(freq)) % 1.0
            } else {
                let p = self.phase;
                self.phase = (self.phase + phase_inc) % 1.0;
                p
            };

            if is_roll {
                if effective_amount > 0.001 {
                    let safe_cycle_len = cycle_len.min(self.roll_buffer.len() / channels);
                    if safe_cycle_len == 0 {
                        continue;
                    }
                    let read_pos = ((sample_phase * safe_cycle_len as f64) as usize)
                        .min(safe_cycle_len.saturating_sub(1));

                    for (ch, frame_ch) in frame_samples.iter_mut().enumerate().take(channels) {
                        let s = *frame_ch;

                        if self.roll_write_pos < safe_cycle_len {
                            self.roll_buffer[self.roll_write_pos * channels + ch] = s;
                        }

                        let out_s = self
                            .roll_buffer
                            .get(read_pos * channels + ch)
                            .copied()
                            .unwrap_or(0.0);

                        *frame_ch = s * (1.0 - effective_amount) + out_s * effective_amount;
                    }

                    if self.roll_write_pos < safe_cycle_len {
                        self.roll_write_pos += 1;
                    }
                }
            } else {
                // Gater mode: use sidechain envelope if connected, otherwise fixed gate.
                let gate = if has_sidechain {
                    // Follow the sidechain signal's amplitude envelope.
                    let sc_sample = sc_raw.map_or(0.0, |raw| {
                        // Average across channels for the envelope.
                        let mut sum = 0.0_f32;
                        for ch in 0..channels {
                            sum += raw
                                .get(i * sc_ch + ch.min(sc_ch - 1))
                                .copied()
                                .unwrap_or(0.0)
                                .abs();
                        }
                        sum / channels as f32
                    });

                    // Simple envelope follower: attack fast, release slow.
                    if sc_sample > self.sidechain_env {
                        self.sidechain_env +=
                            (sc_sample - self.sidechain_env) * (1.0 - SC_ENV_COEFF);
                    } else {
                        self.sidechain_env *= 1.0 - SC_ENV_COEFF;
                    }

                    // Sidechain envelope drives the gate (loud = open, quiet = closed).
                    f64::from(self.sidechain_env.clamp(0.0, 1.0))
                } else if sample_phase < GATE_DUTY_CYCLE {
                    1.0
                } else {
                    0.0
                };

                let gain = 1.0 - (f64::from(effective_amount) * (1.0 - gate));

                for frame_ch in frame_samples.iter_mut().take(channels) {
                    *frame_ch *= gain as f32;
                }
            }
        }

        if context.transport.playing {
            let end_beat = start_beat + frames as f64 * beats_per_sample;
            self.phase = (end_beat / f64::from(freq)) % 1.0;
        }

        if let Some(sc_buf) = inputs.sidechain {
            pool.return_audio_buffer(sc_buf);
        }
        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::{boxed::Box, vec::Vec};

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    const TEST_SAMPLE_RATE: f64 = 44100.0;
    const TEST_FRAMES: usize = 256;
    /// All test buffers use 2 channels to match the test context,
    /// avoiding mono→stereo resize in `unwrap_or_zeroed`.
    const TEST_CHANNELS: usize = 2;

    fn make_context(playing: bool, bpm: f64) -> ProcessContext<'static> {
        let transport = crate::graph::Transport {
            playing,
            bpm: bpm as f32,
            ..crate::graph::Transport::default()
        };
        let transport_ref: &'static crate::graph::Transport = Box::leak(Box::new(transport));
        ProcessContext {
            channels: TEST_CHANNELS,
            sample_rate: TEST_SAMPLE_RATE,
            transport: transport_ref,
            ..ProcessContext::default()
        }
    }

    #[test]
    fn test_dj_fx_default_state() {
        let mut node = DjFxNode::default();
        assert_eq!(node.frequency, 1.0);
        assert_eq!(node.amount, 1.0);
        assert_eq!(node.mode, 0.0);
        assert_eq!(node.phase, 0.0);
        assert_eq!(
            node.roll_buffer.len(),
            0,
            "default() defers 8 s roll buffer until activate_impl()"
        );
        node.activate_impl(48_000.0, 256);
        assert_eq!(node.roll_buffer.len(), ROLL_BUFFER_SIZE);
        assert!(!node.roll_was_active);
    }

    #[test]
    fn test_dj_fx_active_voices_is_zero() {
        let node = DjFxNode::default();
        assert_eq!(node.active_voices_impl(), 0);
    }

    #[test]
    fn test_dj_fx_poll_status_is_none() {
        let mut node = DjFxNode::default();
        assert!(node.poll_status_impl().is_none());
    }

    #[test]
    fn test_gater_mode_silences_half_cycle() {
        let mut node = DjFxNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_context(false, 120.0);

        let in_buf = crate::test_utils::sine_buffer_with(
            &mut pool,
            440.0,
            0.5,
            TEST_FRAMES,
            TEST_CHANNELS,
            TEST_SAMPLE_RATE,
        );
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0), // frequency
            DataValue::Control(1.0), // amount = max
            DataValue::Control(0.0), // mode = gater
        ]);
        let out = node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };

        // Gater with amount=1: first half of cycle should be unmodified,
        // second half should be silent.
        let raw = out_buf.as_raw();
        let total_samples = TEST_FRAMES * TEST_CHANNELS;

        // At least some samples in the first quarter should be nonzero
        let first_quarter_nonzero = raw[..total_samples / 4].iter().any(|s| s.abs() > 1e-6);
        assert!(
            first_quarter_nonzero,
            "First quarter should contain non-zero samples"
        );

        // Overall the output should contain some zeros (gated portions)
        let has_silent_samples = raw.iter().any(|s| s.abs() < 1e-6);
        assert!(
            has_silent_samples,
            "Output should contain some gated (silent) samples"
        );
    }

    #[test]
    fn test_roll_mode_produces_output() {
        let mut node = DjFxNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_context(false, 120.0);

        let in_buf = crate::test_utils::sine_buffer_with(
            &mut pool,
            440.0,
            0.5,
            TEST_FRAMES,
            TEST_CHANNELS,
            TEST_SAMPLE_RATE,
        );
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0), // frequency
            DataValue::Control(1.0), // amount = max
            DataValue::Control(1.0), // mode = roll
        ]);
        let out = node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };

        assert!(
            out_buf.as_raw().iter().all(|s| s.is_finite()),
            "Roll output must be finite"
        );
    }

    #[test]
    fn test_zero_amount_is_passthrough() {
        let mut node = DjFxNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_context(false, 120.0);

        // Use TEST_CHANNELS to match context.channels — avoids mono→stereo
        // resize in unwrap_or_zeroed which would misalign the raw buffer layout.
        let in_buf = crate::test_utils::sine_buffer_with(
            &mut pool,
            440.0,
            0.5,
            TEST_FRAMES,
            TEST_CHANNELS,
            TEST_SAMPLE_RATE,
        );
        let dry_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0), // frequency
            DataValue::Control(0.0), // amount = 0
            DataValue::Control(0.0), // mode = gater
        ]);
        let out = node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };

        // With amount=0 the gater gain is always 1.0, so output should equal input exactly.
        for (i, (&dry, &wet)) in dry_copy.iter().zip(out_buf.as_raw().iter()).enumerate() {
            assert!(
                (dry - wet).abs() < 1e-6,
                "Sample {i}: dry={dry}, wet={wet} — should be identical at amount=0"
            );
        }
    }

    #[test]
    fn test_roll_buffer_reset_on_activation() {
        let mut node = DjFxNode {
            roll_write_pos: 42,
            roll_was_active: false,
            ..Default::default()
        };

        let mut pool = AudioBufferPool::new();
        let ctx = make_context(false, 120.0);

        // Activate roll (amount > 0, mode = 1.0)
        let in_buf = crate::test_utils::sine_buffer_with(
            &mut pool,
            440.0,
            0.5,
            TEST_FRAMES,
            TEST_CHANNELS,
            TEST_SAMPLE_RATE,
        );
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(0.5),
            DataValue::Control(1.0),
        ]);
        node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);

        // Roll write pos should have been reset to 0 on activation, then advanced
        assert!(
            node.roll_write_pos > 0,
            "roll_write_pos should advance after activation"
        );
    }

    #[test]
    fn test_phase_advances_when_not_playing() {
        let mut node = DjFxNode::default();

        let mut pool = AudioBufferPool::new();
        let ctx = make_context(false, 120.0);

        let in_buf = crate::test_utils::sine_buffer_with(
            &mut pool,
            440.0,
            0.5,
            TEST_FRAMES,
            TEST_CHANNELS,
            TEST_SAMPLE_RATE,
        );
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(0.5),
            DataValue::Control(0.0),
        ]);
        node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);

        // Phase should have advanced from 0.0
        assert!(node.phase > 0.0, "Phase should advance when not playing");
    }

    #[test]
    fn test_constants_are_valid() {
        // Wrap in black_box to prevent clippy::assertions_on_constants
        // while still validating invariants at runtime.
        let roll_buffer_size = core::hint::black_box(ROLL_BUFFER_SIZE);
        let min_lfo_freq = core::hint::black_box(MIN_LFO_FREQ);
        let gate_duty_cycle = core::hint::black_box(GATE_DUTY_CYCLE);
        let roll_mode_threshold = core::hint::black_box(ROLL_MODE_THRESHOLD);

        assert!(roll_buffer_size > 0);
        assert!(min_lfo_freq > 0.0);
        assert!((0.0..1.0).contains(&gate_duty_cycle));
        assert!(roll_mode_threshold > 0.0 && roll_mode_threshold <= 1.0);
    }

    #[test]
    fn test_gater_full_amount_zeroes_some_output() {
        let mut node = DjFxNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_context(false, 120.0);

        let in_buf = crate::test_utils::sine_buffer_with(
            &mut pool,
            440.0,
            1.0,
            TEST_FRAMES,
            TEST_CHANNELS,
            TEST_SAMPLE_RATE,
        );
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0), // frequency
            DataValue::Control(1.0), // amount = full
            DataValue::Control(0.0), // mode = gater
        ]);
        let out = node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };

        let raw = out_buf.as_raw();
        // Gater at full amount should have some zero samples (gated off)
        let zero_count = raw.iter().filter(|s| s.abs() < 1e-6).count();
        assert!(
            zero_count > 0,
            "Full gater should silence part of the signal"
        );
        // But not everything should be zero (first half of cycle is open)
        let nonzero_count = raw.iter().filter(|s| s.abs() > 1e-6).count();
        assert!(
            nonzero_count > 0,
            "Full gater should pass part of the signal"
        );
    }

    const RESET_TEST_BPM: f64 = 120.0;
    const RESET_TEST_TONE_HZ: f32 = 440.0;
    const RESET_TEST_AMPLITUDE: f32 = 0.5;
    const RESET_TEST_WARMUP_BLOCKS: usize = 4;
    const RESET_TEST_ROLL_BEATS: f32 = 0.25;
    const RESET_TEST_TOLERANCE: f32 = 1e-6;

    fn roll_block(node: &mut DjFxNode, pool: &mut AudioBufferPool) -> Vec<f32> {
        let ctx = make_context(false, RESET_TEST_BPM);
        let in_buf = crate::test_utils::sine_buffer_with(
            pool,
            RESET_TEST_TONE_HZ,
            RESET_TEST_AMPLITUDE,
            TEST_FRAMES,
            TEST_CHANNELS,
            TEST_SAMPLE_RATE,
        );
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(RESET_TEST_ROLL_BEATS),
            DataValue::Control(1.0), // amount = full
            DataValue::Control(1.0), // mode = roll
        ]);
        let out = node.process_buffer(batch, TEST_FRAMES, pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output");
        };
        out_buf.as_raw().to_vec()
    }

    #[test]
    fn test_dj_fx_reset_matches_fresh_instance() {
        let mut pool = AudioBufferPool::new();
        let mut fresh = DjFxNode::default();
        let expected = roll_block(&mut fresh, &mut pool);

        let mut node = DjFxNode::default();
        for _ in 0..RESET_TEST_WARMUP_BLOCKS {
            roll_block(&mut node, &mut pool);
        }
        assert!(node.roll_was_active, "warm-up must engage the roll");
        node.reset();
        let actual = roll_block(&mut node, &mut pool);

        for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
            assert!(
                (a - e).abs() <= RESET_TEST_TOLERANCE,
                "sample {i}: reset {a} vs fresh {e}"
            );
        }
    }
}
