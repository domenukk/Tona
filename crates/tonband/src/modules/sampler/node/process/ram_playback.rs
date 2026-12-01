use super::{
    FILTER_BYPASS_HIGHPASS, FILTER_BYPASS_LOWPASS, FilterType, LADDER_RESONANCE_SCALING, LoopMode,
    MAX_Q32_SAFE_SPEED, MIN_RELEASE_TIME, SamplerNode, SamplerStaticContext, StandardVoiceArgs,
    VoiceSpecificArgs, compute_voice_loop_bounds_q32, cutoff_hz, frames_usize_to_q32,
    hermite_interp, normalized_cutoff, q32_to_frac_f32, q32_to_frame_isize,
    wrap_voice_loop_bounds_q32_with_reverse_mode,
};

const SLICE_EDGE_FADE_SECS: f32 = 0.002;
const MIN_SLICE_FADE_SPEED: f32 = 0.25;
const MAX_SLICE_FADE_SPAN_FRAC: f32 = 0.25;
const HALF_COSINE_SCALE: f32 = 0.5;
const QUARTER_TURN_SCALE: f32 = 0.25;
const VOICE_FILTER_MOD_SUBBLOCK_FRAMES: usize = 8;
const SINC_SPEED_THRESHOLD: f32 = 1.0001;
const MIN_NYQUIST_HZ: f32 = 20.0;
const NYQUIST_RATIO: f32 = 0.45;
const FILTER_MOD_EPS: f32 = 1.0e-4;
const MIDDLE_C_MIDI: f32 = 60.0;

impl SamplerNode {
    pub(super) fn process_regular_voice_ram(
        static_ctx: &SamplerStaticContext<'_>,
        voice_args: VoiceSpecificArgs<'_>,
        args: &mut StandardVoiceArgs<'_>,
        pcm: &[f32],
    ) {
        let v = voice_args.v;
        let zone = voice_args.zone;
        let pitch_factor = voice_args.pitch_factor;
        let sr_ratio = voice_args.sr_ratio;
        let db_gain = voice_args.db_gain;
        let left_pan = voice_args.left_pan;
        let right_pan = voice_args.right_pan;
        let total_frames = voice_args.total_frames;

        let chunk_frames = args.chunk_frames;
        let out_channels = args.out_channels;
        let chunk_start = args.chunk_start;
        let c_vals = args.c_vals;
        let coeffs = args.coeffs;
        let speed_in = args.speed_in;

        let filter_type = static_ctx.filter_type;
        let step_sign = if zone.loop_mode == LoopMode::Reverse {
            -1.0
        } else {
            1.0
        };

        let is_pad_zone = zone.note_range.0 == zone.note_range.1;
        let (l_start_q32, l_end_q32) =
            compute_voice_loop_bounds_q32(static_ctx, v, zone, total_frames);

        let r_val = if static_ctx.release < MIN_RELEASE_TIME {
            0.0
        } else {
            v.release.unwrap_or(static_ctx.release)
        };

        v.env.set_params(
            v.attack.unwrap_or(static_ctx.attack),
            v.decay.unwrap_or(static_ctx.decay),
            v.sustain.unwrap_or(static_ctx.sustain),
            r_val,
            static_ctx.engine_sample_rate,
        );
        let vel_attack_mult = if v.vel_mod_active {
            v.vel_mod.attack_mult
        } else {
            1.0
        };
        v.filter_env.set_params(
            static_ctx.filter_attack * vel_attack_mult,
            static_ctx.filter_decay,
            static_ctx.filter_sustain,
            static_ctx.filter_release,
            static_ctx.engine_sample_rate,
        );

        let channels = zone.channels as usize;
        if channels == 0 || pcm.is_empty() {
            return;
        }

        let eff_speed_in = v.clip_env.speed_override.unwrap_or(speed_in);
        let safe_speed_in = if eff_speed_in.is_finite() {
            eff_speed_in.max(0.0)
        } else {
            0.0
        };
        let eff_pitch_factor = v.clip_env.pitch_st_override.map_or(
            pitch_factor,
            crate::modules::drum_machine::sample_articulation::exact_semitone_ratio_f32,
        );
        let raw_speed = sr_ratio * eff_pitch_factor * safe_speed_in * step_sign;
        let speed = if raw_speed.is_finite() {
            raw_speed.clamp(-MAX_Q32_SAFE_SPEED, MAX_Q32_SAFE_SPEED)
        } else {
            0.0
        };
        let abs_speed = speed.abs();
        let step_fwd_q32 = crate::fast_math::f32_to_i64_q32_32_soft_free(speed);

        let loop_len_q32 = l_end_q32.saturating_sub(l_start_q32);
        let xfade_samples_q32 = frames_usize_to_q32(zone.loop_crossfade_samples);
        let has_xfade = xfade_samples_q32 > 0 && loop_len_q32 > xfade_samples_q32;
        let inv_xfade_samples = if has_xfade {
            1.0 / (zone.loop_crossfade_samples as f32)
        } else {
            0.0
        };
        let fwd_xfade_start_q32 = l_end_q32.saturating_sub(xfade_samples_q32);
        let rev_xfade_end_q32 = l_start_q32.saturating_add(xfade_samples_q32);

        let is_reverse_one_shot = zone.loop_mode == LoopMode::Reverse
            && v.clip_env
                .reverse_one_shot
                .unwrap_or(static_ctx.reverse_play_mode == super::super::ReversePlayMode::OneShot);
        let is_one_shot = zone.loop_mode == LoopMode::Off || is_reverse_one_shot;
        let is_loop_fwd = zone.loop_mode == LoopMode::Forward;
        let is_loop_rev = zone.loop_mode == LoopMode::Reverse && !is_reverse_one_shot;

        let (min_frame, max_frame) = if is_one_shot {
            (
                q32_to_frame_isize(l_start_q32),
                q32_to_frame_isize(l_end_q32).min(total_frames as isize),
            )
        } else {
            (0, total_frames as isize)
        };

        let vel_amp_gain = if v.vel_mod_active {
            v.vel_mod.amp_gain * v.xfade_weight
        } else {
            v.velocity * v.xfade_weight
        };
        let vel_cutoff_st = if v.vel_mod_active {
            v.vel_mod.cutoff_offset_st
        } else {
            0.0
        };
        let (layer_c_mult, layer_r_off) = if zone.layer == 1 {
            let n = (v.note as usize).min(127);
            (
                static_ctx.layer_b_cutoff[n].clamp(0.01, 1.0),
                static_ctx.layer_b_resonance[n].clamp(-1.0, 1.0),
            )
        } else {
            (1.0, 0.0)
        };
        let has_voice_filter_mod = static_ctx.filter_env_amount.abs() > FILTER_MOD_EPS
            || static_ctx.filter_keytrack.abs() > FILTER_MOD_EPS
            || vel_cutoff_st.abs() > FILTER_MOD_EPS
            || (layer_c_mult - 1.0).abs() > FILTER_MOD_EPS
            || layer_r_off.abs() > FILTER_MOD_EPS;
        let nyquist = (static_ctx.engine_sample_rate * NYQUIST_RATIO).max(MIN_NYQUIST_HZ);
        let inv_nyquist = 1.0 / nyquist;
        let inv_sr = 1.0 / static_ctx.engine_sample_rate.max(1.0);
        let keytrack_st = (f32::from(v.note) - MIDDLE_C_MIDI) * static_ctx.filter_keytrack;
        let use_mip_map = !static_ctx.linear_interpolation
            && channels >= 1
            && min_frame == 0
            && max_frame == total_frames as isize
            && v.mip_map.is_some();
        let use_sinc = !static_ctx.linear_interpolation && abs_speed > SINC_SPEED_THRESHOLD;
        let sinc_tier = if use_sinc {
            crate::dsp::sinc_interp::select_bandlimited_sinc_tier(abs_speed)
        } else {
            0
        };
        let is_start_cropped = min_frame > 0
            && (v.slice_range.is_some()
                || static_ctx.sample_start > 0.0
                || (is_pad_zone && zone.offset > 0.0));
        let is_end_cropped = max_frame < total_frames as isize
            && (v.slice_range.is_some()
                || static_ctx.sample_end < 1.0
                || (is_pad_zone && zone.end < 1.0));
        let slice_span_frames = crate::fast_math::i64_q32_32_to_f32_soft_free(
            loop_len_q32.max(crate::fast_math::Q32_ONE_I64),
        );
        let slice_fade_len = (SLICE_EDGE_FADE_SECS
            * static_ctx.engine_sample_rate
            * abs_speed.max(MIN_SLICE_FADE_SPEED))
        .min(slice_span_frames * MAX_SLICE_FADE_SPAN_FRAC);
        let slice_fade_q32 = crate::fast_math::f32_to_i64_q32_32_soft_free(slice_fade_len);
        let apply_slice_fade = is_one_shot
            && (is_start_cropped || is_end_cropped)
            && slice_fade_q32 > crate::fast_math::Q32_ONE_I64;
        let inv_slice_fade_frames = if apply_slice_fade {
            1.0 / slice_fade_len
        } else {
            0.0
        };

        let crop_start = (min_frame.max(0) as usize).min(total_frames);
        let crop_end = (max_frame.max(0) as usize).min(total_frames);
        let cropped_pcm = if crop_start < crop_end {
            &pcm[crop_start * channels..crop_end * channels]
        } else {
            &[][..]
        };
        let cropped_frames = crop_end.saturating_sub(crop_start);
        let crop_base = crop_start as isize;

        let mut pos_q32 = v.pos_q32();
        let mut mod_subblock_tick = 0usize;
        let (
            mut cached_k,
            mut cached_g,
            mut cached_a1,
            mut cached_a2,
            mut cached_a3,
            mut cached_lf,
            mut cached_eff_c,
        ) = (
            0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 1.0_f32, 1.0_f32,
        );

        for (i, &c_val) in c_vals.iter().enumerate().take(chunk_frames) {
            if let Some(rem) = v.release_delay {
                if rem == 0 {
                    v.release_delay = None;
                    v.env.release();
                    v.filter_env.release();
                } else {
                    v.release_delay = Some(rem - 1);
                }
            }
            if v.delay > 0 {
                v.delay -= 1;
                continue;
            }
            let env_val = v.env.process();
            let f_env_val = v.filter_env.process();

            let (k, g, a1, a2, a3, ladder_factor, effective_c_val) = if has_voice_filter_mod {
                if mod_subblock_tick.is_multiple_of(VOICE_FILTER_MOD_SUBBLOCK_FRAMES) {
                    let base_fc = if nyquist < MIN_NYQUIST_HZ {
                        nyquist
                    } else {
                        (cutoff_hz(c_val) * layer_c_mult).clamp(MIN_NYQUIST_HZ, nyquist)
                    };
                    let total_st =
                        f_env_val * static_ctx.filter_env_amount + keytrack_st + vel_cutoff_st;
                    let fc = (base_fc * crate::fast_math::semitone_ratio(total_st))
                        .clamp(MIN_NYQUIST_HZ, nyquist);
                    cached_g = crate::fast_math::fast_tan_for_filter(fc, inv_sr);
                    cached_k = if layer_r_off.abs() > FILTER_MOD_EPS {
                        (coeffs.ks[i] - layer_r_off * 1.9).clamp(0.05, 2.0)
                    } else {
                        coeffs.ks[i]
                    };
                    cached_a1 = 1.0 / (1.0 + cached_g * (cached_g + cached_k));
                    cached_a2 = cached_g * cached_a1;
                    cached_a3 = cached_g * cached_a2;
                    cached_lf = 1.0 / (1.0 + cached_g.clamp(0.0, 1.0));
                    cached_eff_c = fc * inv_nyquist;
                }
                mod_subblock_tick += 1;
                (
                    cached_k,
                    cached_g,
                    cached_a1,
                    cached_a2,
                    cached_a3,
                    cached_lf,
                    cached_eff_c,
                )
            } else {
                (
                    coeffs.ks[i],
                    coeffs.gs[i],
                    coeffs.a1s[i],
                    coeffs.a2s[i],
                    coeffs.a3s[i],
                    coeffs.ladder_factors[i],
                    normalized_cutoff(c_val),
                )
            };

            let (crossfade_active, weight_fade_in, weight_fade_out, xfade_pos_q32) = if has_xfade {
                if is_loop_fwd && pos_q32 > fwd_xfade_start_q32 {
                    let into_q32 = pos_q32.saturating_sub(fwd_xfade_start_q32);
                    let t = (crate::fast_math::i64_q32_32_to_f32_soft_free(into_q32)
                        * inv_xfade_samples)
                        .clamp(0.0, 1.0);
                    let (sin_t, cos_t) =
                        crate::fast_math::fast_sin_cos_norm(t * QUARTER_TURN_SCALE);
                    (true, sin_t, cos_t, pos_q32.saturating_sub(loop_len_q32))
                } else if is_loop_rev && pos_q32 < rev_xfade_end_q32 {
                    let into_q32 = rev_xfade_end_q32.saturating_sub(pos_q32);
                    let t = (crate::fast_math::i64_q32_32_to_f32_soft_free(into_q32)
                        * inv_xfade_samples)
                        .clamp(0.0, 1.0);
                    let (sin_t, cos_t) =
                        crate::fast_math::fast_sin_cos_norm(t * QUARTER_TURN_SCALE);
                    (true, sin_t, cos_t, pos_q32.saturating_add(loop_len_q32))
                } else {
                    (false, 0.0_f32, 1.0_f32, 0_i64)
                }
            } else {
                (false, 0.0_f32, 1.0_f32, 0_i64)
            };

            let slice_edge_gain = if apply_slice_fade {
                if pos_q32 < l_start_q32 || pos_q32 >= l_end_q32 {
                    0.0
                } else {
                    let mut g_edge = 1.0_f32;
                    if is_start_cropped {
                        let d = pos_q32.saturating_sub(l_start_q32);
                        if d < slice_fade_q32 {
                            let t = (crate::fast_math::i64_q32_32_to_f32_soft_free(d)
                                * inv_slice_fade_frames)
                                .clamp(0.0, 1.0);
                            g_edge *= HALF_COSINE_SCALE
                                * (1.0 - crate::fast_math::fast_cos(core::f32::consts::PI * t));
                        }
                    }
                    if is_end_cropped {
                        let d = l_end_q32.saturating_sub(pos_q32);
                        if d < slice_fade_q32 {
                            let t = (crate::fast_math::i64_q32_32_to_f32_soft_free(d)
                                * inv_slice_fade_frames)
                                .clamp(0.0, 1.0);
                            g_edge *= HALF_COSINE_SCALE
                                * (1.0 - crate::fast_math::fast_cos(core::f32::consts::PI * t));
                        }
                    }
                    g_edge
                }
            } else {
                1.0
            };

            let run_filter = match filter_type {
                FilterType::Lowpass => effective_c_val < FILTER_BYPASS_LOWPASS,
                FilterType::Highpass => effective_c_val > FILTER_BYPASS_HIGHPASS,
                FilterType::Bandpass
                | FilterType::Notch
                | FilterType::Allpass
                | FilterType::Ladder => true,
            };
            if v.clip_env.warp_map.is_active() {
                let (mapped_src, _) = v
                    .clip_env
                    .warp_map
                    .map_frame(v.clip_env.elapsed_frames as f32);
                pos_q32 = crate::fast_math::f32_to_i64_q32_32_soft_free(mapped_src);
            }
            let (clip_gain, clip_fade_finished) = v.clip_env.step_frame();
            let vca = env_val * vel_amp_gain * db_gain * clip_gain;

            let read_channel = |sample_pos_q32: i64, safe_ch: usize| -> f32 {
                let idx = q32_to_frame_isize(sample_pos_q32);
                if idx < min_frame || idx >= max_frame || cropped_frames == 0 {
                    return 0.0;
                }
                let frac = q32_to_frac_f32(sample_pos_q32);
                let rel_idx = ((idx - crop_base).max(0) as usize).min(cropped_frames - 1);
                if static_ctx.linear_interpolation {
                    let next_rel = (rel_idx + 1).min(cropped_frames - 1);
                    let s1 = cropped_pcm[rel_idx * channels + safe_ch];
                    let s2 = cropped_pcm[next_rel * channels + safe_ch];
                    s1 + frac * (s2 - s1)
                } else if use_mip_map && let Some(ref mm) = v.mip_map {
                    mm.sample_at_q32(sample_pos_q32.max(0) as u64, safe_ch, abs_speed)
                } else if use_sinc {
                    if channels == 1 {
                        crate::dsp::sinc_interp::sinc_interp_bandlimited_mono_with_tier(
                            cropped_pcm,
                            rel_idx,
                            frac,
                            sinc_tier,
                        )
                    } else {
                        crate::dsp::sinc_interp::sinc_interp_bandlimited_strided(
                            cropped_pcm,
                            rel_idx,
                            frac,
                            channels,
                            safe_ch,
                            abs_speed,
                        )
                    }
                } else {
                    let max_rel = (cropped_frames - 1) as isize;
                    let r = rel_idx as isize;
                    let s0 = cropped_pcm[(r - 1).clamp(0, max_rel) as usize * channels + safe_ch];
                    let s1 = cropped_pcm[rel_idx * channels + safe_ch];
                    let s2 = cropped_pcm[(r + 1).clamp(0, max_rel) as usize * channels + safe_ch];
                    let s3 = cropped_pcm[(r + 2).clamp(0, max_rel) as usize * channels + safe_ch];
                    hermite_interp(s0, s1, s2, s3, frac)
                }
            };

            let read_stereo_pair = |sample_pos_q32: i64| -> (f32, f32) {
                let idx = q32_to_frame_isize(sample_pos_q32);
                if idx < min_frame || idx >= max_frame || cropped_frames == 0 {
                    return (0.0, 0.0);
                }
                if channels == 1 {
                    let m = read_channel(sample_pos_q32, 0);
                    return (m, m);
                }
                let frac = q32_to_frac_f32(sample_pos_q32);
                let rel_idx = ((idx - crop_base).max(0) as usize).min(cropped_frames - 1);
                if channels == 2 {
                    if static_ctx.linear_interpolation {
                        let next_rel = (rel_idx + 1).min(cropped_frames - 1);
                        let l1 = cropped_pcm[rel_idx * 2];
                        let r1 = cropped_pcm[rel_idx * 2 + 1];
                        let l2 = cropped_pcm[next_rel * 2];
                        let r2 = cropped_pcm[next_rel * 2 + 1];
                        (l1 + frac * (l2 - l1), r1 + frac * (r2 - r1))
                    } else if use_mip_map && let Some(ref mm) = v.mip_map {
                        mm.sample_stereo_at_q32(sample_pos_q32.max(0) as u64, abs_speed)
                    } else if use_sinc {
                        crate::dsp::sinc_interp::sinc_interp_bandlimited_stereo_with_tier(
                            cropped_pcm,
                            rel_idx,
                            frac,
                            sinc_tier,
                        )
                    } else {
                        crate::dsp::sinc_interp::hermite_4pt_stereo(cropped_pcm, rel_idx, frac)
                    }
                } else {
                    (
                        read_channel(sample_pos_q32, 0),
                        read_channel(sample_pos_q32, 1),
                    )
                }
            };

            if out_channels == 2 {
                let (mut sl, mut sr) = read_stereo_pair(pos_q32);
                if crossfade_active {
                    let (xl, xr) = read_stereo_pair(xfade_pos_q32);
                    sl = sl * weight_fade_out + xl * weight_fade_in;
                    sr = sr * weight_fade_out + xr * weight_fade_in;
                } else {
                    sl *= weight_fade_out;
                    sr *= weight_fade_out;
                }
                sl *= slice_edge_gain;
                sr *= slice_edge_gain;

                if run_filter {
                    if filter_type == FilterType::Ladder {
                        let k_ladder = args.r_vals[i] * LADDER_RESONANCE_SCALING;
                        sl = v.ladder_filters[0].process_sample(
                            sl,
                            g,
                            k_ladder,
                            ladder_factor,
                            static_ctx.sqrt_input_gain,
                        );
                        sr = v.ladder_filters[1].process_sample(
                            sr,
                            g,
                            k_ladder,
                            ladder_factor,
                            static_ctx.sqrt_input_gain,
                        );
                    } else {
                        v.filters[0].k = k;
                        v.filters[0].filter_type = filter_type;
                        sl = v.filters[0].process_sample(sl, a1, a2, a3);
                        v.filters[1].k = k;
                        v.filters[1].filter_type = filter_type;
                        sr = v.filters[1].process_sample(sr, a1, a2, a3);
                    }
                }

                let out_base = (chunk_start + i) * 2;
                if out_base + 1 < args.out_raw.len() {
                    args.out_raw[out_base] += sl * vca * left_pan;
                    args.out_raw[out_base + 1] += sr * vca * right_pan;
                }
            } else {
                for ch in 0..out_channels {
                    let safe_ch = if channels == 1 {
                        0
                    } else {
                        (ch % channels).min(channels.saturating_sub(1))
                    };
                    let mut sample = read_channel(pos_q32, safe_ch) * weight_fade_out;
                    if crossfade_active {
                        sample += read_channel(xfade_pos_q32, safe_ch) * weight_fade_in;
                    }
                    sample *= slice_edge_gain;

                    if run_filter {
                        if filter_type == FilterType::Ladder {
                            let f = &mut v.ladder_filters[ch % 2];
                            let k_ladder = args.r_vals[i] * LADDER_RESONANCE_SCALING;
                            sample = f.process_sample(
                                sample,
                                g,
                                k_ladder,
                                ladder_factor,
                                static_ctx.sqrt_input_gain,
                            );
                        } else {
                            let f = &mut v.filters[ch % 2];
                            f.k = k;
                            f.filter_type = filter_type;
                            sample = f.process_sample(sample, a1, a2, a3);
                        }
                    }

                    let pan_gain = if out_channels == 1 {
                        1.0
                    } else if ch == 0 {
                        left_pan
                    } else if ch == 1 {
                        right_pan
                    } else {
                        1.0
                    };
                    let out_idx = (chunk_start + i) * out_channels + ch;
                    if out_idx < args.out_raw.len() {
                        args.out_raw[out_idx] += sample * vca * pan_gain;
                    }
                }
            }

            if clip_fade_finished {
                v.env.state = crate::dsp::EnvelopeState::Idle;
                v.env.current_level = 0.0;
                v.playing = false;
                break;
            }
            if !v.clip_env.warp_map.is_active() {
                let step_q32 = if v.ping_pong_reverse {
                    step_fwd_q32.saturating_neg()
                } else {
                    step_fwd_q32
                };
                pos_q32 = pos_q32.saturating_add(step_q32);
                let eff_rev_mode = match v.clip_env.reverse_one_shot {
                    Some(true) => super::super::ReversePlayMode::OneShot,
                    Some(false) => super::super::ReversePlayMode::Loop,
                    None => static_ctx.reverse_play_mode,
                };
                if (step_q32 >= 0 && pos_q32 >= l_end_q32)
                    || (step_q32 < 0 && pos_q32 < l_start_q32)
                {
                    pos_q32 = wrap_voice_loop_bounds_q32_with_reverse_mode(
                        pos_q32,
                        v,
                        zone.loop_mode,
                        eff_rev_mode,
                        l_start_q32,
                        l_end_q32,
                    );
                }
            }
        }

        v.set_pos_q32(pos_q32);
    }
}
