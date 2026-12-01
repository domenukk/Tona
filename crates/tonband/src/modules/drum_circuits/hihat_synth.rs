use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    dsp::drums::{DrumHitDriftFactors, compute_drum_hit_drift},
    fast_math::{FastMathExt, ext::MissingFloatExt},
    graph::{GraphParameterSmoother, ProcessContext},
};

/// 6 Inharmonic Schmitt-Trigger Square Oscillator Frequencies (Hz).
pub const HIHAT_SCHMITT_FREQS: [f32; 6] = [245.0, 306.0, 384.0, 421.0, 517.0, 577.0];
const OPEN_HIHAT_MIN_DECAY_S: f32 = 0.25;
const CLOSED_HIHAT_MAX_DECAY_S: f32 = 0.12;
const DECAY_OVERRIDE_EPSILON: f32 = 1.0e-5;
const DRIFT_LANE_HIHAT: u32 = 0x4848_4154;
const IDLE_ENV_RESET_EPS: f32 = 1.0e-4;
const AIR_SHELF_CUTOFF_HZ: f32 = 6_400.0;
const AIR_SHELF_MAX_BOOST: f32 = 0.48;
const TONE_MIN_HZ: f32 = 2_000.0;
const TONE_MAX_HZ: f32 = 16_000.0;
const TONE_INV_SPAN: f32 = 1.0 / (TONE_MAX_HZ - TONE_MIN_HZ);
const BPF_Q: f32 = 1.65;
const MIDI_NOTE_OPEN_HIHAT: u8 = 46;

/// Dedicated discrete analog hi-hat circuit synthesizer.
///
/// Models a classic analog 6-Schmitt-trigger square wave metallic ring-mod
/// cluster fed into a resonant 24 dB/oct bandpass/highpass filter with `6.4–15 kHz`
/// air shelf, choke grouping, and optional hit-to-hit `analog_drift`.
#[derive(Debug)]
#[audio_node]
#[node(name = "HiHatSynth", doc = "docs/modules/hihat_synth.md", source)]
#[inputs(
    trigger(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Trigger pulse (rising edge triggers hit)"
    ),
    choke(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Choke trigger (immediately damps open tail)"
    ),
    mode(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Hi-Hat Mode (0=Closed, 1=Open)"
    ),
    decay(
        Audio,
        Control,
        default = 0.08,
        min = 0.01,
        max = 2.0,
        unit = "s",
        doc = "Decay time constant (s)"
    ),
    tone(
        Audio,
        Control,
        default = 8500.0,
        min = 2000.0,
        max = 16000.0,
        unit = "Hz",
        doc = "Bandpass center filter frequency (Hz)"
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
#[outputs(out(Audio, required, doc = "Analog Hi-Hat Output"))]
pub struct HiHatSynthNode {
    pub tone_smoother: GraphParameterSmoother,
    pub decay_smoother: GraphParameterSmoother,
    pub active_decay: f32,
    pub smoothers_initialized: bool,
    pub phases: [f32; 6],
    pub amp_env: f32,
    pub choke_gain: f32,
    pub is_choking: bool,
    pub prev_trigger: f32,
    pub prev_choke: f32,
    pub bpf_s1: f32,
    pub bpf_s2: f32,
    pub hpf_s1: f32,
    pub air_lp: f32,
    pub hit_counter: u32,
    pub hit_drift: DrumHitDriftFactors,
    pub sample_rate: f32,
}

impl Default for HiHatSynthNode {
    fn default() -> Self {
        Self {
            trigger: 0.0,
            choke: 0.0,
            mode: 0.0,
            decay: 0.08,
            tone: 8500.0,
            analog_drift: 0.0,
            tone_smoother: GraphParameterSmoother::new(8500.0),
            decay_smoother: GraphParameterSmoother::new(0.08),
            active_decay: 0.08,
            smoothers_initialized: false,
            phases: [0.0; 6],
            amp_env: 0.0,
            choke_gain: 1.0,
            is_choking: false,
            prev_trigger: 0.0,
            prev_choke: 0.0,
            bpf_s1: 0.0,
            bpf_s2: 0.0,
            hpf_s1: 0.0,
            air_lp: 0.0,
            hit_counter: 0,
            hit_drift: DrumHitDriftFactors::UNITY,
            sample_rate: 44100.0,
        }
    }
}

impl HiHatSynthNode {
    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        if let crate::events::MidiEvent::NoteOn { note, velocity, .. } = event.event
            && velocity > 0.0
        {
            let is_open = note == MIDI_NOTE_OPEN_HIHAT || self.mode >= 0.5;
            if !is_open {
                self.trigger_choke();
            }
            self.trigger_hit(velocity, is_open, self.decay);
        }
    }

    pub fn trigger_hit(&mut self, velocity: f32, is_open: bool, decay_s: f32) {
        let vel = velocity.clamp(0.01, 1.0);
        self.hit_drift =
            compute_drum_hit_drift(DRIFT_LANE_HIHAT, &mut self.hit_counter, self.analog_drift);
        if self.amp_env < IDLE_ENV_RESET_EPS {
            if self.analog_drift <= 0.0 {
                self.phases = [0.0; 6];
                self.bpf_s1 = 0.0;
                self.bpf_s2 = 0.0;
                self.hpf_s1 = 0.0;
                self.air_lp = 0.0;
            } else {
                let mut seed = self.hit_drift.seed_offset;
                for phase in &mut self.phases {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    *phase = ((seed & 0xFFFF) as f32) * (1.0 / 65_536.0);
                }
            }
        }
        self.amp_env = vel;
        self.choke_gain = 1.0;
        self.is_choking = false;
        let base_active = if is_open {
            decay_s.max(OPEN_HIHAT_MIN_DECAY_S)
        } else {
            decay_s.min(CLOSED_HIHAT_MAX_DECAY_S)
        };
        self.active_decay = (base_active * self.hit_drift.decay_mult).clamp(0.01, 2.0);
        self.decay_smoother.reset(self.active_decay);
    }

    pub const fn trigger_choke(&mut self) {
        self.is_choking = true;
    }

    pub const fn reset_impl(&mut self) {
        self.active_decay = self.decay;
        self.tone_smoother.reset(self.tone);
        self.decay_smoother.reset(self.decay);
        self.smoothers_initialized = false;
        self.phases = [0.0; 6];
        self.amp_env = 0.0;
        self.choke_gain = 1.0;
        self.is_choking = false;
        self.prev_trigger = 0.0;
        self.prev_choke = 0.0;
        self.bpf_s1 = 0.0;
        self.bpf_s2 = 0.0;
        self.hpf_s1 = 0.0;
        self.air_lp = 0.0;
        self.hit_counter = 0;
        self.hit_drift = DrumHitDriftFactors::UNITY;
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.tone_smoother.set_sample_rate(self.sample_rate);
        self.decay_smoother.set_sample_rate(self.sample_rate);
    }

    fn sync_hihat_smoothers(&mut self, is_open_mode: bool, in_decay: f32, tone_target: f32) {
        let base_decay_target = if (in_decay - self.decay).abs() > DECAY_OVERRIDE_EPSILON {
            let d = if is_open_mode {
                in_decay.max(OPEN_HIHAT_MIN_DECAY_S)
            } else {
                in_decay.min(CLOSED_HIHAT_MAX_DECAY_S)
            };
            (d * self.hit_drift.decay_mult).clamp(0.01, 2.0)
        } else if self.amp_env == 0.0 {
            if is_open_mode {
                self.decay.max(OPEN_HIHAT_MIN_DECAY_S)
            } else {
                self.decay.min(CLOSED_HIHAT_MAX_DECAY_S)
            }
        } else if is_open_mode && self.active_decay < OPEN_HIHAT_MIN_DECAY_S * 0.90 {
            self.active_decay.max(OPEN_HIHAT_MIN_DECAY_S)
        } else {
            self.active_decay
        };
        if !self.smoothers_initialized {
            self.tone_smoother.reset(tone_target);
            if self.amp_env == 0.0 {
                self.active_decay = base_decay_target;
                self.decay_smoother.reset(base_decay_target);
            }
            self.smoothers_initialized = true;
        }
        self.tone_smoother.set_target(tone_target);
        self.decay_smoother.set_target(base_decay_target);
    }

    #[inline]
    fn step_metallic_cluster_filter(&mut self, cutoff: f32, pitch_mult: f32, inv_sr: f32) -> f32 {
        let tone_norm = ((cutoff - TONE_MIN_HZ) * TONE_INV_SPAN).clamp(0.0, 1.0);
        let freq_scale = pitch_mult * (0.92 + 0.16 * tone_norm);
        let mut sq_vals = [0.0_f32; 6];
        for (p_idx, freq) in HIHAT_SCHMITT_FREQS.iter().enumerate() {
            self.phases[p_idx] += (*freq * freq_scale) * inv_sr;
            if self.phases[p_idx] >= 1.0 {
                self.phases[p_idx] -= MissingFloatExt::floor(self.phases[p_idx]);
            }
            sq_vals[p_idx] = if self.phases[p_idx] < 0.5 { 1.0 } else { -1.0 };
        }
        let linear_sum =
            (sq_vals[0] + sq_vals[1] + sq_vals[2] + sq_vals[3] + sq_vals[4] + sq_vals[5])
                * (1.0 / 6.0);
        let ring_mod = (sq_vals[0] * sq_vals[3]
            + sq_vals[1] * sq_vals[4]
            + sq_vals[2] * sq_vals[5]
            + sq_vals[0] * sq_vals[5])
            * 0.25;
        let cluster = linear_sum * 0.65 + ring_mod * 0.55;

        let g =
            crate::fast_math::tan_svf_f32(core::f32::consts::PI * cutoff * inv_sr).clamp(0.01, 2.5);
        let hp = (cluster - (1.0 / BPF_Q + g) * self.bpf_s1 - self.bpf_s2)
            / (1.0 + (1.0 / BPF_Q) * g + g * g);
        let bp = g * hp + self.bpf_s1;
        self.bpf_s1 = g * hp + bp;
        let lp = g * bp + self.bpf_s2;
        self.bpf_s2 = g * bp + lp;

        let g_hp = g / (1.0 + g);
        let v_hp = g_hp * (bp - self.hpf_s1);
        let lp_hp = v_hp + self.hpf_s1;
        self.hpf_s1 = lp_hp + v_hp;
        let core_hat = bp - lp_hp;

        let air_alpha = (1.0 - (-core::f32::consts::TAU * AIR_SHELF_CUTOFF_HZ * inv_sr).fast_exp())
            .clamp(0.0, 1.0);
        self.air_lp += air_alpha * (hp - self.air_lp);
        let air_band = hp - self.air_lp;
        core_hat + air_band * (AIR_SHELF_MAX_BOOST * tone_norm * tone_norm)
    }

    #[inline]
    fn step_hihat_sample(
        &mut self,
        i: usize,
        inputs: &HiHatSynthNodeInputs,
        (sr, inv_sr, choke_coeff, is_open_mode): (f32, f32, f32, bool),
    ) -> f32 {
        let trig_val = inputs.trigger.at(i);
        let choke_val = inputs.choke.at(i);
        let mut base_decay = self.decay_smoother.next_value();

        if choke_val >= 0.5 && self.prev_choke < 0.5 {
            self.trigger_choke();
        }
        self.prev_choke = choke_val;

        if trig_val >= 0.5 && self.prev_trigger < 0.5 {
            if !inputs.analog_drift.is_constant() {
                let d = inputs.analog_drift.at(i);
                if d.is_finite() {
                    self.analog_drift = d.clamp(0.0, 1.0);
                }
            }
            let d_time = inputs.decay.at(i);
            if !is_open_mode {
                self.trigger_choke();
            }
            self.trigger_hit(trig_val, is_open_mode, d_time);
            base_decay = self.active_decay;
        }
        self.prev_trigger = trig_val;

        if self.is_choking {
            self.choke_gain *= choke_coeff;
            if self.choke_gain < 0.0001 {
                self.amp_env = 0.0;
                self.is_choking = false;
            }
        }

        let drift = self.hit_drift;
        let current_decay = if inputs.decay.is_constant() {
            base_decay
        } else {
            let raw_d = inputs.decay.at(i);
            let mode_d = if is_open_mode {
                raw_d.max(OPEN_HIHAT_MIN_DECAY_S)
            } else {
                raw_d.min(CLOSED_HIHAT_MAX_DECAY_S)
            };
            mode_d * drift.decay_mult
        }
        .clamp(0.01, 2.0);
        let decay_coeff = (-inv_sr / current_decay).fast_exp();

        let base_tone = self.tone_smoother.next_value();
        let raw_tone = if inputs.tone.is_constant() {
            base_tone
        } else {
            inputs.tone.at(i)
        };
        let cutoff = (raw_tone * drift.tone_mult).clamp(TONE_MIN_HZ, (sr * 0.45).min(TONE_MAX_HZ));
        let filtered = self.step_metallic_cluster_filter(cutoff, drift.pitch_mult, inv_sr);
        let sample =
            (filtered * self.amp_env * self.choke_gain * 1.5 * drift.gain_mult).clamp(-1.0, 1.0);
        self.amp_env *= decay_coeff;
        sample
    }

    pub(crate) fn process(
        &mut self,
        inputs: HiHatSynthNodeInputs,
        outputs: &mut HiHatSynthNodeOutputsWriter,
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
        let in_drift = inputs.analog_drift.base();
        if in_drift.is_finite() {
            self.analog_drift = in_drift.clamp(0.0, 1.0);
        }

        let is_open_mode = inputs.mode.base() >= 0.5;
        self.sync_hihat_smoothers(is_open_mode, inputs.decay.base(), inputs.tone.base());
        let choke_coeff = (-inv_sr / 0.0005).fast_exp();
        let step_cfg = (sr, inv_sr, choke_coeff, is_open_mode);

        let mut out_buffer = pool.get_audio_buffer(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        for i in 0..frames {
            let sample = self.step_hihat_sample(i, &inputs, step_cfg);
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
    fn test_hihat_choke_group_immediate_damping() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = HiHatSynthNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0;
        let context = ProcessContext {
            sample_rate: sr,
            channels: 1,
            ..Default::default()
        };

        node.trigger_hit(1.0, true, 0.5);

        let frames_30ms = 1323;
        let inputs_open = DataBatch::new(vec![
            DataValue::Control(0.0),    // trigger
            DataValue::Control(0.0),    // choke
            DataValue::Control(1.0),    // mode = Open
            DataValue::Control(0.5),    // decay
            DataValue::Control(8500.0), // tone
        ]);
        let outputs1 = node.process_buffer(inputs_open, frames_30ms, &mut pool, &context);
        let DataValue::Audio(buf1) = &outputs1[0] else {
            panic!("Expected audio output");
        };
        let peak_before_choke = buf1.as_raw().iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(
            peak_before_choke > 0.2,
            "Open hihat should be ringing loudly before choke"
        );

        node.trigger_choke();

        let frames_10ms = 441;
        let inputs_choked = DataBatch::new(vec![
            DataValue::Control(0.0),    // trigger
            DataValue::Control(1.0),    // choke
            DataValue::Control(0.0),    // mode = Closed
            DataValue::Control(0.08),   // decay
            DataValue::Control(8500.0), // tone
        ]);
        let outputs2 = node.process_buffer(inputs_choked, frames_10ms, &mut pool, &context);
        let DataValue::Audio(buf2) = &outputs2[0] else {
            panic!("Expected audio output");
        };

        let tail_peak = buf2.as_raw()[220..]
            .iter()
            .map(|s| s.abs())
            .fold(0.0f32, f32::max);
        let attenuation_ratio = tail_peak / peak_before_choke;
        assert!(
            attenuation_ratio < 0.01,
            "Choke must damp open tail by > 40 dB (got ratio {attenuation_ratio})"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
