use super::{
    FILTER_BYPASS_HIGHPASS, FILTER_BYPASS_LOWPASS, FastMathExt, FilterType, LoopMode,
    NORMALIZED_CUTOFF_FULL_SCALE_HZ, SamplerNode, SamplerStaticContext, TimeStretchVoiceArgs,
    cutoff_hz, normalized_cutoff,
};
#[cfg(feature = "time-stretch")]
use crate::modules::sampler::lookup::get_sample_flex;

impl SamplerNode {
    #[cfg(feature = "time-stretch")]
    pub(super) fn process_time_stretch_voices(&mut self, args: TimeStretchVoiceArgs<'_>) {
        let chunk_frames = args.chunk_frames;
        let chunk_start = args.chunk_start;
        let c_vals = args.c_vals;
        let r_vals = args.r_vals;
        let coeffs = args.coeffs;
        let out_channels = args.out_channels;
        let out_raw = args.out_raw;
        let bpm = args.bpm;
        let vocoder_done = args.vocoder_done;
        let voice_pitch_factors = args.voice_pitch_factors;
        let context = args.context;

        if context.budget_exceeded() {
            self.shed_excess_voices_for_budget(self.engine_sample_rate);
        }
        let static_ctx = SamplerStaticContext {
            engine_sample_rate: self.engine_sample_rate,
            storage: self.storage.0.as_deref(),
            sqrt_input_gain: (1.0 + self.drive).fast_sqrt(),
            speed: self.speed * self.warp_speed.max(0.01),
            bpm_sync: self.bpm_sync,
            grain_size: self.grain_size,
            stretch_mode: super::SamplerTimeStretchMode::Warp,
            filter_type: self.get_filter_type(),
            release: self.release,
            attack: self.attack,
            decay: self.decay,
            sustain: self.sustain,
            filter_attack: self.filter_attack,
            filter_decay: self.filter_decay,
            filter_sustain: self.filter_sustain,
            filter_release: self.filter_release,
            filter_env_amount: self.filter_env_amount,
            filter_keytrack: self.filter_keytrack,
            sample_start: self.sample_start,
            sample_end: self.sample_end,
            loop_start: self.loop_start,
            loop_end: self.loop_end,
            linear_interpolation: self.linear_interpolation,
            reverse_play_mode: self.reverse_play_mode,
            layer_b_cutoff: &self.layer_b_cutoff,
            layer_b_resonance: &self.layer_b_resonance,
        };
        let filter_type = static_ctx.filter_type;
        if self.scratch.env_vals.len() < chunk_frames
            || self.scratch.vocoder_out.len() < chunk_frames
            || self.scratch.vocoder_in.len() < chunk_frames * 32
        {
            #[cfg(any(feature = "std", test))]
            let allow_cold_alloc = !crate::safety::is_in_real_time_context();
            #[cfg(not(any(feature = "std", test)))]
            let allow_cold_alloc = false;
            if allow_cold_alloc {
                self.scratch
                    .env_vals
                    .resize(self.scratch.env_vals.len().max(chunk_frames), 0.0);
                self.scratch
                    .vocoder_out
                    .resize(self.scratch.vocoder_out.len().max(chunk_frames), 0.0);
                self.scratch
                    .vocoder_in
                    .resize(self.scratch.vocoder_in.len().max(chunk_frames * 32), 0.0);
            } else {
                return;
            }
        }
        let global_is_warp = super::SamplerTimeStretchMode::from_param(self.time_stretch)
            == super::SamplerTimeStretchMode::Warp;
        let crate::modules::sampler::node::SamplerScratchBuffers {
            env_vals: ref mut scratch_env_vals,
            vocoder_in: ref mut scratch_vocoder_in,
            vocoder_out: ref mut scratch_vocoder_out,
            ..
        } = *self.scratch;
        for (v_idx, v) in self.voices.iter_mut().enumerate() {
            let voice_wants_vocoder = v.clip_env.stretch_override.map_or(
                global_is_warp,
                crate::modules::sampler::node::clip_engine::ClipStretchOverride::uses_vocoder,
            );
            if !v.playing || !voice_wants_vocoder || v.vocoders.is_empty() {
                continue;
            }
            if v.delay >= chunk_frames {
                v.delay -= chunk_frames;
                if let Some(slot) = vocoder_done.get_mut(v_idx) {
                    *slot = true;
                }
                continue;
            }

            if let Some(zone) = v.zone.as_ref() {
                let mut warp_speed = v.clip_env.speed_override.unwrap_or(static_ctx.speed);
                if v.clip_env.speed_override.is_none()
                    && let Some(base_bpm) = zone.base_bpm
                    && base_bpm > 0.0
                {
                    warp_speed *= bpm / base_bpm.max(1.0);
                }

                let calculated_sr_ratio = zone.sample_rate / self.engine_sample_rate;
                if calculated_sr_ratio > 32.0 {
                    crate::logging::error!(
                        "process_time_stretch_voices: sr_ratio {calculated_sr_ratio} exceeds limit! Deactivating voice."
                    );
                    v.playing = false;
                    if let Some(z) = v.zone.take() {
                        Self::retire_sample_data(
                            &mut self.garbage_tx,
                            &mut self.garbage_rx,
                            z.data,
                        );
                    }
                    continue;
                }
                let sr_ratio = calculated_sr_ratio;
                let total_frames = zone.data.len() / (zone.channels as usize).max(1);
                let (l_start_q32, l_end_q32) =
                    super::compute_voice_loop_bounds_q32(&static_ctx, v, zone, total_frames);
                let is_reverse = zone.loop_mode == LoopMode::Reverse;
                let rev_one_shot = v.clip_env.reverse_one_shot.unwrap_or(
                    static_ctx.reverse_play_mode == super::super::ReversePlayMode::OneShot,
                );
                let is_one_shot = zone.loop_mode == LoopMode::Off || (is_reverse && rev_one_shot);
                let (cur_pos_q32, target_pos_q32, time_ratio) = if v.clip_env.warp_map.is_active() {
                    let t0 = v.clip_env.elapsed_frames as f32;
                    let t1 = v
                        .clip_env
                        .elapsed_frames
                        .saturating_add(chunk_frames as u32) as f32;
                    let (src0, _) = v.clip_env.warp_map.map_frame(t0);
                    let (src1, _) = v.clip_env.warp_map.map_frame(t1);
                    let ds = (src1 - src0).abs().max(0.01);
                    let tr = ((chunk_frames as f32) / ds).clamp(0.1, 10.0);
                    (
                        crate::fast_math::f32_to_i64_q32_32_soft_free(src0),
                        crate::fast_math::f32_to_i64_q32_32_soft_free(src1),
                        tr,
                    )
                } else {
                    let cp = v.pos_q32();
                    let adv = crate::fast_math::f32_to_i64_q32_32_soft_free(
                        ((chunk_frames as f32) * warp_speed * sr_ratio).max(0.0),
                    );
                    let tp = if is_reverse {
                        cp.saturating_sub(adv)
                    } else {
                        cp.saturating_add(adv)
                    };
                    (cp, tp, 1.0 / (warp_speed * sr_ratio).max(0.01))
                };
                let start_frame = cur_pos_q32 >> crate::fast_math::Q32_SHIFT;
                let end_frame = target_pos_q32 >> crate::fast_math::Q32_SHIFT;
                let calculated_in_count = start_frame.abs_diff(end_frame) as usize;
                if calculated_in_count > chunk_frames * 32 {
                    crate::logging::error!(
                        "process_time_stretch_voices: in_count {calculated_in_count} exceeds limit! Deactivating voice."
                    );
                    v.playing = false;
                    if let Some(z) = v.zone.take() {
                        Self::retire_sample_data(
                            &mut self.garbage_tx,
                            &mut self.garbage_rx,
                            z.data,
                        );
                    }
                    continue;
                }
                let in_count = calculated_in_count;
                let src_channels = zone.channels as usize;

                let env_vals = &mut scratch_env_vals[..chunk_frames];
                let r_val = if self.release < 0.005 {
                    0.0
                } else {
                    v.release.unwrap_or(self.release)
                };

                v.env.set_params(
                    v.attack.unwrap_or(self.attack),
                    v.decay.unwrap_or(self.decay),
                    v.sustain.unwrap_or(self.sustain),
                    r_val,
                    static_ctx.engine_sample_rate,
                );

                let mut filter_env_vals = [0.0_f32; 128];
                for (idx, item) in env_vals.iter_mut().enumerate().take(chunk_frames) {
                    if let Some(rem) = v.release_delay {
                        if rem == 0 {
                            v.release_delay = None;
                            v.env.release();
                            v.filter_env.release();
                        } else {
                            v.release_delay = Some(rem - 1);
                        }
                    }
                    *item = v.env.process();
                    if idx < filter_env_vals.len() {
                        filter_env_vals[idx] = v.filter_env.process();
                    }
                }

                let pan = (zone.pan + self.pan).clamp(-1.0, 1.0);
                let left_pan =
                    crate::fast_math::fast_cos((pan + 1.0) * core::f32::consts::PI / 4.0);
                let right_pan =
                    crate::fast_math::fast_sin((pan + 1.0) * core::f32::consts::PI / 4.0);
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
                let has_voice_filter_mod = static_ctx.filter_env_amount.abs() > 1e-4
                    || static_ctx.filter_keytrack.abs() > 1e-4
                    || vel_cutoff_st.abs() > 1e-4
                    || (layer_c_mult - 1.0).abs() > 1e-4
                    || layer_r_off.abs() > 1e-4;
                let nyquist = (static_ctx.engine_sample_rate * 0.45).max(20.0);
                let inv_sr = 1.0 / static_ctx.engine_sample_rate;
                let keytrack_st = (f32::from(v.note) - 60.0) * static_ctx.filter_keytrack;
                let pitch_scale = v
                    .clip_env
                    .pitch_st_override
                    .map_or_else(
                        || voice_pitch_factors.get(v_idx).copied().unwrap_or(1.0),
                        crate::modules::drum_machine::sample_articulation::exact_semitone_ratio_f32,
                    )
                    .clamp(0.125, 8.0);

                let formant_preserve = v.clip_env.stretch_override.map_or(
                    self.time_stretch >= 0.95,
                    crate::modules::sampler::node::clip_engine::ClipStretchOverride::preserves_formants,
                );
                let loop_span = l_end_q32.abs_diff(l_start_q32);
                let next_pos_q32 = if is_one_shot || loop_span == 0 {
                    target_pos_q32
                } else if target_pos_q32 >= l_end_q32 {
                    l_start_q32
                        .wrapping_add_unsigned(target_pos_q32.abs_diff(l_end_q32) % loop_span)
                } else if target_pos_q32 < l_start_q32 {
                    l_end_q32
                        .wrapping_sub_unsigned(l_start_q32.abs_diff(target_pos_q32) % loop_span)
                } else {
                    target_pos_q32
                };

                for ch in 0..src_channels.min(v.vocoders.len()) {
                    let in_buf = &mut *scratch_vocoder_in;
                    let mut p_q32 = cur_pos_q32;
                    for item in in_buf.iter_mut().take(in_count) {
                        if is_one_shot && (p_q32 < l_start_q32 || p_q32 >= l_end_q32) {
                            *item = 0.0;
                        } else {
                            let frame_u64 = u64::from(super::q32_to_frame_u32(p_q32));
                            *item = get_sample_flex(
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
                                frame_u64 << crate::fast_math::Q32_SHIFT,
                                ch,
                                static_ctx.storage,
                            );
                        }
                        if is_reverse {
                            p_q32 = p_q32.saturating_sub(crate::fast_math::Q32_ONE_I64);
                            if !is_one_shot && p_q32 < l_start_q32 && loop_span > 0 {
                                p_q32 = l_end_q32
                                    .wrapping_sub_unsigned(l_start_q32.abs_diff(p_q32) % loop_span);
                            }
                        } else {
                            p_q32 = p_q32.saturating_add(crate::fast_math::Q32_ONE_I64);
                            if !is_one_shot && p_q32 >= l_end_q32 && loop_span > 0 {
                                p_q32 = l_start_q32
                                    .wrapping_add_unsigned(p_q32.abs_diff(l_end_q32) % loop_span);
                            }
                        }
                    }

                    let out_scratch = &mut *scratch_vocoder_out;
                    v.vocoders[ch].process_block(
                        &in_buf[..in_count],
                        &mut out_scratch[..chunk_frames],
                        time_ratio,
                        pitch_scale,
                        formant_preserve,
                    );

                    let db_gain = crate::fast_math::db_to_linear(zone.attenuation_db)
                        * v.layer_gain
                        * v.slice_gain;

                    for k_frame in 0..chunk_frames {
                        let mut sample = out_scratch[k_frame];
                        let f_env_val = filter_env_vals.get(k_frame).copied().unwrap_or(0.0);

                        let (k, g, a1, a2, a3, ladder_factor, effective_c_val) =
                            if has_voice_filter_mod {
                                let base_fc = (cutoff_hz(c_vals[k_frame]) * layer_c_mult)
                                    .clamp(20.0, nyquist);
                                let total_st = f_env_val * static_ctx.filter_env_amount
                                    + keytrack_st
                                    + vel_cutoff_st;
                                let fc = (base_fc * crate::fast_math::semitone_ratio(total_st))
                                    .clamp(20.0, nyquist);
                                let g_v = crate::fast_math::fast_tan_for_filter(fc, inv_sr);
                                let k_v = if layer_r_off.abs() > 1e-4 {
                                    (coeffs.ks[k_frame] - layer_r_off * 1.9).clamp(0.05, 2.0)
                                } else {
                                    coeffs.ks[k_frame]
                                };
                                let a1_v = 1.0 / (1.0 + g_v * (g_v + k_v));
                                let a2_v = g_v * a1_v;
                                let a3_v = g_v * a2_v;
                                let lf_v = 1.0 / (1.0 + g_v.clamp(0.0, 1.0));
                                (
                                    k_v,
                                    g_v,
                                    a1_v,
                                    a2_v,
                                    a3_v,
                                    lf_v,
                                    fc / NORMALIZED_CUTOFF_FULL_SCALE_HZ,
                                )
                            } else {
                                (
                                    coeffs.ks[k_frame],
                                    coeffs.gs[k_frame],
                                    coeffs.a1s[k_frame],
                                    coeffs.a2s[k_frame],
                                    coeffs.a3s[k_frame],
                                    coeffs.ladder_factors[k_frame],
                                    normalized_cutoff(c_vals[k_frame]),
                                )
                            };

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
                                let k_lad = r_vals[k_frame] * 3.95;

                                sample = f.process_sample(
                                    sample,
                                    g,
                                    k_lad,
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

                        // Per-Voice VCA AFTER Per-Voice VCF (including exact clip fade/crossfade)
                        let clip_g = v.clip_env.gain_at_offset(k_frame as u32);
                        sample *= env_vals[k_frame] * vel_amp_gain * db_gain * clip_g;

                        for out_ch in 0..out_channels {
                            if src_channels == 1 || out_ch == ch {
                                let pan_gain = if out_channels == 1 {
                                    1.0
                                } else if out_ch == 0 {
                                    left_pan
                                } else if out_ch == 1 {
                                    right_pan
                                } else {
                                    1.0
                                };
                                out_raw[(chunk_start + k_frame) * out_channels + out_ch] +=
                                    sample * pan_gain;
                            }
                        }
                    }
                }
                v.set_pos_q32(next_pos_q32);
                let clip_fade_done = if v.clip_env.active {
                    v.clip_env.elapsed_frames = v
                        .clip_env
                        .elapsed_frames
                        .saturating_add(chunk_frames as u32);
                    v.clip_env.total_frames > 0
                        && v.clip_env.fade_out_frames > 0
                        && v.clip_env.elapsed_frames >= v.clip_env.total_frames
                } else {
                    false
                };
                if clip_fade_done {
                    v.env.state = crate::dsp::EnvelopeState::Idle;
                    v.env.current_level = 0.0;
                }
                let past_end = (!is_reverse && next_pos_q32 >= l_end_q32)
                    || (is_reverse && next_pos_q32 < l_start_q32);
                if past_end
                    && is_one_shot
                    && v.env.state != crate::dsp::EnvelopeState::Release
                    && v.env.state != crate::dsp::EnvelopeState::Idle
                {
                    v.env.release();
                    v.filter_env.release();
                }
                if v.env.is_idle() {
                    v.playing = false;
                    if let Some(z) = v.zone.take() {
                        Self::retire_sample_data(
                            &mut self.garbage_tx,
                            &mut self.garbage_rx,
                            z.data,
                        );
                    }
                    for vocoder in &mut v.vocoders {
                        vocoder.reset();
                    }
                }
                if let Some(slot) = vocoder_done.get_mut(v_idx) {
                    *slot = true;
                }
            }
        }
    }
}
