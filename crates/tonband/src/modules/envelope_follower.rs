use alloc::vec::Vec;

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::graph::{AudioBufferPool, DataValue, ProcessContext};

/// Audio node that follows the amplitude of an input signal to generate a control envelope.
#[audio_node]
#[node(
    name = "EnvelopeFollower",
    doc = "docs/modules/envelope_follower.md",
    manual_state
)]
#[inputs(
    r#in(Audio, required, doc = "Input signal to follow."),
    attack(
        Control,
        default = 0.01,
        min = 0.0005,
        max = 0.5,
        unit = "s",
        doc = "Attack time (s)"
    ),
    release(
        Control,
        default = 0.1,
        min = 0.005,
        max = 2.0,
        unit = "s",
        doc = "Release time (s)"
    )
)]
#[outputs(out(Audio, required, doc = "Envelope signal (0.0 - 1.0)."))]
#[derive(Debug)]
pub struct EnvelopeFollowerNode {
    /// Attack time.
    pub attack: f32,
    /// Release time.
    pub release: f32,
    /// Envelope follower DSP primitive.
    pub follower: crate::dsp::envelope_follower::LiteEnvelopeFollower,
    /// Sample rate of the audio context.
    pub sample_rate: f32,
}

impl Default for EnvelopeFollowerNode {
    fn default() -> Self {
        Self {
            attack: 0.01,
            release: 0.1,
            follower: crate::dsp::envelope_follower::LiteEnvelopeFollower::default(),
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
        }
    }
}

impl EnvelopeFollowerNode {
    /// Drops the tracked envelope level so a transport reset starts from silence.
    pub const fn reset_impl(&mut self) {
        self.follower.reset();
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            "attack" => Some(crate::graph::DataValue::Control(self.attack)),
            "release" => Some(crate::graph::DataValue::Control(self.release)),
            _ => None,
        }
    }
    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                "attack" => self.attack = v,
                "release" => self.release = v,
                _ => {}
            }
        }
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

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    pub(crate) fn process(
        &mut self,
        inputs: EnvelopeFollowerNodeInputs,
        outputs: &mut EnvelopeFollowerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);
        let channels = context.channels;
        self.attack = inputs.attack.base();
        self.release = inputs.release.base();

        let attack_coeff =
            1.0 - crate::fast_math::fast_exp(-1.0 / (self.attack * self.sample_rate).max(0.001));
        let release_coeff =
            1.0 - crate::fast_math::fast_exp(-1.0 / (self.release * self.sample_rate).max(0.001));

        self.follower.set_params(attack_coeff, release_coeff);

        let mut out_buf = pool.get_audio_buffer(frames, channels);
        if let Some(mut in_buf) = inputs.r#in {
            in_buf.bake_gain();
            let in_channels = in_buf.channels().max(1);
            let raw = in_buf.as_raw();
            let out_raw = out_buf.as_raw_mut();

            for i in 0..frames {
                let mut input_abs = 0.0f32;
                for ch in 0..in_channels {
                    if let Some(&s) = raw.get(i * in_channels + ch) {
                        input_abs = input_abs.max(s.abs());
                    }
                }

                let out_level = self.follower.process(input_abs);
                for ch in 0..channels {
                    if let Some(s) = out_raw.get_mut(i * channels + ch) {
                        *s = out_level;
                    }
                }
            }
            pool.return_audio_buffer(in_buf);
        } else {
            let out_raw = out_buf.as_raw_mut();
            for i in 0..frames {
                let out_level = self.follower.process(0.0);
                for ch in 0..channels {
                    if let Some(s) = out_raw.get_mut(i * channels + ch) {
                        *s = out_level;
                    }
                }
            }
        }
        outputs.set_out(out_buf, pool);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
/// Serialized state for the Envelope Follower.
pub struct EnvelopeFollowerState {
    /// The `attack`.
    pub attack: f32,
    /// The `release`.
    pub release: f32,
}

impl Default for EnvelopeFollowerState {
    fn default() -> Self {
        Self {
            attack: 0.01,
            release: 0.1,
        }
    }
}

crate::impl_node_state!(EnvelopeFollowerState, "Envelope Follower", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "Attack" | "attack" => Some(0),
            "Release" | "release" => Some(1),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            0 => self.attack = value,
            1 => self.release = value,
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            0 => Some(self.attack),
            1 => Some(self.release),
            _ => None,
        }
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                "Attack" | "attack" => self.attack = v,
                "Release" | "release" => self.release = v,
                _ => {}
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "Attack" | "attack" => Some(DataValue::Control(self.attack)),
            "Release" | "release" => Some(DataValue::Control(self.release)),
            _ => None,
        }
    }
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

    const SAMPLE_RATE: f64 = 44100.0;
    const FRAMES: usize = 256;

    #[test]
    fn test_envelope_follower_tracks_loud_input() {
        // A loud sine wave input should produce an output near its peak amplitude.
        let mut node = EnvelopeFollowerNode {
            attack: 0.001, // 1ms attack — very fast tracking
            release: 0.01,
            ..EnvelopeFollowerNode::default()
        };
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Process several blocks to let the follower settle
        for _ in 0..20 {
            let mut in_buf = pool.get_audio_buffer(FRAMES, 1);
            let raw = in_buf.as_raw_mut();
            for (i, sample) in raw.iter_mut().enumerate().take(FRAMES) {
                let t = i as f32 / SAMPLE_RATE as f32;
                *sample = (core::f32::consts::TAU * 440.0 * t).sin() * 0.8;
            }
            let batch = DataBatch::new(alloc::vec![DataValue::Audio(in_buf)]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        // After convergence, the follower output should be near the peak amplitude (0.8)
        let mut in_buf = pool.get_audio_buffer(FRAMES, 1);
        let raw = in_buf.as_raw_mut();
        for (i, sample) in raw.iter_mut().enumerate().take(FRAMES) {
            let t = i as f32 / SAMPLE_RATE as f32;
            *sample = (core::f32::consts::TAU * 440.0 * t).sin() * 0.8;
        }
        let batch = DataBatch::new(alloc::vec![DataValue::Audio(in_buf)]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let last = out_buf.as_raw()[FRAMES - 1];
        // The envelope follower should track near the peak.
        // With fast attack, it should be within 0.4-1.0 of peak.
        assert!(
            last > 0.3,
            "Envelope follower should track loud input, got {last}"
        );
    }

    #[test]
    fn test_envelope_follower_silence_produces_near_zero() {
        let mut node = EnvelopeFollowerNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Feed silence for several blocks
        for _ in 0..10 {
            let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
            let batch = DataBatch::new(alloc::vec![DataValue::Audio(in_buf)]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
        let batch = DataBatch::new(alloc::vec![DataValue::Audio(in_buf)]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let max_abs = out_buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            max_abs < 0.01,
            "Silence input should produce near-zero output, max_abs={max_abs}"
        );
    }

    #[test]
    fn test_envelope_follower_output_decreases_after_signal_stops() {
        // Feed loud signal, then silence — the output should decrease.
        let mut node = EnvelopeFollowerNode {
            attack: 0.001,
            release: 0.01, // 10ms release
            ..EnvelopeFollowerNode::default()
        };
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Feed loud signal
        for _ in 0..10 {
            let mut in_buf = pool.get_audio_buffer(FRAMES, 1);
            in_buf.as_raw_mut().fill(0.9);
            let batch = DataBatch::new(alloc::vec![DataValue::Audio(in_buf)]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }
        let level_during_signal = node.follower.current_level();

        // Feed silence
        for _ in 0..20 {
            let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
            let batch = DataBatch::new(alloc::vec![DataValue::Audio(in_buf)]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }
        let level_after_silence = node.follower.current_level();

        assert!(
            level_after_silence < level_during_signal * 0.1,
            "Level should drop after silence: during={level_during_signal}, after={level_after_silence}"
        );
    }

    /// Processes one mono block filled with `level` and returns the envelope output.
    fn process_constant_block(
        node: &mut EnvelopeFollowerNode,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
        level: f32,
    ) -> Vec<f32> {
        let mut in_buf = pool.get_audio_buffer(FRAMES, 1);
        in_buf.as_raw_mut().fill(level);
        let batch = DataBatch::new(alloc::vec![DataValue::Audio(in_buf)]);
        let out = node.process_buffer(batch, FRAMES, pool, ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };
        out_buf.as_raw().to_vec()
    }

    #[test]
    fn test_envelope_follower_reset_matches_fresh_instance() {
        const LOUD_LEVEL: f32 = 0.9;
        const SILENCE_LEVEL: f32 = 0.0;
        const WARMUP_BLOCKS: usize = 8;
        const TOLERANCE: f32 = 1e-6;

        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let mut used = EnvelopeFollowerNode::default();
        for _ in 0..WARMUP_BLOCKS {
            let _warmup = process_constant_block(&mut used, &mut pool, &ctx, LOUD_LEVEL);
        }
        assert!(used.follower.current_level() > 0.0);
        used.reset();
        assert_eq!(used.follower.current_level(), 0.0);
        let after_reset = process_constant_block(&mut used, &mut pool, &ctx, SILENCE_LEVEL);

        let mut fresh = EnvelopeFollowerNode::default();
        let expected = process_constant_block(&mut fresh, &mut pool, &ctx, SILENCE_LEVEL);

        for (i, (got, want)) in after_reset.iter().zip(&expected).enumerate() {
            assert!(
                (got - want).abs() <= TOLERANCE,
                "frame {i}: reset output {got} != fresh output {want}"
            );
        }
    }

    #[test]
    fn test_envelope_follower_parameter_get_set() {
        let mut node = EnvelopeFollowerNode::default();

        node.set_parameter_impl("attack", DataValue::Control(0.05));
        assert_eq!(node.attack, 0.05);

        node.set_parameter_impl("release", DataValue::Control(0.2));
        assert_eq!(node.release, 0.2);

        let attack_val = node.get_parameter_impl("attack");
        match attack_val {
            Some(DataValue::Control(v)) => {
                assert!((v - 0.05).abs() < 1e-6, "Expected attack=0.05, got {v}");
            }
            other => panic!("Expected Some(Control(0.05)), got {other:?}"),
        }

        assert!(node.get_parameter_impl("nonexistent").is_none());
    }

    #[test]
    fn test_envelope_follower_state_parameter_roundtrip() {
        use crate::data_model::NodeState;
        let mut state = EnvelopeFollowerState::default();

        state.set_parameter("attack", DataValue::Control(0.02));
        match state.get_parameter("attack") {
            Some(DataValue::Control(v)) => {
                assert!((v - 0.02).abs() < 1e-6, "Expected attack=0.02, got {v}");
            }
            other => panic!("Expected Some(Control(0.02)), got {other:?}"),
        }
        // Also accepts capitalized form
        match state.get_parameter("Attack") {
            Some(DataValue::Control(v)) => {
                assert!((v - 0.02).abs() < 1e-6, "Expected Attack=0.02, got {v}");
            }
            other => panic!("Expected Some(Control(0.02)), got {other:?}"),
        }

        state.set_parameter("Release", DataValue::Control(0.5));
        match state.get_parameter("release") {
            Some(DataValue::Control(v)) => {
                assert!((v - 0.5).abs() < 1e-6, "Expected release=0.5, got {v}");
            }
            other => panic!("Expected Some(Control(0.5)), got {other:?}"),
        }

        assert!(state.get_parameter("nonexistent").is_none());
    }
}
