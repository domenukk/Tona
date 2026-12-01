use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    dsp::drums::{DrumHitDriftFactors, compute_drum_hit_drift},
    fast_math::{FastMathExt, ext::MissingFloatExt},
    graph::{GraphParameterSmoother, ProcessContext},
};

const DRIFT_LANE_CLAP: u32 = 0x434C_4150;
const IDLE_ENV_RESET_EPS: f32 = 1.0e-4;
const DEFAULT_CLAP_RNG_SEED: u32 = 0x85EB_CA6B;
const CLAP_REFERENCE_SAMPLE_RATE: f32 = 44_100.0;

/// Simple xorshift PRNG for noise bursts.
#[inline]
#[must_use]
fn xorshift32(state: &mut u32) -> f32 {
    let mut x = if *state == 0 {
        DEFAULT_CLAP_RNG_SEED
    } else {
        *state
    };
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    (x as f32) * (2.0 / 4_294_967_295.0) - 1.0
}

/// Dedicated discrete analog handclap circuit synthesizer.
///
/// Models 4 pre-burst pseudo-random flam trigger impulses followed by
/// a diffused decaying room tail through a resonant bandpass filter,
/// with optional hit-to-hit `analog_drift`.
#[derive(Debug)]
#[audio_node]
#[node(name = "ClapSynth", doc = "docs/modules/clap_synth.md", source)]
#[inputs(
    trigger(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Trigger pulse (rising edge triggers hit)"
    ),
    decay(
        Audio,
        Control,
        default = 0.28,
        min = 0.02,
        max = 2.0,
        unit = "s",
        doc = "Tail reverb decay time (s)"
    ),
    spread(
        Audio,
        Control,
        default = 0.012,
        min = 0.005,
        max = 0.05,
        unit = "s",
        doc = "Flam burst spacing interval (s)"
    ),
    tone(
        Audio,
        Control,
        default = 1200.0,
        min = 400.0,
        max = 4000.0,
        unit = "Hz",
        doc = "Bandpass center frequency (Hz)"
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
#[outputs(out(Audio, required, doc = "Analog Clap Output"))]
pub struct ClapSynthNode {
    pub tone_smoother: GraphParameterSmoother,
    pub decay_smoother: GraphParameterSmoother,
    pub burst_timer: f32,
    pub burst_count: usize,
    pub burst_env: f32,
    pub tail_env: f32,
    pub prev_trigger: f32,
    pub rng_state: u32,
    pub bpf_s1: f32,
    pub bpf_s2: f32,
    pub hit_counter: u32,
    pub hit_drift: DrumHitDriftFactors,
    pub sample_rate: f32,
}

impl Default for ClapSynthNode {
    fn default() -> Self {
        Self {
            trigger: 0.0,
            decay: 0.28,
            spread: 0.012,
            tone: 1200.0,
            analog_drift: 0.0,
            tone_smoother: GraphParameterSmoother::new(1200.0),
            decay_smoother: GraphParameterSmoother::new(0.28),
            burst_timer: 0.0,
            burst_count: 3,
            burst_env: 0.0,
            tail_env: 0.0,
            prev_trigger: 0.0,
            rng_state: DEFAULT_CLAP_RNG_SEED,
            bpf_s1: 0.0,
            bpf_s2: 0.0,
            hit_counter: 0,
            hit_drift: DrumHitDriftFactors::UNITY,
            sample_rate: 44100.0,
        }
    }
}

impl ClapSynthNode {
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
            compute_drum_hit_drift(DRIFT_LANE_CLAP, &mut self.hit_counter, self.analog_drift);
        if self.analog_drift <= 0.0
            && self.burst_env < IDLE_ENV_RESET_EPS
            && self.tail_env < IDLE_ENV_RESET_EPS
        {
            self.rng_state = DEFAULT_CLAP_RNG_SEED;
            self.bpf_s1 = 0.0;
            self.bpf_s2 = 0.0;
        } else if self.analog_drift > 0.0 {
            self.rng_state ^= self.hit_drift.seed_offset;
            if self.rng_state == 0 {
                self.rng_state = DEFAULT_CLAP_RNG_SEED;
            }
        }
        self.burst_count = 0;
        self.burst_timer = 0.0;
        self.burst_env = vel;
        self.tail_env = 0.0;
    }

    pub const fn reset_impl(&mut self) {
        self.burst_timer = 0.0;
        self.burst_count = 3;
        self.burst_env = 0.0;
        self.tail_env = 0.0;
        self.prev_trigger = 0.0;
        self.rng_state = DEFAULT_CLAP_RNG_SEED;
        self.bpf_s1 = 0.0;
        self.bpf_s2 = 0.0;
        self.hit_counter = 0;
        self.hit_drift = DrumHitDriftFactors::UNITY;
        self.tone_smoother.reset(self.tone);
        self.decay_smoother.reset(self.decay);
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.tone_smoother.set_sample_rate(self.sample_rate);
        self.decay_smoother.set_sample_rate(self.sample_rate);
    }

    #[inline]
    fn step_clap_sample(
        &mut self,
        i: usize,
        inputs: &ClapSynthNodeInputs,
        (inv_sr, noise_sr_scale, spread_base_s, burst_decay_coeff): (f32, f32, f32, f32),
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
        let base_decay = self.decay_smoother.next_value();
        let current_decay = (if inputs.decay.is_constant() {
            base_decay
        } else {
            inputs.decay.at(i)
        } * drift.decay_mult)
            .clamp(0.02, 2.0);
        let tail_decay_coeff = (-inv_sr / current_decay).fast_exp();
        let spread_s = (spread_base_s * drift.pitch_mult.recip()).clamp(0.005, 0.05);

        if self.burst_count < 3 {
            self.burst_timer += inv_sr;
            if self.burst_timer >= spread_s {
                self.burst_timer -= spread_s;
                self.burst_count += 1;
                if self.burst_count == 3 {
                    self.tail_env = 1.0;
                }
                self.burst_env = 1.0;
            }
        }

        let noise = xorshift32(&mut self.rng_state) * noise_sr_scale;
        let total_env = (self.burst_env * 0.8 + self.tail_env * 0.9).min(1.2);
        let raw_signal = noise * total_env;

        let base_tone = self.tone_smoother.next_value();
        let cutoff = (if inputs.tone.is_constant() {
            base_tone
        } else {
            inputs.tone.at(i)
        } * drift.tone_mult)
            .clamp(400.0, 4000.0);
        let g = MissingFloatExt::tan(core::f32::consts::PI * cutoff * inv_sr).clamp(0.01, 0.99);
        let q = 2.2f32;

        let hp = (raw_signal - (1.0 / q + g) * self.bpf_s1 - self.bpf_s2)
            / (1.0 + (1.0 / q) * g + g * g);
        let bp = g * hp + self.bpf_s1;
        self.bpf_s1 = g * hp + bp;
        let lp = g * bp + self.bpf_s2;
        self.bpf_s2 = g * bp + lp;

        let sample = (bp * 1.8 * drift.gain_mult).clamp(-1.0, 1.0);
        self.burst_env *= burst_decay_coeff;
        self.tail_env *= tail_decay_coeff;
        sample
    }

    pub(crate) fn process(
        &mut self,
        inputs: ClapSynthNodeInputs,
        outputs: &mut ClapSynthNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels.max(1);
        let ctx_sr = crate::fast_math::positive_f64_to_f32(context.sample_rate);
        if ctx_sr > 0.0 && (self.sample_rate - ctx_sr).abs() > 0.1 {
            self.sample_rate = ctx_sr;
            self.tone_smoother.set_sample_rate(self.sample_rate);
            self.decay_smoother.set_sample_rate(self.sample_rate);
        }
        let sr = self.sample_rate.max(1000.0);
        let inv_sr = 1.0 / sr;
        let noise_sr_scale = libm::sqrtf(sr / CLAP_REFERENCE_SAMPLE_RATE);
        let in_drift = inputs.analog_drift.base();
        if in_drift.is_finite() {
            self.analog_drift = in_drift.clamp(0.0, 1.0);
        }

        self.tone_smoother.set_target(inputs.tone.base());
        self.decay_smoother.set_target(inputs.decay.base());

        let step_cfg = (
            inv_sr,
            noise_sr_scale,
            inputs.spread.base().clamp(0.005, 0.05),
            (-inv_sr / 0.009).fast_exp(),
        );

        let mut out_buffer = pool.get_audio_buffer(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        for i in 0..frames {
            let sample = self.step_clap_sample(i, &inputs, step_cfg);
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
    fn test_analog_clap_burst_flam_and_decay() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = ClapSynthNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0;
        let context = ProcessContext {
            sample_rate: sr,
            channels: 1,
            ..Default::default()
        };

        node.trigger_hit(1.0);

        let frames = 2646;
        let inputs = DataBatch::new(vec![
            DataValue::Control(0.0),    // trigger
            DataValue::Control(0.28),   // decay
            DataValue::Control(0.012),  // spread
            DataValue::Control(1200.0), // tone
        ]);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let DataValue::Audio(buf) = &outputs[0] else {
            panic!("Expected audio output");
        };

        let raw = buf.as_raw();
        assert_eq!(raw.len(), frames);

        let max_val = raw.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(
            max_val > 0.3,
            "Clap should generate energetic bursts, got {max_val}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
