use core::f32::consts::TAU;

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    dsp::drums::{DrumHitDriftFactors, compute_drum_hit_drift},
    fast_math::{FastMathExt, ext::MissingFloatExt},
    graph::{GraphParameterSmoother, ProcessContext},
};

const DRIFT_LANE_KICK: u32 = 0x4B49_434B;
const IDLE_ENV_RESET_EPS: f32 = 1.0e-3;
const KICK_REFERENCE_SAMPLE_RATE: f32 = 44_100.0;
const KICK_CLICK_FILTER_POLE_44K1: f32 = 0.75;

/// Smooth cubic saturation for analog drum circuit drive.
#[inline]
#[must_use]
fn drum_saturate(x: f32, drive: f32) -> f32 {
    let d = 1.0 + drive.max(0.0) * 3.0;
    let x_driven = (x * d).clamp(-1.5, 1.5);
    let x_clamped = x_driven.clamp(-1.0, 1.0);
    1.5 * (x_clamped - (x_clamped * x_clamped * x_clamped) * 0.333_333_34)
}

/// Dedicated discrete analog kick drum circuit synthesizer.
///
/// Models a bridged T-network sine resonator with nonlinear saturation,
/// exponential pitch dive, transient beater click, and optional hit-to-hit `analog_drift`.
#[derive(Debug)]
#[audio_node]
#[node(name = "KickSynth", doc = "docs/modules/kick_synth.md", source)]
#[inputs(
    trigger(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Trigger pulse (rising edge triggers hit)"
    ),
    tune(
        Audio,
        Control,
        default = 48.0,
        min = 20.0,
        max = 300.0,
        unit = "Hz",
        doc = "Fundamental pitch frequency (Hz)"
    ),
    decay(
        Audio,
        Control,
        default = 0.35,
        min = 0.02,
        max = 3.0,
        unit = "s",
        doc = "Amplitude decay time constant (s)"
    ),
    pitch_depth(
        Audio,
        Control,
        default = 110.0,
        min = 0.0,
        max = 500.0,
        unit = "Hz",
        doc = "Initial pitch dive excursion (Hz)"
    ),
    pitch_decay(
        Audio,
        Control,
        default = 0.045,
        min = 0.005,
        max = 0.5,
        unit = "s",
        doc = "Pitch dive decay time (s)"
    ),
    click(
        Audio,
        Control,
        default = 0.4,
        min = 0.0,
        max = 1.0,
        doc = "Beater click transient level"
    ),
    drive(
        Audio,
        Control,
        default = 0.25,
        min = 0.0,
        max = 2.0,
        doc = "Resonator overdrive saturation"
    ),
    analog_drift(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Hit-to-hit analog component drift amount"
    )
)]
#[outputs(out(Audio, required, doc = "Analog Kick Output"))]
pub struct KickSynthNode {
    pub tune_smoother: GraphParameterSmoother,
    pub decay_smoother: GraphParameterSmoother,
    pub smoothers_initialized: bool,
    pub phase: f32,
    pub amp_env: f32,
    pub pitch_env: f32,
    pub click_env: f32,
    pub amp_attack_deficit: f32,
    pub pitch_attack_deficit: f32,
    pub click_filter: f32,
    pub prev_trigger: f32,
    pub hit_counter: u32,
    pub hit_drift: DrumHitDriftFactors,
    pub sample_rate: f32,
}

impl Default for KickSynthNode {
    fn default() -> Self {
        Self {
            trigger: 0.0,
            tune: 48.0,
            decay: 0.35,
            pitch_depth: 110.0,
            pitch_decay: 0.045,
            click: 0.4,
            drive: 0.25,
            analog_drift: 0.0,
            tune_smoother: GraphParameterSmoother::new(48.0),
            decay_smoother: GraphParameterSmoother::new(0.35),
            smoothers_initialized: false,
            phase: 0.0,
            amp_env: 0.0,
            pitch_env: 0.0,
            click_env: 0.0,
            amp_attack_deficit: 0.0,
            pitch_attack_deficit: 0.0,
            click_filter: 0.0,
            prev_trigger: 0.0,
            hit_counter: 0,
            hit_drift: DrumHitDriftFactors::UNITY,
            sample_rate: 44100.0,
        }
    }
}

impl KickSynthNode {
    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        if let crate::events::MidiEvent::NoteOn { velocity, .. } = event.event
            && velocity > 0.0
        {
            self.trigger_hit(velocity);
        }
    }

    pub fn trigger_hit(&mut self, velocity: f32) {
        let vel = velocity.clamp(0.01, 1.0);
        self.hit_drift =
            compute_drum_hit_drift(DRIFT_LANE_KICK, &mut self.hit_counter, self.analog_drift);
        if self.amp_env < IDLE_ENV_RESET_EPS {
            self.phase = 0.0;
            self.amp_attack_deficit = 0.0;
            self.pitch_attack_deficit = 0.0;
            if self.analog_drift <= 0.0 {
                self.click_filter = 0.0;
            }
        } else {
            let prev_amp = self.amp_env - self.amp_attack_deficit;
            let prev_pitch = self.pitch_env - self.pitch_attack_deficit;
            self.amp_attack_deficit = vel - prev_amp;
            self.pitch_attack_deficit = 1.0 - prev_pitch;
        }
        self.amp_env = vel;
        self.pitch_env = 1.0;
        self.click_env = vel;
    }

    pub const fn reset_impl(&mut self) {
        self.tune_smoother.reset(self.tune);
        self.decay_smoother.reset(self.decay);
        self.smoothers_initialized = false;
        self.phase = 0.0;
        self.amp_env = 0.0;
        self.pitch_env = 0.0;
        self.click_env = 0.0;
        self.amp_attack_deficit = 0.0;
        self.pitch_attack_deficit = 0.0;
        self.click_filter = 0.0;
        self.prev_trigger = 0.0;
        self.hit_counter = 0;
        self.hit_drift = DrumHitDriftFactors::UNITY;
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.tune_smoother.set_sample_rate(self.sample_rate);
        self.decay_smoother.set_sample_rate(self.sample_rate);
    }

    #[inline]
    fn step_kick_sample(
        &mut self,
        i: usize,
        inputs: &KickSynthNodeInputs,
        inv_sr: f32,
        (p_depth, p_decay_s, click_level, drive_level): (f32, f32, f32, f32),
        (click_decay_coeff, retrigger_attack_coeff, click_filter_alpha): (f32, f32, f32),
    ) -> f32 {
        let trig_val = inputs.trigger.at(i);
        if trig_val >= 0.5 && self.prev_trigger < 0.5 {
            if !inputs.analog_drift.is_constant() {
                let d = inputs.analog_drift.at(i);
                if d.is_finite() {
                    self.analog_drift = d.clamp(0.0, 1.0);
                }
            }
            self.trigger_hit(trig_val);
        }
        self.prev_trigger = trig_val;

        let drift = self.hit_drift;
        let base_tune = self.tune_smoother.next_value();
        let current_tune = (if inputs.tune.is_constant() {
            base_tune
        } else {
            inputs.tune.at(i)
        } * drift.pitch_mult)
            .clamp(10.0, 20_000.0);

        let base_decay = self.decay_smoother.next_value();
        let current_decay = (if inputs.decay.is_constant() {
            base_decay
        } else {
            inputs.decay.at(i)
        } * drift.decay_mult)
            .clamp(0.02, 3.0);
        let amp_decay_coeff = (-inv_sr / current_decay).fast_exp();
        let p_decay_coeff = (-inv_sr / (p_decay_s * drift.decay_mult).clamp(0.005, 0.5)).fast_exp();

        let eff_amp = (self.amp_env - self.amp_attack_deficit).max(0.0);
        let eff_pitch = (self.pitch_env - self.pitch_attack_deficit).max(0.0);

        let instantaneous_freq = current_tune + (p_depth * drift.tone_mult) * eff_pitch;
        self.phase += instantaneous_freq * inv_sr;
        if self.phase >= 1.0 {
            self.phase -= MissingFloatExt::floor(self.phase);
        }

        let sine_body = crate::fast_math::sin_exact_f32(self.phase * TAU) * eff_amp;
        let raw_click = self.click_env * 2.0;
        self.click_filter += click_filter_alpha * (raw_click - self.click_filter);
        let click_out =
            (raw_click - self.click_filter) * (click_level * drift.tone_mult).clamp(0.0, 1.0);

        let mixed = sine_body + click_out;
        let sample = (drum_saturate(mixed, drive_level) * drift.gain_mult).clamp(-1.0, 1.0);

        self.amp_env *= amp_decay_coeff;
        self.pitch_env *= p_decay_coeff;
        self.click_env *= click_decay_coeff;
        self.amp_attack_deficit *= retrigger_attack_coeff;
        self.pitch_attack_deficit *= retrigger_attack_coeff;
        sample
    }

    pub(crate) fn process(
        &mut self,
        inputs: KickSynthNodeInputs,
        outputs: &mut KickSynthNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels.max(1);
        let ctx_sr = crate::fast_math::positive_f64_to_f32(context.sample_rate);
        if ctx_sr > 0.0 && (self.sample_rate - ctx_sr).abs() > 0.1 {
            self.sample_rate = ctx_sr;
            self.tune_smoother.set_sample_rate(self.sample_rate);
            self.decay_smoother.set_sample_rate(self.sample_rate);
        }
        let sr = self.sample_rate.max(1000.0);
        let inv_sr = 1.0 / sr;
        let in_drift = inputs.analog_drift.base();
        if in_drift.is_finite() {
            self.analog_drift = in_drift.clamp(0.0, 1.0);
        }

        let tune_target = inputs.tune.base();
        let decay_target = inputs.decay.base();
        if !self.smoothers_initialized {
            self.tune_smoother.reset(tune_target);
            self.decay_smoother.reset(decay_target);
            self.smoothers_initialized = true;
        }
        self.tune_smoother.set_target(tune_target);
        self.decay_smoother.set_target(decay_target);

        let params = (
            inputs.pitch_depth.base().max(0.0),
            inputs.pitch_decay.base().clamp(0.005, 0.5),
            inputs.click.base().clamp(0.0, 1.0),
            inputs.drive.base().max(0.0),
        );
        let coeffs = (
            (-inv_sr / 0.008).fast_exp(),
            (-inv_sr / 0.002).fast_exp(),
            1.0 - libm::powf(
                KICK_CLICK_FILTER_POLE_44K1,
                KICK_REFERENCE_SAMPLE_RATE * inv_sr,
            ),
        );

        let mut out_buffer = pool.get_audio_buffer(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        for i in 0..frames {
            let sample = self.step_kick_sample(i, &inputs, inv_sr, params, coeffs);
            for ch in 0..channels {
                raw_out[i * channels + ch] = sample;
            }
        }

        outputs.set_out(out_buffer, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_analog_kick_pitch_sweep_transient_punch() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = KickSynthNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0;
        let context = ProcessContext {
            sample_rate: sr,
            channels: 1,
            ..Default::default()
        };

        node.trigger_hit(1.0);

        let frames = 8192;
        let inputs = DataBatch::new(vec![
            DataValue::Control(0.0),   // trigger
            DataValue::Control(48.0),  // tune
            DataValue::Control(0.06),  // decay (fast decay for test block)
            DataValue::Control(150.0), // pitch_depth
            DataValue::Control(0.025), // pitch_decay
            DataValue::Control(0.5),   // click
            DataValue::Control(0.2),   // drive
        ]);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let DataValue::Audio(buf) = &outputs[0] else {
            panic!("Expected audio output");
        };

        let raw = buf.as_raw();
        assert_eq!(raw.len(), frames);

        let initial_peak = raw[..100].iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(
            initial_peak > 0.5,
            "Initial punch peak should be strong, got {initial_peak}"
        );

        for w in raw.windows(2) {
            let delta = (w[1] - w[0]).abs();
            assert!(delta < 0.65, "Output should be smooth, max delta = {delta}");
        }

        let tail_peak = raw[frames - 500..]
            .iter()
            .map(|s| s.abs())
            .fold(0.0f32, f32::max);
        assert!(
            tail_peak < initial_peak * 0.5,
            "Tail must decay relative to initial punch, initial={initial_peak}, tail={tail_peak}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
