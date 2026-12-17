//! 8-sample `f32x8` sub-block voice renderer for [`SynthNode`].
//!
//! Evaluates active oscillators (`osc1..3`, `sub_osc`) via [`LiteOscillator::process_vector_pw`],
//! skips zero-gain oscillators, applies vectorized pre/post `C∞` `tanh` saturation, and decimates
//! per-voice dual-SVF coefficient updates (`fast_tan_for_filter` + divisions) to once per
//! 8-sample sub-block backed by [`SynthVoice`]'s settled `(fc_bits, res_bits, inv_sr_bits)` cache.

mod lockstep;

use wide::f32x8;

use super::{
    DEDICATED_VIBRATO_MIN_DEPTH, FilterInputs, LFO_DEST_AMP, LFO_DEST_PITCH, LFO_DEST_PWM,
    LFO_PWM_MOD_SCALE, MAX_PWM, MIN_PWM, SMOOTHSTEP_CUBIC_COEFF, SMOOTHSTEP_LINEAR_COEFF,
    SynthNode, SynthRenderContext, SynthVoice, SynthVoiceParams, VoiceFilterMod, VoiceMixGains,
    params::{
        AMP_LFO_DEPTH_SCALE, LFO_DEPTH_ACTIVE_THRESHOLD, MAX_AMP_LFO_MULT, NOISE_ACTIVE_THRESHOLD,
        PITCH_ST_EPSILON, STEREO_CHANNELS, SUB_LEVEL_ACTIVE_THRESHOLD, SUB_OSC_DUTY_CYCLE,
        SUB_OSC_FREQ_MULT, UNIT_RATIO, VIBRATO_FADE_IN_RATE_HZ, VIBRATO_MOD_DEPTH,
        VOICE_OUT_GAIN_SCALE, ZERO_F32,
    },
};
use crate::{
    data_model::Waveform,
    dsp::{EnvelopeState, FilterType},
};

pub(super) const SIMD_LANES: usize = 8;
pub(super) const LAST_SIMD_LANE: usize = SIMD_LANES - 1;
pub(super) const MID_SIMD_LANE_A: usize = 3;
const MID_SIMD_LANE_B: usize = 4;

#[derive(Clone, Copy)]
pub(super) struct SubblockModulation {
    pub(super) inc_mod_vec: f32x8,
    pub(super) eff_pwm_vec: f32x8,
    pub(super) amp_lfo_vec: f32x8,
    pub(super) lfo_mid: f32,
}

impl SynthNode {
    #[inline(always)]
    pub(super) fn compute_subblock_modulation(
        voice: &mut SynthVoice,
        params: &SynthVoiceParams,
        mix_gains: &VoiceMixGains,
        lfo_inc: f32,
        inc_base: f32,
    ) -> SubblockModulation {
        let target_note = f32::from(voice.note);
        let glide_settled = voice.current_note <= ZERO_F32
            || params.glide_coeff >= UNIT_RATIO
            || (voice.current_note - target_note).abs() <= PITCH_ST_EPSILON;
        let lfo_active = params.lfo_depth > LFO_DEPTH_ACTIVE_THRESHOLD;
        let dedicated_vib_active =
            params.vibrato_depth > DEDICATED_VIBRATO_MIN_DEPTH && params.vibrato_rate > ZERO_F32;
        let pitch_env_active = params.pitch_env_amount.abs() > PITCH_ST_EPSILON
            && (!voice.pitch_env.is_idle() || voice.pitch_env.current_level > ZERO_F32);

        if glide_settled && !lfo_active && !dedicated_vib_active && !pitch_env_active {
            voice.current_note = target_note;
            voice.note_age_samples = voice.note_age_samples.saturating_add(SIMD_LANES as u32);
            return SubblockModulation {
                inc_mod_vec: f32x8::splat(inc_base),
                eff_pwm_vec: f32x8::splat(mix_gains.base_pwm),
                amp_lfo_vec: f32x8::ONE,
                lfo_mid: ZERO_F32,
            };
        }

        let lfo_arr: [f32; SIMD_LANES] = if lfo_active {
            (voice
                .lfo
                .process_vector(f32x8::splat(lfo_inc), params.lfo_waveform)
                * f32x8::splat(params.lfo_depth))
            .into()
        } else {
            [ZERO_F32; SIMD_LANES]
        };
        let pitch_env_arr: [f32; SIMD_LANES] = if pitch_env_active {
            voice.pitch_env.process_vector().into()
        } else {
            [ZERO_F32; SIMD_LANES]
        };

        let dest = params.lfo_dest_idx;
        let vib_fade_step = (params.inv_sr * VIBRATO_FADE_IN_RATE_HZ).min(UNIT_RATIO);
        let mut inc_arr = [ZERO_F32; SIMD_LANES];
        let mut pwm_arr = [mix_gains.base_pwm; SIMD_LANES];
        let mut amp_arr = [UNIT_RATIO; SIMD_LANES];

        for (lane, &lfo_val) in lfo_arr.iter().enumerate() {
            if voice.current_note <= ZERO_F32 || params.glide_coeff >= UNIT_RATIO {
                voice.current_note = target_note;
            } else {
                voice.current_note += (target_note - voice.current_note) * params.glide_coeff;
            }
            let glide_diff = voice.current_note - target_note;
            let inc_glided = if glide_diff.abs() > PITCH_ST_EPSILON {
                inc_base * crate::fast_math::semitone_ratio(glide_diff)
            } else {
                inc_base
            };

            voice.note_age_samples = voice.note_age_samples.saturating_add(1);
            let vib_mod = if dest == LFO_DEST_PITCH {
                let vib_fade =
                    (voice.note_age_samples as f32 * vib_fade_step).clamp(ZERO_F32, UNIT_RATIO);
                UNIT_RATIO + lfo_val * VIBRATO_MOD_DEPTH * vib_fade
            } else {
                UNIT_RATIO
            };
            let dedicated_vib_ratio = if dedicated_vib_active {
                let note_age_sec = (voice.note_age_samples as f32) * params.inv_sr;
                let fade = if params.vibrato_delay > ZERO_F32 {
                    let x = (note_age_sec / params.vibrato_delay).clamp(ZERO_F32, UNIT_RATIO);
                    x * x * (SMOOTHSTEP_LINEAR_COEFF - SMOOTHSTEP_CUBIC_COEFF * x)
                } else {
                    UNIT_RATIO
                };
                let vib_sin = crate::fast_math::fast_sin_norm(voice.vibrato_phase);
                voice.vibrato_phase += params.vibrato_rate * params.inv_sr;
                if voice.vibrato_phase >= UNIT_RATIO {
                    voice.vibrato_phase -= UNIT_RATIO;
                }
                crate::fast_math::semitone_ratio(params.vibrato_depth * fade * vib_sin)
            } else {
                UNIT_RATIO
            };

            let pitch_env_ratio = if pitch_env_active && pitch_env_arr[lane] > ZERO_F32 {
                crate::fast_math::semitone_ratio(pitch_env_arr[lane] * params.pitch_env_amount)
            } else {
                UNIT_RATIO
            };

            inc_arr[lane] = inc_glided * vib_mod * dedicated_vib_ratio * pitch_env_ratio;
            if dest == LFO_DEST_AMP {
                amp_arr[lane] =
                    (UNIT_RATIO + lfo_val * AMP_LFO_DEPTH_SCALE).clamp(ZERO_F32, MAX_AMP_LFO_MULT);
            }
            if dest == LFO_DEST_PWM {
                pwm_arr[lane] =
                    (mix_gains.base_pwm + lfo_val * LFO_PWM_MOD_SCALE).clamp(MIN_PWM, MAX_PWM);
            }
        }

        SubblockModulation {
            inc_mod_vec: f32x8::from_array(inc_arr),
            eff_pwm_vec: f32x8::from_array(pwm_arr),
            amp_lfo_vec: f32x8::from_array(amp_arr),
            lfo_mid: f32::midpoint(lfo_arr[MID_SIMD_LANE_A], lfo_arr[MID_SIMD_LANE_B]),
        }
    }

    #[inline(always)]
    pub(super) fn synthesize_driven_subblock(
        voice: &mut SynthVoice,
        params: &SynthVoiceParams,
        mix_gains: &VoiceMixGains,
        sub_mod: &SubblockModulation,
    ) -> f32x8 {
        let osc_sum = if mix_gains.osc_scale > ZERO_F32 {
            let s1_term = if mix_gains.osc1_gain > ZERO_F32 {
                voice.osc1.process_vector_pw(
                    sub_mod.inc_mod_vec,
                    sub_mod.eff_pwm_vec,
                    params.osc1_waveform,
                ) * f32x8::splat(mix_gains.osc1_gain)
            } else {
                f32x8::ZERO
            };
            let pair_term = if mix_gains.pair_gain > ZERO_F32 {
                let s2 = voice.osc2.process_vector_pw(
                    sub_mod.inc_mod_vec * f32x8::splat(params.osc2_detune_ratio),
                    sub_mod.eff_pwm_vec,
                    params.osc2_waveform,
                );
                let s3 = voice.osc3.process_vector_pw(
                    sub_mod.inc_mod_vec * f32x8::splat(params.osc3_detune_ratio),
                    sub_mod.eff_pwm_vec,
                    params.osc3_waveform,
                );
                (s2 + s3) * f32x8::splat(mix_gains.pair_gain)
            } else {
                f32x8::ZERO
            };
            let sub_term = if params.sub_level > SUB_LEVEL_ACTIVE_THRESHOLD {
                voice.sub_osc.process_vector_pw(
                    sub_mod.inc_mod_vec * f32x8::splat(SUB_OSC_FREQ_MULT),
                    f32x8::splat(SUB_OSC_DUTY_CYCLE),
                    Waveform::Sine,
                ) * f32x8::splat(params.sub_level)
            } else {
                f32x8::ZERO
            };
            (s1_term + pair_term + sub_term) * f32x8::splat(mix_gains.osc_scale)
        } else {
            f32x8::ZERO
        };

        let noise_term = if params.noise > NOISE_ACTIVE_THRESHOLD {
            let mut noise_arr = [ZERO_F32; SIMD_LANES];
            let lp_coeff = mix_gains.noise_lp_coeff;
            let noise_gain = params.noise;
            for slot in &mut noise_arr {
                let raw_noise = voice.noise.process_sample();
                voice.noise_lp_state += lp_coeff * (raw_noise - voice.noise_lp_state);
                *slot = voice.noise_lp_state * noise_gain;
            }
            f32x8::from_array(noise_arr)
        } else {
            f32x8::ZERO
        };

        let mixed = (osc_sum + noise_term) * f32x8::splat(mix_gains.voice_headroom);
        Self::saturate_voice_vec(mixed * f32x8::splat(mix_gains.eff_drive_gain))
    }

    #[inline(always)]
    pub(super) fn advance_subblock_envelopes(
        voice: &mut SynthVoice,
        amp_lfo_vec: f32x8,
    ) -> (f32x8, f32) {
        let amp_env_vec = if voice.use_amp_curve_env {
            let _lite = voice.env.process_vector();
            let curve_vec = voice.amp_curve_env.process_f32x8();
            voice.env.current_level = voice.amp_curve_env.current_level;
            if voice.amp_curve_env.is_idle() {
                voice.env.state = EnvelopeState::Idle;
            }
            curve_vec
        } else {
            voice.env.process_vector()
        };
        let filter_env_mid = voice.filter_env.process_subblock_8_midpoint();
        let amp_vec = amp_env_vec * f32x8::splat(voice.vel_mod.amp_gain) * amp_lfo_vec;
        (amp_vec, filter_env_mid)
    }

    #[inline(always)]
    fn compute_subblock_filter_targets(
        filter_inputs: &FilterInputs,
        cutoff_smoother: &mut crate::dsp::ParameterSmoother,
        resonance_smoother: &mut crate::dsp::ParameterSmoother,
        filter_mod: &VoiceFilterMod,
        filter_env_mid: f32,
        lfo_mid: f32,
        frame_idx: usize,
    ) -> (f32, f32) {
        let base_cutoff = if let Some(slice) = filter_inputs.param_cutoff {
            let mut mid_val = ZERO_F32;
            for lane in 0..SIMD_LANES {
                cutoff_smoother.set_target(slice[frame_idx + lane]);
                let cur = cutoff_smoother.process();
                if lane == MID_SIMD_LANE_A {
                    mid_val = cur;
                }
            }
            mid_val
        } else if cutoff_smoother.is_settled() {
            cutoff_smoother.current
        } else {
            let start_c = cutoff_smoother.process();
            let end_c = cutoff_smoother.advance_n(LAST_SIMD_LANE);
            f32::midpoint(start_c, end_c)
        };

        let cutoff_in_mid = filter_inputs
            .cutoff_in
            .map(|slice| f32::midpoint(slice[frame_idx], slice[frame_idx + LAST_SIMD_LANE]));
        let cutoff = Self::evaluate_modulated_cutoff(
            base_cutoff,
            cutoff_in_mid,
            filter_mod,
            filter_env_mid,
            lfo_mid,
        );

        let base_res = if let Some(slice) = filter_inputs.param_res {
            let mut mid_r = ZERO_F32;
            for lane in 0..SIMD_LANES {
                resonance_smoother.set_target(slice[frame_idx + lane]);
                let cur = resonance_smoother.process();
                if lane == MID_SIMD_LANE_A {
                    mid_r = cur;
                }
            }
            mid_r
        } else if resonance_smoother.is_settled() {
            resonance_smoother.current
        } else {
            let start_r = resonance_smoother.process();
            let end_r = resonance_smoother.advance_n(LAST_SIMD_LANE);
            f32::midpoint(start_r, end_r)
        };
        let c_res = filter_inputs.res_in.map_or(ZERO_F32, |slice| {
            f32::midpoint(slice[frame_idx], slice[frame_idx + LAST_SIMD_LANE])
        });
        let raw_res = base_res.max(filter_mod.voice_res) + c_res + filter_mod.timbre_res;
        (cutoff, raw_res)
    }

    #[inline(always)]
    fn step_dual_svf_subblock(voice: &mut SynthVoice, driven_vec: f32x8) -> f32x8 {
        const MAX_SVF_STATE: f32 = 64.0;
        const UNCLAMPED_HEADROOM_STATE: f32 = 16.0;
        let mut samples: [f32; SIMD_LANES] = driven_vec.into();
        let (a1, a2, a3) = voice.svf_stage1_coeffs;
        let (b1, b2, b3) = voice.svf_stage2_coeffs;

        if voice.filter.filter_type == FilterType::Lowpass
            && voice.filter2.filter_type == FilterType::Lowpass
        {
            let mut s1_ic1 = if voice.filter.ic1eq.is_finite() {
                voice.filter.ic1eq
            } else {
                ZERO_F32
            };
            let mut s1_ic2 = if voice.filter.ic2eq.is_finite() {
                voice.filter.ic2eq
            } else {
                ZERO_F32
            };
            let mut s2_ic1 = if voice.filter2.ic1eq.is_finite() {
                voice.filter2.ic1eq
            } else {
                ZERO_F32
            };
            let mut s2_ic2 = if voice.filter2.ic2eq.is_finite() {
                voice.filter2.ic2eq
            } else {
                ZERO_F32
            };
            let sum_check = (samples[0] + samples[1])
                + (samples[2] + samples[3])
                + (samples[4] + samples[5])
                + (samples[6] + samples[7]);
            if !sum_check.is_finite() {
                for s in &mut samples {
                    if !s.is_finite() {
                        *s = ZERO_F32;
                    }
                }
            }
            let max_init_state = s1_ic1
                .abs()
                .max(s1_ic2.abs())
                .max(s2_ic1.abs().max(s2_ic2.abs()));
            if max_init_state < UNCLAMPED_HEADROOM_STATE {
                Self::step_dual_lp_unclamped(
                    &mut samples,
                    (&mut s1_ic1, &mut s1_ic2, a1, a2, a3),
                    (&mut s2_ic1, &mut s2_ic2, b1, b2, b3),
                );
                s1_ic1 = s1_ic1.clamp(-MAX_SVF_STATE, MAX_SVF_STATE);
                s1_ic2 = s1_ic2.clamp(-MAX_SVF_STATE, MAX_SVF_STATE);
                s2_ic1 = s2_ic1.clamp(-MAX_SVF_STATE, MAX_SVF_STATE);
                s2_ic2 = s2_ic2.clamp(-MAX_SVF_STATE, MAX_SVF_STATE);
            } else {
                for sample in &mut samples {
                    let v3_a = *sample - s1_ic2;
                    let v1_a = a1 * s1_ic1 + a2 * v3_a;
                    let v2_a = s1_ic2 + a2 * s1_ic1 + a3 * v3_a;
                    s1_ic1 = (v1_a + v1_a - s1_ic1).clamp(-MAX_SVF_STATE, MAX_SVF_STATE);
                    s1_ic2 = (v2_a + v2_a - s1_ic2).clamp(-MAX_SVF_STATE, MAX_SVF_STATE);

                    let v3_b = v2_a - s2_ic2;
                    let v1_b = b1 * s2_ic1 + b2 * v3_b;
                    let v2_b = s2_ic2 + b2 * s2_ic1 + b3 * v3_b;
                    s2_ic1 = (v1_b + v1_b - s2_ic1).clamp(-MAX_SVF_STATE, MAX_SVF_STATE);
                    s2_ic2 = (v2_b + v2_b - s2_ic2).clamp(-MAX_SVF_STATE, MAX_SVF_STATE);
                    *sample = v2_b;
                }
            }
            voice.filter.ic1eq = crate::dsp::zdf_ladder::flush_denormal(s1_ic1);
            voice.filter.ic2eq = crate::dsp::zdf_ladder::flush_denormal(s1_ic2);
            voice.filter2.ic1eq = crate::dsp::zdf_ladder::flush_denormal(s2_ic1);
            voice.filter2.ic2eq = crate::dsp::zdf_ladder::flush_denormal(s2_ic2);
        } else {
            for sample in &mut samples {
                let stage1 = voice.filter.process_sample(*sample, a1, a2, a3);
                *sample = voice.filter2.process_sample(stage1, b1, b2, b3);
            }
        }
        f32x8::from_array(samples)
    }

    #[inline(always)]
    fn step_dual_lp_unclamped(
        samples: &mut [f32; SIMD_LANES],
        (s1_ic1, s1_ic2, a1, a2, a3): (&mut f32, &mut f32, f32, f32, f32),
        (s2_ic1, s2_ic2, b1, b2, b3): (&mut f32, &mut f32, f32, f32, f32),
    ) {
        for sample in samples.iter_mut() {
            let v3_a = *sample - *s1_ic2;
            let v1_a = a1 * *s1_ic1 + a2 * v3_a;
            let v2_a = *s1_ic2 + a2 * *s1_ic1 + a3 * v3_a;
            *s1_ic1 = v1_a + v1_a - *s1_ic1;
            *s1_ic2 = v2_a + v2_a - *s1_ic2;
            *sample = v2_a;
        }
        for sample in samples.iter_mut() {
            let v3_b = *sample - *s2_ic2;
            let v1_b = b1 * *s2_ic1 + b2 * v3_b;
            let v2_b = *s2_ic2 + b2 * *s2_ic1 + b3 * v3_b;
            *s2_ic1 = v1_b + v1_b - *s2_ic1;
            *s2_ic2 = v2_b + v2_b - *s2_ic2;
            *sample = v2_b;
        }
    }

    pub(in crate::modules::synth) fn render_voice_simd(
        voice: &mut SynthVoice,
        cutoff_smoother: &mut crate::dsp::ParameterSmoother,
        resonance_smoother: &mut crate::dsp::ParameterSmoother,
        params: &SynthVoiceParams,
        ctx: &mut SynthRenderContext,
        filter_inputs: &FilterInputs,
        mut i: usize,
    ) {
        let filter_mod = Self::build_voice_filter_mod(voice, params, ctx.sample_rate);
        let out_gain_vec = f32x8::splat(params.gain * VOICE_OUT_GAIN_SCALE);

        while i + SIMD_LANES <= ctx.end_frame {
            let sub_mod = Self::compute_subblock_modulation(
                voice,
                params,
                &ctx.mix_gains,
                ctx.lfo_inc,
                ctx.inc_base,
            );
            let driven_vec =
                Self::synthesize_driven_subblock(voice, params, &ctx.mix_gains, &sub_mod);
            let (amp_vec, filter_env_mid) =
                Self::advance_subblock_envelopes(voice, sub_mod.amp_lfo_vec);
            let (cutoff, raw_res) = Self::compute_subblock_filter_targets(
                filter_inputs,
                cutoff_smoother,
                resonance_smoother,
                &filter_mod,
                filter_env_mid,
                sub_mod.lfo_mid,
                i,
            );
            Self::update_voice_svf_coeffs_cached(voice, cutoff, raw_res, filter_mod.inv_sr);
            let filtered_vec = Self::step_dual_svf_subblock(voice, driven_vec);
            let vca_arr: [f32; SIMD_LANES] =
                (Self::saturate_voice_vec(filtered_vec) * amp_vec * out_gain_vec).into();

            if ctx.channels == STEREO_CHANNELS {
                let left_g = ctx.left_gain;
                let right_g = ctx.right_gain;
                let dst = &mut ctx.o_raw[i * STEREO_CHANNELS..(i + SIMD_LANES) * STEREO_CHANNELS];
                for (lane, &vca) in vca_arr.iter().enumerate() {
                    dst[lane * STEREO_CHANNELS] += vca * left_g;
                    dst[lane * STEREO_CHANNELS + 1] += vca * right_g;
                }
            } else {
                for (lane, &vca) in vca_arr.iter().enumerate() {
                    let base = (i + lane) * ctx.channels;
                    for ch in 0..ctx.channels {
                        ctx.o_raw[base + ch] += vca;
                    }
                }
            }

            i += SIMD_LANES;
            if voice.is_amp_env_idle() {
                voice.active = false;
                voice.dying = false;
                Self::advance_smoother_tail(
                    filter_inputs,
                    cutoff_smoother,
                    resonance_smoother,
                    i,
                    ctx.end_frame,
                );
                return;
            }
        }

        if i < ctx.end_frame {
            Self::render_voice_scalar(
                voice,
                cutoff_smoother,
                resonance_smoother,
                params,
                ctx,
                filter_inputs,
                i,
            );
        }
    }

    #[inline]
    pub(super) fn advance_smoother_tail(
        filter_inputs: &FilterInputs,
        cutoff_smoother: &mut crate::dsp::ParameterSmoother,
        resonance_smoother: &mut crate::dsp::ParameterSmoother,
        from_idx: usize,
        end_frame: usize,
    ) {
        let rem = end_frame.saturating_sub(from_idx);
        if rem == 0 {
            return;
        }
        if let Some(slice) = filter_inputs.param_cutoff {
            for &target in &slice[from_idx..end_frame] {
                cutoff_smoother.set_target(target);
                cutoff_smoother.process();
            }
        } else {
            cutoff_smoother.advance_n(rem);
        }
        if let Some(slice) = filter_inputs.param_res {
            for &target in &slice[from_idx..end_frame] {
                resonance_smoother.set_target(target);
                resonance_smoother.process();
            }
        } else {
            resonance_smoother.advance_n(rem);
        }
    }
}
