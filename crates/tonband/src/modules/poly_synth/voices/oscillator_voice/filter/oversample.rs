//! Per-voice 1× fast path and zero-allocation 2× polyphase allpass half-band IIR oversampling
//! (`resample::polyphase_iir`, 16th-order Cauer elliptic `> 106 dB` stopband, `< 0.001 dB` ripple
//! to `0.445 fs`) for both mono and true stereo unison voice channels.

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use wide::f32x8;

use super::{
    DIODE_VOICE_HEADROOM, KORG35_VOICE_HEADROOM, LADDER_GEO_DRIVE_GAIN, LADDER_GEO_DRIVE_NORM,
    LADDER_HEADROOM_RESTORE, LADDER_INPUT_HEADROOM, LADDER_MIN_FEEDBACK_K, LADDER_MIN_SECH2,
    LADDER_NORM_RES_MAX, LADDER_PASSBAND_COMP, LADDER_SELF_OSC_K, MAX_VOICE_FILTER_STATE_F32,
    OversampleGateState, PolySynthFilterType, SVF_Q_RESONANCE_SPAN_INV, VoiceSvfState,
    geometric_drive, next_oversample_rate,
};
use crate::{
    dsp::filter_korg35::Korg35Mode,
    modules::poly_synth::{patch::PolySynthPatch, voices::OscillatorVoice},
    resample::polyphase_iir::{PolyphaseIirDownsampler, PolyphaseIirUpsampler},
};

const HALF: f32 = 0.5;
const SUBBLOCK_INV_STEP_7: f32 = 1.0 / 7.0;
const SUBBLOCK_XFADE_INV_LEN: f32 = 1.0 / 8.0;
const REL_STEADY_TOL: f32 = 2.0e-4;
const LADDER_MIN_G: f32 = 1.0e-6;
const LADDER_MAX_G: f32 = 20.0;
const LADDER_MAX_BIG_G: f32 = 0.999;

/// Zero-allocation per-channel 2× polyphase half-band IIR oversampler state.
///
/// Wraps a paired 4-section parallel-allpass Cauer elliptic [`PolyphaseIirUpsampler`] and
/// [`PolyphaseIirDownsampler`] (`64` bytes stack footprint, `#![no_std]`-compatible).
#[derive(Debug, Clone, Copy, Default)]
pub struct VoiceOversampler2x {
    /// 2× upsampler feeding `even = A_0(x)` and `odd = A_1(x)` to the nonlinear voice filter.
    pub up: PolyphaseIirUpsampler,
    /// 2× downsampler decimating the post-filter saturated `(s_even, s_odd)` pair back to base rate.
    pub down: PolyphaseIirDownsampler,
}

impl VoiceOversampler2x {
    /// Creates a zero-initialized half-band 2× oversampler pair.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            up: PolyphaseIirUpsampler::new(),
            down: PolyphaseIirDownsampler::new(),
        }
    }

    /// Resets both upsampler and downsampler allpass delay registers to zero.
    #[inline]
    pub const fn reset(&mut self) {
        self.up.reset();
        self.down.reset();
    }

    /// Primes the upsampler and downsampler to DC steady state `(in_dc, out_dc)` so engaging 2×
    /// oversampling mid-note produces zero cold-start ringing.
    #[inline]
    pub fn prime_dc(&mut self, in_dc: f32, out_dc: f32) {
        self.up.prime_dc(in_dc);
        self.down.prime_dc(out_dc);
    }

    /// Flushes subnormal/denormal values in both allpass filters after a sub-block loop.
    #[inline]
    pub fn flush_denormals(&mut self) {
        self.up.flush_denormals();
        self.down.flush_denormals();
    }
}

#[derive(Clone, Copy)]
pub(super) struct ChannelFilterSpec {
    pub filter_type: PolySynthFilterType,
    pub waveform: PolySynthPatch,
    pub resonance: f32,
    pub sr_inv: f32,
    pub unison: f32,
    pub current_timbre: f32,
}

struct VoiceChannelRef<'a> {
    state: &'a mut VoiceSvfState,
    oversampler: &'a mut VoiceOversampler2x,
    prev_input: &'a mut f32,
    prev_output: &'a mut f32,
}

#[inline(always)]
fn step_svf_lp_sample(
    ic1eq: &mut f32,
    ic2eq: &mut f32,
    input: f32,
    (a1, a2, a3): (f32, f32, f32),
) -> f32 {
    let v3 = input - *ic2eq;
    let v1 = a1 * *ic1eq + a2 * v3;
    let v2 = *ic2eq + a2 * *ic1eq + a3 * v3;
    *ic1eq = (2.0 * v1 - *ic1eq).clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);
    *ic2eq = (2.0 * v2 - *ic2eq).clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);
    v2
}

#[inline(always)]
fn step_ladder_zdf_sample(
    states: &mut [f32; 4],
    input: f32,
    big_g: f32,
    (in_scale, out_comp, k_lad): (f32, f32, f32),
    is_12: bool,
) -> f32 {
    let v_in = input * in_scale;
    let u = if k_lad <= LADDER_MIN_FEEDBACK_K {
        crate::fast_math::fast_tanh(v_in)
    } else {
        let inv_1pg = 1.0 - big_g;
        let big_g2 = big_g * big_g;
        let big_g3 = big_g2 * big_g;
        let big_g4 = big_g2 * big_g2;
        let sigma =
            (big_g3 * states[0] + big_g2 * states[1] + big_g * states[2] + states[3]) * inv_1pg;
        let mut y4_est = (big_g4 * v_in + sigma) / (1.0 + k_lad * big_g4);
        let arg = v_in - k_lad * y4_est;
        let t = crate::fast_math::fast_tanh(arg);
        let sech2 = (1.0 - t * t).max(LADDER_MIN_SECH2);
        let f_val = big_g4 * t + sigma - y4_est;
        let df_val = -big_g4 * k_lad * sech2 - 1.0;
        y4_est -= f_val / df_val;
        crate::fast_math::fast_tanh(v_in - k_lad * y4_est)
    };
    let v_1 = (u - states[0]) * big_g;
    let y1 = v_1 + states[0];
    states[0] = (y1 + v_1).clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);
    let v_2 = (y1 - states[1]) * big_g;
    let y2 = v_2 + states[1];
    states[1] = (y2 + v_2).clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);
    let v_3 = (y2 - states[2]) * big_g;
    let y3 = v_3 + states[2];
    states[2] = (y3 + v_3).clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);
    let v_4 = (y3 - states[3]) * big_g;
    let y4 = v_4 + states[3];
    states[3] = (y4 + v_4).clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);
    (if is_12 { y2 } else { y4 }) * out_comp
}

#[inline]
fn ladder_subblock_params(
    fc_lanes: &[f32; 8],
    q: f32,
    sr_inv: f32,
    geo_drive: f32,
) -> (f32, f32, f32, f32, f32) {
    let norm_res = ((q - crate::dsp::filter::BUTTERWORTH_Q) * SVF_Q_RESONANCE_SPAN_INV)
        .clamp(0.0, LADDER_NORM_RES_MAX);
    let k_lad = LADDER_SELF_OSC_K * norm_res;
    let in_scale = LADDER_INPUT_HEADROOM * (1.0 + LADDER_GEO_DRIVE_GAIN * geo_drive);
    let out_comp = LADDER_HEADROOM_RESTORE * (1.0 + LADDER_PASSBAND_COMP * k_lad)
        / (1.0 + LADDER_GEO_DRIVE_NORM * geo_drive);
    let max_fc = super::MAX_LADDER_NYQUIST_RATIO / sr_inv.max(super::MIN_SAMPLE_RATE_INV);
    let g_start = crate::fast_math::fast_tan_for_filter(fc_lanes[0].min(max_fc), sr_inv)
        .clamp(LADDER_MIN_G, LADDER_MAX_G);
    let big_g_start = g_start / (1.0 + g_start);
    let big_g_end = if (fc_lanes[7] - fc_lanes[0]).abs() < 1e-4 {
        big_g_start
    } else {
        let g_end = crate::fast_math::fast_tan_for_filter(fc_lanes[7].min(max_fc), sr_inv)
            .clamp(LADDER_MIN_G, LADDER_MAX_G);
        g_end / (1.0 + g_end)
    };
    (
        in_scale,
        out_comp,
        k_lad,
        big_g_start,
        (big_g_end - big_g_start) * SUBBLOCK_INV_STEP_7,
    )
}

#[inline]
fn step_single_raw_sample(
    state: &mut VoiceSvfState,
    input: f32,
    fc: f32,
    q: f32,
    sr_inv: f32,
    filter_type: PolySynthFilterType,
    drive_f32: f32,
) -> f32 {
    match filter_type {
        PolySynthFilterType::Diode => {
            state.sync_topology(PolySynthFilterType::Diode);
            state.refresh_diode_coeffs(fc, q, drive_f32, sr_inv);
            let raw_y = state
                .diode_kernel
                .process_sample(input * DIODE_VOICE_HEADROOM, &state.diode_coeffs)
                * state.diode_cached_out_norm;
            state.last_fc = fc;
            state.last_q = q;
            state.sample_rate_inv = sr_inv;
            state.last_output = raw_y;
            raw_y
        }
        PolySynthFilterType::Korg35 | PolySynthFilterType::Korg35Hp => {
            let mode = if filter_type == PolySynthFilterType::Korg35Hp {
                Korg35Mode::HighPass12
            } else {
                Korg35Mode::LowPass12
            };
            state.sync_topology(filter_type);
            state.refresh_korg35_coeffs(fc, q, drive_f32, sr_inv);
            let raw_y = state.korg35_kernel.process_sample(
                input * KORG35_VOICE_HEADROOM,
                &state.korg35_coeffs,
                mode,
            ) * state.korg35_cached_out_norm;
            state.last_fc = fc;
            state.last_q = q;
            state.sample_rate_inv = sr_inv;
            state.last_output = raw_y;
            raw_y
        }
        PolySynthFilterType::Ladder12 | PolySynthFilterType::Ladder24 => {
            state.last_fc = -1.0;
            state.update_ladder_coeffs(fc, q, sr_inv);
            state.step_topology(input, filter_type, drive_f32)
        }
        _ => {
            state.update_coeffs(fc, q, sr_inv);
            state.step_topology(input, filter_type, drive_f32)
        }
    }
}

#[inline]
fn step_channel_scalar_impl(
    ch: VoiceChannelRef<'_>,
    input: f32,
    (fc, q): (f32, f32),
    spec: ChannelFilterSpec,
    (use_2x, entering_2x_mid_note): (bool, bool),
) -> f32 {
    let drive_f32 = geometric_drive(spec.waveform, spec.current_timbre);
    if use_2x {
        if entering_2x_mid_note {
            ch.oversampler.prime_dc(*ch.prev_input, *ch.prev_output);
        }
        let half_sr_inv = HALF * spec.sr_inv;
        let (x_even, x_odd) = ch.oversampler.up.process_sample(input);
        *ch.prev_input = input;
        let y0 = step_single_raw_sample(
            ch.state,
            x_even,
            fc,
            q,
            half_sr_inv,
            spec.filter_type,
            drive_f32,
        );
        let y1 = step_single_raw_sample(
            ch.state,
            x_odd,
            fc,
            q,
            half_sr_inv,
            spec.filter_type,
            drive_f32,
        );
        let s0 =
            OscillatorVoice::saturate_voice(y0, spec.waveform, spec.unison, spec.current_timbre);
        let s1 =
            OscillatorVoice::saturate_voice(y1, spec.waveform, spec.unison, spec.current_timbre);
        let out = ch.oversampler.down.process_pair(s0, s1);
        *ch.prev_output = out;
        out
    } else {
        *ch.prev_input = input;
        let y = step_single_raw_sample(
            ch.state,
            input,
            fc,
            q,
            spec.sr_inv,
            spec.filter_type,
            drive_f32,
        );
        let out =
            OscillatorVoice::saturate_voice(y, spec.waveform, spec.unison, spec.current_timbre);
        *ch.prev_output = out;
        out
    }
}

fn apply_svf_lp_block_8(
    state: &mut VoiceSvfState,
    osc_arr: &mut [f32; 8],
    fc_lanes: &[f32; 8],
    q: f32,
    sr_inv: f32,
) {
    state.sync_topology(PolySynthFilterType::SvfLp);
    let steady_tol = (fc_lanes[0] * REL_STEADY_TOL).max(1.0e-4);
    let is_steady = (fc_lanes[7] - fc_lanes[0]).abs() <= steady_tol
        && (fc_lanes[3] - fc_lanes[0]).abs() <= steady_tol;
    let mut ic1eq = state.ic1eq;
    let mut ic2eq = state.ic2eq;
    if is_steady {
        state.update_coeffs(f32::midpoint(fc_lanes[0], fc_lanes[7]), q, sr_inv);
        let coeffs = (state.a1, state.a2, state.a3);
        for s in osc_arr.iter_mut() {
            *s = step_svf_lp_sample(&mut ic1eq, &mut ic2eq, *s, coeffs);
        }
    } else {
        let k = 1.0 / q;
        state.k = k;
        state.last_q = q;
        let g_start = crate::fast_math::fast_tan_for_filter(fc_lanes[0], sr_inv);
        let g_end = crate::fast_math::fast_tan_for_filter(fc_lanes[7], sr_inv);
        let g_step = (g_end - g_start) * SUBBLOCK_INV_STEP_7;
        for (lane, s) in osc_arr.iter_mut().enumerate() {
            let g = g_start + (lane as f32) * g_step;
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            let a3 = g * a2;
            *s = step_svf_lp_sample(&mut ic1eq, &mut ic2eq, *s, (a1, a2, a3));
        }
        state.last_fc = fc_lanes[7];
        state.g = g_end;
        let a1_end = 1.0 / (1.0 + g_end * (g_end + k));
        state.a1 = a1_end;
        state.a2 = g_end * a1_end;
        state.a3 = g_end * state.a2;
    }
    state.ic1eq = ic1eq;
    state.ic2eq = ic2eq;
    state.sample_rate_inv = sr_inv;
    state.last_output = osc_arr[7];
}

fn apply_ladder_block_8_1x(
    state: &mut VoiceSvfState,
    osc_arr: &mut [f32; 8],
    fc_lanes: &[f32; 8],
    q: f32,
    sr_inv: f32,
    filter_type: PolySynthFilterType,
    geo_drive: f32,
) {
    state.sync_topology(filter_type);
    let is_12 = filter_type == PolySynthFilterType::Ladder12;
    let (in_scale, out_comp, k_lad, mut big_g, big_g_step) =
        ladder_subblock_params(fc_lanes, q, sr_inv, geo_drive);
    let mut reg = [state.ic1eq, state.ic2eq, state.s3, state.s4];
    for s in osc_arr.iter_mut() {
        *s = step_ladder_zdf_sample(&mut reg, *s, big_g, (in_scale, out_comp, k_lad), is_12);
        big_g += big_g_step;
    }
    state.ic1eq = reg[0];
    state.ic2eq = reg[1];
    state.s3 = reg[2];
    state.s4 = reg[3];
    state.last_fc = -1.0;
    state.sample_rate_inv = sr_inv;
    state.last_output = osc_arr[7];
}

#[inline(always)]
fn saturate_and_decimate_pair(
    down: &mut PolyphaseIirDownsampler,
    y_even: f32,
    y_odd: f32,
    sat_in: f32,
    sat_out: f32,
) -> f32 {
    let s0 = crate::dsp::soft_clip(y_even * sat_in) * sat_out;
    let s1 = crate::dsp::soft_clip(y_odd * sat_in) * sat_out;
    down.step_pair_fast(s0, s1)
}

fn filter_svf_lp_block_8_2x(
    state: &mut VoiceSvfState,
    oversampler: &mut VoiceOversampler2x,
    osc_arr: &mut [f32; 8],
    fc_lanes: &[f32; 8],
    (q, half_sr_inv, sat_in, sat_out): (f32, f32, f32, f32),
) {
    state.sync_topology(PolySynthFilterType::SvfLp);
    let steady_tol = (fc_lanes[0] * REL_STEADY_TOL).max(1.0e-4);
    let is_steady = (fc_lanes[7] - fc_lanes[0]).abs() <= steady_tol
        && (fc_lanes[3] - fc_lanes[0]).abs() <= steady_tol;
    let mut ic1eq = state.ic1eq;
    let mut ic2eq = state.ic2eq;
    let mut last_raw = state.last_output;
    if is_steady {
        state.update_coeffs(f32::midpoint(fc_lanes[0], fc_lanes[7]), q, half_sr_inv);
        let coeffs = (state.a1, state.a2, state.a3);
        for x_slot in osc_arr.iter_mut() {
            let (x_even, x_odd) = oversampler.up.step_sample_fast(*x_slot);
            let y0 = step_svf_lp_sample(&mut ic1eq, &mut ic2eq, x_even, coeffs);
            let y1 = step_svf_lp_sample(&mut ic1eq, &mut ic2eq, x_odd, coeffs);
            last_raw = y1;
            *x_slot = saturate_and_decimate_pair(&mut oversampler.down, y0, y1, sat_in, sat_out);
        }
    } else {
        let k = 1.0 / q;
        state.k = k;
        state.last_q = q;
        let g_start = crate::fast_math::fast_tan_for_filter(fc_lanes[0], half_sr_inv);
        let g_end = crate::fast_math::fast_tan_for_filter(fc_lanes[7], half_sr_inv);
        let g_step = (g_end - g_start) * SUBBLOCK_INV_STEP_7;
        for (lane, x_slot) in osc_arr.iter_mut().enumerate() {
            let g = g_start + (lane as f32) * g_step;
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            let a3 = g * a2;
            let (x_even, x_odd) = oversampler.up.step_sample_fast(*x_slot);
            let y0 = step_svf_lp_sample(&mut ic1eq, &mut ic2eq, x_even, (a1, a2, a3));
            let y1 = step_svf_lp_sample(&mut ic1eq, &mut ic2eq, x_odd, (a1, a2, a3));
            last_raw = y1;
            *x_slot = saturate_and_decimate_pair(&mut oversampler.down, y0, y1, sat_in, sat_out);
        }
        state.last_fc = fc_lanes[7];
        state.g = g_end;
        let a1_end = 1.0 / (1.0 + g_end * (g_end + k));
        state.a1 = a1_end;
        state.a2 = g_end * a1_end;
        state.a3 = g_end * state.a2;
    }
    state.ic1eq = ic1eq;
    state.ic2eq = ic2eq;
    state.sample_rate_inv = half_sr_inv;
    state.last_output = last_raw;
}

fn filter_ladder_block_8_2x(
    state: &mut VoiceSvfState,
    oversampler: &mut VoiceOversampler2x,
    osc_arr: &mut [f32; 8],
    fc_lanes: &[f32; 8],
    filter_type: PolySynthFilterType,
    (q, half_sr_inv, drive_f32, sat_in, sat_out): (f32, f32, f32, f32, f32),
) {
    state.sync_topology(filter_type);
    let is_12 = filter_type == PolySynthFilterType::Ladder12;
    let (in_scale, out_comp, k_lad, mut big_g, big_g_step) =
        ladder_subblock_params(fc_lanes, q, half_sr_inv, drive_f32);
    let half_step = HALF * big_g_step;
    let mut reg = [state.ic1eq, state.ic2eq, state.s3, state.s4];
    let mut last_raw = state.last_output;
    for x_slot in osc_arr.iter_mut() {
        let (x_even, x_odd) = oversampler.up.step_sample_fast(*x_slot);
        let y0 =
            step_ladder_zdf_sample(&mut reg, x_even, big_g, (in_scale, out_comp, k_lad), is_12);
        let odd_big_g = (big_g + half_step).clamp(0.0, LADDER_MAX_BIG_G);
        let y1 = step_ladder_zdf_sample(
            &mut reg,
            x_odd,
            odd_big_g,
            (in_scale, out_comp, k_lad),
            is_12,
        );
        big_g += big_g_step;
        last_raw = y1;
        *x_slot = saturate_and_decimate_pair(&mut oversampler.down, y0, y1, sat_in, sat_out);
    }
    state.ic1eq = reg[0];
    state.ic2eq = reg[1];
    state.s3 = reg[2];
    state.s4 = reg[3];
    state.last_fc = -1.0;
    state.sample_rate_inv = half_sr_inv;
    state.last_output = last_raw;
}

fn filter_diode_block_8_2x(
    state: &mut VoiceSvfState,
    oversampler: &mut VoiceOversampler2x,
    osc_arr: &mut [f32; 8],
    (fc_sub, last_fc, q, drive_f32, half_sr_inv): (f32, f32, f32, f32, f32),
    (sat_in, sat_out): (f32, f32),
) {
    state.sync_topology(PolySynthFilterType::Diode);
    state.refresh_diode_coeffs_block_8(fc_sub, q, drive_f32, half_sr_inv);
    let out_norm = state.diode_cached_out_norm;
    let coeffs = state.diode_coeffs;
    for x_slot in osc_arr.iter_mut() {
        let (x_even, x_odd) = oversampler.up.step_sample_fast(*x_slot);
        let y0 = state
            .diode_kernel
            .process_sample(x_even * DIODE_VOICE_HEADROOM, &coeffs)
            * out_norm;
        let y1 = state
            .diode_kernel
            .process_sample(x_odd * DIODE_VOICE_HEADROOM, &coeffs)
            * out_norm;
        state.last_output = y1;
        *x_slot = saturate_and_decimate_pair(&mut oversampler.down, y0, y1, sat_in, sat_out);
    }
    state.last_fc = last_fc;
    state.last_q = q;
    state.sample_rate_inv = half_sr_inv;
}

fn filter_korg35_block_8_2x(
    state: &mut VoiceSvfState,
    oversampler: &mut VoiceOversampler2x,
    osc_arr: &mut [f32; 8],
    filter_type: PolySynthFilterType,
    (fc_sub, last_fc, q, drive_f32, half_sr_inv): (f32, f32, f32, f32, f32),
    (sat_in, sat_out): (f32, f32),
) {
    state.sync_topology(filter_type);
    let mode = if filter_type == PolySynthFilterType::Korg35Hp {
        Korg35Mode::HighPass12
    } else {
        Korg35Mode::LowPass12
    };
    state.refresh_korg35_coeffs(fc_sub, q, drive_f32, half_sr_inv);
    let out_norm = state.korg35_cached_out_norm;
    let coeffs = state.korg35_coeffs;
    for x_slot in osc_arr.iter_mut() {
        let (x_even, x_odd) = oversampler.up.step_sample_fast(*x_slot);
        let y0 = state
            .korg35_kernel
            .process_sample(x_even * KORG35_VOICE_HEADROOM, &coeffs, mode)
            * out_norm;
        let y1 = state
            .korg35_kernel
            .process_sample(x_odd * KORG35_VOICE_HEADROOM, &coeffs, mode)
            * out_norm;
        state.last_output = y1;
        *x_slot = saturate_and_decimate_pair(&mut oversampler.down, y0, y1, sat_in, sat_out);
    }
    state.last_fc = last_fc;
    state.last_q = q;
    state.sample_rate_inv = half_sr_inv;
}

fn filter_channel_block_8_oversampled_2x(
    state: &mut VoiceSvfState,
    oversampler: &mut VoiceOversampler2x,
    prev_input: &mut f32,
    osc_arr: &mut [f32; 8],
    fc_lanes: &[f32; 8],
    spec: ChannelFilterSpec,
) {
    *prev_input = osc_arr[7];
    let q = crate::dsp::filter::resonance_to_svf_q(spec.resonance);
    let half_sr_inv = HALF * spec.sr_inv;
    let drive_f32 = geometric_drive(spec.waveform, spec.current_timbre);
    let (sat_drive, sat_makeup) =
        OscillatorVoice::saturation_curve(spec.waveform, spec.unison, spec.current_timbre);
    let (in_headroom, out_comp) = OscillatorVoice::saturation_headroom_pair(spec.waveform);
    let (sat_in, sat_out) = (sat_drive * in_headroom, out_comp * sat_makeup);

    match spec.filter_type {
        PolySynthFilterType::SvfLp => filter_svf_lp_block_8_2x(
            state,
            oversampler,
            osc_arr,
            fc_lanes,
            (q, half_sr_inv, sat_in, sat_out),
        ),
        PolySynthFilterType::Ladder12 | PolySynthFilterType::Ladder24 => filter_ladder_block_8_2x(
            state,
            oversampler,
            osc_arr,
            fc_lanes,
            spec.filter_type,
            (q, half_sr_inv, drive_f32, sat_in, sat_out),
        ),
        PolySynthFilterType::Diode => filter_diode_block_8_2x(
            state,
            oversampler,
            osc_arr,
            (
                OscillatorVoice::subblock_mean_cutoff(fc_lanes),
                fc_lanes[7],
                q,
                drive_f32,
                half_sr_inv,
            ),
            (sat_in, sat_out),
        ),
        PolySynthFilterType::Korg35 | PolySynthFilterType::Korg35Hp => filter_korg35_block_8_2x(
            state,
            oversampler,
            osc_arr,
            spec.filter_type,
            (
                OscillatorVoice::subblock_mean_cutoff(fc_lanes),
                fc_lanes[7],
                q,
                drive_f32,
                half_sr_inv,
            ),
            (sat_in, sat_out),
        ),
        PolySynthFilterType::SvfHp | PolySynthFilterType::SvfBp | PolySynthFilterType::SvfNotch => {
            for (lane, x_slot) in osc_arr.iter_mut().enumerate() {
                let (x_even, x_odd) = oversampler.up.step_sample_fast(*x_slot);
                let fc = fc_lanes[lane];
                let y0 = step_single_raw_sample(
                    state,
                    x_even,
                    fc,
                    q,
                    half_sr_inv,
                    spec.filter_type,
                    drive_f32,
                );
                let y1 = step_single_raw_sample(
                    state,
                    x_odd,
                    fc,
                    q,
                    half_sr_inv,
                    spec.filter_type,
                    drive_f32,
                );
                *x_slot =
                    saturate_and_decimate_pair(&mut oversampler.down, y0, y1, sat_in, sat_out);
            }
        }
    }
    oversampler.flush_denormals();
}

#[inline]
fn saturate_block_8_1x(arr: &mut [f32; 8], spec: ChannelFilterSpec) {
    let (drive, makeup) =
        OscillatorVoice::saturation_curve(spec.waveform, spec.unison, spec.current_timbre);
    let (in_headroom, out_comp) = OscillatorVoice::saturation_headroom_pair(spec.waveform);
    let sat_in = drive * in_headroom;
    let sat_out = out_comp * makeup;
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    {
        *arr = (crate::dsp::soft_clip_vec(f32x8::from_array(*arr) * f32x8::splat(sat_in))
            * f32x8::splat(sat_out))
        .to_array();
    }
    #[cfg(not(all(feature = "simd", not(feature = "embedded-dsp"))))]
    {
        for s in arr.iter_mut() {
            *s = crate::dsp::soft_clip(*s * sat_in) * sat_out;
        }
    }
}

fn filter_channel_block_8_with_gate(
    ch: VoiceChannelRef<'_>,
    arr: &mut [f32; 8],
    fc_lanes: &[f32; 8],
    spec: ChannelFilterSpec,
    (prev_gate, next_2x): (OversampleGateState, bool),
) {
    let run_1x = |st: &mut VoiceSvfState, p_in: &mut f32, buf: &mut [f32; 8]| {
        OscillatorVoice::filter_channel_block_8_1x(
            st,
            p_in,
            buf,
            fc_lanes,
            (
                spec.filter_type,
                spec.waveform,
                spec.resonance,
                spec.sr_inv,
                spec.current_timbre,
            ),
        );
        saturate_block_8_1x(buf, spec);
    };

    match (prev_gate, next_2x) {
        (OversampleGateState::Rate1x, true) => {
            let mut old_arr = *arr;
            let mut old_state = ch.state.clone();
            let mut old_prev_in = *ch.prev_input;
            run_1x(&mut old_state, &mut old_prev_in, &mut old_arr);
            ch.oversampler.prime_dc(*ch.prev_input, *ch.prev_output);
            filter_channel_block_8_oversampled_2x(
                ch.state,
                ch.oversampler,
                ch.prev_input,
                arr,
                fc_lanes,
                spec,
            );
            for (lane, (new_s, old_s)) in arr.iter_mut().zip(old_arr.iter()).enumerate() {
                let alpha = (lane as f32 + 1.0) * SUBBLOCK_XFADE_INV_LEN;
                *new_s = old_s + (*new_s - old_s) * alpha;
            }
        }
        (OversampleGateState::Rate2x, false) => {
            let mut old_arr = *arr;
            let mut old_state = ch.state.clone();
            let mut old_os = *ch.oversampler;
            let mut old_prev_in = *ch.prev_input;
            filter_channel_block_8_oversampled_2x(
                &mut old_state,
                &mut old_os,
                &mut old_prev_in,
                &mut old_arr,
                fc_lanes,
                spec,
            );
            run_1x(ch.state, ch.prev_input, arr);
            for (lane, (new_s, old_s)) in arr.iter_mut().zip(old_arr.iter()).enumerate() {
                let alpha = (lane as f32 + 1.0) * SUBBLOCK_XFADE_INV_LEN;
                *new_s = old_s + (*new_s - old_s) * alpha;
            }
        }
        (_, true) => {
            filter_channel_block_8_oversampled_2x(
                ch.state,
                ch.oversampler,
                ch.prev_input,
                arr,
                fc_lanes,
                spec,
            );
        }
        (_, false) => {
            run_1x(ch.state, ch.prev_input, arr);
        }
    }
    *ch.prev_output = arr[7];
}

impl OscillatorVoice {
    #[inline]
    pub(super) fn filter_channel_block_8_1x(
        state: &mut VoiceSvfState,
        prev_input: &mut f32,
        osc_arr: &mut [f32; 8],
        fc_lanes: &[f32; 8],
        (filter_type, waveform, resonance, sr_inv, current_timbre): (
            PolySynthFilterType,
            PolySynthPatch,
            f32,
            f32,
            f32,
        ),
    ) {
        *prev_input = osc_arr[7];
        let q = crate::dsp::filter::resonance_to_svf_q(resonance);
        let drive_f32 = geometric_drive(waveform, current_timbre);
        match filter_type {
            PolySynthFilterType::SvfLp => {
                apply_svf_lp_block_8(state, osc_arr, fc_lanes, q, sr_inv);
            }
            PolySynthFilterType::Ladder12 | PolySynthFilterType::Ladder24 => {
                apply_ladder_block_8_1x(
                    state,
                    osc_arr,
                    fc_lanes,
                    q,
                    sr_inv,
                    filter_type,
                    drive_f32,
                );
            }
            PolySynthFilterType::Diode => {
                state.sync_topology(PolySynthFilterType::Diode);
                let fc_sub = Self::subblock_mean_cutoff(fc_lanes);
                state.refresh_diode_coeffs_block_8(fc_sub, q, drive_f32, sr_inv);
                let out_norm = state.diode_cached_out_norm;
                state.diode_kernel.process_block_8(
                    osc_arr,
                    DIODE_VOICE_HEADROOM,
                    out_norm,
                    &state.diode_coeffs,
                );
                state.last_fc = fc_lanes[7];
                state.last_q = q;
                state.sample_rate_inv = sr_inv;
                state.last_output = osc_arr[7];
            }
            PolySynthFilterType::Korg35 | PolySynthFilterType::Korg35Hp => {
                state.sync_topology(filter_type);
                let mode = if filter_type == PolySynthFilterType::Korg35Hp {
                    Korg35Mode::HighPass12
                } else {
                    Korg35Mode::LowPass12
                };
                let fc_sub = Self::subblock_mean_cutoff(fc_lanes);
                state.refresh_korg35_coeffs(fc_sub, q, drive_f32, sr_inv);
                let out_norm = state.korg35_cached_out_norm;
                state.korg35_kernel.process_block_8(
                    osc_arr,
                    KORG35_VOICE_HEADROOM,
                    out_norm,
                    &state.korg35_coeffs,
                    mode,
                );
                state.last_fc = fc_lanes[7];
                state.last_q = q;
                state.sample_rate_inv = sr_inv;
                state.last_output = osc_arr[7];
            }
            PolySynthFilterType::SvfHp
            | PolySynthFilterType::SvfBp
            | PolySynthFilterType::SvfNotch => {
                for (lane, s) in osc_arr.iter_mut().enumerate() {
                    if lane & 1 == 0 || lane == 7 {
                        state.update_coeffs(fc_lanes[lane], q, sr_inv);
                    }
                    *s = state.step_topology(*s, filter_type, drive_f32);
                }
            }
        }
    }

    /// Filters and saturates an 8-sample mono oscillator block in-place (using 2× polyphase
    /// half-band IIR oversampling with hysteresis and an 8-sample transition crossfade when
    /// nonlinear filter drive crosses the topology-dependent oversampling drive threshold).
    #[inline]
    pub fn filter_and_saturate_block_8_mono(
        &mut self,
        osc_arr: &mut [f32; 8],
        fc_lanes: &[f32; 8],
        current_timbre: f32,
    ) {
        let spec = ChannelFilterSpec {
            filter_type: self.filter_type,
            waveform: self.waveform,
            resonance: self.resonance,
            sr_inv: self.sample_rate_inv,
            unison: self.unison,
            current_timbre,
        };
        let prev_gate = self.oversample_gate_state;
        let next_2x = next_oversample_rate(
            prev_gate,
            spec.filter_type,
            spec.waveform,
            spec.current_timbre,
            spec.resonance,
        );
        filter_channel_block_8_with_gate(
            VoiceChannelRef {
                state: &mut self.svf_state,
                oversampler: &mut self.oversampler_l,
                prev_input: &mut self.prev_filter_input,
                prev_output: &mut self.prev_filter_output,
            },
            osc_arr,
            fc_lanes,
            spec,
            (prev_gate, next_2x),
        );
        self.oversample_gate_state = if next_2x {
            OversampleGateState::Rate2x
        } else {
            OversampleGateState::Rate1x
        };
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    pub(crate) fn filter_and_saturate_block_8_stereo(
        &mut self,
        left_arr: &mut [f32; 8],
        right_arr: &mut [f32; 8],
        fc_lanes: &[f32; 8],
        current_timbre: f32,
    ) {
        let spec = ChannelFilterSpec {
            filter_type: self.filter_type,
            waveform: self.waveform,
            resonance: self.resonance,
            sr_inv: self.sample_rate_inv,
            unison: self.unison,
            current_timbre,
        };
        let prev_gate = self.oversample_gate_state;
        let next_2x = next_oversample_rate(
            prev_gate,
            spec.filter_type,
            spec.waveform,
            spec.current_timbre,
            spec.resonance,
        );
        filter_channel_block_8_with_gate(
            VoiceChannelRef {
                state: &mut self.svf_state,
                oversampler: &mut self.oversampler_l,
                prev_input: &mut self.prev_filter_input,
                prev_output: &mut self.prev_filter_output,
            },
            left_arr,
            fc_lanes,
            spec,
            (prev_gate, next_2x),
        );
        filter_channel_block_8_with_gate(
            VoiceChannelRef {
                state: &mut self.svf_state_r,
                oversampler: &mut self.oversampler_r,
                prev_input: &mut self.prev_filter_input_r,
                prev_output: &mut self.prev_filter_output_r,
            },
            right_arr,
            fc_lanes,
            spec,
            (prev_gate, next_2x),
        );
        self.oversample_gate_state = if next_2x {
            OversampleGateState::Rate2x
        } else {
            OversampleGateState::Rate1x
        };
    }

    /// Applies the scalar multi-mode filter with normalized `current_timbre` and returns the
    /// saturated sample.
    #[inline]
    pub(crate) fn apply_svf_filter_scalar_with_timbre(
        &mut self,
        input: f32,
        fc: f32,
        q: f32,
        unison: f32,
        current_timbre: f32,
    ) -> f32 {
        let spec = ChannelFilterSpec {
            filter_type: self.filter_type,
            waveform: self.waveform,
            resonance: self.resonance,
            sr_inv: self.sample_rate_inv,
            unison,
            current_timbre,
        };
        let prev_gate = self.oversample_gate_state;
        let next_2x = next_oversample_rate(
            prev_gate,
            spec.filter_type,
            spec.waveform,
            spec.current_timbre,
            spec.resonance,
        );
        let entering = next_2x && prev_gate == OversampleGateState::Rate1x;
        let out = step_channel_scalar_impl(
            VoiceChannelRef {
                state: &mut self.svf_state,
                oversampler: &mut self.oversampler_l,
                prev_input: &mut self.prev_filter_input,
                prev_output: &mut self.prev_filter_output,
            },
            input,
            (fc, q),
            spec,
            (next_2x, entering),
        );
        self.oversample_gate_state = if next_2x {
            OversampleGateState::Rate2x
        } else {
            OversampleGateState::Rate1x
        };
        out
    }

    /// Applies the scalar multi-mode filter to stereo `(in_l, in_r)` channels.
    #[inline]
    pub(crate) fn apply_svf_filter_stereo_scalar_with_timbre(
        &mut self,
        (in_l, in_r): (f32, f32),
        fc: f32,
        q: f32,
        unison: f32,
        current_timbre: f32,
    ) -> (f32, f32) {
        let spec = ChannelFilterSpec {
            filter_type: self.filter_type,
            waveform: self.waveform,
            resonance: self.resonance,
            sr_inv: self.sample_rate_inv,
            unison,
            current_timbre,
        };
        let prev_gate = self.oversample_gate_state;
        let next_2x = next_oversample_rate(
            prev_gate,
            spec.filter_type,
            spec.waveform,
            spec.current_timbre,
            spec.resonance,
        );
        let entering = next_2x && prev_gate == OversampleGateState::Rate1x;
        let out_l = step_channel_scalar_impl(
            VoiceChannelRef {
                state: &mut self.svf_state,
                oversampler: &mut self.oversampler_l,
                prev_input: &mut self.prev_filter_input,
                prev_output: &mut self.prev_filter_output,
            },
            in_l,
            (fc, q),
            spec,
            (next_2x, entering),
        );
        let out_r = step_channel_scalar_impl(
            VoiceChannelRef {
                state: &mut self.svf_state_r,
                oversampler: &mut self.oversampler_r,
                prev_input: &mut self.prev_filter_input_r,
                prev_output: &mut self.prev_filter_output_r,
            },
            in_r,
            (fc, q),
            spec,
            (next_2x, entering),
        );
        self.oversample_gate_state = if next_2x {
            OversampleGateState::Rate2x
        } else {
            OversampleGateState::Rate1x
        };
        (out_l, out_r)
    }

    /// Applies the scalar multi-mode filter using the voice's current timbre fields.
    #[cfg(test)]
    #[inline]
    pub(crate) fn apply_svf_filter_scalar(
        &mut self,
        input: f32,
        fc: f32,
        q: f32,
        unison: f32,
    ) -> f32 {
        let current_timbre = (self.timbre + self.mpe_timbre).clamp(0.0, 1.0);
        self.apply_svf_filter_scalar_with_timbre(input, fc, q, unison, current_timbre)
    }
}
