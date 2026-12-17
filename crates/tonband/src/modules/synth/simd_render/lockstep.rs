//! 8-voice lockstep `f32x8` transposed dual-SVF sub-block renderer for [`SynthNode`].

use wide::f32x8;

use super::{
    super::{
        FilterInputs, MAX_CONFIGURABLE_VOICES, MAX_TIMBRE, MIN_TIMBRE, SynthNode,
        SynthRenderContext, SynthVoice, SynthVoiceParams, VoiceFilterMod, VoiceMixGains,
        params::{
            DEFAULT_CUTOFF_HZ, STEREO_CHANNELS, UNIT_RATIO, VOICE_OUT_GAIN_SCALE,
            VOICE_POOL_HEADROOM, ZERO_F32,
        },
    },
    LAST_SIMD_LANE, MID_SIMD_LANE_A, SIMD_LANES,
};
use crate::dsp::FilterType;

const MIN_LOCKSTEP_VOICES: usize = 2;
const MAX_VOICE_SLOTS: usize = MAX_CONFIGURABLE_VOICES + VOICE_POOL_HEADROOM;
const MAX_LOCKSTEP_SVF_STATE: f32 = 64.0;
const HALF_VEC_COUNT: usize = 2;

#[inline(always)]
#[must_use]
fn transpose_8x8(rows: [f32x8; SIMD_LANES]) -> [f32x8; SIMD_LANES] {
    use wide::f32x4;
    let parts: [[f32x4; HALF_VEC_COUNT]; SIMD_LANES] = rows.map(bytemuck::cast);
    let t00 = f32x4::transpose([parts[0][0], parts[1][0], parts[2][0], parts[3][0]]);
    let t01 = f32x4::transpose([parts[0][1], parts[1][1], parts[2][1], parts[3][1]]);
    let t10 = f32x4::transpose([parts[4][0], parts[5][0], parts[6][0], parts[7][0]]);
    let t11 = f32x4::transpose([parts[4][1], parts[5][1], parts[6][1], parts[7][1]]);
    [
        bytemuck::cast([t00[0], t10[0]]),
        bytemuck::cast([t00[1], t10[1]]),
        bytemuck::cast([t00[2], t10[2]]),
        bytemuck::cast([t00[3], t10[3]]),
        bytemuck::cast([t01[0], t11[0]]),
        bytemuck::cast([t01[1], t11[1]]),
        bytemuck::cast([t01[2], t11[2]]),
        bytemuck::cast([t01[3], t11[3]]),
    ]
}

#[inline(always)]
#[must_use]
fn hsum_8_f32x8(vecs: [f32x8; SIMD_LANES]) -> f32x8 {
    use wide::f32x4;
    let fold = |v: f32x8| -> f32x4 {
        let [lo, hi]: [f32x4; HALF_VEC_COUNT] = bytemuck::cast(v);
        lo + hi
    };
    let [a0, a1, a2, a3] =
        f32x4::transpose([fold(vecs[0]), fold(vecs[1]), fold(vecs[2]), fold(vecs[3])]);
    let [b0, b1, b2, b3] =
        f32x4::transpose([fold(vecs[4]), fold(vecs[5]), fold(vecs[6]), fold(vecs[7])]);
    bytemuck::cast([(a0 + a1) + (a2 + a3), (b0 + b1) + (b2 + b3)])
}

#[inline(always)]
#[must_use]
const fn sanitize_svf_state(val: f32) -> f32 {
    if val.is_finite() { val } else { ZERO_F32 }
}

struct LockstepChunkSetup {
    count: usize,
    inc_bases: [f32; SIMD_LANES],
    left_gains: [f32; SIMD_LANES],
    right_gains: [f32; SIMD_LANES],
    pressures: [f32; SIMD_LANES],
    timbres: [f32; SIMD_LANES],
    mix_gains: [VoiceMixGains; SIMD_LANES],
    filter_mods: [VoiceFilterMod; SIMD_LANES],
    left_out_vec: f32x8,
    right_out_vec: f32x8,
    mono_out_vec: f32x8,
    lane_alive: [bool; SIMD_LANES],
    s1_ic1: f32x8,
    s1_ic2: f32x8,
    s2_ic1: f32x8,
    s2_ic2: f32x8,
    stage1_coeffs: (f32x8, f32x8, f32x8),
    stage2_coeffs: (f32x8, f32x8, f32x8),
    g_vec: f32x8,
}

#[inline(always)]
fn step_dual_svf_8x8(
    (s1_ic1, s1_ic2, s2_ic1, s2_ic2): (&mut f32x8, &mut f32x8, &mut f32x8, &mut f32x8),
    (a1, a2, a3): (f32x8, f32x8, f32x8),
    (b1, b2, b3): (f32x8, f32x8, f32x8),
    driven_by_lane: [f32x8; SIMD_LANES],
    amp_by_lane: [f32x8; SIMD_LANES],
) -> [f32x8; SIMD_LANES] {
    const MIN_SVF_VEC: f32x8 = f32x8::from_array([-MAX_LOCKSTEP_SVF_STATE; SIMD_LANES]);
    const MAX_SVF_VEC: f32x8 = f32x8::from_array([MAX_LOCKSTEP_SVF_STATE; SIMD_LANES]);
    let driven_by_time = transpose_8x8(driven_by_lane);
    let amp_by_time = transpose_8x8(amp_by_lane);
    let mut out = [f32x8::ZERO; SIMD_LANES];
    for t in 0..SIMD_LANES {
        let raw_in = driven_by_time[t];
        let v0 = raw_in.abs().simd_lt(f32x8::INFINITY) & raw_in;
        let v3_a = v0 - *s1_ic2;
        let v1_a = a1 * *s1_ic1 + a2 * v3_a;
        let v2_a = *s1_ic2 + a2 * *s1_ic1 + a3 * v3_a;
        *s1_ic1 = (v1_a + v1_a - *s1_ic1).max(MIN_SVF_VEC).min(MAX_SVF_VEC);
        *s1_ic2 = (v2_a + v2_a - *s1_ic2).max(MIN_SVF_VEC).min(MAX_SVF_VEC);

        let v3_b = v2_a - *s2_ic2;
        let v1_b = b1 * *s2_ic1 + b2 * v3_b;
        let v2_b = *s2_ic2 + b2 * *s2_ic1 + b3 * v3_b;
        *s2_ic1 = (v1_b + v1_b - *s2_ic1).max(MIN_SVF_VEC).min(MAX_SVF_VEC);
        *s2_ic2 = (v2_b + v2_b - *s2_ic2).max(MIN_SVF_VEC).min(MAX_SVF_VEC);
        out[t] = SynthNode::saturate_voice_vec(v2_b) * amp_by_time[t];
    }
    out
}

#[inline(always)]
fn accumulate_vca_8x8_to_out(
    o_raw: &mut [f32],
    frame_idx: usize,
    channels: usize,
    vca_by_time: &[f32x8; SIMD_LANES],
    (left_out_vec, right_out_vec, mono_out_vec): (f32x8, f32x8, f32x8),
) {
    if channels == STEREO_CHANNELS {
        let sum_l: [f32; SIMD_LANES] = hsum_8_f32x8([
            vca_by_time[0] * left_out_vec,
            vca_by_time[1] * left_out_vec,
            vca_by_time[2] * left_out_vec,
            vca_by_time[3] * left_out_vec,
            vca_by_time[4] * left_out_vec,
            vca_by_time[5] * left_out_vec,
            vca_by_time[6] * left_out_vec,
            vca_by_time[7] * left_out_vec,
        ])
        .into();
        let sum_r: [f32; SIMD_LANES] = hsum_8_f32x8([
            vca_by_time[0] * right_out_vec,
            vca_by_time[1] * right_out_vec,
            vca_by_time[2] * right_out_vec,
            vca_by_time[3] * right_out_vec,
            vca_by_time[4] * right_out_vec,
            vca_by_time[5] * right_out_vec,
            vca_by_time[6] * right_out_vec,
            vca_by_time[7] * right_out_vec,
        ])
        .into();
        let dst =
            &mut o_raw[frame_idx * STEREO_CHANNELS..(frame_idx + SIMD_LANES) * STEREO_CHANNELS];
        for t in 0..SIMD_LANES {
            dst[t * STEREO_CHANNELS] += sum_l[t];
            dst[t * STEREO_CHANNELS + 1] += sum_r[t];
        }
    } else {
        let sum_m: [f32; SIMD_LANES] = hsum_8_f32x8([
            vca_by_time[0] * mono_out_vec,
            vca_by_time[1] * mono_out_vec,
            vca_by_time[2] * mono_out_vec,
            vca_by_time[3] * mono_out_vec,
            vca_by_time[4] * mono_out_vec,
            vca_by_time[5] * mono_out_vec,
            vca_by_time[6] * mono_out_vec,
            vca_by_time[7] * mono_out_vec,
        ])
        .into();
        for (t, &mono) in sum_m.iter().enumerate() {
            let base = (frame_idx + t) * channels;
            for ch in 0..channels {
                o_raw[base + ch] += mono;
            }
        }
    }
}

#[inline]
const fn store_lane_svf_state(
    voice: &mut SynthVoice,
    lane: usize,
    (s1_ic1, s1_ic2, s2_ic1, s2_ic2): (f32x8, f32x8, f32x8, f32x8),
    (a1, a2, a3): (f32x8, f32x8, f32x8),
    (b1, b2, b3): (f32x8, f32x8, f32x8),
    g_vec: f32x8,
) {
    use crate::dsp::zdf_ladder::flush_denormal;
    voice.filter.ic1eq = flush_denormal(s1_ic1.as_array()[lane]);
    voice.filter.ic2eq = flush_denormal(s1_ic2.as_array()[lane]);
    voice.filter2.ic1eq = flush_denormal(s2_ic1.as_array()[lane]);
    voice.filter2.ic2eq = flush_denormal(s2_ic2.as_array()[lane]);
    voice.filter2.k = core::f32::consts::SQRT_2;
    voice.svf_stage1_coeffs = (
        a1.as_array()[lane],
        a2.as_array()[lane],
        a3.as_array()[lane],
    );
    voice.svf_stage2_coeffs = (
        b1.as_array()[lane],
        b2.as_array()[lane],
        b3.as_array()[lane],
    );
    voice.svf_cached_g = g_vec.as_array()[lane];
}

impl SynthNode {
    #[inline]
    fn step_shared_subblock_smoothers(
        filter_inputs: &FilterInputs,
        cutoff_smoother: &mut crate::dsp::ParameterSmoother,
        resonance_smoother: &mut crate::dsp::ParameterSmoother,
        frame_idx: usize,
    ) -> (f32, Option<f32>, f32, f32) {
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
        (base_cutoff, cutoff_in_mid, base_res, c_res)
    }

    fn build_lockstep_chunk_setup(
        &self,
        chunk: &[usize],
        sample_rate: f32,
        base_params: &SynthVoiceParams,
    ) -> LockstepChunkSetup {
        let count = chunk.len().min(SIMD_LANES);
        let inv_sr = UNIT_RATIO / sample_rate;
        let out_gain = base_params.gain * VOICE_OUT_GAIN_SCALE;
        let default_mix =
            Self::build_voice_mix_gains_with_unison(base_params, self.unison, self.osc_mix);
        let default_fmod = Self::build_voice_filter_mod(
            &self.voice_mgr.voices[chunk[0]],
            base_params,
            sample_rate,
        );

        let mut inc_bases = [ZERO_F32; SIMD_LANES];
        let mut left_gains = [ZERO_F32; SIMD_LANES];
        let mut right_gains = [ZERO_F32; SIMD_LANES];
        let mut pressures = [ZERO_F32; SIMD_LANES];
        let mut timbres = [ZERO_F32; SIMD_LANES];
        let mut mix_gains = [default_mix; SIMD_LANES];
        let mut filter_mods = [default_fmod; SIMD_LANES];
        let mut left_out = [ZERO_F32; SIMD_LANES];
        let mut right_out = [ZERO_F32; SIMD_LANES];
        let mut mono_out = [ZERO_F32; SIMD_LANES];
        let mut lane_alive = [false; SIMD_LANES];
        let (mut s1_ic1, mut s1_ic2) = ([ZERO_F32; SIMD_LANES], [ZERO_F32; SIMD_LANES]);
        let (mut s2_ic1, mut s2_ic2) = ([ZERO_F32; SIMD_LANES], [ZERO_F32; SIMD_LANES]);
        let (mut a1, mut a2, mut a3) = (
            [ZERO_F32; SIMD_LANES],
            [ZERO_F32; SIMD_LANES],
            [ZERO_F32; SIMD_LANES],
        );
        let (mut b1, mut b2, mut b3) = (
            [ZERO_F32; SIMD_LANES],
            [ZERO_F32; SIMD_LANES],
            [ZERO_F32; SIMD_LANES],
        );
        let mut g_arr = [ZERO_F32; SIMD_LANES];
        let mut local_p = base_params.clone();

        for (lane, &slot) in chunk.iter().take(count).enumerate() {
            let voice = &self.voice_mgr.voices[slot];
            inc_bases[lane] =
                Self::compute_voice_inc_base(self.tuning_table.as_ref(), self.pitch, voice, inv_sr);
            let (lg, rg) = crate::graph::buffers::audio_buffer::stereo_balance_gains(voice.pan);
            left_gains[lane] = lg;
            right_gains[lane] = rg;
            pressures[lane] = voice.pressure;
            timbres[lane] = (self.timbre + voice.timbre).clamp(MIN_TIMBRE, MAX_TIMBRE);
            local_p.pressure = pressures[lane];
            local_p.timbre = timbres[lane];
            mix_gains[lane] =
                Self::build_voice_mix_gains_with_unison(&local_p, self.unison, self.osc_mix);
            filter_mods[lane] = Self::build_voice_filter_mod(voice, &local_p, sample_rate);
            left_out[lane] = lg * out_gain;
            right_out[lane] = rg * out_gain;
            mono_out[lane] = out_gain;
            lane_alive[lane] = true;
            s1_ic1[lane] = sanitize_svf_state(voice.filter.ic1eq);
            s1_ic2[lane] = sanitize_svf_state(voice.filter.ic2eq);
            s2_ic1[lane] = sanitize_svf_state(voice.filter2.ic1eq);
            s2_ic2[lane] = sanitize_svf_state(voice.filter2.ic2eq);
            (a1[lane], a2[lane], a3[lane]) = voice.svf_stage1_coeffs;
            (b1[lane], b2[lane], b3[lane]) = voice.svf_stage2_coeffs;
            g_arr[lane] = voice.svf_cached_g;
        }

        LockstepChunkSetup {
            count,
            inc_bases,
            left_gains,
            right_gains,
            pressures,
            timbres,
            mix_gains,
            filter_mods,
            left_out_vec: f32x8::from_array(left_out),
            right_out_vec: f32x8::from_array(right_out),
            mono_out_vec: f32x8::from_array(mono_out),
            lane_alive,
            s1_ic1: f32x8::from_array(s1_ic1),
            s1_ic2: f32x8::from_array(s1_ic2),
            s2_ic1: f32x8::from_array(s2_ic1),
            s2_ic2: f32x8::from_array(s2_ic2),
            stage1_coeffs: (
                f32x8::from_array(a1),
                f32x8::from_array(a2),
                f32x8::from_array(a3),
            ),
            stage2_coeffs: (
                f32x8::from_array(b1),
                f32x8::from_array(b2),
                f32x8::from_array(b3),
            ),
            g_vec: f32x8::from_array(g_arr),
        }
    }

    #[inline]
    fn step_lockstep_chunk_voices_subblock(
        voices: &mut [SynthVoice],
        chunk: &[usize],
        setup: &LockstepChunkSetup,
        local_p: &mut SynthVoiceParams,
        lfo_inc: f32,
        smoother_vals: (f32, Option<f32>, f32, f32),
    ) -> (
        [f32x8; SIMD_LANES],
        [f32x8; SIMD_LANES],
        [f32; SIMD_LANES],
        [f32; SIMD_LANES],
        bool,
    ) {
        let (base_cutoff, cutoff_in_mid, base_res, c_res) = smoother_vals;
        let inv_sr = local_p.inv_sr;
        let inv_sr_bits = inv_sr.to_bits();
        let mut driven_by_lane = [f32x8::ZERO; SIMD_LANES];
        let mut amp_by_lane = [f32x8::ZERO; SIMD_LANES];
        let mut cutoff_arr = [DEFAULT_CUTOFF_HZ; SIMD_LANES];
        let mut k1_arr = [core::f32::consts::SQRT_2; SIMD_LANES];
        let mut any_coeff_changed = false;

        for lane in 0..setup.count {
            if !setup.lane_alive[lane] {
                continue;
            }
            let voice = &mut voices[chunk[lane]];
            local_p.pressure = setup.pressures[lane];
            local_p.timbre = setup.timbres[lane];
            let sub_mod = Self::compute_subblock_modulation(
                voice,
                local_p,
                &setup.mix_gains[lane],
                lfo_inc,
                setup.inc_bases[lane],
            );
            driven_by_lane[lane] =
                Self::synthesize_driven_subblock(voice, local_p, &setup.mix_gains[lane], &sub_mod);
            let (amp_vec, filter_env_mid) =
                Self::advance_subblock_envelopes(voice, sub_mod.amp_lfo_vec);
            amp_by_lane[lane] = amp_vec;

            let fmod = &setup.filter_mods[lane];
            let cutoff = Self::evaluate_modulated_cutoff(
                base_cutoff,
                cutoff_in_mid,
                fmod,
                filter_env_mid,
                sub_mod.lfo_mid,
            );
            let raw_res = base_res.max(fmod.voice_res) + c_res + fmod.timbre_res;
            let fc_bits = cutoff.to_bits();
            let res_bits = raw_res.to_bits();
            if res_bits != voice.svf_cached_res_bits || voice.filter.k <= ZERO_F32 {
                voice.svf_cached_res_bits = res_bits;
                voice.filter.k = Self::compute_resonance_damping(raw_res);
                any_coeff_changed = true;
            }
            if fc_bits != voice.svf_cached_fc_bits || inv_sr_bits != voice.svf_cached_inv_sr_bits {
                voice.svf_cached_fc_bits = fc_bits;
                voice.svf_cached_inv_sr_bits = inv_sr_bits;
                any_coeff_changed = true;
            }
            cutoff_arr[lane] = cutoff;
            k1_arr[lane] = voice.filter.k;
        }
        (
            driven_by_lane,
            amp_by_lane,
            cutoff_arr,
            k1_arr,
            any_coeff_changed,
        )
    }

    #[inline]
    fn recompute_lockstep_svf_coeffs(
        setup: &mut LockstepChunkSetup,
        cutoff_arr: [f32; SIMD_LANES],
        k1_arr: [f32; SIMD_LANES],
        inv_sr: f32,
    ) {
        let g = crate::fast_math::fast_tan_for_filter_f32x8(f32x8::from_array(cutoff_arr), inv_sr);
        let k1 = f32x8::from_array(k1_arr);
        let k2 = f32x8::splat(core::f32::consts::SQRT_2);
        let d1 = f32x8::ONE + g * (g + k1);
        let d2 = f32x8::ONE + g * (g + k2);
        let inv_prod = f32x8::ONE / (d1 * d2);
        let a1 = d2 * inv_prod;
        let a2 = g * a1;
        setup.stage1_coeffs = (a1, a2, g * a2);
        let b1 = d1 * inv_prod;
        let b2 = g * b1;
        setup.stage2_coeffs = (b1, b2, g * b2);
        setup.g_vec = g;
    }

    fn render_lockstep_lp_chunk(
        &mut self,
        chunk: &[usize],
        o_raw: &mut [f32],
        (start_frame, end_frame, channels, sample_rate, lfo_inc): (usize, usize, usize, f32, f32),
        base_params: &SynthVoiceParams,
        filter_inputs: &FilterInputs,
        (cutoff_smoother, resonance_smoother): (
            &mut crate::dsp::ParameterSmoother,
            &mut crate::dsp::ParameterSmoother,
        ),
    ) {
        let mut setup = self.build_lockstep_chunk_setup(chunk, sample_rate, base_params);
        let mut local_p = base_params.clone();
        let mut i = start_frame;

        while i + SIMD_LANES <= end_frame {
            let smoother_vals = Self::step_shared_subblock_smoothers(
                filter_inputs,
                cutoff_smoother,
                resonance_smoother,
                i,
            );
            let (driven_by_lane, amp_by_lane, cutoff_arr, k1_arr, any_changed) =
                Self::step_lockstep_chunk_voices_subblock(
                    &mut self.voice_mgr.voices,
                    chunk,
                    &setup,
                    &mut local_p,
                    lfo_inc,
                    smoother_vals,
                );
            if any_changed {
                Self::recompute_lockstep_svf_coeffs(&mut setup, cutoff_arr, k1_arr, local_p.inv_sr);
            }
            let vca_by_time = step_dual_svf_8x8(
                (
                    &mut setup.s1_ic1,
                    &mut setup.s1_ic2,
                    &mut setup.s2_ic1,
                    &mut setup.s2_ic2,
                ),
                setup.stage1_coeffs,
                setup.stage2_coeffs,
                driven_by_lane,
                amp_by_lane,
            );
            accumulate_vca_8x8_to_out(
                o_raw,
                i,
                channels,
                &vca_by_time,
                (setup.left_out_vec, setup.right_out_vec, setup.mono_out_vec),
            );
            i += SIMD_LANES;

            let states_snap = (setup.s1_ic1, setup.s1_ic2, setup.s2_ic1, setup.s2_ic2);
            let mut any_alive = false;
            for (lane, &v_idx) in chunk.iter().enumerate().take(setup.count) {
                if !setup.lane_alive[lane] {
                    continue;
                }
                let voice = &mut self.voice_mgr.voices[v_idx];
                if voice.is_amp_env_idle() {
                    voice.active = false;
                    voice.dying = false;
                    setup.lane_alive[lane] = false;
                    store_lane_svf_state(
                        voice,
                        lane,
                        states_snap,
                        setup.stage1_coeffs,
                        setup.stage2_coeffs,
                        setup.g_vec,
                    );
                } else {
                    any_alive = true;
                }
            }
            if !any_alive {
                Self::advance_smoother_tail(
                    filter_inputs,
                    cutoff_smoother,
                    resonance_smoother,
                    i,
                    end_frame,
                );
                return;
            }
        }

        let states_snap = (setup.s1_ic1, setup.s1_ic2, setup.s2_ic1, setup.s2_ic2);
        for (lane, &v_idx) in chunk.iter().enumerate().take(setup.count) {
            if setup.lane_alive[lane] {
                store_lane_svf_state(
                    &mut self.voice_mgr.voices[v_idx],
                    lane,
                    states_snap,
                    setup.stage1_coeffs,
                    setup.stage2_coeffs,
                    setup.g_vec,
                );
            }
        }
        if i < end_frame {
            self.render_lockstep_scalar_tail(
                (chunk, &setup),
                o_raw,
                (i, end_frame, channels, sample_rate, lfo_inc),
                base_params,
                filter_inputs,
                (cutoff_smoother, resonance_smoother),
            );
        }
    }

    fn render_lockstep_scalar_tail(
        &mut self,
        (chunk, setup): (&[usize], &LockstepChunkSetup),
        o_raw: &mut [f32],
        (tail_start, end_frame, channels, sample_rate, lfo_inc): (usize, usize, usize, f32, f32),
        base_params: &SynthVoiceParams,
        filter_inputs: &FilterInputs,
        (cutoff_smoother, resonance_smoother): (
            &mut crate::dsp::ParameterSmoother,
            &mut crate::dsp::ParameterSmoother,
        ),
    ) {
        let init_cs = cutoff_smoother.clone();
        let init_rs = resonance_smoother.clone();
        let mut tail_stepped = None;
        let mut local_p = base_params.clone();
        for (lane, &v_idx) in chunk.iter().enumerate().take(setup.count) {
            if !setup.lane_alive[lane] {
                continue;
            }
            local_p.pressure = setup.pressures[lane];
            local_p.timbre = setup.timbres[lane];
            let mut ctx = SynthRenderContext {
                o_raw,
                end_frame,
                channels,
                sample_rate,
                lfo_inc,
                inc_base: setup.inc_bases[lane],
                left_gain: setup.left_gains[lane],
                right_gain: setup.right_gains[lane],
                mix_gains: setup.mix_gains[lane],
            };
            let mut vcs = init_cs.clone();
            let mut vrs = init_rs.clone();
            Self::render_voice_scalar(
                &mut self.voice_mgr.voices[v_idx],
                &mut vcs,
                &mut vrs,
                &local_p,
                &mut ctx,
                filter_inputs,
                tail_start,
            );
            if tail_stepped.is_none() {
                tail_stepped = Some((vcs, vrs));
            }
        }
        if let Some((cs, rs)) = tail_stepped {
            *cutoff_smoother = cs;
            *resonance_smoother = rs;
        } else {
            Self::advance_smoother_tail(
                filter_inputs,
                cutoff_smoother,
                resonance_smoother,
                tail_start,
                end_frame,
            );
        }
    }

    pub(in crate::modules::synth) fn try_render_voices_lockstep_simd(
        &mut self,
        o_raw: &mut [f32],
        slice_spec: (usize, usize, usize, f32, f32),
        base_params: &SynthVoiceParams,
        filter_inputs: &FilterInputs,
        (init_cs, init_rs): (
            &crate::dsp::ParameterSmoother,
            &crate::dsp::ParameterSmoother,
        ),
        stepped_smoothers: &mut Option<(
            crate::dsp::ParameterSmoother,
            crate::dsp::ParameterSmoother,
        )>,
    ) -> u64 {
        let (start_frame, end_frame, _, _, _) = slice_spec;
        if end_frame.saturating_sub(start_frame) < SIMD_LANES {
            return 0;
        }
        let mut lp_slots = [0_usize; MAX_VOICE_SLOTS];
        let mut lp_count = 0_usize;
        let bound = self
            .voice_mgr
            .voices
            .len()
            .min(MAX_VOICE_SLOTS)
            .min(u64::BITS as usize);
        for (slot_idx, voice) in self.voice_mgr.voices.iter().enumerate().take(bound) {
            if voice.active
                && voice.filter.filter_type == FilterType::Lowpass
                && voice.filter2.filter_type == FilterType::Lowpass
            {
                lp_slots[lp_count] = slot_idx;
                lp_count += 1;
            }
        }
        if lp_count < MIN_LOCKSTEP_VOICES {
            return 0;
        }

        let mut handled_mask = 0_u64;
        for chunk in lp_slots[..lp_count].chunks(SIMD_LANES) {
            if chunk.len() < MIN_LOCKSTEP_VOICES {
                continue;
            }
            let mut chunk_cs = init_cs.clone();
            let mut chunk_rs = init_rs.clone();
            self.render_lockstep_lp_chunk(
                chunk,
                o_raw,
                slice_spec,
                base_params,
                filter_inputs,
                (&mut chunk_cs, &mut chunk_rs),
            );
            if stepped_smoothers.is_none() {
                *stepped_smoothers = Some((chunk_cs, chunk_rs));
            }
            for &slot_idx in chunk {
                handled_mask |= 1_u64 << slot_idx;
            }
        }
        handled_mask
    }
}
