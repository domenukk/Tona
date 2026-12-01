use super::{
    FILTER_BYPASS_HIGHPASS, FILTER_BYPASS_LOWPASS, FilterType, LADDER_RESONANCE_SCALING, LoopMode,
    MAX_Q32_SAFE_SPEED, MIN_RELEASE_TIME, SamplerNode, SamplerStaticContext, StandardVoiceArgs,
    VoiceSpecificArgs, compute_voice_loop_bounds_q32, cutoff_hz, frames_usize_to_q32,
    hermite_interp, normalized_cutoff, q32_to_frac_f32, q32_to_frame_isize,
    wrap_voice_loop_bounds_q32_with_reverse_mode,
};

const QUARTER_TURN_SCALE: f32 = 0.25;
const VOICE_FILTER_MOD_SUBBLOCK_FRAMES: usize = 8;
const MIN_NYQUIST_HZ: f32 = 20.0;
const NYQUIST_RATIO: f32 = 0.45;
const FILTER_MOD_EPS: f32 = 1.0e-4;
const MIDDLE_C_MIDI: f32 = 60.0;

impl SamplerNode {
    pub(super) fn process_regular_voice_disk(
        static_ctx: &SamplerStaticContext<'_>,
        voice_args: VoiceSpecificArgs<'_>,
        args: &mut StandardVoiceArgs<'_>,
    ) {
        let v = &mut *voice_args.v;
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

        let (l_start_q32, l_end_q32) =
            compute_voice_loop_bounds_q32(static_ctx, v, zone, total_frames);
        let l_start_frame = q32_to_frame_isize(l_start_q32);
        let l_end_frame = q32_to_frame_isize(l_end_q32);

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

        let safe_speed_in = if speed_in.is_finite() {
            speed_in.max(0.0)
        } else {
            0.0
        };
        let raw_speed = sr_ratio * pitch_factor * safe_speed_in * step_sign;
        let speed = if raw_speed.is_finite() {
            raw_speed.clamp(-MAX_Q32_SAFE_SPEED, MAX_Q32_SAFE_SPEED)
        } else {
            0.0
        };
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
            && static_ctx.reverse_play_mode == super::super::ReversePlayMode::OneShot;
        let is_one_shot = zone.loop_mode == LoopMode::Off || is_reverse_one_shot;
        let is_loop_fwd = zone.loop_mode == LoopMode::Forward;
        let is_loop_rev = zone.loop_mode == LoopMode::Reverse && !is_reverse_one_shot;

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

            let idx1 = q32_to_frame_isize(pos_q32);
            let frac1 = q32_to_frac_f32(pos_q32);
            let (idx2, frac2) = if crossfade_active {
                (
                    q32_to_frame_isize(xfade_pos_q32),
                    q32_to_frac_f32(xfade_pos_q32),
                )
            } else {
                (0, 0.0)
            };

            let ch_u64 = u64::from(zone.channels.max(1));
            let cache_origin_frame = v.cache_origin_pos / ch_u64;
            let cached_mono = if zone.channels == 1 {
                let mut read_mono = |idx: isize, frac: f32| -> f32 {
                    let mut get_raw = |offset: isize| -> f32 {
                        let curr = idx.saturating_add(offset);
                        if curr < 0 || curr >= total_frames as isize {
                            return 0.0;
                        }
                        if (curr as u64) < cache_origin_frame {
                            return 0.0;
                        }
                        if is_one_shot && (curr >= l_end_frame || curr < l_start_frame) {
                            return 0.0;
                        }
                        crate::modules::sampler::lookup::get_sample_flex(
                            crate::modules::sampler::lookup::SampleLookupContext {
                                block_valid: &mut v.block_valid,
                                block_start: &mut v.block_start,
                                block_buf: &mut v.block_buf,
                                byte_buf: &mut v.byte_buf,
                                stream_idx: v.stream_idx,
                                rolling_cache: &v.rolling_cache,
                                cache_write_pos: v.cache_write_pos,
                            },
                            zone,
                            (curr as u64) << crate::fast_math::Q32_SHIFT,
                            0,
                            static_ctx.storage,
                        )
                    };
                    if static_ctx.linear_interpolation {
                        let s1 = get_raw(0);
                        let s2 = get_raw(1);
                        s1 + frac * (s2 - s1)
                    } else {
                        hermite_interp(get_raw(-1), get_raw(0), get_raw(1), get_raw(2), frac)
                    }
                };
                let mut m = read_mono(idx1, frac1) * weight_fade_out;
                if crossfade_active {
                    m += read_mono(idx2, frac2) * weight_fade_in;
                }
                Some(m)
            } else {
                None
            };

            for ch in 0..out_channels {
                let mut sample = if let Some(m) = cached_mono {
                    m
                } else {
                    let sample_ch = match core::num::NonZeroUsize::new(zone.channels as usize) {
                        Some(zone_ch) if zone_ch.get() > 1 => ch % zone_ch,
                        Some(_) | None => 0,
                    };
                    let mut read_sample = |idx: isize, frac: f32| -> f32 {
                        let mut get_raw = |offset: isize| -> f32 {
                            let curr = idx.saturating_add(offset);
                            if curr < 0 || curr >= total_frames as isize {
                                return 0.0;
                            }
                            if (curr as u64) < cache_origin_frame {
                                return 0.0;
                            }
                            if is_one_shot && (curr >= l_end_frame || curr < l_start_frame) {
                                return 0.0;
                            }
                            crate::modules::sampler::lookup::get_sample_flex(
                                crate::modules::sampler::lookup::SampleLookupContext {
                                    block_valid: &mut v.block_valid,
                                    block_start: &mut v.block_start,
                                    block_buf: &mut v.block_buf,
                                    byte_buf: &mut v.byte_buf,
                                    stream_idx: v.stream_idx,
                                    rolling_cache: &v.rolling_cache,
                                    cache_write_pos: v.cache_write_pos,
                                },
                                zone,
                                (curr as u64) << crate::fast_math::Q32_SHIFT,
                                sample_ch,
                                static_ctx.storage,
                            )
                        };
                        if static_ctx.linear_interpolation {
                            let s1 = get_raw(0);
                            let s2 = get_raw(1);
                            s1 + frac * (s2 - s1)
                        } else {
                            hermite_interp(get_raw(-1), get_raw(0), get_raw(1), get_raw(2), frac)
                        }
                    };
                    let mut s = read_sample(idx1, frac1) * weight_fade_out;
                    if crossfade_active {
                        s += read_sample(idx2, frac2) * weight_fade_in;
                    }
                    s
                };

                // Canonical per-voice chain: Sample Interp -> Per-Voice VCF -> Per-Voice VCA -> Pan
                let run_filter = match filter_type {
                    FilterType::Lowpass => effective_c_val < FILTER_BYPASS_LOWPASS,
                    FilterType::Highpass => effective_c_val > FILTER_BYPASS_HIGHPASS,
                    FilterType::Bandpass
                    | FilterType::Notch
                    | FilterType::Allpass
                    | FilterType::Ladder => true,
                };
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

                sample *= env_val * vel_amp_gain * db_gain * pan_gain;

                args.out_raw[(chunk_start + i) * out_channels + ch] += sample;
            }

            let step_q32 = if v.ping_pong_reverse {
                step_fwd_q32.saturating_neg()
            } else {
                step_fwd_q32
            };
            pos_q32 = pos_q32.saturating_add(step_q32);
            if (step_q32 >= 0 && pos_q32 >= l_end_q32) || (step_q32 < 0 && pos_q32 < l_start_q32) {
                pos_q32 = wrap_voice_loop_bounds_q32_with_reverse_mode(
                    pos_q32,
                    v,
                    zone.loop_mode,
                    static_ctx.reverse_play_mode,
                    l_start_q32,
                    l_end_q32,
                );
            }
        }

        v.set_pos_q32(pos_q32);
    }
}
