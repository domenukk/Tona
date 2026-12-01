//! Zero-allocation stereo feedback allpass diffuser and gentle musical high-pass sweep
//! for the [`super::PerformanceFxNode`] `ReverbWash` (`avalanche`) performance macro.

use alloc::{vec, vec::Vec};

use super::{
    FILTER_SWEEP_CLIP_CEILING,
    buffers::{raised_cosine_01, step_svf},
};
use crate::fast_math::FastMathExt;

pub(super) const AVALANCHE_ENGAGE_THRESHOLD: f32 = 0.1;

const WASH_TOTAL_SAMPLES: usize = 8_192;
const AP_L_OFFSET: usize = 0;
const AP_R_OFFSET: usize = 512;
const TANK_L_OFFSET: usize = 1_024;
const TANK_R_OFFSET: usize = 4_096;

const AP_MAX_LEN: usize = 511;
const TANK_L_MAX_LEN: usize = 3_071;
const TANK_R_MAX_LEN: usize = 4_095;

const REF_SR_HZ: f32 = 44_100.0;
const MIN_WASH_SR_HZ: f32 = 8_000.0;
const MAX_WASH_SR_HZ: f32 = 384_000.0;
const BASE_AP_L_LEN: f32 = 347.0;
const BASE_AP_R_LEN: f32 = 463.0;
const BASE_TANK_L_LEN: f32 = 2_689.0;
const BASE_TANK_L_MID: f32 = 1_613.0;
const BASE_TANK_R_LEN: f32 = 3_307.0;
const BASE_TANK_R_MID: f32 = 1_997.0;

const WASH_HP_MIN_HZ: f32 = 80.0;
const WASH_HP_SPAN_HZ: f32 = 440.0;
const WASH_HP_Q: f32 = 0.85;
const WASH_DAMP_CUTOFF_HZ: f32 = 5_800.0;
const WASH_ENGAGE_FADE_FRAMES: f32 = 256.0;

const ALLPASS_GAIN: f32 = 0.60;
const ROT_COS: f32 = 0.80;
const ROT_SIN: f32 = 0.60;
const WASH_BASE_FEEDBACK: f32 = 0.58;
const WASH_SPAN_FEEDBACK: f32 = 0.28;
const WASH_MAX_FEEDBACK: f32 = 0.86;
const WASH_INPUT_GAIN: f32 = 0.48;
const TAP_END_GAIN: f32 = 0.68;
const TAP_MID_GAIN: f32 = 0.46;
const TAP_AP_GAIN: f32 = 0.34;
const WASH_BASE_MIX: f32 = 0.30;
const WASH_SPAN_MIX: f32 = 0.42;
const WASH_MAX_HP_BLEND: f32 = 0.55;
const WASH_BODY_DUCK: f32 = 0.28;

/// Per-block precomputed filter, delay-tap, and feedback parameters for [`ReverbWashTank`].
#[derive(Debug, Clone, Copy)]
pub(super) struct WashBlockParams {
    norm: f32,
    hp_k: f32,
    hp_coeffs: (f32, f32, f32),
    damp_alpha: f32,
    feedback: f32,
    wash_mix: f32,
    ap_l_len: usize,
    ap_r_len: usize,
    tank_l_len: usize,
    tank_l_mid: usize,
    tank_r_len: usize,
    tank_r_mid: usize,
}

#[inline]
pub(super) const fn sanitize_finite(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

#[inline]
pub(super) const fn sanitize_clamped(v: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}

#[inline]
pub(super) fn prepare_pooled_input(
    in_opt: Option<crate::graph::AudioBuffer>,
    frames: usize,
    channels: usize,
    pool: &mut crate::graph::AudioBufferPool,
) -> crate::graph::AudioBuffer {
    let Some(mut in_buf) = in_opt else {
        return pool.get_audio_buffer_zeroed(frames, channels);
    };
    in_buf.sanitize_non_finite();
    if in_buf.is_silent() || in_buf.gain() == 0.0 {
        if !in_buf.is_silent() {
            in_buf.make_silent();
        }
        if in_buf.buffer.capacity() >= frames * channels {
            in_buf.ensure_size(frames, channels);
            return in_buf;
        }
        pool.return_audio_buffer(in_buf);
        return pool.get_audio_buffer_zeroed(frames, channels);
    }
    in_buf.bake_gain();
    if in_buf.buffer.capacity() >= frames * channels {
        in_buf.ensure_size(frames, channels);
        return in_buf;
    }
    let mut out = pool.get_audio_buffer_zeroed(frames, channels);
    let in_ch = in_buf.channels();
    if in_ch > 0 && channels > 0 {
        let out_frames = out.frames();
        let (raw_in, dst) = (in_buf.as_raw(), out.as_raw_mut());
        let copy_frames = frames.min(out_frames).min(raw_in.len() / in_ch);
        for f in 0..copy_frames {
            for ch in 0..channels {
                let src_ch = if in_ch == 1 { 0 } else { ch.min(in_ch - 1) };
                dst[f * channels + ch] = raw_in[f * in_ch + src_ch];
            }
        }
    }
    pool.return_audio_buffer(in_buf);
    out
}

impl WashBlockParams {
    #[inline]
    #[must_use]
    pub(super) fn compute(avalanche: f32, sample_rate: f32) -> Self {
        let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate.clamp(MIN_WASH_SR_HZ, MAX_WASH_SR_HZ)
        } else {
            REF_SR_HZ
        };
        let clean_avalanche = if avalanche.is_finite() {
            avalanche.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let norm = ((clean_avalanche - AVALANCHE_ENGAGE_THRESHOLD)
            / (1.0 - AVALANCHE_ENGAGE_THRESHOLD))
            .clamp(0.0, 1.0);
        let cutoff_hz = WASH_HP_MIN_HZ + WASH_HP_SPAN_HZ * norm * norm;
        let g = crate::fast_math::fast_tan_for_filter(cutoff_hz, 1.0 / sr);
        let hp_k = 1.0 / WASH_HP_Q;
        let a1 = 1.0 / (1.0 + g * (g + hp_k));
        let a2 = g * a1;
        let a3 = g * a2;

        let damp_alpha = (core::f32::consts::TAU * WASH_DAMP_CUTOFF_HZ / sr).clamp(0.08, 0.65);
        let feedback = (WASH_BASE_FEEDBACK + WASH_SPAN_FEEDBACK * norm).min(WASH_MAX_FEEDBACK);
        let wash_mix = (WASH_BASE_MIX + WASH_SPAN_MIX * norm).clamp(0.0, 1.0);

        let sr_scale = (sr / REF_SR_HZ).clamp(0.25, 1.25);
        let scale_len = |base: f32, cap: usize| -> usize {
            ((base * sr_scale).fast_round() as usize).clamp(16, cap)
        };
        let tank_l_len = scale_len(BASE_TANK_L_LEN, TANK_L_MAX_LEN);
        let tank_r_len = scale_len(BASE_TANK_R_LEN, TANK_R_MAX_LEN);

        Self {
            norm,
            hp_k,
            hp_coeffs: (a1, a2, a3),
            damp_alpha,
            feedback,
            wash_mix,
            ap_l_len: scale_len(BASE_AP_L_LEN, AP_MAX_LEN),
            ap_r_len: scale_len(BASE_AP_R_LEN, AP_MAX_LEN),
            tank_l_len,
            tank_l_mid: scale_len(BASE_TANK_L_MID, tank_l_len.saturating_sub(1).max(1)),
            tank_r_len,
            tank_r_mid: scale_len(BASE_TANK_R_MID, tank_r_len.saturating_sub(1).max(1)),
        }
    }
}

/// Pre-allocated stereo feedback allpass diffuser tank (`32 KiB`, `0` RT heap allocations).
#[derive(Debug, Clone)]
pub(super) struct ReverbWashTank {
    buf: Vec<f32>,
    ap_l_idx: usize,
    ap_r_idx: usize,
    tank_l_idx: usize,
    tank_r_idx: usize,
    hp_ic1: [f32; 2],
    hp_ic2: [f32; 2],
    damp_state: [f32; 2],
    engage_env: f32,
}

impl Default for ReverbWashTank {
    fn default() -> Self {
        Self::new()
    }
}

impl ReverbWashTank {
    #[must_use]
    pub(super) fn new() -> Self {
        Self {
            buf: vec![0.0_f32; WASH_TOTAL_SAMPLES],
            ap_l_idx: 0,
            ap_r_idx: 0,
            tank_l_idx: 0,
            tank_r_idx: 0,
            hp_ic1: [0.0; 2],
            hp_ic2: [0.0; 2],
            damp_state: [0.0; 2],
            engage_env: 0.0,
        }
    }

    #[inline]
    #[must_use]
    pub(super) const fn is_active(&self) -> bool {
        self.engage_env > 0.0
    }

    pub(super) fn reset(&mut self) {
        self.buf.fill(0.0);
        self.ap_l_idx = 0;
        self.ap_r_idx = 0;
        self.tank_l_idx = 0;
        self.tank_r_idx = 0;
        self.hp_ic1 = [0.0; 2];
        self.hp_ic2 = [0.0; 2];
        self.damp_state = [0.0; 2];
        self.engage_env = 0.0;
    }

    #[inline]
    fn step_schroeder_allpass(
        buf: &mut [f32],
        offset: usize,
        idx: &mut usize,
        len: usize,
        input: f32,
    ) -> f32 {
        let cur = *idx % len;
        let delayed = buf[offset + cur];
        let v = input - ALLPASS_GAIN * delayed;
        let out = delayed + ALLPASS_GAIN * v;
        buf[offset + cur] = if v.is_finite() { v } else { 0.0 };
        *idx = if cur + 1 >= len { 0 } else { cur + 1 };
        out
    }

    #[inline]
    pub(super) fn process_stereo_frame(
        &mut self,
        in_l: f32,
        in_r: f32,
        avalanche: f32,
        params: &WashBlockParams,
    ) -> [f32; 2] {
        let in_l = sanitize_finite(in_l, 0.0);
        let in_r = sanitize_finite(in_r, 0.0);
        let avalanche = sanitize_finite(avalanche, 0.0);
        if !self.engage_env.is_finite() {
            self.engage_env = 0.0;
        }
        let step = 1.0 / WASH_ENGAGE_FADE_FRAMES;
        let engaged = avalanche > AVALANCHE_ENGAGE_THRESHOLD;
        if engaged {
            self.engage_env = (self.engage_env + step).min(1.0);
        } else if self.engage_env > 0.0 {
            self.engage_env = (self.engage_env - step).max(0.0);
            if self.engage_env <= 0.0 {
                self.reset();
                return [in_l, in_r];
            }
        } else {
            return [in_l, in_r];
        }

        for ch in 0..2 {
            if !self.hp_ic1[ch].is_finite() || !self.hp_ic2[ch].is_finite() {
                self.hp_ic1[ch] = 0.0;
                self.hp_ic2[ch] = 0.0;
            }
            if !self.damp_state[ch].is_finite() {
                self.damp_state[ch] = 0.0;
            }
        }
        let (v1_l, v2_l) = step_svf(
            in_l,
            params.hp_coeffs,
            &mut self.hp_ic1[0],
            &mut self.hp_ic2[0],
        );
        let (v1_r, v2_r) = step_svf(
            in_r,
            params.hp_coeffs,
            &mut self.hp_ic1[1],
            &mut self.hp_ic2[1],
        );
        for ch in 0..2 {
            self.hp_ic1[ch] = sanitize_finite(self.hp_ic1[ch], 0.0);
            self.hp_ic2[ch] = sanitize_finite(self.hp_ic2[ch], 0.0);
        }
        let hp_l = sanitize_finite(in_l - params.hp_k * v1_l - v2_l, 0.0);
        let hp_r = sanitize_finite(in_r - params.hp_k * v1_r - v2_r, 0.0);

        let tl_cur = self.tank_l_idx % params.tank_l_len;
        let tr_cur = self.tank_r_idx % params.tank_r_len;
        let dl_end = sanitize_finite(self.buf[TANK_L_OFFSET + tl_cur], 0.0);
        let dr_end = sanitize_finite(self.buf[TANK_R_OFFSET + tr_cur], 0.0);
        let dl_mid = sanitize_finite(
            self.buf[TANK_L_OFFSET + ((tl_cur + params.tank_l_mid) % params.tank_l_len)],
            0.0,
        );
        let dr_mid = sanitize_finite(
            self.buf[TANK_R_OFFSET + ((tr_cur + params.tank_r_mid) % params.tank_r_len)],
            0.0,
        );

        self.damp_state[0] = sanitize_finite(
            self.damp_state[0] + params.damp_alpha * (dl_end - self.damp_state[0]),
            0.0,
        );
        self.damp_state[1] = sanitize_finite(
            self.damp_state[1] + params.damp_alpha * (dr_end - self.damp_state[1]),
            0.0,
        );

        let rot_l = ROT_COS * self.damp_state[0] + ROT_SIN * self.damp_state[1];
        let rot_r = -ROT_SIN * self.damp_state[0] + ROT_COS * self.damp_state[1];

        let feed_in_scale = if engaged { WASH_INPUT_GAIN } else { 0.0 };
        let ap_in_l = hp_l * feed_in_scale + rot_l * params.feedback;
        let ap_in_r = hp_r * feed_in_scale + rot_r * params.feedback;

        let ap_out_l = Self::step_schroeder_allpass(
            &mut self.buf,
            AP_L_OFFSET,
            &mut self.ap_l_idx,
            params.ap_l_len,
            ap_in_l,
        );
        let ap_out_r = Self::step_schroeder_allpass(
            &mut self.buf,
            AP_R_OFFSET,
            &mut self.ap_r_idx,
            params.ap_r_len,
            ap_in_r,
        );

        self.buf[TANK_L_OFFSET + tl_cur] = if ap_out_l.is_finite() { ap_out_l } else { 0.0 };
        self.buf[TANK_R_OFFSET + tr_cur] = if ap_out_r.is_finite() { ap_out_r } else { 0.0 };
        self.tank_l_idx = if tl_cur + 1 >= params.tank_l_len {
            0
        } else {
            tl_cur + 1
        };
        self.tank_r_idx = if tr_cur + 1 >= params.tank_r_len {
            0
        } else {
            tr_cur + 1
        };

        let wet_l = TAP_END_GAIN * dl_end + TAP_MID_GAIN * dr_mid + TAP_AP_GAIN * ap_out_l;
        let wet_r = TAP_END_GAIN * dr_end + TAP_MID_GAIN * dl_mid + TAP_AP_GAIN * ap_out_r;

        let hp_blend = WASH_MAX_HP_BLEND * params.norm;
        let body_l = in_l * (1.0 - hp_blend) + hp_l * hp_blend;
        let body_r = in_r * (1.0 - hp_blend) + hp_r * hp_blend;
        let dry_duck = 1.0 - WASH_BODY_DUCK * params.wash_mix;
        let raw_wet_l = body_l * dry_duck + wet_l * params.wash_mix;
        let raw_wet_r = body_r * dry_duck + wet_r * params.wash_mix;

        let clip_l = FILTER_SWEEP_CLIP_CEILING
            * crate::fast_math::fast_tanh(raw_wet_l / FILTER_SWEEP_CLIP_CEILING);
        let clip_r = FILTER_SWEEP_CLIP_CEILING
            * crate::fast_math::fast_tanh(raw_wet_r / FILTER_SWEEP_CLIP_CEILING);
        let w_env = raised_cosine_01(self.engage_env);
        [
            sanitize_finite(in_l * (1.0 - w_env) + clip_l * w_env, 0.0),
            sanitize_finite(in_r * (1.0 - w_env) + clip_r * w_env, 0.0),
        ]
    }
}
