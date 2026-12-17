use alloc::vec::Vec;

use crate::{
    dsp::{LiteEnvelope, LiteOscillator, LiteSvf},
    modules::voice_manager::Voice,
    resample::Downsampler,
};

/// Initial frame capacity for pre-allocated voice buffers.
/// Sized to cover common audio block sizes without RT reallocation.
pub const INITIAL_VOICE_BUFFER_FRAMES: usize =
    if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
        256
    } else {
        1024
    };

/// Per-operator ratios, levels, and ADSR (attack, decay, sustain, release) tuples.
pub type OperatorParams = ([f32; 4], [f32; 4], [(f32, f32, f32, f32); 4]);

/// A single operator in the `FmSynth` synth.
#[derive(Debug, Clone)]
pub struct FmSynthOperator {
    pub osc: LiteOscillator,
    pub env: LiteEnvelope,
    pub ratio: f32,
    pub offset: f32, // Fixed frequency offset in Hz
    pub level: f32,
    pub adsr: (f32, f32, f32, f32), // attack, decay, sustain, release
}

impl Default for FmSynthOperator {
    fn default() -> Self {
        Self {
            osc: LiteOscillator::default(),
            env: LiteEnvelope::default(),
            ratio: 1.0,
            offset: 0.0,
            level: 0.8,
            adsr: (0.01, 0.2, 0.5, 0.3),
        }
    }
}

/// A polyphonic voice for the `FmSynth` synth.
#[derive(Debug, Clone)]
pub struct FmSynthVoice {
    pub note: u8,
    pub channel: u8,
    pub velocity: f32,
    pub vel_mod: crate::dsp::velocity_matrix::EvaluatedVelocityMod,
    pub pressure: f32,
    pub timbre: f32,
    pub timbre_active: bool,
    pub operators: [FmSynthOperator; 4],
    pub active: bool,
    pub filter: LiteSvf,
    pub pan: f32,
    pub pitch_bend: f32,
    /// Current slewed base frequency (Hz) used to declick stolen voices and portamento glides.
    pub current_freq: f32,
    pub cross_feedback: [f32; 4], // Substep-rate cross-operator modulation history
    pub feedback_storage: [f32; 4], // 1-substep delayed operator output for self-feedback
    pub feedback_prev: [f32; 4],  // 2-substep delayed operator output for self-feedback
    pub feedback_hist2: [f32; 4], // 3-substep delayed operator output for self-feedback
    pub feedback_hist3: [f32; 4], // 4-substep delayed operator output for self-feedback
    pub phase_mod_lp: [f32; 4],   // 1-pole 2x-substep phase-modulation anti-aliasing filter state
    pub downsampler: Downsampler,
}

impl Default for FmSynthVoice {
    fn default() -> Self {
        Self {
            note: 0,
            channel: 0,
            velocity: 0.0,
            vel_mod: crate::dsp::velocity_matrix::EvaluatedVelocityMod::default(),
            pressure: 0.0,
            timbre: 0.0,
            timbre_active: false,
            operators: [
                FmSynthOperator::default(),
                FmSynthOperator::default(),
                FmSynthOperator::default(),
                FmSynthOperator::default(),
            ],
            active: false,
            filter: LiteSvf::default(),
            pan: 0.0,
            pitch_bend: 0.0,
            current_freq: 0.0,
            cross_feedback: [0.0; 4],
            feedback_storage: [0.0; 4],
            feedback_prev: [0.0; 4],
            feedback_hist2: [0.0; 4],
            feedback_hist3: [0.0; 4],
            phase_mod_lp: [0.0; 4],
            downsampler: Downsampler::new(),
        }
    }
}

impl FmSynthVoice {
    /// Sets analog drift / warmth on all FM operators in the voice.
    pub fn set_warmth(&mut self, warmth: f32) {
        for op in &mut self.operators {
            op.osc.set_warmth(warmth);
        }
    }
}

impl Voice for FmSynthVoice {
    fn is_idle(&self) -> bool {
        !self.active && self.operators.iter().all(|op| op.env.current_level < 1e-5)
    }

    fn steal_priority(&self) -> f32 {
        // Lower envelope level = more stealable.
        self.operators
            .iter()
            .map(|op| op.env.current_level)
            .fold(0.0_f32, f32::max)
    }

    fn prepare_steal(&mut self, sample_rate: f32) {
        self.active = false;
        for op in &mut self.operators {
            op.env.force_release_fast(sample_rate);
        }
    }

    fn trigger_note(&mut self, note: u8, channel: u8, velocity: f32, _sample_rate: f32) {
        let was_audible = self.operators.iter().any(|op| op.env.current_level > 1e-5);
        self.note = note;
        self.channel = channel;
        self.velocity = velocity;
        self.vel_mod = crate::dsp::velocity_matrix::VelocityMatrix::default_synth()
            .evaluate_midi_velocity(velocity);
        self.pressure = 0.0;
        self.timbre = 0.0;
        self.timbre_active = false;
        self.pitch_bend = 0.0;
        self.active = true;
        if was_audible {
            for op in &mut self.operators {
                op.env.state = crate::dsp::EnvelopeState::Attack;
                op.env.is_fade_out = false;
            }
        } else {
            self.current_freq = 0.0;
            for op in &mut self.operators {
                op.osc.reset();
                op.env.trigger();
            }
            self.cross_feedback = [0.0; 4];
            self.feedback_storage = [0.0; 4];
            self.feedback_prev = [0.0; 4];
            self.feedback_hist2 = [0.0; 4];
            self.feedback_hist3 = [0.0; 4];
            self.phase_mod_lp = [0.0; 4];
            self.filter.reset();
            self.downsampler.reset();
        }
    }

    fn trigger_note_legato(&mut self, note: u8, channel: u8, velocity: f32, _sample_rate: f32) {
        self.note = note;
        self.channel = channel;
        self.velocity = velocity;
        self.vel_mod = crate::dsp::velocity_matrix::VelocityMatrix::default_synth()
            .evaluate_midi_velocity(velocity);
        self.active = true;
        for op in &mut self.operators {
            op.env.trigger_legato();
        }
    }

    fn release_note(&mut self) {
        self.active = false;
        for op in &mut self.operators {
            op.env.release();
        }
    }

    fn kill_sound(&mut self) {
        self.active = false;
        self.timbre = 0.0;
        self.timbre_active = false;
        for op in &mut self.operators {
            op.osc.reset();
            op.env.state = crate::dsp::EnvelopeState::Idle;
            op.env.current_level = 0.0;
            op.env.is_fade_out = false;
        }
        self.cross_feedback = [0.0; 4];
        self.feedback_storage = [0.0; 4];
        self.feedback_prev = [0.0; 4];
        self.feedback_hist2 = [0.0; 4];
        self.feedback_hist3 = [0.0; 4];
        self.phase_mod_lp = [0.0; 4];
        self.filter.reset();
        self.downsampler.reset();
    }

    fn note(&self) -> u8 {
        self.note
    }

    fn channel(&self) -> u8 {
        self.channel
    }

    fn is_active(&self) -> bool {
        self.active
    }

    fn set_pressure(&mut self, pressure: f32) {
        self.pressure = pressure;
    }

    fn set_timbre(&mut self, timbre: f32) {
        if timbre.is_finite() {
            self.timbre = timbre.clamp(0.0, 1.0);
            self.timbre_active = true;
        }
    }

    fn set_pan(&mut self, pan: f32) {
        self.pan = pan;
    }

    fn set_pitch_bend(&mut self, value: f32) {
        self.pitch_bend = value;
    }
}

/// Parameters for processing a single FM voice within a block or sub-block slice.
#[derive(Debug)]
pub struct FmVoiceParams<'a> {
    pub matrix: &'a [[f32; 4]; 4],
    pub fm_depth: f32,
    pub carriers: [bool; 4],
    pub carrier_gains: [f32; 4],
    pub glide: f32,
    pub start_frame: usize,
    pub end_frame: usize,
    pub sample_rate: f32,
    pub lfo_raw: &'a [f32],
    pub cutoff_curve: &'a [f32],
    pub res_curve: &'a [f32],
    pub filter_varying: bool,
    pub channels: usize,
    pub raw_out: &'a mut [f32],
    pub master_cutoff: f32,
    pub master_resonance: f32,
    pub prev_voice_buffers: &'a Vec<Vec<[f32; 4]>>,
    pub voice_op_buffer: &'a mut [[f32; 4]],
    pub cross_mod_depth: f32,
    pub lfo_dest: super::FmLfoDest,
    pub mod_env_amount: f32,
    pub voice_idx: usize,
    pub pitch_offset: f32,
    pub tuning_table: Option<&'a crate::tuning::Tuning>,
}

impl super::FmSynthNode {
    pub(super) fn update_voice_params_static(
        voice: &mut FmSynthVoice,
        sample_rate: f32,
        ratios: &[f32; 4],
        levels: &[f32; 4],
        adsrs: &[(f32, f32, f32, f32); 4],
    ) {
        let atk_mult = voice.vel_mod.attack_mult;
        let rel_mult = voice.vel_mod.release_mult.max(0.1);
        for i in 0..4 {
            voice.operators[i].ratio = ratios[i];
            voice.operators[i].level = levels[i];
            voice.operators[i].adsr = adsrs[i];
            if !voice.operators[i].env.is_fade_out {
                let (a, d, s, r) = adsrs[i];
                voice.operators[i].env.set_params(
                    (a * atk_mult).max(0.0005),
                    d,
                    s,
                    (r * rel_mult).clamp(0.001, super::MAX_OP_ENVELOPE_SECONDS),
                    sample_rate,
                );
            }
        }
    }
}

/// Pre-resolved per-voice pitch, filter, and gain invariants for one slice.
#[derive(Debug, Clone, Copy)]
pub(super) struct FmVoiceResolvedSetup {
    pub base_freq: f32,
    pub base_voice_cutoff: f32,
    pub timbre_cutoff_scale: f32,
    pub vel_cutoff_ratio: f32,
    pub pressure_cutoff_hz: f32,
    pub inv_sr: f32,
    pub inv_2x_sample_rate: f32,
    pub declick_rate: f32,
    pub k_f32: f32,
    pub a1: f32,
    pub a2: f32,
    pub a3: f32,
    pub base_fm_depth: f32,
    pub vel_gain: f32,
    pub pan_l: f32,
    pub pan_r: f32,
    pub op_active: [bool; 4],
    pub op_env_needed: [bool; 4],
}

/// Shared post-downsampler context for SVF filtering, soft-clipping, and stereo mixing.
pub(super) struct FmPostFilterCtx<'a> {
    pub lfo_raw: &'a [f32],
    pub cutoff_curve: &'a [f32],
    pub res_curve: &'a [f32],
    pub filter_varying: bool,
    pub lfo_dest: super::FmLfoDest,
    pub channels: usize,
    pub raw_out: &'a mut [f32],
    pub frame_base: usize,
}

const MPE_BEND_SEMITONES: f32 = 48.0;
const VEL_BRIGHT_BASE: f32 = 0.68;
const VEL_BRIGHT_SCALE: f32 = 0.40;
const MAX_VEL_CLAMP: f32 = 1.25;
const CC74_MIN_CUTOFF_HZ: f32 = 250.0;
const CC74_MAX_CUTOFF_HZ: f32 = 12_000.0;
const CC74_DEFAULT_MID_HZ: f32 = 1_732.050_8;
const OVERSAMPLE_FACTOR: f32 = 2.0;
const DECLICK_TAU_SEC: f32 = 0.0008;
const FM_GLIDE_TAU_SCALE: f32 = 0.25;
pub(super) const FM_GLIDE_ACTIVE_EPSILON: f32 = 1.0e-4;
pub(super) const FM_FILTER_SMOOTHER_TIME_SEC: f32 = 0.005;
const NORMALIZED_CUTOFF_MOD_LIMIT: f32 = 1.05;
const CUTOFF_AUDIO_MOD_OCTAVES: f32 = 3.0;
const FREQ_SLEW_EPSILON: f32 = 1.0e-4;
const VOICE_AMP_GAIN_SCALE: f32 = 0.5;
const MAX_AMP_MOD: f32 = 2.0;
const STEREO_CH: usize = 2;
const MONO_CH: usize = 1;
const LFO_SYNC_THRESHOLD: f32 = 0.5;

/// Inputs for resolving per-voice pitch, filter, and gain invariants.
#[derive(Debug, Clone, Copy)]
pub(super) struct FmVoiceSetupInputs<'a> {
    pub tuning_table: Option<&'a crate::tuning::Tuning>,
    pub pitch_offset: f32,
    pub glide: f32,
    pub master_cutoff: f32,
    pub master_resonance: f32,
    pub fm_depth: f32,
    pub mod_env_amount: f32,
    pub sample_rate: f32,
}

impl super::FmSynthNode {
    #[inline]
    #[must_use]
    pub(super) fn resolve_cc74_cutoff_hz(
        master_cutoff: f32,
        timbre: f32,
        timbre_active: bool,
    ) -> f32 {
        if !timbre_active && timbre == 0.0 {
            return master_cutoff;
        }
        let t = if timbre.is_finite() {
            timbre.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let mid_hz = if master_cutoff > CC74_MIN_CUTOFF_HZ && master_cutoff < CC74_MAX_CUTOFF_HZ {
            master_cutoff
        } else {
            CC74_DEFAULT_MID_HZ
        };
        if t <= 0.5 {
            CC74_MIN_CUTOFF_HZ * libm::powf(mid_hz / CC74_MIN_CUTOFF_HZ, t * 2.0)
        } else {
            mid_hz * libm::powf(CC74_MAX_CUTOFF_HZ / mid_hz, (t - 0.5) * 2.0)
        }
    }

    pub(super) fn init_filter_and_gain_smoothers(
        &mut self,
        sample_rate: f32,
        snap_immediate: bool,
    ) {
        if !self.smoothers_initialized || snap_immediate {
            self.cutoff_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                self.cutoff,
                FM_FILTER_SMOOTHER_TIME_SEC,
                sample_rate,
            );
            self.resonance_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                self.resonance,
                FM_FILTER_SMOOTHER_TIME_SEC,
                sample_rate,
            );
            self.gain_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                self.gain,
                FM_FILTER_SMOOTHER_TIME_SEC,
                sample_rate,
            );
            self.fm_depth_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                self.fm_depth,
                FM_FILTER_SMOOTHER_TIME_SEC,
                sample_rate,
            );
            self.feedback_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                self.feedback,
                FM_FILTER_SMOOTHER_TIME_SEC,
                sample_rate,
            );
            self.last_smoother_sr = sample_rate;
            self.smoothers_initialized = true;
        } else {
            if (sample_rate - self.last_smoother_sr).abs() > 0.5 {
                self.cutoff_smoother
                    .set_alpha_from_time_constant_f32(FM_FILTER_SMOOTHER_TIME_SEC, sample_rate);
                self.resonance_smoother
                    .set_alpha_from_time_constant_f32(FM_FILTER_SMOOTHER_TIME_SEC, sample_rate);
                self.gain_smoother
                    .set_alpha_from_time_constant_f32(FM_FILTER_SMOOTHER_TIME_SEC, sample_rate);
                self.fm_depth_smoother
                    .set_alpha_from_time_constant_f32(FM_FILTER_SMOOTHER_TIME_SEC, sample_rate);
                self.feedback_smoother
                    .set_alpha_from_time_constant_f32(FM_FILTER_SMOOTHER_TIME_SEC, sample_rate);
                self.last_smoother_sr = sample_rate;
            }
            self.cutoff_smoother.set_target(self.cutoff);
            self.resonance_smoother.set_target(self.resonance);
            self.gain_smoother.set_target(self.gain);
            self.fm_depth_smoother.set_target(self.fm_depth);
            self.feedback_smoother.set_target(self.feedback);
        }
    }

    pub(super) fn prepare_smoothed_filter_curves_slice(
        &mut self,
        inputs_cutoff: &crate::graph::Param<'_>,
        inputs_res: &crate::graph::Param<'_>,
        cutoff_curve: &mut [f32],
        res_curve: &mut [f32],
        start_frame: usize,
        end_frame: usize,
    ) -> bool {
        use crate::fast_math::FastMathExt;
        self.cutoff_smoother.set_target(self.cutoff);
        self.resonance_smoother.set_target(self.resonance);
        self.gain_smoother.set_target(self.gain);

        let cutoff_audio_mod = !inputs_cutoff.is_constant();
        let res_audio_mod = !inputs_res.is_constant();
        let filter_varying = cutoff_audio_mod
            || res_audio_mod
            || !self.cutoff_smoother.is_settled()
            || !self.resonance_smoother.is_settled();
        if !filter_varying {
            return false;
        }

        let end = end_frame.min(cutoff_curve.len()).min(res_curve.len());
        let start = start_frame.min(end);
        for i in start..end {
            let base_c = self.cutoff_smoother.process();
            let eff_c = if cutoff_audio_mod {
                let c_mod = inputs_cutoff.at(i);
                if c_mod.is_finite() {
                    if c_mod.abs() <= NORMALIZED_CUTOFF_MOD_LIMIT {
                        (base_c * (c_mod * CUTOFF_AUDIO_MOD_OCTAVES).fast_exp2()).clamp(
                            crate::constants::MIN_CUTOFF_HZ,
                            crate::constants::MAX_CUTOFF_HZ,
                        )
                    } else {
                        c_mod.clamp(
                            crate::constants::MIN_CUTOFF_HZ,
                            crate::constants::MAX_CUTOFF_HZ,
                        )
                    }
                } else {
                    base_c
                }
            } else {
                base_c
            };
            cutoff_curve[i] = eff_c;

            let base_r = self.resonance_smoother.process();
            let eff_r = if res_audio_mod {
                let r_mod = inputs_res.at(i);
                if r_mod.is_finite() {
                    (base_r + r_mod).clamp(0.0, 1.0)
                } else {
                    base_r
                }
            } else {
                base_r
            };
            res_curve[i] = eff_r;
        }
        true
    }

    #[inline]
    pub(super) fn resolve_voice_setup(
        voice: &mut FmSynthVoice,
        inputs: FmVoiceSetupInputs<'_>,
    ) -> FmVoiceResolvedSetup {
        let note_freq = if let Some(tuning) = inputs.tuning_table {
            tuning.note_to_freq(voice.note)
        } else {
            crate::fast_math::midi_note_to_freq(voice.note)
        };
        let pitch_ratio = if inputs.pitch_offset.abs() > f32::EPSILON {
            crate::fast_math::semitone_ratio(inputs.pitch_offset)
        } else {
            1.0
        };
        let raw_base_freq = note_freq * pitch_ratio;
        let base_freq = if voice.pitch_bend.abs() > f32::EPSILON {
            raw_base_freq * crate::fast_math::semitone_ratio(voice.pitch_bend * MPE_BEND_SEMITONES)
        } else {
            raw_base_freq
        };
        if voice.current_freq <= 0.0 {
            voice.current_freq = base_freq;
        }

        let vel_bright =
            VEL_BRIGHT_BASE + VEL_BRIGHT_SCALE * voice.velocity.clamp(0.0, MAX_VEL_CLAMP);
        let vel_cutoff_ratio =
            crate::fast_math::semitone_ratio(voice.vel_mod.cutoff_offset_st) * vel_bright;
        let pressure_cutoff_hz = voice.pressure * crate::constants::MPE_PRESSURE_CUTOFF_SCALE;
        let effective_master_cutoff =
            Self::resolve_cc74_cutoff_hz(inputs.master_cutoff, voice.timbre, voice.timbre_active);
        let timbre_cutoff_scale = if inputs.master_cutoff > crate::constants::MIN_CUTOFF_HZ {
            effective_master_cutoff / inputs.master_cutoff
        } else {
            1.0
        };
        let base_voice_cutoff = (effective_master_cutoff * vel_cutoff_ratio + pressure_cutoff_hz)
            .clamp(
                crate::constants::MIN_CUTOFF_HZ,
                crate::constants::MAX_CUTOFF_HZ,
            );
        let voice_q =
            crate::dsp::filter::resonance_to_svf_q(inputs.master_resonance.clamp(0.0, 1.0));
        let inv_sr = 1.0 / inputs.sample_rate;
        let g = crate::fast_math::fast_tan_for_filter(base_voice_cutoff, inv_sr);
        let k_f32 = 1.0 / voice_q;
        voice.filter.k = k_f32;
        let a1 = 1.0 / (1.0 + g * (g + k_f32));
        let a2 = g * a1;
        let a3 = g * a2;

        let mapped_fm_depth = super::algorithms::map_fm_depth_to_phase_cycles(inputs.fm_depth);
        let base_fm_depth = mapped_fm_depth * voice.vel_mod.filter_env_scale * vel_bright;
        let (pan_l, pan_r) = crate::graph::buffers::audio_buffer::stereo_balance_gains(voice.pan);
        let op_active = [
            voice.operators[0].level > super::OP_LEVEL_ACTIVE_EPSILON,
            voice.operators[1].level > super::OP_LEVEL_ACTIVE_EPSILON,
            voice.operators[2].level > super::OP_LEVEL_ACTIVE_EPSILON,
            voice.operators[3].level > super::OP_LEVEL_ACTIVE_EPSILON,
        ];
        let op_env_needed = [
            op_active[0] || inputs.mod_env_amount > 0.0,
            op_active[1],
            op_active[2],
            op_active[3],
        ];
        let slew_tau_sec = if inputs.glide > FM_GLIDE_ACTIVE_EPSILON {
            (inputs.glide * FM_GLIDE_TAU_SCALE).max(DECLICK_TAU_SEC)
        } else {
            DECLICK_TAU_SEC
        };

        FmVoiceResolvedSetup {
            base_freq,
            base_voice_cutoff,
            timbre_cutoff_scale,
            vel_cutoff_ratio,
            pressure_cutoff_hz,
            inv_sr,
            inv_2x_sample_rate: 1.0 / (inputs.sample_rate * OVERSAMPLE_FACTOR),
            declick_rate: 1.0 / (slew_tau_sec * inputs.sample_rate + 1.0),
            k_f32,
            a1,
            a2,
            a3,
            base_fm_depth,
            vel_gain: voice.vel_mod.amp_gain * VOICE_AMP_GAIN_SCALE,
            pan_l,
            pan_r,
            op_active,
            op_env_needed,
        }
    }

    pub(super) fn render_filtered_voice_chunk(
        voice: &mut FmSynthVoice,
        setup: &FmVoiceResolvedSetup,
        decimated: &[f32],
        post: &mut FmPostFilterCtx<'_>,
    ) {
        use super::{LFO_AMP_DEPTH, LFO_FILTER_SEMITONES};
        let filter_lfo = post.lfo_dest == super::FmLfoDest::Filter;
        let amp_lfo = post.lfo_dest == super::FmLfoDest::Amp;

        #[cfg(feature = "simd")]
        if !post.filter_varying
            && !filter_lfo
            && !amp_lfo
            && voice.filter.filter_type == crate::dsp::FilterType::Lowpass
            && post.channels == STEREO_CH
            && post.raw_out.len() >= (post.frame_base + decimated.len()) * STEREO_CH
        {
            let chunk_len = decimated.len();
            let mut cursor = 0_usize;
            while cursor + 8 <= chunk_len {
                let mut f_arr = [0.0_f32; 8];
                for lane in 0..8 {
                    let raw_s = decimated[cursor + lane] * setup.vel_gain;
                    f_arr[lane] = voice
                        .filter
                        .process_lowpass(raw_s, setup.a1, setup.a2, setup.a3);
                }
                let warm_arr: [f32; 8] =
                    crate::dsp::soft_clip_vec(wide::f32x8::from_array(f_arr)).into();
                let dst_start = (post.frame_base + cursor) * STEREO_CH;
                let dst = &mut post.raw_out[dst_start..dst_start + 8 * STEREO_CH];
                for (lane, &warm) in warm_arr.iter().enumerate() {
                    dst[lane * STEREO_CH] += warm * setup.pan_l;
                    dst[lane * STEREO_CH + 1] += warm * setup.pan_r;
                }
                cursor += 8;
            }
            for (j, &dec_sample) in decimated[cursor..].iter().enumerate() {
                let i = post.frame_base + cursor + j;
                let raw_s = dec_sample * setup.vel_gain;
                let final_s = voice
                    .filter
                    .process_lowpass(raw_s, setup.a1, setup.a2, setup.a3);
                let warm = crate::dsp::soft_clip(final_s);
                post.raw_out[i * STEREO_CH] += warm * setup.pan_l;
                post.raw_out[i * STEREO_CH + 1] += warm * setup.pan_r;
            }
            return;
        }

        for (j, &dec_sample) in decimated.iter().enumerate() {
            let i = post.frame_base + j;
            let amp_mod = if amp_lfo {
                (1.0 + post.lfo_raw[i] * LFO_AMP_DEPTH).clamp(0.0, MAX_AMP_MOD)
            } else {
                1.0
            };
            let (s_a1, s_a2, s_a3) = if post.filter_varying
                || (filter_lfo && post.lfo_raw[i].abs() > f32::EPSILON)
            {
                let frame_base_fc = if post.filter_varying && i < post.cutoff_curve.len() {
                    post.cutoff_curve[i] * setup.timbre_cutoff_scale * setup.vel_cutoff_ratio
                        + setup.pressure_cutoff_hz
                } else {
                    setup.base_voice_cutoff
                };
                let lfo_mult = if filter_lfo && post.lfo_raw[i].abs() > f32::EPSILON {
                    crate::fast_math::semitone_ratio(post.lfo_raw[i] * LFO_FILTER_SEMITONES)
                } else {
                    1.0
                };
                let mod_cutoff = (frame_base_fc * lfo_mult).clamp(
                    crate::constants::MIN_CUTOFF_HZ,
                    crate::constants::MAX_CUTOFF_HZ,
                );
                let k_i = if post.filter_varying && i < post.res_curve.len() {
                    let q_i =
                        crate::dsp::filter::resonance_to_svf_q(post.res_curve[i].clamp(0.0, 1.0));
                    let k_val = 1.0 / q_i;
                    voice.filter.k = k_val;
                    k_val
                } else {
                    setup.k_f32
                };
                let g_i = crate::fast_math::fast_tan_for_filter(mod_cutoff, setup.inv_sr);
                let a1_i = 1.0 / (1.0 + g_i * (g_i + k_i));
                let a2_i = g_i * a1_i;
                let a3_i = g_i * a2_i;
                (a1_i, a2_i, a3_i)
            } else {
                (setup.a1, setup.a2, setup.a3)
            };
            let raw_sample = dec_sample * setup.vel_gain * amp_mod;
            let final_sample = voice.filter.process_sample(raw_sample, s_a1, s_a2, s_a3);
            let warm_sample = crate::dsp::soft_clip(final_sample);
            let base = i * post.channels;
            if post.channels == STEREO_CH && post.raw_out.len() >= base + STEREO_CH {
                post.raw_out[base] += warm_sample * setup.pan_l;
                post.raw_out[base + 1] += warm_sample * setup.pan_r;
            } else if post.channels == MONO_CH && base < post.raw_out.len() {
                post.raw_out[base] += warm_sample;
            } else if post.channels > STEREO_CH && post.raw_out.len() >= base + post.channels {
                post.raw_out[base] += warm_sample * setup.pan_l;
                for ch in 1..post.channels {
                    post.raw_out[base + ch] += warm_sample * setup.pan_r;
                }
            }
        }
    }

    #[inline(always)]
    #[must_use]
    fn scalar_sin_norm_minimax(p: f32) -> f32 {
        use crate::fast_math::FastMathExt;
        const PHASE_LIMIT: f32 = 8_388_608.0;
        const QUARTER_TURN: f32 = 0.25;
        const HALF_TURN: f32 = 0.5;
        const C3: f32 = -0.166_666_6;
        const C5: f32 = 0.008_333_07;
        const C7: f32 = -0.000_198_1;
        const C9: f32 = 0.000_002_606_728;

        let p_safe = if p.is_finite() && p.abs() < PHASE_LIMIT {
            p
        } else {
            0.0
        };
        let q = p_safe - QUARTER_TURN;
        let u = q - q.fast_floor();
        let w = (u - HALF_TURN).abs() - QUARTER_TURN;
        let z = w * core::f32::consts::TAU;
        let z2 = z * z;
        z * (1.0 + z2 * (C3 + z2 * (C5 + z2 * (C7 + z2 * C9))))
    }

    #[inline(always)]
    fn eval_scalar_voice_substep(
        voice: &mut FmSynthVoice,
        matrix: &[[f32; 4]; 4],
        op_active: [bool; 4],
        phase_incs_u64: &[u64; 4],
        phase_incs: &[f32; 4],
        (cross_mod, voice_fm_depth): (&[f32; 4], f32),
        env_vals: &[f32; 4],
    ) -> [f32; 4] {
        use super::algorithms::{
            FM_INV_CARSON_HEADROOM_PHASE_INC, FM_INV_SUBSTEP_MAX_PHASE_INC, FM_PHASE_MOD_LP_ALPHA,
            FM_SELF_FB_QUARTER_WEIGHT, FM_SUBSTEP_MAX_PHASE_INC,
        };
        let cross_fb = voice.cross_feedback;
        let fb1 = voice.feedback_storage;
        let fb2 = voice.feedback_prev;
        let fb3 = voice.feedback_hist2;
        let fb4 = voice.feedback_hist3;
        let mut out = [0.0_f32; 4];

        for op_idx in (0..4).rev() {
            if !op_active[op_idx] {
                continue;
            }
            let op = &mut voice.operators[op_idx];
            let abs_inc = phase_incs[op_idx].abs();
            let amp = env_vals[op_idx] * op.level;
            let unit_phase = crate::fast_math::phase_u64_to_unit_f32(op.osc.phase_u64);
            if abs_inc < FM_SUBSTEP_MAX_PHASE_INC && amp > 0.0 {
                let mut row_fb = cross_fb;
                row_fb[(op_idx + 1)..4].copy_from_slice(&out[(op_idx + 1)..4]);
                let fb_norm = (1.0 - abs_inc * FM_INV_SUBSTEP_MAX_PHASE_INC).clamp(0.0, 1.0);
                let fb_taper = fb_norm * fb_norm;
                row_fb[op_idx] = (fb1[op_idx] + fb2[op_idx] + fb3[op_idx] + fb4[op_idx])
                    * (FM_SELF_FB_QUARTER_WEIGHT * fb_taper);
                let mat = matrix[op_idx];
                let mut mod_sum = 0.0_f32;
                if mat[0] != 0.0 {
                    mod_sum += row_fb[0] * mat[0];
                }
                if mat[1] != 0.0 {
                    mod_sum += row_fb[1] * mat[1];
                }
                if mat[2] != 0.0 {
                    mod_sum += row_fb[2] * mat[2];
                }
                if mat[3] != 0.0 {
                    mod_sum += row_fb[3] * mat[3];
                }
                let raw_mod = mod_sum * voice_fm_depth + cross_mod[op_idx];
                let carson_headroom =
                    (1.0 - abs_inc * FM_INV_CARSON_HEADROOM_PHASE_INC).clamp(0.0, 1.0);
                let target_mod = if raw_mod.is_finite() {
                    (raw_mod * carson_headroom).clamp(-8.0, 8.0)
                } else {
                    0.0
                };
                let prev_lp = if voice.phase_mod_lp[op_idx].is_finite() {
                    voice.phase_mod_lp[op_idx]
                } else {
                    0.0
                };
                let lp = prev_lp + FM_PHASE_MOD_LP_ALPHA * (target_mod - prev_lp);
                voice.phase_mod_lp[op_idx] = lp;
                out[op_idx] = Self::scalar_sin_norm_minimax(unit_phase + lp) * amp;
            }
            op.osc.phase_u64 = op.osc.phase_u64.wrapping_add(phase_incs_u64[op_idx]);
            op.osc.phase = crate::fast_math::phase_u64_to_unit_f32(op.osc.phase_u64);
        }
        voice.cross_feedback = out;
        voice.feedback_hist3 = voice.feedback_hist2;
        voice.feedback_hist2 = voice.feedback_prev;
        voice.feedback_prev = voice.feedback_storage;
        voice.feedback_storage = out;
        out
    }

    fn synthesize_scalar_voice_chunk(
        voice: &mut FmSynthVoice,
        params: &mut FmVoiceParams,
        setup: &FmVoiceResolvedSetup,
        static_phase_incs: ([u64; 4], [f32; 4]),
        frame_base: usize,
        chunk_len: usize,
        oversampled: &mut [f32],
    ) {
        use super::LFO_PITCH_SEMITONES;
        const HALF_F32: f32 = 0.5;
        let cross_mod_active = params.cross_mod_depth > super::CROSS_MOD_ACTIVE_EPSILON;
        let pitch_lfo_active = params.lfo_dest == super::FmLfoDest::Pitch;
        let op_ratios = core::array::from_fn(|k| voice.operators[k].ratio);
        let op_offsets = core::array::from_fn(|k| voice.operators[k].offset);

        for j in 0..chunk_len {
            let i = frame_base + j;
            let freq_slewing = (setup.base_freq - voice.current_freq).abs() > FREQ_SLEW_EPSILON;
            if freq_slewing {
                voice.current_freq += (setup.base_freq - voice.current_freq) * setup.declick_rate;
            } else {
                voice.current_freq = setup.base_freq;
            }
            let vibrato = if pitch_lfo_active && params.lfo_raw[i].abs() > f32::EPSILON {
                crate::fast_math::semitone_ratio(params.lfo_raw[i] * LFO_PITCH_SEMITONES)
            } else {
                1.0
            };

            let (phase_incs_u64, phase_incs) =
                if !freq_slewing && (vibrato - 1.0).abs() <= f32::EPSILON {
                    static_phase_incs
                } else {
                    super::algorithms::compute_operator_phase_incs_u64(
                        voice.current_freq * vibrato,
                        setup.inv_2x_sample_rate,
                        op_ratios,
                        op_offsets.map(|off| off * vibrato),
                    )
                };

            let cross_mod = if cross_mod_active {
                let mut cm = [0.0f32; 4];
                let mut other_count: u32 = 0;
                for (other_idx, other_buf) in params.prev_voice_buffers.iter().enumerate() {
                    if other_idx != params.voice_idx
                        && let Some(other_frame) = other_buf.get(i)
                    {
                        cm[0] += other_frame[0];
                        cm[1] += other_frame[1];
                        cm[2] += other_frame[2];
                        cm[3] += other_frame[3];
                        other_count += 1;
                    }
                }
                if other_count > 0 {
                    let scale = params.cross_mod_depth / (other_count as f32);
                    cm[0] *= scale;
                    cm[1] *= scale;
                    cm[2] *= scale;
                    cm[3] *= scale;
                }
                cm
            } else {
                [0.0f32; 4]
            };

            let env_vals = core::array::from_fn(|k| {
                if setup.op_env_needed[k] {
                    voice.operators[k].env.process()
                } else {
                    0.0
                }
            });
            let voice_fm_depth = setup.base_fm_depth * (1.0 + params.mod_env_amount * env_vals[0]);

            let op_out_0 = Self::eval_scalar_voice_substep(
                voice,
                params.matrix,
                setup.op_active,
                &phase_incs_u64,
                &phase_incs,
                (&cross_mod, voice_fm_depth),
                &env_vals,
            );
            let op_out_1 = Self::eval_scalar_voice_substep(
                voice,
                params.matrix,
                setup.op_active,
                &phase_incs_u64,
                &phase_incs,
                (&cross_mod, voice_fm_depth),
                &env_vals,
            );

            if cross_mod_active {
                let frame_avg = core::array::from_fn(|k| {
                    if setup.op_active[k] {
                        (op_out_0[k] + op_out_1[k]) * HALF_F32
                    } else {
                        0.0
                    }
                });
                params.voice_op_buffer[i] = frame_avg;
            }
            let (mut s0, mut s1) = (0.0_f32, 0.0_f32);
            for k in 0..4 {
                if setup.op_active[k] && params.carriers[k] {
                    let cg = params.carrier_gains[k];
                    s0 += op_out_0[k] * cg;
                    s1 += op_out_1[k] * cg;
                }
            }
            oversampled[2 * j] = s0;
            oversampled[2 * j + 1] = s1;
        }
    }

    #[inline(never)]
    pub(super) fn process_voice(voice: &mut FmSynthVoice, params: &mut FmVoiceParams) {
        const CHUNK_SIZE: usize = 32;

        let setup = Self::resolve_voice_setup(
            voice,
            FmVoiceSetupInputs {
                tuning_table: params.tuning_table,
                pitch_offset: params.pitch_offset,
                glide: params.glide,
                master_cutoff: params.master_cutoff,
                master_resonance: params.master_resonance,
                fm_depth: params.fm_depth,
                mod_env_amount: params.mod_env_amount,
                sample_rate: params.sample_rate,
            },
        );
        let cross_mod_active = params.cross_mod_depth > super::CROSS_MOD_ACTIVE_EPSILON;
        let end_frame = if cross_mod_active {
            params
                .end_frame
                .min(params.lfo_raw.len())
                .min(params.voice_op_buffer.len())
        } else {
            params.end_frame.min(params.lfo_raw.len())
        };
        let start_frame = params.start_frame.min(end_frame);
        let slice_frames = end_frame - start_frame;
        let op_ratios = core::array::from_fn(|k| voice.operators[k].ratio);
        let op_offsets = core::array::from_fn(|k| voice.operators[k].offset);
        let static_phase_incs = super::algorithms::compute_operator_phase_incs_u64(
            setup.base_freq,
            setup.inv_2x_sample_rate,
            op_ratios,
            op_offsets,
        );

        let mut chunk_start = 0;
        while chunk_start < slice_frames {
            let chunk_len = (slice_frames - chunk_start).min(CHUNK_SIZE);
            let frame_base = start_frame + chunk_start;
            let mut oversampled = [0.0f32; CHUNK_SIZE * 2];
            let mut decimated = [0.0f32; CHUNK_SIZE];
            Self::synthesize_scalar_voice_chunk(
                voice,
                params,
                &setup,
                static_phase_incs,
                frame_base,
                chunk_len,
                &mut oversampled,
            );
            voice
                .downsampler
                .process_block(&oversampled[..2 * chunk_len], &mut decimated[..chunk_len]);
            let mut post_ctx = FmPostFilterCtx {
                lfo_raw: params.lfo_raw,
                cutoff_curve: params.cutoff_curve,
                res_curve: params.res_curve,
                filter_varying: params.filter_varying,
                lfo_dest: params.lfo_dest,
                channels: params.channels,
                raw_out: params.raw_out,
                frame_base,
            };
            Self::render_filtered_voice_chunk(
                voice,
                &setup,
                &decimated[..chunk_len],
                &mut post_ctx,
            );
            chunk_start += chunk_len;
        }

        for (k, &needed) in setup.op_env_needed.iter().enumerate() {
            if !needed {
                voice.operators[k].env.advance_n(slice_frames);
            }
        }
    }

    /// Fill the LFO buffer with per-sample modulation values using the
    /// selected waveform shape.
    pub(super) fn compute_lfo_buffer(
        &self,
        lfo_raw: &mut [f32],
        frames: usize,
        sample_rate: f32,
        transport_pos: i64,
        is_playing: bool,
    ) {
        let len = frames.min(lfo_raw.len());
        let eff_depth = self.effective_lfo_depth();
        if eff_depth <= super::CROSS_MOD_ACTIVE_EPSILON {
            lfo_raw[..len].fill(0.0);
            return;
        }
        let phase_inc = crate::fast_math::SampleRatePhaseScale::from_sample_rate(sample_rate)
            .hz_to_inc_u64(self.lfo_rate);
        let shape = self.lfo_shape_enum();
        let sync_active = is_playing && self.lfo_sync > LFO_SYNC_THRESHOLD;
        let mut free_phase_u64 = crate::fast_math::unit_f32_to_phase_u64(self.lfo_phase);
        for (i, val) in lfo_raw.iter_mut().take(len).enumerate() {
            let current_lfo_phase = if sync_active {
                let current_abs = transport_pos.wrapping_add(i as i64) as u64;
                crate::fast_math::phase_u64_to_unit_f32(current_abs.wrapping_mul(phase_inc))
            } else {
                let p = crate::fast_math::phase_u64_to_unit_f32(free_phase_u64);
                free_phase_u64 = free_phase_u64.wrapping_add(phase_inc);
                p
            };

            let raw_lfo = match shape {
                super::FmLfoShape::Saw => 2.0 * current_lfo_phase - 1.0,
                super::FmLfoShape::Square => {
                    if current_lfo_phase < LFO_SYNC_THRESHOLD {
                        1.0
                    } else {
                        -1.0
                    }
                }
                super::FmLfoShape::Triangle => {
                    libm::fabsf(2.0 * current_lfo_phase - 1.0) * 2.0 - 1.0
                }
                super::FmLfoShape::Sine => crate::fast_math::fast_sin_norm(current_lfo_phase),
            };
            *val = raw_lfo * eff_depth;
        }
    }

    /// Collect per-operator ratios, levels, and ADSR tuples from current state.
    pub(super) const fn collect_operator_params(&self) -> OperatorParams {
        let ratios = [
            self.op1_ratio,
            self.op2_ratio,
            self.op3_ratio,
            self.op4_ratio,
        ];
        let levels = [
            self.op1_level,
            self.op2_level,
            self.op3_level,
            self.op4_level,
        ];
        let adsrs = [
            (
                self.op1_attack,
                self.op1_decay,
                self.op1_sustain,
                self.op1_release,
            ),
            (
                self.op2_attack,
                self.op2_decay,
                self.op2_sustain,
                self.op2_release,
            ),
            (
                self.op3_attack,
                self.op3_decay,
                self.op3_sustain,
                self.op3_release,
            ),
            (
                self.op4_attack,
                self.op4_decay,
                self.op4_sustain,
                self.op4_release,
            ),
        ];
        (ratios, levels, adsrs)
    }

    /// Advance the global LFO phase after processing a block.
    pub(super) fn update_lfo_phase(
        &mut self,
        frames: usize,
        sample_rate: f32,
        transport_pos: i64,
        is_playing: bool,
    ) {
        let phase_inc = crate::fast_math::SampleRatePhaseScale::from_sample_rate(sample_rate)
            .hz_to_inc_u64(self.lfo_rate);
        let next_u64 = if is_playing && self.lfo_sync > LFO_SYNC_THRESHOLD {
            let end_abs = transport_pos.wrapping_add(frames as i64) as u64;
            end_abs.wrapping_mul(phase_inc)
        } else {
            let base_u64 = crate::fast_math::unit_f32_to_phase_u64(self.lfo_phase);
            base_u64.wrapping_add(phase_inc.wrapping_mul(frames as u64))
        };
        self.lfo_phase = crate::fast_math::phase_u64_to_unit_f32(next_u64);
    }
}
