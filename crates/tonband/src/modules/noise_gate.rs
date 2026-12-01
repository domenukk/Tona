use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

use crate::graph::{AudioBufferExt, AudioBufferPool, DataValue, ProcessContext};
/// State for the Noise Gate module.
///
/// This struct holds the parameters for the noise gate, which can be serialized and persisted.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseGateState {
    /// Threshold in dB below which the gate closes.
    pub threshold: f32,
    /// Hysteresis in dB to prevent chattering.
    pub hysteresis: f32,
    /// Attack time in milliseconds.
    pub attack: f32,
    /// Release time in milliseconds.
    pub release: f32,
}
impl Default for NoiseGateState {
    fn default() -> Self {
        Self {
            threshold: -60.0,
            hysteresis: 3.0,
            attack: 2.0,
            release: 100.0,
        }
    }
}
use audio_engine_macros::audio_node;

/// A hysteresis-based Noise Gate node.
///
/// The noise gate silences background noise when the signal falls below a certain threshold.
/// It uses hysteresis to prevent rapid opening and closing ("chattering") when the signal
/// is near the threshold.
#[derive(Debug)]
#[audio_node]
#[node(name = "NoiseGate", doc = "docs/modules/noise_gate.md", manual_state)]
#[inputs(
    r#in(Audio, required, doc = "Audio Input"),
    sidechain(Audio, doc = "Sidechain Key Input"),
    threshold(Control, default = -60.0, min = -96.0, max = 0.0, unit = "dB", doc = "Threshold (dB)"),
    hysteresis(Control, default = 3.0, min = 0.0, max = 24.0, unit = "dB", doc = "Hysteresis (dB)"),
    attack(Control, default = 2.0, min = 0.1, max = 500.0, unit = "ms", doc = "Attack (ms)"),
    release(Control, default = 100.0, min = 10.0, max = 2000.0, unit = "ms", doc = "Release (ms)")
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
pub struct NoiseGateNode {
    pub threshold: f32,
    pub hysteresis: f32,
    pub attack: f32,
    pub release: f32,
    pub envelope_follower: Vec<crate::dsp::envelope_follower::LiteEnvelopeFollower>,
    pub gate_state: Vec<bool>,
    pub gain_state: Vec<crate::dsp::envelope_follower::LiteEnvelopeFollower>,
}

impl Default for NoiseGateNode {
    fn default() -> Self {
        Self {
            threshold: -60.0,
            hysteresis: 3.0,
            attack: 2.0,
            release: 100.0,
            envelope_follower: Vec::new(),
            gate_state: Vec::new(),
            gain_state: Vec::new(),
        }
    }
}

impl NoiseGateNode {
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

    /// Resets all internal DSP state (envelope followers, gate states)
    /// without changing parameter values.
    pub fn activate_impl(&mut self, _sr: f64, _frames: usize) {
        let max_channels = 8;
        if self.envelope_follower.len() < max_channels {
            self.envelope_follower.resize(
                max_channels,
                crate::dsp::envelope_follower::LiteEnvelopeFollower::default(),
            );
            self.gate_state.resize(max_channels, false);
            self.gain_state.resize(
                max_channels,
                crate::dsp::envelope_follower::LiteEnvelopeFollower::default(),
            );
        }
        for ef in &mut self.envelope_follower {
            ef.reset();
        }
        self.gate_state.fill(false);
        for ef in &mut self.gain_state {
            ef.reset();
        }
    }

    pub fn reset_impl(&mut self) {
        for ef in &mut self.envelope_follower {
            ef.reset();
        }
        self.gate_state.fill(false);
        for ef in &mut self.gain_state {
            ef.reset();
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: NoiseGateNodeInputs,
        outputs: &mut NoiseGateNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);
        self.threshold = inputs.threshold.base();
        self.hysteresis = inputs.hysteresis.base();
        self.attack = inputs.attack.base();
        self.release = inputs.release.base();

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);

        let mut key_in = inputs.sidechain;
        if let Some(ref mut kb) = key_in {
            kb.bake_gain();
        }

        if self.envelope_follower.len() < channels {
            self.envelope_follower.resize(
                channels,
                crate::dsp::envelope_follower::LiteEnvelopeFollower::default(),
            );
            self.gate_state.resize(channels, false);
            self.gain_state.resize(
                channels,
                crate::dsp::envelope_follower::LiteEnvelopeFollower::default(),
            );
        }

        let threshold_v = crate::fast_math::db_to_linear(self.threshold);
        let hys_ratio = crate::fast_math::db_to_linear(self.hysteresis);
        let off_threshold = threshold_v / hys_ratio;
        let attack_coeff =
            1.0 - crate::fast_math::fast_exp(-1.0 / (self.attack * sample_rate * 0.001));
        let release_coeff =
            1.0 - crate::fast_math::fast_exp(-1.0 / (self.release * sample_rate * 0.001));

        for ch in 0..channels {
            self.envelope_follower[ch].set_params(1.0, release_coeff);
            self.gain_state[ch].set_params(attack_coeff, release_coeff);
        }

        let raw = audio_in.as_raw_mut();
        for i in 0..frames {
            for ch in 0..channels {
                let idx = i * channels + ch;
                let sample = raw[idx];
                let key_sample = if let Some(key_buf) = key_in.as_ref() {
                    let key_channels = key_buf.channels();
                    let key_idx = i * key_channels + (ch % key_channels);
                    key_buf
                        .as_raw()
                        .get(key_idx)
                        .copied()
                        .unwrap_or(sample)
                        .abs()
                } else {
                    sample.abs()
                };

                // Peak follower on sidechain or main input
                let current_envelope = self.envelope_follower[ch].process(key_sample);

                // Gate logic
                if current_envelope > threshold_v {
                    self.gate_state[ch] = true;
                } else if current_envelope < off_threshold {
                    self.gate_state[ch] = false;
                }

                // Gain smoothing
                let target_gain = if self.gate_state[ch] { 1.0 } else { 0.0 };
                let current_gain = self.gain_state[ch].process(target_gain);

                raw[idx] *= current_gain;
            }
        }
        if let Some(key_buf) = key_in {
            pool.return_audio_buffer(key_buf);
        }
        outputs.set_out(audio_in, pool);
    }
}

crate::impl_node_state!(NoiseGateState, "Noise Gate", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                "threshold" => self.threshold = v,
                "hysteresis" => self.hysteresis = v,
                "attack" => self.attack = v,
                "release" => self.release = v,
                _ => {}
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "threshold" => Some(DataValue::Control(self.threshold)),
            "hysteresis" => Some(DataValue::Control(self.hysteresis)),
            "attack" => Some(DataValue::Control(self.attack)),
            "release" => Some(DataValue::Control(self.release)),
            _ => None,
        }
    }
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GraphNode, data_model::NodeState};

    #[test]
    fn test_noise_gate_default_values() {
        let node = NoiseGateNode::default();
        assert_eq!(node.threshold, -60.0);
        assert_eq!(node.hysteresis, 3.0);
        assert_eq!(node.attack, 2.0);
        assert_eq!(node.release, 100.0);
        assert_eq!(node.envelope_follower.len(), 0);
        assert_eq!(node.gate_state.len(), 0);
        assert_eq!(node.gain_state.len(), 0);
    }

    #[test]
    fn test_noise_gate_reset_clears_state() {
        let mut node = NoiseGateNode::default();
        // Simulate initialization with non-zero state
        let mut ef = crate::dsp::envelope_follower::LiteEnvelopeFollower::default();
        ef.set_params(1.0, 0.5);
        assert!(ef.process(0.8) > 0.0);
        node.envelope_follower.push(ef);
        node.gate_state.push(true);
        let mut gs = crate::dsp::envelope_follower::LiteEnvelopeFollower::default();
        gs.set_params(1.0, 0.5);
        assert!(gs.process(1.0) > 0.0);
        node.gain_state.push(gs);

        node.reset_impl();

        // Pre-allocated channel capacity/length must be preserved so the next
        // RT process() call does not re-allocate, while all state is zeroed.
        assert_eq!(node.envelope_follower.len(), 1);
        assert_eq!(node.gate_state, vec![false]);
        assert_eq!(node.gain_state.len(), 1);
        assert_eq!(node.envelope_follower[0].process(0.0), 0.0);
        assert_eq!(node.gain_state[0].process(0.0), 0.0);
    }

    #[test]
    fn test_noise_gate_latency_is_zero() {
        let node = NoiseGateNode::default();
        assert_eq!(node.latency_samples_impl(), 0);
    }

    #[test]
    fn test_noise_gate_state_parameter_roundtrip() {
        use crate::graph::DataValue;
        let mut state = NoiseGateState::default();

        state.set_parameter("threshold", DataValue::Control(-30.0));
        state.set_parameter("hysteresis", DataValue::Control(6.0));
        state.set_parameter("attack", DataValue::Control(5.0));
        state.set_parameter("release", DataValue::Control(200.0));

        assert_eq!(state.threshold, -30.0);
        assert_eq!(state.hysteresis, 6.0);
        assert_eq!(state.attack, 5.0);
        assert_eq!(state.release, 200.0);

        assert_eq!(
            state
                .get_parameter("threshold")
                .and_then(|v| v.as_control()),
            Some(-30.0)
        );
        assert_eq!(
            state
                .get_parameter("hysteresis")
                .and_then(|v| v.as_control()),
            Some(6.0)
        );
        assert!(state.get_parameter("nonexistent").is_none());
    }

    #[test]
    fn test_noise_gate_gates_quiet_signal() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = NoiseGateNode {
            threshold: -20.0, // -20 dB threshold
            hysteresis: 3.0,
            attack: 0.1,
            release: 10.0,
            ..Default::default()
        };
        let mut pool = crate::buffer_pool::AudioBufferPool::new();
        let ctx = crate::ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..Default::default()
        };

        // First, process a loud signal to open the gate
        let frames = 256;
        let mut loud_buf = pool.get_audio_buffer(frames, 1);
        loud_buf.as_raw_mut().fill(0.5); // well above -20 dB
        let mut batch_loud = crate::graph::DataBatch::default();
        batch_loud.push(crate::graph::DataValue::Audio(loud_buf));
        let out_loud = node.process_buffer(batch_loud, frames, &mut pool, &ctx);
        let loud_rms: f32 = {
            let raw = out_loud[0].as_audio().unwrap().as_raw();
            (raw.iter().map(|s| s * s).sum::<f32>() / raw.len() as f32).sqrt()
        };
        // Loud signal should pass through (gate open)
        assert!(
            loud_rms > 0.1,
            "Loud signal should pass through the gate, got rms={loud_rms}"
        );

        // Now process a very quiet signal — should be gated after release
        for _ in 0..20 {
            let mut quiet_buf = pool.get_audio_buffer(frames, 1);
            quiet_buf.as_raw_mut().fill(0.001); // way below -20 dB
            let mut batch_q = crate::graph::DataBatch::default();
            batch_q.push(crate::graph::DataValue::Audio(quiet_buf));
            let out_q = node.process_buffer(batch_q, frames, &mut pool, &ctx);
            let _out_q = out_q; // let the gate close
        }

        let mut quiet_buf2 = pool.get_audio_buffer(frames, 1);
        quiet_buf2.as_raw_mut().fill(0.001);
        let mut batch_quiet = crate::graph::DataBatch::default();
        batch_quiet.push(crate::graph::DataValue::Audio(quiet_buf2));
        let out_quiet = node.process_buffer(batch_quiet, frames, &mut pool, &ctx);
        let quiet_rms: f32 = {
            let raw = out_quiet[0].as_audio().unwrap().as_raw();
            (raw.iter().map(|s| s * s).sum::<f32>() / raw.len() as f32).sqrt()
        };

        assert!(
            quiet_rms < loud_rms * 0.1,
            "Gated quiet signal should be much quieter than loud: quiet_rms={quiet_rms}, loud_rms={loud_rms}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_noise_gate_sidechain_key_input() {
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let mut node = NoiseGateNode {
            threshold: -10.0,
            hysteresis: 3.0,
            attack: 0.1,
            release: 10.0,
            ..Default::default()
        };

        let frames = 64;
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            channels: 1,
            ..Default::default()
        };

        let mut inputs = NoiseGateNodeInputs {
            r#in: None,
            sidechain: None,
            threshold: crate::graph::Param::constant(-60.0),
            hysteresis: crate::graph::Param::constant(3.0),
            attack: crate::graph::Param::constant(2.0),
            release: crate::graph::Param::constant(100.0),
            _marker: std::marker::PhantomData,
        };
        let mut audio_in = pool.get_audio_buffer(frames, 1);
        audio_in.as_raw_mut().fill(0.001); // quiet audio in
        inputs.r#in = Some(audio_in);

        let mut sidechain_in = pool.get_audio_buffer(frames, 1);
        sidechain_in.as_raw_mut().fill(0.8); // loud key input > -10dB
        inputs.sidechain = Some(sidechain_in);

        let mut output_batch = crate::graph::DataBatch::default();
        let mut writer = NoiseGateNodeOutputsWriter {
            batch: &mut output_batch,
            port_0_idx: 0,
        };
        node.process(inputs, &mut writer, frames, &mut pool, &ctx);

        let out = output_batch
            .get(0)
            .and_then(DataValue::as_audio)
            .expect("Output buffer should be produced");
        let raw = out.as_raw();
        // Since sidechain is loud, gate should open and allow audio_in through
        let sum: f32 = raw.iter().map(|s| s.abs()).sum();
        assert!(
            sum > 0.0,
            "Sidechain key should open gate to let signal pass"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
