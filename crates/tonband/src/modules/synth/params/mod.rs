//! Name-based parameter access and state hydration for [`SynthNode`].

mod filter_and_voice;

use super::{MAX_TIMBRE, MIN_TIMBRE, SynthNode, SynthNodeInputs, SynthState};
use crate::{
    data_model::{ParameterId, StandardParameter, Waveform},
    graph::ProcessContext,
};

pub(in crate::modules::synth) const VOICE_POOL_HEADROOM: usize = 4;
pub(in crate::modules::synth) const ZERO_F32: f32 = 0.0;
pub(in crate::modules::synth) const UNIT_RATIO: f32 = 1.0;
pub(in crate::modules::synth) const ROUND_HALF_OFFSET: f32 = 0.5;
pub(in crate::modules::synth) const BOOL_SWITCH_THRESHOLD: f32 = 0.5;

pub(in crate::modules::synth) const DEFAULT_GAIN: f32 = 1.0;
pub(in crate::modules::synth) const DEFAULT_PITCH_ST: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_DETUNE: f32 = 0.005;
pub(in crate::modules::synth) const DEFAULT_CUTOFF_HZ: f32 = 20000.0;
pub(in crate::modules::synth) const DEFAULT_RESONANCE: f32 = 0.0;
pub(in crate::modules::synth) const SMOOTHER_TIME_SEC: f32 = 0.005;
pub(in crate::modules::synth) const DEFAULT_PAN: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_SAMPLE_RATE_HZ: f32 = 44100.0;
pub(in crate::modules::synth) const DEFAULT_ENV_MOD_HZ: f32 = 4000.0;
pub(in crate::modules::synth) const DEFAULT_ATTACK_SEC: f32 = 0.01;
pub(in crate::modules::synth) const DEFAULT_DECAY_SEC: f32 = 0.2;
pub(in crate::modules::synth) const DEFAULT_SUSTAIN_LEVEL: f32 = 0.5;
pub(in crate::modules::synth) const DEFAULT_RELEASE_SEC: f32 = 0.3;
pub(in crate::modules::synth) const DEFAULT_FILTER_ENV_AMOUNT: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_FILTER_KEYTRACK: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_FILTER_CURVE: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_SPREAD: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_DRIVE: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_NOISE: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_TIMBRE: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_PWM: f32 = 0.5;
pub(in crate::modules::synth) const DEFAULT_LFO_RATE_HZ: f32 = 3.0;
pub(in crate::modules::synth) const DEFAULT_LFO_DEPTH: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_LFO_SHAPE: f32 = 3.0;
pub(in crate::modules::synth) const DEFAULT_LFO_DEST: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_LFO_SYNC: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_OSC1_WAVEFORM: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_OSC2_WAVEFORM: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_OSC3_WAVEFORM: f32 = 1.0;
pub(in crate::modules::synth) const DEFAULT_SUB_LEVEL: f32 = 0.22;
pub(in crate::modules::synth) const DEFAULT_GLIDE_SEC: f32 = 0.0;
pub(in crate::modules::synth) const DEFAULT_PITCH_DECAY_SEC: f32 = 0.12;
pub(in crate::modules::synth) const DEFAULT_PITCH_RELEASE_SEC: f32 = 0.08;

pub(in crate::modules::synth) const STEREO_CHANNELS: usize = 2;
pub(in crate::modules::synth) const RNG_U32_MASK: u64 = 0xFFFF_FFFF;
pub(in crate::modules::synth) const DEFAULT_SYNTH_RNG_SEED: u64 = 0x517C_CAFE_1337_BEEF;
pub(in crate::modules::synth) const DEFAULT_MIDI_CHANNEL: u8 = 0;
pub(in crate::modules::synth) const IMMEDIATE_TIMING: u32 = 0;
pub(in crate::modules::synth) const MIN_PAN: f32 = -1.0;
pub(in crate::modules::synth) const MAX_PAN: f32 = 1.0;
pub(in crate::modules::synth) const MIN_GLIDE_SEC: f32 = 0.0;
pub(in crate::modules::synth) const MAX_GLIDE_SEC: f32 = 5.0;
pub(in crate::modules::synth) const GLIDE_ACTIVE_EPSILON: f32 = 0.0001;
pub(in crate::modules::synth) const DC_SILENCE_EPSILON: f32 = 1e-9;
pub(in crate::modules::synth) const DC_BLOCK_POLE_HZ: f32 = 3.8;
pub(in crate::modules::synth) const CUSTOM_ADSR_DIFF_EPSILON: f32 = 1e-5;
pub(in crate::modules::synth) const MPE_PITCH_BEND_RANGE_ST: f32 = 48.0;
pub(in crate::modules::synth) const PURE_SINE_MOD_EPSILON: f32 = 1.0e-4;

pub(in crate::modules::synth) const LFO_DEPTH_ACTIVE_THRESHOLD: f32 = 0.001;
pub(in crate::modules::synth) const VIBRATO_FADE_IN_SEC: f32 = 3200.0 / 48_000.0;
pub(in crate::modules::synth) const VIBRATO_FADE_IN_RATE_HZ: f32 = UNIT_RATIO / VIBRATO_FADE_IN_SEC;
pub(in crate::modules::synth) const VIBRATO_MOD_DEPTH: f32 = 0.024;
pub(in crate::modules::synth) const AMP_LFO_DEPTH_SCALE: f32 = 0.5;
pub(in crate::modules::synth) const MAX_AMP_LFO_MULT: f32 = 2.0;
pub(in crate::modules::synth) const DETUNE_NONLINEAR_THRESHOLD: f32 = 0.008;
pub(in crate::modules::synth) const DETUNE_CLAMP_SCALE: f32 = 0.015;
pub(in crate::modules::synth) const OSC2_DETUNE_ASYMMETRY: f32 = 1.0;
pub(in crate::modules::synth) const OSC3_DETUNE_ASYMMETRY: f32 = 1.0;
pub(in crate::modules::synth) const SUB_LEVEL_ACTIVE_THRESHOLD: f32 = 0.001;
pub(in crate::modules::synth) const SUB_OSC_FREQ_MULT: f32 = 0.5;
pub(in crate::modules::synth) const SUB_OSC_DUTY_CYCLE: f32 = 0.5;
pub(in crate::modules::synth) const NOISE_ACTIVE_THRESHOLD: f32 = 0.001;
pub(in crate::modules::synth) const NOISE_DUCK_OSC_THRESHOLD: f32 = 0.50;
pub(in crate::modules::synth) const NOISE_DUCK_OSC_SLOPE: f32 = 2.0;
pub(in crate::modules::synth) const SAW_UNISON_PAIR_GAIN: f32 = 0.68;
pub(in crate::modules::synth) const SAW_VOICE_HEADROOM: f32 = 0.68;
pub(in crate::modules::synth) const FUNDAMENTAL_DOMINANT_OSC1_GAIN: f32 = 1.25;
pub(in crate::modules::synth) const FUNDAMENTAL_DOMINANT_PAIR_GAIN: f32 = 0.35;
pub(in crate::modules::synth) const FUNDAMENTAL_DOMINANT_HEADROOM: f32 = 0.42;
pub(in crate::modules::synth) const KEYTRACK_REF_NOTE: f32 = 60.0;
pub(in crate::modules::synth) const PITCH_ST_EPSILON: f32 = 1e-4;
pub(in crate::modules::synth) const VEL_BRIGHT_BASE: f32 = 0.68;
pub(in crate::modules::synth) const VEL_BRIGHT_SCALE: f32 = 0.40;
pub(in crate::modules::synth) const MAX_VELOCITY_CLAMP: f32 = 1.25;
pub(in crate::modules::synth) const FILTER_ENV_VEL_BASE: f32 = 0.60;
pub(in crate::modules::synth) const FILTER_ENV_VEL_SCALE: f32 = 0.50;
pub(in crate::modules::synth) const VOICE_OUT_GAIN_SCALE: f32 = 0.3;

pub(super) const MAX_GAIN: f32 = 4.0;
pub(super) const MIN_POLYPHONY: usize = 1;
pub(super) const FILTER_ENV_AMOUNT_EPSILON: f32 = 1e-4;

const EXPLICIT_WAVEFORM_DIFF_EPSILON: f32 = 1.0e-4;
const MIN_ENV_TIME_SEC: f32 = 0.0001;
const MIN_CUTOFF_VEL_ST: f32 = -60.0;
const MAX_CUTOFF_VEL_ST: f32 = 60.0;
const MAX_SUB_LEVEL: f32 = 2.0;
const MAX_POLYPHONY: usize = 32;

const WAVEFORM_SQUARE_IDX: i32 = 1;
const WAVEFORM_TRIANGLE_IDX: i32 = 2;
const WAVEFORM_SINE_IDX: i32 = 3;

const PARAM_GAIN: &str = "gain";
const PARAM_VOL: &str = "vol";
const PARAM_VOLUME: &str = "volume";
const PARAM_LEVEL: &str = "level";
const PARAM_RES: &str = "res";
const PARAM_HOLD: &str = "hold";
const PARAM_FILTER_ATTACK: &str = "filter_attack";
const PARAM_FILTER_HOLD: &str = "filter_hold";
const PARAM_FILTER_DECAY: &str = "filter_decay";
const PARAM_FILTER_SUSTAIN: &str = "filter_sustain";
const PARAM_FILTER_RELEASE: &str = "filter_release";
const PARAM_FILTER_ENV_AMOUNT: &str = "filter_env_amount";
const PARAM_FILTER_KEYTRACK: &str = "filter_keytrack";
const PARAM_ATTACK_CURVE: &str = "attack_curve";
const PARAM_DECAY_CURVE: &str = "decay_curve";
const PARAM_RELEASE_CURVE: &str = "release_curve";
const PARAM_FILTER_ATTACK_CURVE: &str = "filter_attack_curve";
const PARAM_FILTER_DECAY_CURVE: &str = "filter_decay_curve";
const PARAM_FILTER_RELEASE_CURVE: &str = "filter_release_curve";
const PARAM_LEGATO: &str = "legato";
const PARAM_VEL_CURVE: &str = "vel_curve";
const PARAM_VEL_TO_AMP: &str = "vel_to_amp";
const PARAM_VEL_TO_CUTOFF: &str = "vel_to_cutoff";
const PARAM_VEL_TO_CUTOFF_ST: &str = "vel_to_cutoff_st";
const PARAM_VEL_TO_FILTER_ENV: &str = "vel_to_filter_env";
const PARAM_VEL_TO_ATTACK: &str = "vel_to_attack";
const PARAM_VEL_TO_SAMPLE_OFFSET: &str = "vel_to_sample_offset";
const PARAM_RELEASE_VEL_TO_RELEASE: &str = "release_vel_to_release";
const PARAM_OSC1_TYPE: &str = "osc1_type";
const PARAM_WAVEFORM: &str = "waveform";
const PARAM_OSC2_TYPE: &str = "osc2_type";
const PARAM_OSC3_TYPE: &str = "osc3_type";
const PARAM_SUB_LEVEL: &str = "sub_level";
const PARAM_SUB_OSC: &str = "sub_osc";
const PARAM_GLIDE: &str = "glide";
const PARAM_PORTAMENTO: &str = "portamento";
const PARAM_VOICES: &str = "voices";
const PARAM_POLYPHONY: &str = "polyphony";
const PARAM_MAX_VOICES: &str = "max_voices";
const PARAM_FILTER_TYPE: &str = "filter_type";
const PARAM_UNISON: &str = "unison";
const PARAM_OSC_DETUNE: &str = "osc_detune";
const PARAM_OSC_MIX: &str = "osc_mix";
const PARAM_MIX: &str = "mix";
const PARAM_VIBRATO_RATE: &str = "vibrato_rate";
const PARAM_VIBRATO_DEPTH: &str = "vibrato_depth";
const PARAM_VIBRATO_DELAY: &str = "vibrato_delay";
const PARAM_PITCH_ENV_AMOUNT: &str = "pitch_env_amount";
const PARAM_PITCH_ENV: &str = "pitch_env";
const PARAM_PITCH_ATTACK: &str = "pitch_attack";
const PARAM_PITCH_DECAY: &str = "pitch_decay";
const PARAM_PITCH_ENV_DECAY: &str = "pitch_env_decay";
const PARAM_PITCH_SUSTAIN: &str = "pitch_sustain";
const PARAM_PITCH_RELEASE: &str = "pitch_release";
const MAX_FILTER_TYPE_INDEX: f32 = 8.0;
const MAX_VIBRATO_RATE_HZ: f32 = 50.0;
const MAX_VIBRATO_DEPTH_ST: f32 = 12.0;
const MAX_VIBRATO_DELAY_SEC: f32 = 10.0;
const MAX_PITCH_ENV_SEMITONES: f32 = 48.0;
const MAX_PITCH_STAGE_SEC: f32 = 10.0;
const MAX_HOLD_TIME_SEC: f32 = 10.0;
const MIN_PITCH_DECAY_SEC: f32 = 0.001;
const MAX_ENV_TIME_SEC: f32 = 60.0;
const MAX_DRIVE_AMOUNT: f32 = 10.0;
const MAX_WAVE_IDX: f32 = 3.0;
const MAX_LFO_RATE_HZ: f32 = 200.0;

impl SynthNode {
    fn apply_sanitized_scalars(&mut self, s: &SynthState) {
        let max_fc = crate::constants::MAX_CUTOFF_HZ;
        for (slot, val, lo, hi) in [
            (&mut self.detune, s.detune, MIN_PAN, MAX_PAN),
            (&mut self.env_mod, s.env_mod, -max_fc, max_fc),
            (&mut self.attack, s.attack, ZERO_F32, MAX_ENV_TIME_SEC),
            (&mut self.decay, s.decay, ZERO_F32, MAX_ENV_TIME_SEC),
            (&mut self.sustain, s.sustain, ZERO_F32, UNIT_RATIO),
            (&mut self.release, s.release, ZERO_F32, MAX_ENV_TIME_SEC),
            (&mut self.spread, s.spread, -MAX_SUB_LEVEL, MAX_SUB_LEVEL),
            (&mut self.drive, s.drive, ZERO_F32, MAX_DRIVE_AMOUNT),
            (&mut self.noise, s.noise, ZERO_F32, MAX_GAIN),
            (&mut self.timbre, s.timbre, MIN_TIMBRE, MAX_TIMBRE),
            (&mut self.lfo_rate, s.lfo_rate, ZERO_F32, MAX_LFO_RATE_HZ),
            (&mut self.lfo_depth, s.lfo_depth, -MAX_GAIN, MAX_GAIN),
            (&mut self.lfo_shape, s.lfo_shape, ZERO_F32, MAX_WAVE_IDX),
            (&mut self.lfo_dest, s.lfo_dest, ZERO_F32, MAX_WAVE_IDX),
            (&mut self.lfo_sync, s.lfo_sync, ZERO_F32, UNIT_RATIO),
            (&mut self.pwm, s.pwm, ZERO_F32, UNIT_RATIO),
            (
                &mut self.pitch,
                s.pitch,
                -MPE_PITCH_BEND_RANGE_ST,
                MPE_PITCH_BEND_RANGE_ST,
            ),
            (
                &mut self.osc1_waveform,
                s.osc1_waveform,
                ZERO_F32,
                MAX_WAVE_IDX,
            ),
            (
                &mut self.osc2_waveform,
                s.osc2_waveform,
                ZERO_F32,
                MAX_WAVE_IDX,
            ),
            (
                &mut self.osc3_waveform,
                s.osc3_waveform,
                ZERO_F32,
                MAX_WAVE_IDX,
            ),
            (&mut self.pan, s.pan, MIN_PAN, MAX_PAN),
        ] {
            if val.is_finite() {
                *slot = val.clamp(lo, hi);
            }
        }
    }

    /// Applies a persisted [`SynthState`] snapshot to this node and updates active voices.
    pub fn apply_synth_state(&mut self, state: &SynthState) {
        if state.cutoff.is_finite() {
            let c = state.cutoff.clamp(
                crate::constants::MIN_CUTOFF_HZ,
                crate::constants::MAX_CUTOFF_HZ,
            );
            self.cutoff = c;
            self.last_cutoff_input = c;
        }
        if state.resonance.is_finite() {
            let r = state.resonance.clamp(ZERO_F32, MAX_GAIN);
            self.resonance = r;
            self.last_resonance_input = r;
        }
        self.midi_cutoff_override = None;
        self.midi_resonance_override = None;
        self.cutoff_smoother.set_immediate(self.cutoff);
        self.resonance_smoother.set_immediate(self.resonance);
        self.apply_sanitized_scalars(state);
        if state.gain.is_finite() {
            self.gain = state.gain.clamp(ZERO_F32, MAX_GAIN);
        }
        self.osc2_explicit =
            (self.osc2_waveform - self.osc1_waveform).abs() > EXPLICIT_WAVEFORM_DIFF_EPSILON;
        self.osc3_explicit = !((self.osc1_waveform - DEFAULT_OSC1_WAVEFORM).abs()
            <= CUSTOM_ADSR_DIFF_EPSILON
            && (self.osc3_waveform - DEFAULT_OSC3_WAVEFORM).abs() <= CUSTOM_ADSR_DIFF_EPSILON)
            && (self.osc3_waveform - self.osc1_waveform).abs() > EXPLICIT_WAVEFORM_DIFF_EPSILON;
        self.env_mod_explicit = (self.env_mod - DEFAULT_ENV_MOD_HZ).abs()
            > CUSTOM_ADSR_DIFF_EPSILON
            || self.filter_env_amount.abs() > FILTER_ENV_AMOUNT_EPSILON;
        self.pan_smoother.reset(self.pan);
        self.update_active_voice_params(self.sample_rate);
    }

    fn sync_constant_filter_inputs(&mut self, inputs: &SynthNodeInputs) {
        if inputs.cutoff.is_constant() {
            let raw_cutoff = inputs.cutoff.base();
            if raw_cutoff.is_finite() {
                let in_cutoff = raw_cutoff.clamp(
                    crate::constants::MIN_CUTOFF_HZ,
                    crate::constants::MAX_CUTOFF_HZ,
                );
                if let Some(override_cutoff) = self.midi_cutoff_override {
                    if (in_cutoff - self.last_cutoff_input).abs() > f32::EPSILON
                        && (in_cutoff - override_cutoff).abs() > f32::EPSILON
                    {
                        self.midi_cutoff_override = None;
                        self.last_cutoff_input = in_cutoff;
                        self.cutoff = in_cutoff;
                    } else {
                        self.cutoff = override_cutoff;
                    }
                } else {
                    self.cutoff = in_cutoff;
                    self.last_cutoff_input = in_cutoff;
                }
            }
        }
        if inputs.resonance.is_constant() {
            let raw_res = inputs.resonance.base();
            if raw_res.is_finite() {
                let in_res = raw_res.clamp(ZERO_F32, MAX_GAIN);
                if let Some(override_res) = self.midi_resonance_override {
                    if (in_res - self.last_resonance_input).abs() > f32::EPSILON
                        && (in_res - override_res).abs() > f32::EPSILON
                    {
                        self.midi_resonance_override = None;
                        self.last_resonance_input = in_res;
                        self.resonance = in_res;
                    } else {
                        self.resonance = override_res;
                    }
                } else {
                    self.resonance = in_res;
                    self.last_resonance_input = in_res;
                }
            }
        }
    }

    fn resolve_synced_osc_waveforms(&mut self, inputs: &SynthNodeInputs) -> (f32, f32, f32) {
        let in_env = inputs.env_mod.base();
        if in_env.is_finite() && (in_env - self.env_mod).abs() > CUSTOM_ADSR_DIFF_EPSILON {
            self.env_mod_explicit = true;
        }
        let in_osc1 = inputs.osc1_waveform.base();
        let in_osc2 = inputs.osc2_waveform.base();
        let in_osc3 = inputs.osc3_waveform.base();
        let osc1_changed =
            in_osc1.is_finite() && (in_osc1 - self.osc1_waveform).abs() > CUSTOM_ADSR_DIFF_EPSILON;
        let osc2_changed =
            in_osc2.is_finite() && (in_osc2 - self.osc2_waveform).abs() > CUSTOM_ADSR_DIFF_EPSILON;
        let osc3_changed =
            in_osc3.is_finite() && (in_osc3 - self.osc3_waveform).abs() > CUSTOM_ADSR_DIFF_EPSILON;
        if osc2_changed && in_osc1.is_finite() {
            self.osc2_explicit = (in_osc2 - in_osc1).abs() > EXPLICIT_WAVEFORM_DIFF_EPSILON;
        }
        if osc3_changed && in_osc1.is_finite() {
            self.osc3_explicit = (in_osc3 - in_osc1).abs() > EXPLICIT_WAVEFORM_DIFF_EPSILON;
        }
        let eff_osc2 = if osc1_changed && !osc2_changed && !self.osc2_explicit {
            in_osc1
        } else {
            in_osc2
        };
        let eff_osc3 = if osc1_changed && !osc3_changed && !self.osc3_explicit {
            if (in_osc1 - DEFAULT_OSC1_WAVEFORM).abs() <= CUSTOM_ADSR_DIFF_EPSILON {
                DEFAULT_OSC3_WAVEFORM
            } else {
                in_osc1
            }
        } else {
            in_osc3
        };
        (in_osc1, eff_osc2, eff_osc3)
    }

    pub(in crate::modules::synth) fn sync_parameters_from_inputs(
        &mut self,
        inputs: &SynthNodeInputs,
        sample_rate: f32,
    ) {
        let sr_changed = sample_rate > ZERO_F32
            && sample_rate.is_finite()
            && (sample_rate - self.sample_rate).abs() > 0.5;
        if sr_changed {
            self.sample_rate = sample_rate;
        }
        self.sync_constant_filter_inputs(inputs);
        let (eff_osc1, eff_osc2, eff_osc3) = self.resolve_synced_osc_waveforms(inputs);
        self.apply_sanitized_scalars(&SynthState {
            cutoff: self.cutoff,
            resonance: self.resonance,
            detune: inputs.detune.base(),
            env_mod: inputs.env_mod.base(),
            attack: inputs.attack.base(),
            decay: inputs.decay.base(),
            sustain: inputs.sustain.base(),
            release: inputs.release.base(),
            spread: inputs.spread.base(),
            drive: inputs.drive.base(),
            noise: inputs.noise.base(),
            timbre: inputs.timbre.base(),
            lfo_rate: inputs.lfo_rate.base(),
            lfo_depth: inputs.lfo_depth.base(),
            lfo_shape: inputs.lfo_shape.base(),
            lfo_dest: inputs.lfo_dest.base(),
            lfo_sync: inputs.lfo_sync.base(),
            pwm: inputs.pwm.base(),
            pitch: inputs.pitch.base(),
            osc1_waveform: eff_osc1,
            osc2_waveform: eff_osc2,
            osc3_waveform: eff_osc3,
            pan: inputs.pan.base(),
            gain: self.gain,
            pitch_env_amount: self.pitch_env_amount,
            pitch_attack: self.pitch_attack,
            pitch_decay: self.pitch_decay,
            pitch_sustain: self.pitch_sustain,
            pitch_release: self.pitch_release,
        });
        if inputs.gain.is_constant() && inputs.gain.base().is_finite() {
            self.gain = inputs.gain.base().clamp(ZERO_F32, MAX_GAIN);
        }
        self.pan_smoother.set_sample_rate(self.sample_rate);
        self.pan_smoother.set_target(self.pan);

        if self.smoothers_initialized {
            if sr_changed {
                self.cutoff_smoother
                    .set_alpha_from_time_constant_f32(SMOOTHER_TIME_SEC, self.sample_rate);
                self.resonance_smoother
                    .set_alpha_from_time_constant_f32(SMOOTHER_TIME_SEC, self.sample_rate);
            }
            self.cutoff_smoother.set_target(self.cutoff);
            self.resonance_smoother.set_target(self.resonance);
        } else {
            self.cutoff_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                self.cutoff,
                SMOOTHER_TIME_SEC,
                self.sample_rate,
            );
            self.resonance_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                self.resonance,
                SMOOTHER_TIME_SEC,
                self.sample_rate,
            );
            self.pan_smoother.reset(self.pan);
            self.smoothers_initialized = true;
        }

        self.update_active_voice_params(self.sample_rate);
    }

    pub fn reset_impl(&mut self) {
        let sr = self.sample_rate;
        for v in &mut self.voice_mgr.voices {
            *v = super::SynthVoice::default();
            v.set_sample_rate(sr);
        }
        self.voice_mgr.pending_midi.clear();
        self.voice_mgr.midi_scratch.clear();
        self.rng = fast_rands::StdRand::with_seed(DEFAULT_SYNTH_RNG_SEED);
        self.last_note = ZERO_F32;
        if self.midi_cutoff_override.take().is_some() {
            self.cutoff = self.last_cutoff_input;
        }
        if self.midi_resonance_override.take().is_some() {
            self.resonance = self.last_resonance_input;
        }
        self.cutoff_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
            self.cutoff,
            SMOOTHER_TIME_SEC,
            sr,
        );
        self.resonance_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
            self.resonance,
            SMOOTHER_TIME_SEC,
            sr,
        );
        self.pan_smoother.reset(self.pan);
        self.smoothers_initialized = false;
        self.dc_x = [ZERO_F32; STEREO_CHANNELS];
        self.dc_y = [ZERO_F32; STEREO_CHANNELS];
    }

    fn set_filter_or_velocity_parameter(&mut self, name: &str, v: f32) -> bool {
        match name {
            PARAM_HOLD => {
                self.hold = v.clamp(ZERO_F32, MAX_HOLD_TIME_SEC);
            }
            PARAM_FILTER_ATTACK => {
                self.filter_attack = v.max(MIN_ENV_TIME_SEC);
                self.has_custom_filter_adsr = true;
            }
            PARAM_FILTER_HOLD => {
                self.filter_hold = v.clamp(ZERO_F32, MAX_HOLD_TIME_SEC);
                self.has_custom_filter_hold = true;
            }
            PARAM_FILTER_DECAY => {
                self.filter_decay = v.max(MIN_ENV_TIME_SEC);
                self.has_custom_filter_adsr = true;
            }
            PARAM_FILTER_SUSTAIN => {
                self.filter_sustain = v.clamp(ZERO_F32, UNIT_RATIO);
                self.has_custom_filter_adsr = true;
            }
            PARAM_FILTER_RELEASE => {
                self.filter_release = v.max(MIN_ENV_TIME_SEC);
                self.has_custom_filter_adsr = true;
            }
            PARAM_FILTER_ENV_AMOUNT => {
                self.filter_env_amount = v;
                self.env_mod_explicit = true;
            }
            PARAM_FILTER_KEYTRACK => self.filter_keytrack = v.clamp(ZERO_F32, UNIT_RATIO),
            PARAM_ATTACK_CURVE => self.attack_curve = v.clamp(MIN_PAN, MAX_PAN),
            PARAM_DECAY_CURVE => self.decay_curve = v.clamp(MIN_PAN, MAX_PAN),
            PARAM_RELEASE_CURVE => self.release_curve = v.clamp(MIN_PAN, MAX_PAN),
            PARAM_FILTER_ATTACK_CURVE => self.filter_attack_curve = v.clamp(MIN_PAN, MAX_PAN),
            PARAM_FILTER_DECAY_CURVE => self.filter_decay_curve = v.clamp(MIN_PAN, MAX_PAN),
            PARAM_FILTER_RELEASE_CURVE => self.filter_release_curve = v.clamp(MIN_PAN, MAX_PAN),
            PARAM_LEGATO => {
                self.legato = v >= BOOL_SWITCH_THRESHOLD;
                self.voice_mgr.legato = self.legato;
            }
            PARAM_VEL_CURVE => self.velocity_matrix.vel_curve = v.clamp(MIN_PAN, MAX_PAN),
            PARAM_VEL_TO_AMP => self.velocity_matrix.vel_to_amp = v.clamp(ZERO_F32, UNIT_RATIO),
            PARAM_VEL_TO_CUTOFF | PARAM_VEL_TO_CUTOFF_ST => {
                self.velocity_matrix.vel_to_cutoff_st =
                    v.clamp(MIN_CUTOFF_VEL_ST, MAX_CUTOFF_VEL_ST);
            }
            PARAM_VEL_TO_FILTER_ENV => {
                self.velocity_matrix.vel_to_filter_env = v.clamp(MIN_PAN, MAX_PAN);
            }
            PARAM_VEL_TO_ATTACK => self.velocity_matrix.vel_to_attack = v.clamp(MIN_PAN, MAX_PAN),
            PARAM_VEL_TO_SAMPLE_OFFSET => {
                self.velocity_matrix.vel_to_sample_offset = v.clamp(MIN_PAN, MAX_PAN);
            }
            PARAM_RELEASE_VEL_TO_RELEASE => {
                self.velocity_matrix.release_vel_to_release = v.clamp(MIN_PAN, MAX_PAN);
            }
            _ => return false,
        }
        true
    }

    #[must_use]
    pub fn extra_parameters_impl(&self) -> alloc::vec::Vec<crate::graph::ParameterDefinition> {
        use crate::graph::ParameterDefinition;
        alloc::vec![
            ParameterDefinition::new(PARAM_HOLD, "Hold", ZERO_F32, MAX_HOLD_TIME_SEC, ZERO_F32)
                .with_unit("s"),
            ParameterDefinition::new(
                PARAM_FILTER_HOLD,
                "Filter Hold",
                ZERO_F32,
                MAX_HOLD_TIME_SEC,
                ZERO_F32,
            )
            .with_unit("s"),
        ]
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        let Some(v) = value.as_control() else {
            return;
        };
        if !v.is_finite() {
            return;
        }
        if self.set_filter_or_velocity_parameter(name, v) {
            return;
        }
        match name {
            PARAM_GAIN | PARAM_VOL | PARAM_VOLUME | PARAM_LEVEL => {
                self.gain = v.clamp(ZERO_F32, MAX_GAIN);
            }
            Self::PARAM_CUTOFF => {
                self.cutoff = v;
                self.last_cutoff_input = v;
                self.midi_cutoff_override = None;
                self.cutoff_smoother.set_target(v);
            }
            Self::PARAM_RESONANCE | PARAM_RES => {
                self.resonance = v;
                self.last_resonance_input = v;
                self.midi_resonance_override = None;
                self.resonance_smoother.set_target(v);
            }
            Self::PARAM_DETUNE | PARAM_OSC_DETUNE => self.detune = v,
            Self::PARAM_ENV_MOD => {
                self.env_mod = v;
                self.env_mod_explicit = true;
            }
            Self::PARAM_ATTACK => self.attack = v.max(MIN_ENV_TIME_SEC),
            Self::PARAM_DECAY => self.decay = v.max(MIN_ENV_TIME_SEC),
            Self::PARAM_SUSTAIN => self.sustain = v.clamp(ZERO_F32, UNIT_RATIO),
            Self::PARAM_RELEASE => self.release = v.max(MIN_ENV_TIME_SEC),
            Self::PARAM_SPREAD => self.spread = v,
            Self::PARAM_DRIVE => self.drive = v,
            Self::PARAM_NOISE => self.noise = v,
            Self::PARAM_TIMBRE => self.timbre = v,
            Self::PARAM_LFO_RATE => self.lfo_rate = v,
            Self::PARAM_LFO_DEPTH => self.lfo_depth = v,
            Self::PARAM_LFO_SHAPE => self.lfo_shape = v,
            Self::PARAM_LFO_DEST => self.lfo_dest = v,
            Self::PARAM_LFO_SYNC => self.lfo_sync = v,
            Self::PARAM_PWM => self.pwm = v,
            Self::PARAM_PITCH => self.pitch = v,
            Self::PARAM_OSC1_WAVEFORM | PARAM_OSC1_TYPE | PARAM_WAVEFORM => {
                self.osc1_waveform = v;
                if !self.osc2_explicit {
                    self.osc2_waveform = v;
                }
                if !self.osc3_explicit {
                    self.osc3_waveform =
                        if (v - DEFAULT_OSC1_WAVEFORM).abs() <= CUSTOM_ADSR_DIFF_EPSILON {
                            DEFAULT_OSC3_WAVEFORM
                        } else {
                            v
                        };
                }
            }
            Self::PARAM_OSC2_WAVEFORM | PARAM_OSC2_TYPE => {
                self.osc2_waveform = v;
                self.osc2_explicit =
                    (v - self.osc1_waveform).abs() > EXPLICIT_WAVEFORM_DIFF_EPSILON;
            }
            Self::PARAM_OSC3_WAVEFORM | PARAM_OSC3_TYPE => {
                self.osc3_waveform = v;
                self.osc3_explicit =
                    (v - self.osc1_waveform).abs() > EXPLICIT_WAVEFORM_DIFF_EPSILON;
            }
            PARAM_SUB_LEVEL | PARAM_SUB_OSC => {
                self.sub_level = v.clamp(ZERO_F32, MAX_SUB_LEVEL);
                self.sub_explicit = true;
            }
            PARAM_GLIDE | PARAM_PORTAMENTO => self.glide = v.clamp(MIN_GLIDE_SEC, MAX_GLIDE_SEC),
            Self::PARAM_PAN => self.pan = v.clamp(MIN_PAN, MAX_PAN),
            PARAM_VOICES | PARAM_POLYPHONY | PARAM_MAX_VOICES => {
                let count = ((v + ROUND_HALF_OFFSET) as usize).clamp(MIN_POLYPHONY, MAX_POLYPHONY);
                self.max_voices = count;
                self.voice_mgr.max_voices = count;
                let pool_size = count + VOICE_POOL_HEADROOM;
                let sr = self.sample_rate;
                self.voice_mgr.voices.resize_with(pool_size, || {
                    let mut voice = super::SynthVoice::default();
                    voice.set_sample_rate(sr);
                    voice
                });
            }
            PARAM_FILTER_TYPE => self.filter_type = v.clamp(ZERO_F32, MAX_FILTER_TYPE_INDEX),
            PARAM_UNISON => self.unison = v.clamp(ZERO_F32, UNIT_RATIO),
            PARAM_OSC_MIX | PARAM_MIX => self.osc_mix = v.clamp(ZERO_F32, UNIT_RATIO),
            PARAM_VIBRATO_RATE => self.vibrato_rate = v.clamp(ZERO_F32, MAX_VIBRATO_RATE_HZ),
            PARAM_VIBRATO_DEPTH => self.vibrato_depth = v.clamp(ZERO_F32, MAX_VIBRATO_DEPTH_ST),
            PARAM_VIBRATO_DELAY => self.vibrato_delay = v.clamp(ZERO_F32, MAX_VIBRATO_DELAY_SEC),
            PARAM_PITCH_ENV_AMOUNT | PARAM_PITCH_ENV => {
                self.pitch_env_amount = v.clamp(-MAX_PITCH_ENV_SEMITONES, MAX_PITCH_ENV_SEMITONES);
            }
            PARAM_PITCH_ATTACK => self.pitch_attack = v.clamp(ZERO_F32, MAX_PITCH_STAGE_SEC),
            PARAM_PITCH_DECAY | PARAM_PITCH_ENV_DECAY => {
                self.pitch_decay = v.clamp(MIN_PITCH_DECAY_SEC, MAX_PITCH_STAGE_SEC);
            }
            PARAM_PITCH_SUSTAIN => self.pitch_sustain = v.clamp(ZERO_F32, UNIT_RATIO),
            PARAM_PITCH_RELEASE => {
                self.pitch_release = v.clamp(MIN_PITCH_DECAY_SEC, MAX_PITCH_STAGE_SEC);
            }
            _ => crate::logging::debug!("SynthNode ignores unknown parameter {name}"),
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        use crate::graph::DataValue;
        let v = match name {
            PARAM_GAIN | PARAM_VOL | PARAM_VOLUME | PARAM_LEVEL => self.gain,
            Self::PARAM_CUTOFF => self.cutoff,
            Self::PARAM_RESONANCE | PARAM_RES => self.resonance,
            Self::PARAM_DETUNE | PARAM_OSC_DETUNE => self.detune,
            PARAM_FILTER_TYPE => self.filter_type,
            PARAM_UNISON => self.unison,
            PARAM_OSC_MIX | PARAM_MIX => self.osc_mix,
            PARAM_VIBRATO_RATE => self.vibrato_rate,
            PARAM_VIBRATO_DEPTH => self.vibrato_depth,
            PARAM_VIBRATO_DELAY => self.vibrato_delay,
            PARAM_PITCH_ENV_AMOUNT | PARAM_PITCH_ENV => self.pitch_env_amount,
            PARAM_PITCH_ATTACK => self.pitch_attack,
            PARAM_PITCH_DECAY | PARAM_PITCH_ENV_DECAY => self.pitch_decay,
            PARAM_PITCH_SUSTAIN => self.pitch_sustain,
            PARAM_PITCH_RELEASE => self.pitch_release,
            Self::PARAM_ENV_MOD => self.env_mod,
            Self::PARAM_ATTACK => self.attack,
            PARAM_HOLD => self.hold,
            Self::PARAM_DECAY => self.decay,
            Self::PARAM_SUSTAIN => self.sustain,
            Self::PARAM_RELEASE => self.release,
            PARAM_FILTER_ATTACK => self.filter_attack,
            PARAM_FILTER_HOLD => self.filter_hold,
            PARAM_FILTER_DECAY => self.filter_decay,
            PARAM_FILTER_SUSTAIN => self.filter_sustain,
            PARAM_FILTER_RELEASE => self.filter_release,
            PARAM_FILTER_ENV_AMOUNT => self.filter_env_amount,
            PARAM_FILTER_KEYTRACK => self.filter_keytrack,
            PARAM_ATTACK_CURVE => self.attack_curve,
            PARAM_DECAY_CURVE => self.decay_curve,
            PARAM_RELEASE_CURVE => self.release_curve,
            PARAM_FILTER_ATTACK_CURVE => self.filter_attack_curve,
            PARAM_FILTER_DECAY_CURVE => self.filter_decay_curve,
            PARAM_FILTER_RELEASE_CURVE => self.filter_release_curve,
            PARAM_LEGATO => {
                if self.legato {
                    UNIT_RATIO
                } else {
                    ZERO_F32
                }
            }
            PARAM_VEL_CURVE => self.velocity_matrix.vel_curve,
            PARAM_VEL_TO_AMP => self.velocity_matrix.vel_to_amp,
            PARAM_VEL_TO_CUTOFF | PARAM_VEL_TO_CUTOFF_ST => self.velocity_matrix.vel_to_cutoff_st,
            PARAM_VEL_TO_FILTER_ENV => self.velocity_matrix.vel_to_filter_env,
            PARAM_VEL_TO_ATTACK => self.velocity_matrix.vel_to_attack,
            PARAM_VEL_TO_SAMPLE_OFFSET => self.velocity_matrix.vel_to_sample_offset,
            PARAM_RELEASE_VEL_TO_RELEASE => self.velocity_matrix.release_vel_to_release,
            Self::PARAM_SPREAD => self.spread,
            Self::PARAM_DRIVE => self.drive,
            Self::PARAM_NOISE => self.noise,
            Self::PARAM_TIMBRE => self.timbre,
            Self::PARAM_LFO_RATE => self.lfo_rate,
            Self::PARAM_LFO_DEPTH => self.lfo_depth,
            Self::PARAM_LFO_SHAPE => self.lfo_shape,
            Self::PARAM_LFO_DEST => self.lfo_dest,
            Self::PARAM_LFO_SYNC => self.lfo_sync,
            Self::PARAM_PWM => self.pwm,
            Self::PARAM_PITCH => self.pitch,
            Self::PARAM_OSC1_WAVEFORM | PARAM_OSC1_TYPE | PARAM_WAVEFORM => self.osc1_waveform,
            Self::PARAM_OSC2_WAVEFORM | PARAM_OSC2_TYPE => self.osc2_waveform,
            Self::PARAM_OSC3_WAVEFORM | PARAM_OSC3_TYPE => self.osc3_waveform,
            PARAM_SUB_LEVEL | PARAM_SUB_OSC => self.sub_level,
            PARAM_GLIDE | PARAM_PORTAMENTO => self.glide,
            Self::PARAM_PAN => self.pan,
            PARAM_VOICES | PARAM_POLYPHONY | PARAM_MAX_VOICES => self.max_voices as f32,
            _ => return None,
        };
        Some(DataValue::Control(v))
    }

    pub(in crate::modules::synth) fn ensure_param_indices(&mut self, context: &ProcessContext<'_>) {
        if !self.param_indices_checked {
            self.cutoff_idx =
                context.get_parameter_index(&ParameterId::Standard(StandardParameter::Cutoff));
            self.resonance_idx =
                context.get_parameter_index(&ParameterId::Standard(StandardParameter::Resonance));
            self.param_indices_checked = true;
        }
    }

    #[must_use]
    pub(in crate::modules::synth) const fn resolve_waveform(value: f32) -> Waveform {
        match (value + ROUND_HALF_OFFSET) as i32 {
            WAVEFORM_SQUARE_IDX => Waveform::Square,
            WAVEFORM_TRIANGLE_IDX => Waveform::Triangle,
            WAVEFORM_SINE_IDX => Waveform::Sine,
            _ => Waveform::Saw,
        }
    }

    pub(in crate::modules::synth) fn apply_gain_modulation(
        o_raw: &mut [f32],
        gain_param: crate::graph::Param<'_>,
        frames: usize,
        channels: usize,
    ) {
        if channels == 0 {
            return;
        }
        let max_frames = frames.min(o_raw.len() / channels);
        for frame_idx in 0..max_frames {
            let raw_g = gain_param.at(frame_idx);
            let g = if raw_g.is_finite() {
                raw_g.clamp(ZERO_F32, MAX_GAIN)
            } else {
                ZERO_F32
            };
            let base = frame_idx * channels;
            for sample in &mut o_raw[base..base + channels] {
                *sample *= g;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataValue, GraphNode};

    const TEST_MAX_VOICES: usize = 4;
    const TEST_GAIN_VALUE: f32 = 0.25;
    const GAIN_ROUNDTRIP_EPS: f32 = 1.0e-6;

    #[test]
    fn synth_node_exposes_gain_parameter_metadata_and_roundtrips_aliases() {
        let mut node = SynthNode::new(TEST_MAX_VOICES);
        let def = node.definition();
        assert!(
            def.inputs.iter().any(|p| p.name == PARAM_GAIN),
            "SynthNode::definition().inputs must expose `gain` for modulation cables"
        );
        let params = node.parameters();
        let gain_defs: alloc::vec::Vec<_> =
            params.iter().filter(|d| d.name == PARAM_GAIN).collect();
        assert_eq!(gain_defs.len(), 1, "`gain` must appear exactly once");
        let gain_def = gain_defs[0];
        assert!((gain_def.min - ZERO_F32).abs() < GAIN_ROUNDTRIP_EPS);
        assert!((gain_def.max - MAX_GAIN).abs() < GAIN_ROUNDTRIP_EPS);
        assert!((gain_def.default - DEFAULT_GAIN).abs() < GAIN_ROUNDTRIP_EPS);

        for alias in [PARAM_GAIN, PARAM_VOL, PARAM_VOLUME, PARAM_LEVEL] {
            node.set_parameter(alias, DataValue::Control(TEST_GAIN_VALUE));
            let got = node
                .get_parameter(alias)
                .and_then(|v| v.as_control())
                .expect("SynthNode::get_parameter must return Control value");
            assert!((got - TEST_GAIN_VALUE).abs() < GAIN_ROUNDTRIP_EPS);
        }
    }

    #[test]
    fn synth_node_rejects_non_finite_parameters_and_resets_prng_deterministically() {
        const TEST_SPREAD: f32 = 0.6;
        let mut node = SynthNode::new(TEST_MAX_VOICES);
        node.set_parameter(PARAM_GAIN, DataValue::Control(TEST_GAIN_VALUE));
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            node.set_parameter(PARAM_GAIN, DataValue::Control(bad));
            let got = node
                .get_parameter(PARAM_GAIN)
                .and_then(|v| v.as_control())
                .expect("gain remains Control");
            assert!(got.is_finite() && (got - TEST_GAIN_VALUE).abs() < GAIN_ROUNDTRIP_EPS);
        }

        node.set_parameter(SynthNode::PARAM_SPREAD, DataValue::Control(TEST_SPREAD));
        let mut fresh = SynthNode::new(TEST_MAX_VOICES);
        fresh.set_parameter(SynthNode::PARAM_SPREAD, DataValue::Control(TEST_SPREAD));

        let warmup_pan = node.random_pan();
        assert!(warmup_pan.is_finite());
        node.reset();

        for _ in 0..TEST_MAX_VOICES {
            assert_eq!(node.random_pan(), fresh.random_pan());
        }
    }
}
