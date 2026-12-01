use core::f32::consts::TAU;

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    dsp::drums::{DrumHitDriftFactors, compute_drum_hit_drift},
    fast_math::{FastMathExt, ext::MissingFloatExt},
    graph::{GraphParameterSmoother, ProcessContext},
};

const DRIFT_LANE_SNARE: u32 = 0x534E_4152;
const IDLE_ENV_RESET_EPS: f32 = 1.0e-3;
const DEFAULT_SNARE_RNG_SEED: u32 = 0x9E37_79B9;
const SNARE_REFERENCE_SAMPLE_RATE: f32 = 44_100.0;
const SNARE_NOISE_HP_POLE_44K1: f32 = 0.88;
const SNARE_NOISE_LP_POLE_44K1: f32 = 0.35;

/// Simple xorshift PRNG for noise generation without heap allocations.
#[inline]
#[must_use]
fn xorshift32(state: &mut u32) -> f32 {
    let mut x = if *state == 0 {
        DEFAULT_SNARE_RNG_SEED
    } else {
        *state
    };
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    (x as f32) * (2.0 / 4_294_967_295.0) - 1.0
}

/// Dedicated discrete analog snare drum circuit synthesizer.
///
/// Models dual resonant shell oscillators (fundamental `f_0` and second mode `1.83 * f_0`) mixed with
/// highpass/bandpass filtered white noise for snare wires and optional hit-to-hit `analog_drift`.
#[derive(Debug)]
#[audio_node]
#[node(name = "SnareSynth", doc = "docs/modules/snare_synth.md", source)]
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
        default = 180.0,
        min = 80.0,
        max = 500.0,
        unit = "Hz",
        doc = "Shell fundamental tune (Hz)"
    ),
    decay(
        Audio,
        Control,
        default = 0.20,
        min = 0.02,
        max = 2.0,
        unit = "s",
        doc = "Shell tone decay time (s)"
    ),
    snappy(
        Audio,
        Control,
        default = 0.50,
        min = 0.0,
        max = 1.0,
        doc = "Snare wire snappy noise amount"
    ),
    noise_decay(
        Audio,
        Control,
        default = 0.25,
        min = 0.02,
        max = 2.0,
        unit = "s",
        doc = "Snare wire noise decay time (s)"
    ),
    tone(
        Audio,
        Control,
        default = 0.50,
        min = 0.0,
        max = 1.0,
        doc = "Shell harmonic blend ratio"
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
#[outputs(out(Audio, required, doc = "Analog Snare Output"))]
pub struct SnareSynthNode {
    pub tune_smoother: GraphParameterSmoother,
    pub decay_smoother: GraphParameterSmoother,
    pub phase1: f32,
    pub phase2: f32,
    pub tone_env: f32,
    pub noise_env: f32,
    pub tone_attack_deficit: f32,
    pub noise_attack_deficit: f32,
    pub noise_hp: f32,
    pub noise_lp: f32,
    pub prev_trigger: f32,
    pub rng_state: u32,
    pub hit_counter: u32,
    pub hit_drift: DrumHitDriftFactors,
    pub sample_rate: f32,
}

impl Default for SnareSynthNode {
    fn default() -> Self {
        Self {
            trigger: 0.0,
            tune: 180.0,
            decay: 0.20,
            snappy: 0.50,
            noise_decay: 0.25,
            tone: 0.50,
            analog_drift: 0.0,
            tune_smoother: GraphParameterSmoother::new(180.0),
            decay_smoother: GraphParameterSmoother::new(0.20),
            phase1: 0.0,
            phase2: 0.0,
            tone_env: 0.0,
            noise_env: 0.0,
            tone_attack_deficit: 0.0,
            noise_attack_deficit: 0.0,
            noise_hp: 0.0,
            noise_lp: 0.0,
            prev_trigger: 0.0,
            rng_state: DEFAULT_SNARE_RNG_SEED,
            hit_counter: 0,
            hit_drift: DrumHitDriftFactors::UNITY,
            sample_rate: 44100.0,
        }
    }
}

impl SnareSynthNode {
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
            compute_drum_hit_drift(DRIFT_LANE_SNARE, &mut self.hit_counter, self.analog_drift);
        if self.tone_env < IDLE_ENV_RESET_EPS {
            self.phase1 = 0.0;
            self.phase2 = 0.0;
            self.tone_attack_deficit = 0.0;
            self.noise_attack_deficit = 0.0;
            if self.analog_drift <= 0.0 && self.noise_env < IDLE_ENV_RESET_EPS {
                self.rng_state = DEFAULT_SNARE_RNG_SEED;
                self.noise_hp = 0.0;
                self.noise_lp = 0.0;
            }
        } else {
            let prev_tone = self.tone_env - self.tone_attack_deficit;
            let prev_noise = self.noise_env - self.noise_attack_deficit;
            self.tone_attack_deficit = vel - prev_tone;
            self.noise_attack_deficit = vel - prev_noise;
        }
        if self.analog_drift > 0.0 {
            self.rng_state ^= self.hit_drift.seed_offset;
            if self.rng_state == 0 {
                self.rng_state = DEFAULT_SNARE_RNG_SEED;
            }
        }
        self.tone_env = vel;
        self.noise_env = vel;
    }

    pub const fn reset_impl(&mut self) {
        self.phase1 = 0.0;
        self.phase2 = 0.0;
        self.tone_env = 0.0;
        self.noise_env = 0.0;
        self.tone_attack_deficit = 0.0;
        self.noise_attack_deficit = 0.0;
        self.noise_hp = 0.0;
        self.noise_lp = 0.0;
        self.prev_trigger = 0.0;
        self.rng_state = DEFAULT_SNARE_RNG_SEED;
        self.hit_counter = 0;
        self.hit_drift = DrumHitDriftFactors::UNITY;
        self.tune_smoother.reset(self.tune);
        self.decay_smoother.reset(self.decay);
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.tune_smoother.set_sample_rate(self.sample_rate);
        self.decay_smoother.set_sample_rate(self.sample_rate);
    }

    #[inline]
    fn step_snare_sample(
        &mut self,
        i: usize,
        inputs: &SnareSynthNodeInputs,
        inv_sr: f32,
        (snappy_level, n_decay_s, tone_mix_base): (f32, f32, f32),
        (retrigger_attack_coeff, noise_hp_alpha, noise_lp_alpha, noise_sr_scale): (
            f32,
            f32,
            f32,
            f32,
        ),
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
        let f0 = (if inputs.tune.is_constant() {
            base_tune
        } else {
            inputs.tune.at(i)
        } * drift.pitch_mult)
            .clamp(20.0, 20_000.0);
        let f1 = f0 * 1.833;

        let base_decay = self.decay_smoother.next_value();
        let current_decay = (if inputs.decay.is_constant() {
            base_decay
        } else {
            inputs.decay.at(i)
        } * drift.decay_mult)
            .clamp(0.02, 2.0);
        let tone_decay_coeff = (-inv_sr / current_decay).fast_exp();
        let noise_decay_coeff =
            (-inv_sr / (n_decay_s * drift.decay_mult).clamp(0.02, 2.0)).fast_exp();

        self.phase1 += f0 * inv_sr;
        if self.phase1 >= 1.0 {
            self.phase1 -= MissingFloatExt::floor(self.phase1);
        }
        self.phase2 += f1 * inv_sr;
        if self.phase2 >= 1.0 {
            self.phase2 -= crate::fast_math::floor_f32(self.phase2);
        }

        let eff_tone = (self.tone_env - self.tone_attack_deficit).max(0.0);
        let eff_noise = (self.noise_env - self.noise_attack_deficit).max(0.0);
        let tone_mix = (tone_mix_base * drift.tone_mult).clamp(0.0, 1.0);

        let s1 = crate::fast_math::sin_exact_f32(self.phase1 * TAU);
        let s2 = crate::fast_math::sin_exact_f32(self.phase2 * TAU);
        let shell_tone = (s1 * (1.0 - tone_mix * 0.4) + s2 * (tone_mix * 0.4)) * eff_tone;

        let white = xorshift32(&mut self.rng_state) * noise_sr_scale;
        self.noise_hp += noise_hp_alpha * (white - self.noise_hp);
        let hp_noise = white - self.noise_hp;
        self.noise_lp += noise_lp_alpha * (hp_noise - self.noise_lp);
        let filtered_noise = self.noise_lp * eff_noise * snappy_level * 1.3;

        let sample = ((shell_tone * 0.7 + filtered_noise * 0.8) * drift.gain_mult).clamp(-1.0, 1.0);

        self.tone_env *= tone_decay_coeff;
        self.noise_env *= noise_decay_coeff;
        self.tone_attack_deficit *= retrigger_attack_coeff;
        self.noise_attack_deficit *= retrigger_attack_coeff;
        sample
    }

    pub(crate) fn process(
        &mut self,
        inputs: SnareSynthNodeInputs,
        outputs: &mut SnareSynthNodeOutputsWriter,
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

        self.tune_smoother.set_target(inputs.tune.base());
        self.decay_smoother.set_target(inputs.decay.base());

        let params = (
            inputs.snappy.base().clamp(0.0, 1.0),
            inputs.noise_decay.base().clamp(0.02, 2.0),
            inputs.tone.base().clamp(0.0, 1.0),
        );
        let sr_exponent = SNARE_REFERENCE_SAMPLE_RATE * inv_sr;
        let coeffs = (
            (-inv_sr / 0.002).fast_exp(),
            1.0 - libm::powf(SNARE_NOISE_HP_POLE_44K1, sr_exponent),
            1.0 - libm::powf(SNARE_NOISE_LP_POLE_44K1, sr_exponent),
            libm::sqrtf(sr / SNARE_REFERENCE_SAMPLE_RATE),
        );

        let mut out_buffer = pool.get_audio_buffer(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        for i in 0..frames {
            let sample = self.step_snare_sample(i, &inputs, inv_sr, params, coeffs);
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
    fn test_analog_snare_tone_and_snappy_mix() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = SnareSynthNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0;
        let context = ProcessContext {
            sample_rate: sr,
            channels: 1,
            ..Default::default()
        };

        node.trigger_hit(1.0);

        let frames = 512;
        let inputs = DataBatch::new(vec![
            DataValue::Control(0.0),   // trigger
            DataValue::Control(180.0), // tune
            DataValue::Control(0.18),  // decay
            DataValue::Control(0.7),   // snappy
            DataValue::Control(0.22),  // noise_decay
            DataValue::Control(0.5),   // tone
        ]);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let DataValue::Audio(buf) = &outputs[0] else {
            panic!("Expected audio output");
        };

        let raw = buf.as_raw();
        assert_eq!(raw.len(), frames);

        let max_val = raw.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(
            max_val > 0.4,
            "Snare should generate energetic hit, got {max_val}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
