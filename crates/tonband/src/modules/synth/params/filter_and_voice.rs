//! Sub-block MIDI dispatch, filter envelope cutoff evaluation, dual-SVF coefficient cache,
//! voice parameter hydration, and scalar voice rendering for [`SynthNode`].

use super::{
    super::{
        DEFAULT_DECAY_RELEASE_CURVE, FilterEnvMod, FilterInputs, LFO_DEST_FILTER, MAX_PWM,
        MAX_TIMBRE, MIN_PWM, MIN_TIMBRE, SMOOTHER_TIME_SEC, SynthNode, SynthRenderContext,
        SynthVoice, SynthVoiceParams, TIMBRE_CUTOFF_BOOST, TIMBRE_RES_SCALE, VoiceFilterMod,
    },
    BOOL_SWITCH_THRESHOLD, CUSTOM_ADSR_DIFF_EPSILON, DC_BLOCK_POLE_HZ, DC_SILENCE_EPSILON,
    DEFAULT_ATTACK_SEC, DEFAULT_DECAY_SEC, DEFAULT_RELEASE_SEC, DEFAULT_SUSTAIN_LEVEL,
    DETUNE_CLAMP_SCALE, DETUNE_NONLINEAR_THRESHOLD, FILTER_ENV_AMOUNT_EPSILON, FILTER_ENV_VEL_BASE,
    FILTER_ENV_VEL_SCALE, GLIDE_ACTIVE_EPSILON, KEYTRACK_REF_NOTE, LFO_DEPTH_ACTIVE_THRESHOLD,
    MAX_GAIN, MAX_GLIDE_SEC, MAX_PAN, MAX_VELOCITY_CLAMP, MIN_GLIDE_SEC, MIN_PAN, MIN_POLYPHONY,
    OSC2_DETUNE_ASYMMETRY, OSC3_DETUNE_ASYMMETRY, PITCH_ST_EPSILON, PURE_SINE_MOD_EPSILON,
    ROUND_HALF_OFFSET, STEREO_CHANNELS, UNIT_RATIO, VEL_BRIGHT_BASE, VEL_BRIGHT_SCALE,
    VOICE_OUT_GAIN_SCALE, ZERO_F32,
};
use crate::{
    data_model::Waveform, dsp::soft_clip, fast_math::ext::FastMathExt,
    modules::voice_manager::Voice,
};

const NORMALIZED_CUTOFF_MOD_LIMIT: f32 = 1.05;
const CUTOFF_MOD_OCTAVES: f32 = 3.0;
const LFO_FILTER_MOD_OCTAVES: f32 = 2.5;
const DEFAULT_ENV_CUTOFF_KNEE_HZ: f32 = 600.0;
const MAX_SEMITONE_FILTER_ENV_AMOUNT: f32 = 96.0;
const MAX_FILTER_ENV_SEMITONES_SAFE: f32 = 120.0;

const RES_MIN_THRESHOLD: f32 = 0.01;
const BUTTERWORTH_Q: f32 = 0.707_106_77;
const RES_KNEE: f32 = 1.0;
const RES_LINEAR_SLOPE: f32 = 1.5;
const RES_QUAD_SLOPE: f32 = 3.8;
const RES_KNEE_Q: f32 = 6.007_107;
const RES_HIGH_SLOPE: f32 = 5.0;
const MAX_RESONANCE_Q: f32 = 30.0;

const MONO_VOICE_HEADROOM_BOOST: f32 = 1.8;
const GLIDE_TIME_SCALE: f32 = 0.25;
const DRIVE_GAIN_SCALE: f32 = 5.0;
const UNISON_DETUNE_SCALE: f32 = 0.012;
const DETUNE_TO_SEMITONES_SCALE: f32 = 4.6;
const CC_RESONANCE_CONTROLLER: u8 = 71;
const CC_CUTOFF_CONTROLLER: u8 = 74;
const CC_CUTOFF_FREQ_SPAN: f32 = 1000.0;
const FILTER_TYPE_HIGHPASS_IDX: i32 = 1;
const FILTER_TYPE_BANDPASS_IDX: i32 = 2;
const FILTER_TYPE_NOTCH_IDX: i32 = 3;
/// Smooth `C∞` per-voice saturation ceiling (`1.2 * tanh(x / 1.2)`), avoiding the sharp
/// `|f''| = 20` knee discontinuity of [`crate::dsp::soft_clip`] at `±0.9` when resonant
/// filter peaks or stacked oscillators cross `±0.9`, while keeping small-signal gain unity.
const VOICE_SAT_CEILING: f32 = 1.2;
const VOICE_SAT_INV_CEILING: f32 = 1.0 / VOICE_SAT_CEILING;
#[cfg(feature = "simd")]
const SOFT_CLIP_SIMD_LANES: usize = 8;

impl SynthNode {
    /// Smooth `C∞` per-voice saturation (`VOICE_SAT_CEILING * tanh(x / VOICE_SAT_CEILING)`).
    #[inline(always)]
    #[must_use]
    pub(in crate::modules::synth) fn saturate_voice_scalar(x: f32) -> f32 {
        crate::fast_math::fast_tanh(x * VOICE_SAT_INV_CEILING) * VOICE_SAT_CEILING
    }

    /// Vectorized 8-lane counterpart of [`Self::saturate_voice_scalar`].
    #[cfg(feature = "simd")]
    #[inline(always)]
    #[must_use]
    pub(in crate::modules::synth) fn saturate_voice_vec(x: wide::f32x8) -> wide::f32x8 {
        crate::fast_math::fast_tanh_f32x8(x * wide::f32x8::splat(VOICE_SAT_INV_CEILING))
            * wide::f32x8::splat(VOICE_SAT_CEILING)
    }

    pub(in crate::modules::synth) fn dispatch_subblock_midi_events(
        &mut self,
        events_at_start: &[crate::events::TimedMidiEvent],
        sample_rate: f32,
    ) {
        for &timed_ev in events_at_start {
            if let crate::events::MidiEvent::ControlChange {
                controller, value, ..
            } = timed_ev.event
                && value.is_finite()
            {
                if controller
                    == crate::modules::sequencer::engine::SequencerEngine::CC_PORTAMENTO_TIME
                {
                    self.glide = value.clamp(MIN_GLIDE_SEC, MAX_GLIDE_SEC);
                } else if controller
                    == crate::modules::sequencer::engine::SequencerEngine::CC_PORTAMENTO_SWITCH
                {
                    self.legato = value >= BOOL_SWITCH_THRESHOLD;
                } else if controller == CC_RESONANCE_CONTROLLER {
                    let res = value.clamp(ZERO_F32, UNIT_RATIO);
                    self.resonance = res;
                    self.midi_resonance_override = Some(res);
                    self.resonance_smoother.set_target(self.resonance);
                } else if controller == CC_CUTOFF_CONTROLLER {
                    let cutoff_hz = (crate::constants::MIN_CUTOFF_HZ
                        * libm::powf(CC_CUTOFF_FREQ_SPAN, value.clamp(ZERO_F32, UNIT_RATIO)))
                    .clamp(
                        crate::constants::MIN_CUTOFF_HZ,
                        crate::constants::MAX_CUTOFF_HZ,
                    );
                    self.cutoff = cutoff_hz;
                    self.midi_cutoff_override = Some(cutoff_hz);
                    self.cutoff_smoother.set_target(self.cutoff);
                }
            }
        }
        self.voice_mgr.legato = self.legato;
        for &timed_ev in events_at_start {
            if let crate::events::MidiEvent::NoteOn { note, velocity, .. } = timed_ev.event
                && velocity > ZERO_F32
            {
                let any_sounding = self.voice_mgr.voices.iter().any(|v| !v.is_idle());
                if !any_sounding {
                    self.cutoff_smoother.set_immediate(self.cutoff);
                    self.resonance_smoother.set_immediate(self.resonance);
                    self.pan_smoother.reset(self.pan);
                }
                let start_note = if any_sounding
                    && self.glide > GLIDE_ACTIVE_EPSILON
                    && self.last_note > ZERO_F32
                {
                    self.last_note
                } else {
                    f32::from(note)
                };
                for v in &mut self.voice_mgr.voices {
                    if v.is_idle() {
                        v.current_note = start_note;
                    }
                }
                self.last_note = f32::from(note);
            }
            let pan = self.random_pan();
            self.voice_mgr
                .process_midi_event(timed_ev.event, sample_rate, pan);
        }
        self.update_active_voice_params(sample_rate);
    }

    pub(in crate::modules::synth) fn finalize_output_buffer(
        &mut self,
        out_buf: &mut crate::graph::AudioBuffer,
        frames: usize,
        channels: usize,
        has_active: bool,
    ) {
        if !has_active
            && self.dc_x[0].abs() < DC_SILENCE_EPSILON
            && self.dc_x[1].abs() < DC_SILENCE_EPSILON
            && self.dc_y[0].abs() < DC_SILENCE_EPSILON
            && self.dc_y[1].abs() < DC_SILENCE_EPSILON
        {
            out_buf.silent = true;
            self.pan_smoother.advance_by(frames);
            self.dc_x = [ZERO_F32; STEREO_CHANNELS];
            self.dc_y = [ZERO_F32; STEREO_CHANNELS];
            return;
        }

        if channels == STEREO_CHANNELS {
            crate::graph::buffers::audio_buffer::apply_smoothed_stereo_balance(
                out_buf.as_raw_mut(),
                &mut self.pan_smoother,
            );
        } else {
            self.pan_smoother.advance_by(frames);
        }
        let dc_block_coeff = (-core::f32::consts::TAU * DC_BLOCK_POLE_HZ
            / self.sample_rate.max(UNIT_RATIO))
        .fast_exp();
        let o_raw = out_buf.as_raw_mut();
        if channels == STEREO_CHANNELS {
            let [mut dc_x0, mut dc_x1] = self.dc_x;
            let [mut dc_y0, mut dc_y1] = self.dc_y;
            let total_samples = (frames * STEREO_CHANNELS).min(o_raw.len());
            for frame in o_raw[..total_samples].as_chunks_mut::<STEREO_CHANNELS>().0 {
                let in0 = frame[0];
                let out0 = in0 - dc_x0 + dc_block_coeff * dc_y0;
                dc_x0 = in0;
                let clean0 = if out0.is_finite() { out0 } else { ZERO_F32 };
                dc_y0 = clean0;
                frame[0] = clean0;

                let in1 = frame[1];
                let out1 = in1 - dc_x1 + dc_block_coeff * dc_y1;
                dc_x1 = in1;
                let clean1 = if out1.is_finite() { out1 } else { ZERO_F32 };
                dc_y1 = clean1;
                frame[1] = clean1;
            }
            self.dc_x = [dc_x0, dc_x1];
            self.dc_y = [dc_y0, dc_y1];
            Self::soft_clip_slice_in_place(&mut o_raw[..total_samples]);
        } else {
            let ch_max = channels.min(STEREO_CHANNELS);
            for f in 0..frames {
                for c in 0..ch_max {
                    let idx = f * channels + c;
                    let in_val = o_raw[idx];
                    let out_val = in_val - self.dc_x[c] + dc_block_coeff * self.dc_y[c];
                    self.dc_x[c] = in_val;
                    let clean = if out_val.is_finite() {
                        out_val
                    } else {
                        ZERO_F32
                    };
                    self.dc_y[c] = clean;
                    o_raw[idx] = soft_clip(clean);
                }
            }
        }
    }

    #[inline]
    fn soft_clip_slice_in_place(samples: &mut [f32]) {
        #[cfg(feature = "simd")]
        {
            let (chunks, rem) = samples.as_chunks_mut::<SOFT_CLIP_SIMD_LANES>();
            for chunk in chunks {
                let clipped = crate::dsp::soft_clip_vec(wide::f32x8::from_array(*chunk));
                *chunk = clipped.into();
            }
            for s in rem {
                *s = soft_clip(*s);
            }
        }
        #[cfg(not(feature = "simd"))]
        {
            for s in samples {
                *s = soft_clip(*s);
            }
        }
    }

    /// Updates the node sample rate and propagates it to all smoothers and voice oscillators.
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if !(sample_rate > ZERO_F32 && sample_rate.is_finite()) {
            return;
        }
        self.sample_rate = sample_rate;
        self.cutoff_smoother
            .set_alpha_from_time_constant_f32(SMOOTHER_TIME_SEC, sample_rate);
        self.resonance_smoother
            .set_alpha_from_time_constant_f32(SMOOTHER_TIME_SEC, sample_rate);
        self.pan_smoother.set_sample_rate(sample_rate);
        for voice in &mut self.voice_mgr.voices {
            voice.set_sample_rate(sample_rate);
        }
        self.update_active_voice_params(sample_rate);
    }

    /// Activates the node at `sample_rate` and synchronizes all voice oscillators and envelopes.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::f64_to_f32_soft_free(sample_rate);
        if sr > ZERO_F32 && sr.is_finite() {
            self.set_sample_rate(sr);
        }
    }

    pub(in crate::modules::synth) fn update_active_voice_params(&mut self, sample_rate: f32) {
        self.voice_mgr.legato = self.legato;
        self.voice_mgr.max_voices = self.max_voices.max(MIN_POLYPHONY);
        let use_custom_filter = self.has_custom_filter_adsr
            || (self.filter_attack - DEFAULT_ATTACK_SEC).abs() > CUSTOM_ADSR_DIFF_EPSILON
            || (self.filter_decay - DEFAULT_DECAY_SEC).abs() > CUSTOM_ADSR_DIFF_EPSILON
            || (self.filter_sustain - DEFAULT_SUSTAIN_LEVEL).abs() > CUSTOM_ADSR_DIFF_EPSILON
            || (self.filter_release - DEFAULT_RELEASE_SEC).abs() > CUSTOM_ADSR_DIFF_EPSILON;
        let (f_atk, f_dec, f_sus, f_rel) = if use_custom_filter {
            (
                self.filter_attack,
                self.filter_decay,
                self.filter_sustain,
                self.filter_release,
            )
        } else {
            (self.attack, self.decay, self.sustain, self.release)
        };
        let f_hold = if self.has_custom_filter_hold {
            self.filter_hold
        } else if use_custom_filter {
            ZERO_F32
        } else {
            self.hold
        };
        let use_amp_curve = self.hold > ZERO_F32
            || self.attack_curve.abs() > CUSTOM_ADSR_DIFF_EPSILON
            || (self.decay_curve - DEFAULT_DECAY_RELEASE_CURVE).abs() > CUSTOM_ADSR_DIFF_EPSILON
            || (self.release_curve - DEFAULT_DECAY_RELEASE_CURVE).abs() > CUSTOM_ADSR_DIFF_EPSILON;
        let filter_type = match (self.filter_type + ROUND_HALF_OFFSET) as i32 {
            FILTER_TYPE_HIGHPASS_IDX => crate::dsp::FilterType::Highpass,
            FILTER_TYPE_BANDPASS_IDX => crate::dsp::FilterType::Bandpass,
            FILTER_TYPE_NOTCH_IDX => crate::dsp::FilterType::Notch,
            _ => crate::dsp::FilterType::Lowpass,
        };
        for voice in &mut self.voice_mgr.voices {
            voice.set_sample_rate(sample_rate);
            voice.filter.filter_type = filter_type;
            voice.filter2.filter_type = filter_type;
            voice.velocity_matrix = self.velocity_matrix;
            voice.vel_mod = self.velocity_matrix.evaluate_midi_velocity(voice.velocity);
            let scaled_atk = self.attack * voice.vel_mod.attack_mult;
            let scaled_rel = self.release * voice.vel_mod.release_mult;
            voice.env.set_params(
                scaled_atk,
                self.decay,
                self.sustain,
                scaled_rel,
                sample_rate,
            );
            voice.use_amp_curve_env = use_amp_curve;
            if use_amp_curve {
                voice.amp_curve_env.set_curves(
                    self.attack_curve,
                    self.decay_curve,
                    self.release_curve,
                );
                voice.amp_curve_env.set_stages(
                    (ZERO_F32, self.hold),
                    (scaled_atk, self.decay, self.sustain, scaled_rel),
                    sample_rate,
                );
            }
            voice.filter_env.set_curves(
                self.filter_attack_curve,
                self.filter_decay_curve,
                self.filter_release_curve,
            );
            voice.filter_env.set_stages(
                (ZERO_F32, f_hold),
                (
                    f_atk * voice.vel_mod.attack_mult,
                    f_dec,
                    f_sus,
                    f_rel * voice.vel_mod.release_mult,
                ),
                sample_rate,
            );
            voice.pitch_env.set_params(
                self.pitch_attack,
                self.pitch_decay,
                self.pitch_sustain,
                self.pitch_release,
                sample_rate,
            );
        }
    }

    #[inline]
    #[must_use]
    pub(in crate::modules::synth) fn evaluate_modulated_cutoff(
        base_cutoff: f32,
        cutoff_in_mod: Option<f32>,
        filter_mod: &VoiceFilterMod,
        filter_env_val: f32,
        lfo_val: f32,
    ) -> f32 {
        let effective_base_cutoff = if let Some(c_mod) = cutoff_in_mod {
            if c_mod.abs() <= NORMALIZED_CUTOFF_MOD_LIMIT {
                base_cutoff * (c_mod * CUTOFF_MOD_OCTAVES).fast_exp2()
            } else {
                c_mod
            }
        } else {
            base_cutoff
        };
        let lfo_filter_mult = if filter_mod.lfo_to_filter {
            (lfo_val * LFO_FILTER_MOD_OCTAVES).fast_exp2()
        } else {
            UNIT_RATIO
        };
        let pitched_base = effective_base_cutoff * filter_mod.vel_cutoff_mult * lfo_filter_mult;
        let env_modulated = match filter_mod.env_mod {
            FilterEnvMod::Semitones(raw_st) if raw_st.abs() > ZERO_F32 => {
                let st = raw_st.clamp(
                    -MAX_FILTER_ENV_SEMITONES_SAFE,
                    MAX_FILTER_ENV_SEMITONES_SAFE,
                );
                let mod_st = st * filter_mod.filter_env_scale;
                let peak_ratio = if st > ZERO_F32 {
                    crate::fast_math::semitone_ratio(mod_st)
                } else {
                    UNIT_RATIO
                };
                let headroom_base = if peak_ratio > UNIT_RATIO
                    && pitched_base * peak_ratio > crate::constants::MAX_CUTOFF_HZ
                {
                    (crate::constants::MAX_CUTOFF_HZ / peak_ratio)
                        .max(crate::constants::MIN_CUTOFF_HZ)
                } else {
                    pitched_base
                };
                headroom_base * crate::fast_math::semitone_ratio(filter_env_val * mod_st)
            }
            FilterEnvMod::Semitones(_) => pitched_base,
            FilterEnvMod::Hz(hz) => {
                let eff_env_hz = if !filter_mod.env_mod_explicit && hz > ZERO_F32 {
                    hz * (pitched_base / (pitched_base + DEFAULT_ENV_CUTOFF_KNEE_HZ))
                } else {
                    hz
                };
                pitched_base + filter_env_val * eff_env_hz * filter_mod.filter_env_scale
            }
        };
        (env_modulated + filter_mod.pressure_hz).clamp(
            crate::constants::MIN_CUTOFF_HZ,
            crate::constants::MAX_CUTOFF_HZ,
        )
    }

    pub(in crate::modules::synth) fn compute_filter_targets_scalar(
        filter_inputs: &FilterInputs,
        cutoff_smoother: &mut crate::dsp::ParameterSmoother,
        resonance_smoother: &mut crate::dsp::ParameterSmoother,
        filter_mod: &VoiceFilterMod,
        (filter_env_val, lfo_val): (f32, f32),
        i: usize,
    ) -> (f32, f32) {
        let c_res = filter_inputs.res_in.map_or(ZERO_F32, |slice| {
            let v = slice[i];
            if v.is_finite() { v } else { ZERO_F32 }
        });
        if let Some(slice) = filter_inputs.param_cutoff
            && slice[i].is_finite()
        {
            cutoff_smoother.set_target(slice[i].clamp(
                crate::constants::MIN_CUTOFF_HZ,
                crate::constants::MAX_CUTOFF_HZ,
            ));
        }
        let base_cutoff = cutoff_smoother.process();
        let cutoff = Self::evaluate_modulated_cutoff(
            base_cutoff,
            filter_inputs
                .cutoff_in
                .and_then(|slice| slice[i].is_finite().then_some(slice[i])),
            filter_mod,
            filter_env_val,
            lfo_val,
        );
        if let Some(slice) = filter_inputs.param_res
            && slice[i].is_finite()
        {
            resonance_smoother.set_target(slice[i].clamp(ZERO_F32, MAX_GAIN));
        }
        let base_res = resonance_smoother.process();
        let raw_res = base_res.max(filter_mod.voice_res) + c_res + filter_mod.timbre_res;
        (cutoff, raw_res)
    }

    /// Updates dual-SVF coefficients on `voice` only when `(cutoff, raw_res, inv_sr)` bit-patterns change.
    #[inline]
    pub(in crate::modules::synth) fn update_voice_svf_coeffs_cached(
        voice: &mut SynthVoice,
        cutoff: f32,
        raw_res: f32,
        inv_sr: f32,
    ) {
        let fc_bits = cutoff.to_bits();
        let res_bits = raw_res.to_bits();
        let inv_sr_bits = inv_sr.to_bits();
        let sr_changed = inv_sr_bits != voice.svf_cached_inv_sr_bits;
        let fc_changed = fc_bits != voice.svf_cached_fc_bits || sr_changed;
        let res_changed = res_bits != voice.svf_cached_res_bits || voice.filter.k <= ZERO_F32;
        if !fc_changed && !res_changed {
            return;
        }
        voice.svf_cached_inv_sr_bits = inv_sr_bits;
        if res_changed {
            voice.svf_cached_res_bits = res_bits;
            voice.filter.k = Self::compute_resonance_damping(raw_res);
        }
        if fc_changed {
            voice.svf_cached_fc_bits = fc_bits;
            let g = crate::fast_math::fast_tan_for_filter(cutoff, inv_sr);
            voice.svf_cached_g = g;
            let k1 = voice.filter.k;
            let k2 = core::f32::consts::SQRT_2;
            voice.filter2.k = k2;
            let d1 = UNIT_RATIO + g * (g + k1);
            let d2 = UNIT_RATIO + g * (g + k2);
            let inv_prod = UNIT_RATIO / (d1 * d2);
            let a1 = d2 * inv_prod;
            let a2 = g * a1;
            voice.svf_stage1_coeffs = (a1, a2, g * a2);
            let b1 = d1 * inv_prod;
            let b2 = g * b1;
            voice.svf_stage2_coeffs = (b1, b2, g * b2);
        } else {
            voice.svf_stage1_coeffs =
                Self::compute_svf_stage1_coeffs(voice.svf_cached_g, voice.filter.k);
        }
    }

    #[inline]
    #[must_use]
    pub(in crate::modules::synth) fn compute_resonance_damping(raw_res: f32) -> f32 {
        let resonance = if raw_res <= RES_MIN_THRESHOLD {
            BUTTERWORTH_Q
        } else if raw_res <= RES_KNEE {
            BUTTERWORTH_Q + raw_res * (RES_LINEAR_SLOPE + raw_res * RES_QUAD_SLOPE)
        } else {
            (RES_KNEE_Q + (raw_res - RES_KNEE) * RES_HIGH_SLOPE)
                .clamp(BUTTERWORTH_Q, MAX_RESONANCE_Q)
        };
        UNIT_RATIO / resonance
    }

    #[inline(always)]
    #[must_use]
    pub(in crate::modules::synth) fn compute_svf_stage1_coeffs(g: f32, k: f32) -> (f32, f32, f32) {
        let a1 = UNIT_RATIO / (UNIT_RATIO + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        (a1, a2, a3)
    }

    #[cfg(test)]
    #[must_use]
    pub(in crate::modules::synth) fn build_voice_params(&self) -> SynthVoiceParams {
        self.build_voice_params_with_gain(self.gain)
    }

    #[must_use]
    pub(in crate::modules::synth) fn build_voice_params_with_gain(
        &self,
        gain: f32,
    ) -> SynthVoiceParams {
        let eff_env_mod = if self.filter_env_amount.abs() > FILTER_ENV_AMOUNT_EPSILON {
            if self.filter_env_amount.abs() <= MAX_SEMITONE_FILTER_ENV_AMOUNT {
                FilterEnvMod::Semitones(self.filter_env_amount)
            } else {
                FilterEnvMod::Hz(self.filter_env_amount)
            }
        } else {
            FilterEnvMod::Hz(self.env_mod)
        };
        let glide_samples = self.glide * self.sample_rate * GLIDE_TIME_SCALE;
        let glide_coeff = if glide_samples > UNIT_RATIO {
            UNIT_RATIO / glide_samples
        } else {
            UNIT_RATIO
        };
        let base_detune = if self.detune.abs() > DETUNE_NONLINEAR_THRESHOLD {
            self.detune.clamp(MIN_PAN, MAX_PAN) * DETUNE_CLAMP_SCALE
        } else {
            self.detune
        };
        let eff_detune = base_detune + self.unison * UNISON_DETUNE_SCALE;
        let mono_headroom_scale = if self.max_voices <= MIN_POLYPHONY {
            MONO_VOICE_HEADROOM_BOOST
        } else {
            UNIT_RATIO
        };
        let osc1_wave = Self::resolve_waveform(self.osc1_waveform);
        let eff_sub_level = if osc1_wave == Waveform::Sine
            && !self.sub_explicit
            && self.unison <= PURE_SINE_MOD_EPSILON
            && self.timbre <= PURE_SINE_MOD_EPSILON
        {
            ZERO_F32
        } else {
            self.sub_level
        };
        let detune_st = eff_detune * DETUNE_TO_SEMITONES_SCALE;
        SynthVoiceParams {
            gain: gain * mono_headroom_scale,
            osc2_detune_ratio: crate::fast_math::semitone_ratio(-detune_st * OSC2_DETUNE_ASYMMETRY),
            osc3_detune_ratio: crate::fast_math::semitone_ratio(detune_st * OSC3_DETUNE_ASYMMETRY),
            lfo_depth: self.lfo_depth,
            lfo_dest_idx: (self.lfo_dest + ROUND_HALF_OFFSET) as i32,
            lfo_waveform: Self::resolve_waveform(self.lfo_shape),
            vibrato_rate: self.vibrato_rate,
            vibrato_depth: self.vibrato_depth,
            vibrato_delay: self.vibrato_delay,
            pitch_env_amount: self.pitch_env_amount,
            inv_sr: UNIT_RATIO / self.sample_rate.max(UNIT_RATIO),
            env_mod: eff_env_mod,
            env_mod_explicit: self.env_mod_explicit
                || self.filter_env_amount.abs() > FILTER_ENV_AMOUNT_EPSILON,
            filter_keytrack: self.filter_keytrack,
            noise: self.noise,
            pwm: self.pwm.clamp(MIN_PWM, MAX_PWM),
            osc1_waveform: osc1_wave,
            osc2_waveform: Self::resolve_waveform(self.osc2_waveform),
            osc3_waveform: Self::resolve_waveform(self.osc3_waveform),
            sub_level: eff_sub_level,
            glide_coeff,
            drive_gain: UNIT_RATIO + self.drive * DRIVE_GAIN_SCALE,
            pressure: ZERO_F32,
            timbre: self.timbre.clamp(MIN_TIMBRE, MAX_TIMBRE),
        }
    }

    #[inline]
    #[must_use]
    pub(in crate::modules::synth) fn build_voice_filter_mod(
        voice: &SynthVoice,
        params: &SynthVoiceParams,
        sample_rate: f32,
    ) -> VoiceFilterMod {
        let keytrack_st = if params.filter_keytrack.abs() > CUSTOM_ADSR_DIFF_EPSILON {
            (f32::from(voice.note) - KEYTRACK_REF_NOTE) * params.filter_keytrack
        } else {
            ZERO_F32
        };
        let total_pitch_st = keytrack_st + voice.vel_mod.cutoff_offset_st;
        let timbre_cutoff_mult = UNIT_RATIO + params.timbre * TIMBRE_CUTOFF_BOOST;
        let vel_bright = (VEL_BRIGHT_BASE
            + VEL_BRIGHT_SCALE * voice.velocity.clamp(ZERO_F32, MAX_VELOCITY_CLAMP))
            * timbre_cutoff_mult;
        let vel_cutoff_mult = if total_pitch_st.abs() > PITCH_ST_EPSILON {
            crate::fast_math::semitone_ratio(total_pitch_st) * vel_bright
        } else {
            vel_bright
        };
        VoiceFilterMod {
            vel_cutoff_mult,
            env_mod: params.env_mod,
            env_mod_explicit: params.env_mod_explicit,
            filter_env_scale: voice.vel_mod.filter_env_scale
                * (FILTER_ENV_VEL_BASE
                    + FILTER_ENV_VEL_SCALE * voice.velocity.clamp(ZERO_F32, MAX_VELOCITY_CLAMP)),
            pressure_hz: params.pressure * crate::constants::MPE_PRESSURE_CUTOFF_SCALE,
            timbre_res: params.timbre * TIMBRE_RES_SCALE,
            voice_res: voice.resonance,
            lfo_to_filter: params.lfo_dest_idx == LFO_DEST_FILTER
                && params.lfo_depth > LFO_DEPTH_ACTIVE_THRESHOLD,
            inv_sr: UNIT_RATIO / sample_rate,
        }
    }

    pub(in crate::modules::synth) fn render_voice_scalar(
        voice: &mut SynthVoice,
        cutoff_smoother: &mut crate::dsp::ParameterSmoother,
        resonance_smoother: &mut crate::dsp::ParameterSmoother,
        params: &SynthVoiceParams,
        ctx: &mut SynthRenderContext,
        filter_inputs: &FilterInputs,
        mut i: usize,
    ) {
        let filter_mod = Self::build_voice_filter_mod(voice, params, ctx.sample_rate);
        let out_gain = params.gain * VOICE_OUT_GAIN_SCALE;

        while i < ctx.end_frame {
            let (driven, amp, filter_env_val, lfo_val) =
                Self::generate_mixed_oscillator_signal_with_gains(
                    voice,
                    ctx.lfo_inc,
                    ctx.inc_base,
                    params,
                    &ctx.mix_gains,
                );

            let (cutoff, raw_res) = Self::compute_filter_targets_scalar(
                filter_inputs,
                cutoff_smoother,
                resonance_smoother,
                &filter_mod,
                (filter_env_val, lfo_val),
                i,
            );
            Self::update_voice_svf_coeffs_cached(voice, cutoff, raw_res, filter_mod.inv_sr);
            let (a1, a2, a3) = voice.svf_stage1_coeffs;
            let (b1, b2, b3) = voice.svf_stage2_coeffs;

            let stage1_sample = voice.filter.process_sample(driven, a1, a2, a3);
            let filtered_sample = voice.filter2.process_sample(stage1_sample, b1, b2, b3);
            let vca_sample = Self::saturate_voice_scalar(filtered_sample) * amp * out_gain;

            if ctx.channels == STEREO_CHANNELS {
                ctx.o_raw[i * STEREO_CHANNELS] += vca_sample * ctx.left_gain;
                ctx.o_raw[i * STEREO_CHANNELS + 1] += vca_sample * ctx.right_gain;
            } else {
                for ch in 0..ctx.channels {
                    ctx.o_raw[i * ctx.channels + ch] += vca_sample;
                }
            }
            i += 1;
        }
        if voice.is_amp_env_idle() {
            voice.active = false;
            voice.dying = false;
        }
    }
}
