//! 8-voice `f32x8` lockstep FM voice batch renderer for [`FmSynthNode`].
//!
//! Evaluates up to 8 active voices in lockstep per `fast_sin_norm_f32x8` call across the
//! 2x-oversampled operator DAG in reverse topological order (`3 -> 2 -> 1 -> 0`), with
//! 64-bit fixed-point harmonic phase lock, 4-substep boxcar anti-hunting self-feedback,
//! Carson Nyquist headroom + 1-pole `2x` phase-modulation filtering, continuous carrier weights,
//! and fused 8-lane `f32x8` HIIR `2x` downsampling + SVF lowpass + stereo mixing.

use wide::f32x8;

use super::{
    FmLfoDest, FmSynthNode, LFO_PITCH_SEMITONES,
    algorithms::{
        FM_INV_CARSON_HEADROOM_PHASE_INC, FM_INV_SUBSTEP_MAX_PHASE_INC, FM_PHASE_MOD_LP_ALPHA,
        FM_SELF_FB_QUARTER_WEIGHT, FM_SUBSTEP_MAX_PHASE_INC, compute_operator_phase_incs_u64,
    },
    operators::{FmPostFilterCtx, FmSynthVoice, FmVoiceResolvedSetup, FmVoiceSetupInputs},
};
use crate::{
    dsp::{FilterType, zdf_ladder::flush_denormal},
    resample::{
        HIIR_2X_CAUER4_COEFFS_A0, HIIR_2X_CAUER4_COEFFS_A1, OversampleMode,
        polyphase_iir::step_allpass_4_simd8,
    },
};

pub(super) const SIMD_VOICE_LANES: usize = 8;
const CHUNK_FRAMES: usize = 64;
const ENV_SUBBLOCK_FRAMES: usize = 8;
const NUM_OPS: usize = 4;
const OVERSAMPLE_STRIDE: usize = 2;
const HIIR_ALLPASS_SECTIONS: usize = 4;
const STEREO_CH: usize = 2;
const FREQ_SLEW_EPSILON: f32 = 1.0e-4;
const LITE_SVF_STATE_LIMIT: f32 = 64.0;

pub(super) struct FmSimdSliceArgs<'a> {
    pub matrix: &'a [[f32; NUM_OPS]; NUM_OPS],
    pub carriers: [bool; NUM_OPS],
    pub carrier_gains: [f32; NUM_OPS],
    pub fm_depth: f32,
    pub mod_env_amount: f32,
    pub glide: f32,
    pub master_cutoff: f32,
    pub master_resonance: f32,
    pub pitch_offset: f32,
    pub sample_rate: f32,
    pub start_frame: usize,
    pub end_frame: usize,
    pub lfo_raw: &'a [f32],
    pub cutoff_curve: &'a [f32],
    pub res_curve: &'a [f32],
    pub filter_varying: bool,
    pub lfo_dest: FmLfoDest,
    pub channels: usize,
    pub raw_out: &'a mut [f32],
    pub tuning_table: Option<&'a crate::tuning::Tuning>,
}

struct SimdBatchState {
    op_phase_u64: [[u64; SIMD_VOICE_LANES]; NUM_OPS],
    cross_fb: [f32x8; NUM_OPS],
    fb_storage: [f32x8; NUM_OPS],
    fb_prev: [f32x8; NUM_OPS],
    fb_hist2: [f32x8; NUM_OPS],
    fb_hist3: [f32x8; NUM_OPS],
    phase_mod_lp: [f32x8; NUM_OPS],
    op_levels_vec: [f32x8; NUM_OPS],
    op_ratios_arr: [[f32; SIMD_VOICE_LANES]; NUM_OPS],
    op_offsets_arr: [[f32; SIMD_VOICE_LANES]; NUM_OPS],
    static_incs_u64: [[u64; SIMD_VOICE_LANES]; NUM_OPS],
    static_incs: [f32x8; NUM_OPS],
    static_nyq_ok: [CmpMask; NUM_OPS],
    static_carson_headroom: [f32x8; NUM_OPS],
    static_quarter_fb_taper: [f32x8; NUM_OPS],
    base_fm_depth: f32x8,
    current_freqs: [f32; SIMD_VOICE_LANES],
    base_freqs: [f32; SIMD_VOICE_LANES],
    inv_2x_sr: f32,
    declick_rate: f32,
    op_active: [bool; NUM_OPS],
    op_env_needed: [bool; NUM_OPS],
}

struct FusedPostFilterSimd8 {
    dn_a0: [f32x8; HIIR_ALLPASS_SECTIONS],
    dn_a1: [f32x8; HIIR_ALLPASS_SECTIONS],
    svf_ic1: f32x8,
    svf_ic2: f32x8,
    svf_a1: f32x8,
    svf_a2: f32x8,
    svf_a3: f32x8,
    vel_gain: f32x8,
    pan_l: f32x8,
    pan_r: f32x8,
}

type CmpMask = f32x8;
type DerivedOpInc = (CmpMask, f32x8, f32x8);
type DerivedIncQuad = [DerivedOpInc; NUM_OPS];
type FramePhaseIncs = ([[u64; SIMD_VOICE_LANES]; NUM_OPS], DerivedIncQuad);

#[inline(always)]
fn precompute_inc_derived_simd8(phase_inc: f32x8) -> (CmpMask, f32x8, f32x8) {
    let abs_inc = phase_inc.abs();
    let nyq_ok = abs_inc.simd_lt(f32x8::splat(FM_SUBSTEP_MAX_PHASE_INC));
    let carson_headroom = (-abs_inc)
        .mul_add(f32x8::splat(FM_INV_CARSON_HEADROOM_PHASE_INC), f32x8::ONE)
        .max(f32x8::ZERO)
        .min(f32x8::ONE);
    let fb_norm = (-abs_inc)
        .mul_add(f32x8::splat(FM_INV_SUBSTEP_MAX_PHASE_INC), f32x8::ONE)
        .max(f32x8::ZERO)
        .min(f32x8::ONE);
    let quarter_fb_taper = (fb_norm * fb_norm) * f32x8::splat(FM_SELF_FB_QUARTER_WEIGHT);
    (nyq_ok, carson_headroom, quarter_fb_taper)
}

#[inline(always)]
fn step_hiir_down_and_svf_stereo_simd8(
    post: &mut FusedPostFilterSimd8,
    sum_0: f32x8,
    sum_1: f32x8,
    lane_mask: CmpMask,
) -> (f32, f32) {
    const HALF_VEC: f32x8 = f32x8::from_array([0.5; SIMD_VOICE_LANES]);
    const TWO_VEC: f32x8 = f32x8::from_array([2.0; SIMD_VOICE_LANES]);
    const MIN_SVF: f32x8 = f32x8::from_array([-LITE_SVF_STATE_LIMIT; SIMD_VOICE_LANES]);
    const MAX_SVF: f32x8 = f32x8::from_array([LITE_SVF_STATE_LIMIT; SIMD_VOICE_LANES]);

    let y0 = step_allpass_4_simd8(sum_1, &HIIR_2X_CAUER4_COEFFS_A0, &mut post.dn_a0);
    let y1 = step_allpass_4_simd8(sum_0, &HIIR_2X_CAUER4_COEFFS_A1, &mut post.dn_a1);
    let decimated = (y0 + y1) * HALF_VEC;
    let raw_s = decimated * post.vel_gain;

    let v3 = raw_s - post.svf_ic2;
    let v1 = post.svf_a1.mul_add(post.svf_ic1, post.svf_a2 * v3);
    let v2 = post.svf_ic2 + post.svf_a2.mul_add(post.svf_ic1, post.svf_a3 * v3);
    post.svf_ic1 = lane_mask & TWO_VEC.mul_add(v1, -post.svf_ic1).max(MIN_SVF).min(MAX_SVF);
    post.svf_ic2 = lane_mask & TWO_VEC.mul_add(v2, -post.svf_ic2).max(MIN_SVF).min(MAX_SVF);

    let warm = lane_mask & crate::dsp::soft_clip_vec(v2);
    let l_arr = (warm * post.pan_l).to_array();
    let r_arr = (warm * post.pan_r).to_array();
    let out_l = (l_arr[0] + l_arr[1])
        + (l_arr[2] + l_arr[3])
        + ((l_arr[4] + l_arr[5]) + (l_arr[6] + l_arr[7]));
    let out_r = (r_arr[0] + r_arr[1])
        + (r_arr[2] + r_arr[3])
        + ((r_arr[4] + r_arr[5]) + (r_arr[6] + r_arr[7]));
    (out_l, out_r)
}

#[derive(Clone, Copy)]
enum RowModSpec {
    Zero,
    Single(usize, f32x8),
    General([f32x8; NUM_OPS]),
}

impl RowModSpec {
    #[inline]
    #[must_use]
    fn from_row(row: [f32; NUM_OPS]) -> Self {
        let mut count = 0_usize;
        let mut single_col = 0_usize;
        for (col, &w) in row.iter().enumerate() {
            if w != 0.0 {
                count += 1;
                single_col = col;
            }
        }
        match count {
            0 => Self::Zero,
            1 => Self::Single(single_col, f32x8::splat(row[single_col])),
            _ => Self::General(row.map(f32x8::splat)),
        }
    }
}

#[inline(always)]
fn eval_single_op_fast_vec_phase_simd8(
    unit_phase: &mut f32x8,
    phase_inc: f32x8,
    phase_mod_lp: &mut f32x8,
    mod_spec: &RowModSpec,
    row_fb: &[f32x8; NUM_OPS],
    (nyq_ok, carson_headroom, voice_fm_depth): (CmpMask, f32x8, f32x8),
    (amp, lane_mask): (f32x8, CmpMask),
) -> f32x8 {
    let audible = lane_mask & nyq_ok & amp.simd_gt(f32x8::ZERO);
    let out = if audible.any() {
        let lp = match *mod_spec {
            RowModSpec::Zero => *phase_mod_lp * f32x8::splat(1.0 - FM_PHASE_MOD_LP_ALPHA),
            RowModSpec::Single(col, w_vec) => {
                let raw_mod = (row_fb[col] * w_vec) * voice_fm_depth;
                f32x8::splat(FM_PHASE_MOD_LP_ALPHA).mul_add(
                    raw_mod.mul_add(carson_headroom, -*phase_mod_lp),
                    *phase_mod_lp,
                )
            }
            RowModSpec::General(w_vecs) => {
                let m01 = row_fb[0].mul_add(w_vecs[0], row_fb[1] * w_vecs[1]);
                let m23 = row_fb[2].mul_add(w_vecs[2], row_fb[3] * w_vecs[3]);
                let raw_mod = (m01 + m23) * voice_fm_depth;
                f32x8::splat(FM_PHASE_MOD_LP_ALPHA).mul_add(
                    raw_mod.mul_add(carson_headroom, -*phase_mod_lp),
                    *phase_mod_lp,
                )
            }
        };
        *phase_mod_lp = lane_mask & lp;
        let mod_phase = *unit_phase + *phase_mod_lp;
        audible & (crate::fast_math::fast_sin_norm_f32x8(mod_phase) * amp)
    } else {
        f32x8::ZERO
    };
    *unit_phase += phase_inc;
    out
}

#[inline(always)]
fn eval_all_ops_substep_static_simd8(
    state: &mut SimdBatchState,
    unit_phases: &mut [f32x8; NUM_OPS],
    (matrix, row_specs): (&[[f32; NUM_OPS]; NUM_OPS], &[RowModSpec; NUM_OPS]),
    voice_fm_depth: f32x8,
    amps: &[f32x8; NUM_OPS],
    lane_mask: CmpMask,
) -> [f32x8; NUM_OPS] {
    let cross_snapshot = state.cross_fb;
    let fb1 = state.fb_storage;
    let fb2 = state.fb_prev;
    let fb3 = state.fb_hist2;
    let fb4 = state.fb_hist3;
    let mut out = [f32x8::ZERO; NUM_OPS];

    for op_idx in (0..NUM_OPS).rev() {
        if !state.op_active[op_idx] {
            continue;
        }
        let mut row_fb = cross_snapshot;
        row_fb[(op_idx + 1)..NUM_OPS].copy_from_slice(&out[(op_idx + 1)..NUM_OPS]);
        if matrix[op_idx][op_idx] != 0.0 {
            row_fb[op_idx] = ((fb1[op_idx] + fb2[op_idx]) + (fb3[op_idx] + fb4[op_idx]))
                * state.static_quarter_fb_taper[op_idx];
        }
        out[op_idx] = eval_single_op_fast_vec_phase_simd8(
            &mut unit_phases[op_idx],
            state.static_incs[op_idx],
            &mut state.phase_mod_lp[op_idx],
            &row_specs[op_idx],
            &row_fb,
            (
                state.static_nyq_ok[op_idx],
                state.static_carson_headroom[op_idx],
                voice_fm_depth,
            ),
            (amps[op_idx], lane_mask),
        );
    }
    state.cross_fb = out;
    state.fb_hist3 = state.fb_hist2;
    state.fb_hist2 = state.fb_prev;
    state.fb_prev = state.fb_storage;
    state.fb_storage = out;
    out
}

#[inline(always)]
fn eval_single_op_simd8(
    phase_u64_lanes: &mut [u64; SIMD_VOICE_LANES],
    phase_mod_lp: &mut f32x8,
    mat: [f32; NUM_OPS],
    row_fb: &[f32x8; NUM_OPS],
    phase_inc_u64: &[u64; SIMD_VOICE_LANES],
    (nyq_ok, carson_headroom, voice_fm_depth): (CmpMask, f32x8, f32x8),
    (amp, batch_len, lane_mask): (f32x8, usize, CmpMask),
) -> f32x8 {
    let audible = lane_mask & nyq_ok & amp.simd_gt(f32x8::ZERO);

    let out = if audible.any() {
        let unit_phase = if batch_len == SIMD_VOICE_LANES {
            f32x8::from_array(phase_u64_lanes.map(crate::fast_math::phase_u64_to_unit_f32))
        } else {
            let mut unit_phase_arr = [0.0_f32; SIMD_VOICE_LANES];
            for lane in 0..batch_len {
                unit_phase_arr[lane] =
                    crate::fast_math::phase_u64_to_unit_f32(phase_u64_lanes[lane]);
            }
            f32x8::from_array(unit_phase_arr)
        };
        let mut mod_sum = f32x8::ZERO;
        if mat[0] != 0.0 {
            mod_sum = row_fb[0].mul_add(f32x8::splat(mat[0]), mod_sum);
        }
        if mat[1] != 0.0 {
            mod_sum = row_fb[1].mul_add(f32x8::splat(mat[1]), mod_sum);
        }
        if mat[2] != 0.0 {
            mod_sum = row_fb[2].mul_add(f32x8::splat(mat[2]), mod_sum);
        }
        if mat[3] != 0.0 {
            mod_sum = row_fb[3].mul_add(f32x8::splat(mat[3]), mod_sum);
        }
        let raw_mod = mod_sum * voice_fm_depth;
        let lp = f32x8::splat(FM_PHASE_MOD_LP_ALPHA).mul_add(
            raw_mod.mul_add(carson_headroom, -*phase_mod_lp),
            *phase_mod_lp,
        );
        *phase_mod_lp = lane_mask & lp;
        let mod_phase = unit_phase + *phase_mod_lp;
        audible & (crate::fast_math::fast_sin_norm_f32x8(mod_phase) * amp)
    } else {
        f32x8::ZERO
    };

    if batch_len == SIMD_VOICE_LANES {
        for lane in 0..SIMD_VOICE_LANES {
            phase_u64_lanes[lane] = phase_u64_lanes[lane].wrapping_add(phase_inc_u64[lane]);
        }
    } else {
        for lane in 0..batch_len {
            phase_u64_lanes[lane] = phase_u64_lanes[lane].wrapping_add(phase_inc_u64[lane]);
        }
    }
    out
}

#[inline(always)]
fn eval_all_ops_substep_simd8(
    state: &mut SimdBatchState,
    matrix: &[[f32; NUM_OPS]; NUM_OPS],
    phase_incs_u64: &[[u64; SIMD_VOICE_LANES]; NUM_OPS],
    derived_incs: &[(CmpMask, f32x8, f32x8); NUM_OPS],
    voice_fm_depth: f32x8,
    amps: &[f32x8; NUM_OPS],
    (batch_len, lane_mask): (usize, CmpMask),
) -> [f32x8; NUM_OPS] {
    let cross_snapshot = state.cross_fb;
    let fb1 = state.fb_storage;
    let fb2 = state.fb_prev;
    let fb3 = state.fb_hist2;
    let fb4 = state.fb_hist3;
    let mut out = [f32x8::ZERO; NUM_OPS];

    for op_idx in (0..NUM_OPS).rev() {
        if !state.op_active[op_idx] {
            continue;
        }
        let mat_row = matrix[op_idx];
        let (nyq_ok, carson_headroom, quarter_fb_taper) = derived_incs[op_idx];
        let mut row_fb = cross_snapshot;
        row_fb[(op_idx + 1)..NUM_OPS].copy_from_slice(&out[(op_idx + 1)..NUM_OPS]);
        if mat_row[op_idx] != 0.0 {
            row_fb[op_idx] =
                ((fb1[op_idx] + fb2[op_idx]) + (fb3[op_idx] + fb4[op_idx])) * quarter_fb_taper;
        }
        out[op_idx] = eval_single_op_simd8(
            &mut state.op_phase_u64[op_idx],
            &mut state.phase_mod_lp[op_idx],
            mat_row,
            &row_fb,
            &phase_incs_u64[op_idx],
            (nyq_ok, carson_headroom, voice_fm_depth),
            (amps[op_idx], batch_len, lane_mask),
        );
    }
    state.cross_fb = out;
    state.fb_hist3 = state.fb_hist2;
    state.fb_hist2 = state.fb_prev;
    state.fb_prev = state.fb_storage;
    state.fb_storage = out;
    out
}

impl FusedPostFilterSimd8 {
    fn try_load(
        voices: &[FmSynthVoice],
        batch_indices: &[usize],
        setups: &[FmVoiceResolvedSetup; SIMD_VOICE_LANES],
        args: &FmSimdSliceArgs<'_>,
        end_frame: usize,
    ) -> Option<Self> {
        if args.filter_varying
            || args.lfo_dest == FmLfoDest::Filter
            || args.lfo_dest == FmLfoDest::Amp
            || args.channels != STEREO_CH
            || args.raw_out.len() < end_frame * STEREO_CH
        {
            return None;
        }
        let mut dn_a0_arr = [[0.0_f32; SIMD_VOICE_LANES]; HIIR_ALLPASS_SECTIONS];
        let mut dn_a1_arr = [[0.0_f32; SIMD_VOICE_LANES]; HIIR_ALLPASS_SECTIONS];
        let mut ic1 = [0.0_f32; SIMD_VOICE_LANES];
        let mut ic2 = [0.0_f32; SIMD_VOICE_LANES];
        let mut a1 = [0.0_f32; SIMD_VOICE_LANES];
        let mut a2 = [0.0_f32; SIMD_VOICE_LANES];
        let mut a3 = [0.0_f32; SIMD_VOICE_LANES];
        let mut vel_gain = [0.0_f32; SIMD_VOICE_LANES];
        let mut pan_l = [0.0_f32; SIMD_VOICE_LANES];
        let mut pan_r = [0.0_f32; SIMD_VOICE_LANES];

        for (lane, &v_idx) in batch_indices.iter().enumerate() {
            let v = &voices[v_idx];
            if v.downsampler.mode() != OversampleMode::MinimumPhaseIir
                || v.filter.filter_type != FilterType::Lowpass
            {
                return None;
            }
            let (da0, da1) = v.downsampler.iir_states();
            for sec in 0..HIIR_ALLPASS_SECTIONS {
                dn_a0_arr[sec][lane] = da0[sec];
                dn_a1_arr[sec][lane] = da1[sec];
            }
            ic1[lane] = if v.filter.ic1eq.is_finite() {
                v.filter.ic1eq
            } else {
                0.0
            };
            ic2[lane] = if v.filter.ic2eq.is_finite() {
                v.filter.ic2eq
            } else {
                0.0
            };
            let s = &setups[lane];
            a1[lane] = s.a1;
            a2[lane] = s.a2;
            a3[lane] = s.a3;
            vel_gain[lane] = s.vel_gain;
            pan_l[lane] = s.pan_l;
            pan_r[lane] = s.pan_r;
        }

        Some(Self {
            dn_a0: dn_a0_arr.map(f32x8::from_array),
            dn_a1: dn_a1_arr.map(f32x8::from_array),
            svf_ic1: f32x8::from_array(ic1),
            svf_ic2: f32x8::from_array(ic2),
            svf_a1: f32x8::from_array(a1),
            svf_a2: f32x8::from_array(a2),
            svf_a3: f32x8::from_array(a3),
            vel_gain: f32x8::from_array(vel_gain),
            pan_l: f32x8::from_array(pan_l),
            pan_r: f32x8::from_array(pan_r),
        })
    }

    fn store(&self, voices: &mut [FmSynthVoice], batch_indices: &[usize]) {
        let dn_a0_arr = self.dn_a0.map(f32x8::to_array);
        let dn_a1_arr = self.dn_a1.map(f32x8::to_array);
        let ic1 = self.svf_ic1.to_array();
        let ic2 = self.svf_ic2.to_array();
        for (lane, &v_idx) in batch_indices.iter().enumerate() {
            let v = &mut voices[v_idx];
            v.downsampler.set_iir_states(
                core::array::from_fn(|sec| dn_a0_arr[sec][lane]),
                core::array::from_fn(|sec| dn_a1_arr[sec][lane]),
            );
            v.filter.ic1eq = flush_denormal(ic1[lane]);
            v.filter.ic2eq = flush_denormal(ic2[lane]);
        }
    }
}

impl FmSynthNode {
    fn pack_simd_batch_state(
        voices: &[FmSynthVoice],
        batch_indices: &[usize],
        setups: &[FmVoiceResolvedSetup; SIMD_VOICE_LANES],
    ) -> (SimdBatchState, CmpMask) {
        let mut op_phase_u64 = [[0_u64; SIMD_VOICE_LANES]; NUM_OPS];
        let mut cross_fb_arr = [[0.0_f32; SIMD_VOICE_LANES]; NUM_OPS];
        let mut fb_stor_arr = [[0.0_f32; SIMD_VOICE_LANES]; NUM_OPS];
        let mut fb_prev_arr = [[0.0_f32; SIMD_VOICE_LANES]; NUM_OPS];
        let mut fb_h2_arr = [[0.0_f32; SIMD_VOICE_LANES]; NUM_OPS];
        let mut fb_h3_arr = [[0.0_f32; SIMD_VOICE_LANES]; NUM_OPS];
        let mut mod_lp_arr = [[0.0_f32; SIMD_VOICE_LANES]; NUM_OPS];
        let mut ratios_arr = [[0.0_f32; SIMD_VOICE_LANES]; NUM_OPS];
        let mut offsets_arr = [[0.0_f32; SIMD_VOICE_LANES]; NUM_OPS];
        let mut static_inc_u64 = [[0_u64; SIMD_VOICE_LANES]; NUM_OPS];
        let mut static_inc_arr = [[0.0_f32; SIMD_VOICE_LANES]; NUM_OPS];
        let mut fm_depth_arr = [0.0_f32; SIMD_VOICE_LANES];
        let mut mask_arr = [0.0_f32; SIMD_VOICE_LANES];
        let mut current_freqs = [0.0_f32; SIMD_VOICE_LANES];
        let mut base_freqs = [0.0_f32; SIMD_VOICE_LANES];

        let first_voice = &voices[batch_indices[0]];
        let op_levels_vec = core::array::from_fn(|k| f32x8::splat(first_voice.operators[k].level));

        for (lane, &v_idx) in batch_indices.iter().enumerate() {
            let voice = &voices[v_idx];
            let setup = &setups[lane];
            mask_arr[lane] = 1.0;
            fm_depth_arr[lane] = setup.base_fm_depth;
            current_freqs[lane] = voice.current_freq;
            base_freqs[lane] = setup.base_freq;
            let voice_ratios = core::array::from_fn(|k| voice.operators[k].ratio);
            let voice_offsets = core::array::from_fn(|k| voice.operators[k].offset);
            let (incs_u64, incs_f32) = compute_operator_phase_incs_u64(
                setup.base_freq,
                setup.inv_2x_sample_rate,
                voice_ratios,
                voice_offsets,
            );
            for k in 0..NUM_OPS {
                op_phase_u64[k][lane] = voice.operators[k].osc.phase_u64;
                cross_fb_arr[k][lane] = voice.cross_feedback[k];
                fb_stor_arr[k][lane] = voice.feedback_storage[k];
                fb_prev_arr[k][lane] = voice.feedback_prev[k];
                fb_h2_arr[k][lane] = voice.feedback_hist2[k];
                fb_h3_arr[k][lane] = voice.feedback_hist3[k];
                mod_lp_arr[k][lane] = voice.phase_mod_lp[k];
                ratios_arr[k][lane] = voice_ratios[k];
                offsets_arr[k][lane] = voice_offsets[k];
                static_inc_u64[k][lane] = incs_u64[k];
                static_inc_arr[k][lane] = incs_f32[k];
            }
        }

        let static_incs = static_inc_arr.map(f32x8::from_array);
        let static_derived = static_incs.map(precompute_inc_derived_simd8);
        let lane_cmp = f32x8::from_array(mask_arr).simd_gt(f32x8::ZERO);
        let state = SimdBatchState {
            op_phase_u64,
            cross_fb: cross_fb_arr.map(f32x8::from_array),
            fb_storage: fb_stor_arr.map(f32x8::from_array),
            fb_prev: fb_prev_arr.map(f32x8::from_array),
            fb_hist2: fb_h2_arr.map(f32x8::from_array),
            fb_hist3: fb_h3_arr.map(f32x8::from_array),
            phase_mod_lp: mod_lp_arr.map(f32x8::from_array),
            op_levels_vec,
            op_ratios_arr: ratios_arr,
            op_offsets_arr: offsets_arr,
            static_incs_u64: static_inc_u64,
            static_incs,
            static_nyq_ok: static_derived.map(|d| d.0),
            static_carson_headroom: static_derived.map(|d| d.1),
            static_quarter_fb_taper: static_derived.map(|d| d.2),
            base_fm_depth: f32x8::from_array(fm_depth_arr),
            current_freqs,
            base_freqs,
            inv_2x_sr: setups[0].inv_2x_sample_rate,
            declick_rate: setups[0].declick_rate,
            op_active: setups[0].op_active,
            op_env_needed: setups[0].op_env_needed,
        };
        (state, lane_cmp)
    }

    fn unpack_simd_batch_state(
        voices: &mut [FmSynthVoice],
        batch_indices: &[usize],
        state: &SimdBatchState,
    ) {
        let cross_fb_arr: [[f32; SIMD_VOICE_LANES]; NUM_OPS] = state.cross_fb.map(Into::into);
        let fb_stor_arr: [[f32; SIMD_VOICE_LANES]; NUM_OPS] = state.fb_storage.map(Into::into);
        let fb_prev_arr: [[f32; SIMD_VOICE_LANES]; NUM_OPS] = state.fb_prev.map(Into::into);
        let fb_h2_arr: [[f32; SIMD_VOICE_LANES]; NUM_OPS] = state.fb_hist2.map(Into::into);
        let fb_h3_arr: [[f32; SIMD_VOICE_LANES]; NUM_OPS] = state.fb_hist3.map(Into::into);
        let mod_lp_arr: [[f32; SIMD_VOICE_LANES]; NUM_OPS] = state.phase_mod_lp.map(Into::into);

        for (lane, &v_idx) in batch_indices.iter().enumerate() {
            let voice = &mut voices[v_idx];
            voice.current_freq = state.current_freqs[lane];
            for k in 0..NUM_OPS {
                let p_u64 = state.op_phase_u64[k][lane];
                voice.operators[k].osc.phase_u64 = p_u64;
                voice.operators[k].osc.phase = crate::fast_math::phase_u64_to_unit_f32(p_u64);
                voice.cross_feedback[k] = cross_fb_arr[k][lane];
                voice.feedback_storage[k] = fb_stor_arr[k][lane];
                voice.feedback_prev[k] = fb_prev_arr[k][lane];
                voice.feedback_hist2[k] = fb_h2_arr[k][lane];
                voice.feedback_hist3[k] = fb_h3_arr[k][lane];
                voice.phase_mod_lp[k] = mod_lp_arr[k][lane];
            }
        }
    }

    fn sample_envelopes_for_subblock(
        voices: &mut [FmSynthVoice],
        batch_indices: &[usize],
        op_env_needed: [bool; NUM_OPS],
        op_levels_vec: &[f32x8; NUM_OPS],
        sub_len: usize,
    ) -> (
        [[f32x8; NUM_OPS]; ENV_SUBBLOCK_FRAMES],
        [f32x8; ENV_SUBBLOCK_FRAMES],
    ) {
        let mut amp_frames = [[f32x8::ZERO; NUM_OPS]; ENV_SUBBLOCK_FRAMES];
        let mut env0_frames = [f32x8::ZERO; ENV_SUBBLOCK_FRAMES];
        for (k, &needed) in op_env_needed.iter().enumerate() {
            if !needed {
                continue;
            }
            let mut per_lane_time = [[0.0_f32; SIMD_VOICE_LANES]; ENV_SUBBLOCK_FRAMES];
            if sub_len == ENV_SUBBLOCK_FRAMES {
                for (lane, &v_idx) in batch_indices.iter().enumerate() {
                    let vec_vals: [f32; ENV_SUBBLOCK_FRAMES] =
                        voices[v_idx].operators[k].env.process_vector().into();
                    for t in 0..ENV_SUBBLOCK_FRAMES {
                        per_lane_time[t][lane] = vec_vals[t];
                    }
                }
            } else {
                for (lane, &v_idx) in batch_indices.iter().enumerate() {
                    for slot in per_lane_time.iter_mut().take(sub_len) {
                        slot[lane] = voices[v_idx].operators[k].env.process();
                    }
                }
            }
            let level_v = op_levels_vec[k];
            for t in 0..sub_len {
                let ev = f32x8::from_array(per_lane_time[t]);
                if k == 0 {
                    env0_frames[t] = ev;
                }
                amp_frames[t][k] = ev * level_v;
            }
        }
        (amp_frames, env0_frames)
    }

    #[inline(always)]
    fn compute_frame_phase_incs_simd(
        state: &mut SimdBatchState,
        batch_len: usize,
        lfo_val: f32,
        pitch_lfo_active: bool,
    ) -> FramePhaseIncs {
        let mut any_slewing = false;
        for lane in 0..batch_len {
            let diff = state.base_freqs[lane] - state.current_freqs[lane];
            if diff.abs() > FREQ_SLEW_EPSILON {
                state.current_freqs[lane] += diff * state.declick_rate;
                any_slewing = true;
            } else {
                state.current_freqs[lane] = state.base_freqs[lane];
            }
        }
        let vibrato = if pitch_lfo_active && lfo_val.abs() > f32::EPSILON {
            crate::fast_math::semitone_ratio(lfo_val * LFO_PITCH_SEMITONES)
        } else {
            1.0
        };
        if !any_slewing && (vibrato - 1.0).abs() <= f32::EPSILON {
            let cached = core::array::from_fn(|k| {
                (
                    state.static_nyq_ok[k],
                    state.static_carson_headroom[k],
                    state.static_quarter_fb_taper[k],
                )
            });
            return (state.static_incs_u64, cached);
        }
        let mut incs_u64 = [[0_u64; SIMD_VOICE_LANES]; NUM_OPS];
        let mut incs_f32 = [[0.0_f32; SIMD_VOICE_LANES]; NUM_OPS];
        for lane in 0..batch_len {
            let lane_ratios = core::array::from_fn(|k| state.op_ratios_arr[k][lane]);
            let lane_offsets = core::array::from_fn(|k| state.op_offsets_arr[k][lane] * vibrato);
            let (u, f) = compute_operator_phase_incs_u64(
                state.current_freqs[lane] * vibrato,
                state.inv_2x_sr,
                lane_ratios,
                lane_offsets,
            );
            for k in 0..NUM_OPS {
                incs_u64[k][lane] = u[k];
                incs_f32[k][lane] = f[k];
            }
        }
        let dyn_derived = incs_f32
            .map(f32x8::from_array)
            .map(precompute_inc_derived_simd8);
        (incs_u64, dyn_derived)
    }

    fn synthesize_simd_chunk_fused_stereo(
        voices: &mut [FmSynthVoice],
        batch_indices: &[usize],
        state: &mut SimdBatchState,
        post: &mut FusedPostFilterSimd8,
        args: &mut FmSimdSliceArgs<'_>,
        lane_mask: CmpMask,
        (frame_base, chunk_len): (usize, usize),
    ) {
        let batch_len = batch_indices.len();
        let pitch_lfo_active = args.lfo_dest == FmLfoDest::Pitch;
        let mod_env_vec = f32x8::splat(args.mod_env_amount);
        let carriers = args.carriers;
        let carrier_gains_vec = args.carrier_gains.map(f32x8::splat);
        let row_specs = args.matrix.map(RowModSpec::from_row);

        let mut sub_offset = 0_usize;
        while sub_offset < chunk_len {
            let sub_len = (chunk_len - sub_offset).min(ENV_SUBBLOCK_FRAMES);
            let (amp_frames, env0_frames) = Self::sample_envelopes_for_subblock(
                voices,
                batch_indices,
                state.op_env_needed,
                &state.op_levels_vec,
                sub_len,
            );

            let static_subblock = !pitch_lfo_active
                && (0..batch_len).all(|lane| {
                    (state.base_freqs[lane] - state.current_freqs[lane]).abs() <= FREQ_SLEW_EPSILON
                });
            if static_subblock {
                for lane in 0..batch_len {
                    state.current_freqs[lane] = state.base_freqs[lane];
                }
                let mut unit_phases: [f32x8; NUM_OPS] = core::array::from_fn(|k| {
                    if state.op_active[k] {
                        f32x8::from_array(
                            state.op_phase_u64[k].map(crate::fast_math::phase_u64_to_unit_f32),
                        )
                    } else {
                        f32x8::ZERO
                    }
                });
                for (t, amps) in amp_frames.iter().enumerate().take(sub_len) {
                    let i = frame_base + sub_offset + t;
                    let voice_fm_depth =
                        state.base_fm_depth * mod_env_vec.mul_add(env0_frames[t], f32x8::ONE);
                    let op_out_0 = eval_all_ops_substep_static_simd8(
                        state,
                        &mut unit_phases,
                        (args.matrix, &row_specs),
                        voice_fm_depth,
                        amps,
                        lane_mask,
                    );
                    let op_out_1 = eval_all_ops_substep_static_simd8(
                        state,
                        &mut unit_phases,
                        (args.matrix, &row_specs),
                        voice_fm_depth,
                        amps,
                        lane_mask,
                    );
                    let mut sum_0 = f32x8::ZERO;
                    let mut sum_1 = f32x8::ZERO;
                    for k in 0..NUM_OPS {
                        if state.op_active[k] && carriers[k] {
                            sum_0 = op_out_0[k].mul_add(carrier_gains_vec[k], sum_0);
                            sum_1 = op_out_1[k].mul_add(carrier_gains_vec[k], sum_1);
                        }
                    }
                    let (out_l, out_r) =
                        step_hiir_down_and_svf_stereo_simd8(post, sum_0, sum_1, lane_mask);
                    args.raw_out[i * STEREO_CH] += out_l;
                    args.raw_out[i * STEREO_CH + 1] += out_r;
                }
                let total_substeps = (OVERSAMPLE_STRIDE * sub_len) as u64;
                for k in 0..NUM_OPS {
                    if state.op_active[k] {
                        for lane in 0..batch_len {
                            state.op_phase_u64[k][lane] = state.op_phase_u64[k][lane].wrapping_add(
                                state.static_incs_u64[k][lane].wrapping_mul(total_substeps),
                            );
                        }
                    }
                }
                sub_offset += sub_len;
                continue;
            }

            for (t, amps) in amp_frames.iter().enumerate().take(sub_len) {
                let i = frame_base + sub_offset + t;
                let (phase_incs_u64, derived_incs) = Self::compute_frame_phase_incs_simd(
                    state,
                    batch_len,
                    args.lfo_raw[i],
                    pitch_lfo_active,
                );
                let voice_fm_depth =
                    state.base_fm_depth * mod_env_vec.mul_add(env0_frames[t], f32x8::ONE);

                let op_out_0 = eval_all_ops_substep_simd8(
                    state,
                    args.matrix,
                    &phase_incs_u64,
                    &derived_incs,
                    voice_fm_depth,
                    amps,
                    (batch_len, lane_mask),
                );
                let op_out_1 = eval_all_ops_substep_simd8(
                    state,
                    args.matrix,
                    &phase_incs_u64,
                    &derived_incs,
                    voice_fm_depth,
                    amps,
                    (batch_len, lane_mask),
                );

                let mut sum_0 = f32x8::ZERO;
                let mut sum_1 = f32x8::ZERO;
                for k in 0..NUM_OPS {
                    if state.op_active[k] && carriers[k] {
                        sum_0 = op_out_0[k].mul_add(carrier_gains_vec[k], sum_0);
                        sum_1 = op_out_1[k].mul_add(carrier_gains_vec[k], sum_1);
                    }
                }

                let (out_l, out_r) =
                    step_hiir_down_and_svf_stereo_simd8(post, sum_0, sum_1, lane_mask);
                args.raw_out[i * STEREO_CH] += out_l;
                args.raw_out[i * STEREO_CH + 1] += out_r;
            }
            sub_offset += sub_len;
        }
    }

    fn synthesize_simd_chunk(
        voices: &mut [FmSynthVoice],
        batch_indices: &[usize],
        state: &mut SimdBatchState,
        args: &FmSimdSliceArgs<'_>,
        lane_mask: CmpMask,
        frame_base: usize,
        chunk_len: usize,
    ) -> [[f32; CHUNK_FRAMES * OVERSAMPLE_STRIDE]; SIMD_VOICE_LANES] {
        let batch_len = batch_indices.len();
        let pitch_lfo_active = args.lfo_dest == FmLfoDest::Pitch;
        let mod_env_vec = f32x8::splat(args.mod_env_amount);
        let carriers = args.carriers;
        let carrier_gains_vec = args.carrier_gains.map(f32x8::splat);
        let mut oversampled_lanes = [[0.0_f32; CHUNK_FRAMES * OVERSAMPLE_STRIDE]; SIMD_VOICE_LANES];

        let mut sub_offset = 0_usize;
        while sub_offset < chunk_len {
            let sub_len = (chunk_len - sub_offset).min(ENV_SUBBLOCK_FRAMES);
            let (amp_frames, env0_frames) = Self::sample_envelopes_for_subblock(
                voices,
                batch_indices,
                state.op_env_needed,
                &state.op_levels_vec,
                sub_len,
            );

            for (t, amps) in amp_frames.iter().enumerate().take(sub_len) {
                let j = sub_offset + t;
                let i = frame_base + j;
                let (phase_incs_u64, derived_incs) = Self::compute_frame_phase_incs_simd(
                    state,
                    batch_len,
                    args.lfo_raw[i],
                    pitch_lfo_active,
                );
                let voice_fm_depth =
                    state.base_fm_depth * mod_env_vec.mul_add(env0_frames[t], f32x8::ONE);

                let op_out_0 = eval_all_ops_substep_simd8(
                    state,
                    args.matrix,
                    &phase_incs_u64,
                    &derived_incs,
                    voice_fm_depth,
                    amps,
                    (batch_len, lane_mask),
                );
                let op_out_1 = eval_all_ops_substep_simd8(
                    state,
                    args.matrix,
                    &phase_incs_u64,
                    &derived_incs,
                    voice_fm_depth,
                    amps,
                    (batch_len, lane_mask),
                );

                let mut sum_0 = f32x8::ZERO;
                let mut sum_1 = f32x8::ZERO;
                for k in 0..NUM_OPS {
                    if state.op_active[k] && carriers[k] {
                        sum_0 = op_out_0[k].mul_add(carrier_gains_vec[k], sum_0);
                        sum_1 = op_out_1[k].mul_add(carrier_gains_vec[k], sum_1);
                    }
                }

                let s0_arr: [f32; SIMD_VOICE_LANES] = sum_0.into();
                let s1_arr: [f32; SIMD_VOICE_LANES] = sum_1.into();
                for lane in 0..batch_len {
                    oversampled_lanes[lane][OVERSAMPLE_STRIDE * j] = s0_arr[lane];
                    oversampled_lanes[lane][OVERSAMPLE_STRIDE * j + 1] = s1_arr[lane];
                }
            }
            sub_offset += sub_len;
        }
        oversampled_lanes
    }

    pub(super) fn process_voice_batch_simd(
        voices: &mut [FmSynthVoice],
        batch_indices: &[usize],
        args: &mut FmSimdSliceArgs<'_>,
    ) {
        if batch_indices.is_empty() {
            return;
        }
        let end_frame = args.end_frame.min(args.lfo_raw.len());
        let start_frame = args.start_frame.min(end_frame);
        let slice_frames = end_frame - start_frame;
        if slice_frames == 0 {
            return;
        }

        let mut setups = [FmVoiceResolvedSetup {
            base_freq: 0.0,
            base_voice_cutoff: 0.0,
            timbre_cutoff_scale: 1.0,
            vel_cutoff_ratio: 1.0,
            pressure_cutoff_hz: 0.0,
            inv_sr: 1.0,
            inv_2x_sample_rate: 0.5,
            declick_rate: 1.0,
            k_f32: 1.0,
            a1: 0.0,
            a2: 0.0,
            a3: 0.0,
            base_fm_depth: 0.0,
            vel_gain: 0.0,
            pan_l: 0.0,
            pan_r: 0.0,
            op_active: [false; NUM_OPS],
            op_env_needed: [false; NUM_OPS],
        }; SIMD_VOICE_LANES];

        for (lane, &v_idx) in batch_indices.iter().enumerate() {
            setups[lane] = Self::resolve_voice_setup(
                &mut voices[v_idx],
                FmVoiceSetupInputs {
                    tuning_table: args.tuning_table,
                    pitch_offset: args.pitch_offset,
                    glide: args.glide,
                    master_cutoff: args.master_cutoff,
                    master_resonance: args.master_resonance,
                    fm_depth: args.fm_depth,
                    mod_env_amount: args.mod_env_amount,
                    sample_rate: args.sample_rate,
                },
            );
        }

        let (mut state, lane_mask) = Self::pack_simd_batch_state(voices, batch_indices, &setups);
        let mut chunk_start = 0_usize;
        if let Some(mut fused_post) =
            FusedPostFilterSimd8::try_load(voices, batch_indices, &setups, args, end_frame)
        {
            while chunk_start < slice_frames {
                let chunk_len = (slice_frames - chunk_start).min(CHUNK_FRAMES);
                let frame_base = start_frame + chunk_start;
                Self::synthesize_simd_chunk_fused_stereo(
                    voices,
                    batch_indices,
                    &mut state,
                    &mut fused_post,
                    args,
                    lane_mask,
                    (frame_base, chunk_len),
                );
                chunk_start += chunk_len;
            }
            fused_post.store(voices, batch_indices);
        } else {
            while chunk_start < slice_frames {
                let chunk_len = (slice_frames - chunk_start).min(CHUNK_FRAMES);
                let frame_base = start_frame + chunk_start;
                let oversampled_lanes = Self::synthesize_simd_chunk(
                    voices,
                    batch_indices,
                    &mut state,
                    args,
                    lane_mask,
                    frame_base,
                    chunk_len,
                );
                let mut decimated = [0.0_f32; CHUNK_FRAMES];
                for (lane, &v_idx) in batch_indices.iter().enumerate() {
                    voices[v_idx].downsampler.process_block(
                        &oversampled_lanes[lane][..OVERSAMPLE_STRIDE * chunk_len],
                        &mut decimated[..chunk_len],
                    );
                    let mut post_ctx = FmPostFilterCtx {
                        lfo_raw: args.lfo_raw,
                        cutoff_curve: args.cutoff_curve,
                        res_curve: args.res_curve,
                        filter_varying: args.filter_varying,
                        lfo_dest: args.lfo_dest,
                        channels: args.channels,
                        raw_out: args.raw_out,
                        frame_base,
                    };
                    Self::render_filtered_voice_chunk(
                        &mut voices[v_idx],
                        &setups[lane],
                        &decimated[..chunk_len],
                        &mut post_ctx,
                    );
                }
                chunk_start += chunk_len;
            }
        }

        Self::unpack_simd_batch_state(voices, batch_indices, &state);
        for (lane, &v_idx) in batch_indices.iter().enumerate() {
            for (k, &needed) in setups[lane].op_env_needed.iter().enumerate() {
                if !needed {
                    voices[v_idx].operators[k].env.advance_n(slice_frames);
                }
            }
            if voices[v_idx].operators.iter().all(|op| op.env.is_idle()) {
                voices[v_idx].active = false;
            }
        }
    }
}
