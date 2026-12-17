//! Cross-voice 8-lane `f32x8` lockstep Diode, Korg-35, and SVF LP batch rendering for [`PolySynthNode`].

use wide::f32x8;

use super::{MAX_POLY_VOICES, POLY_HEADROOM_GAIN, PolySynthNode, STEAL_HEADROOM_VOICES};
use crate::{
    dsp::{
        filter_diode::{DiodeLadderKernel, DiodeLadderSimd8, DiodeLadderSimd8Coeffs},
        filter_korg35::{Korg35Kernel, Korg35Mode, Korg35Simd8, Korg35Simd8Coeffs},
        zdf_ladder::DEFAULT_BASS_COMP,
    },
    graph::{GraphParameterSmoother, ProcessContext, buffers::audio_buffer::stereo_balance_gains},
    modules::poly_synth::{
        voice::PolyVoice,
        voices::oscillator_voice::{
            OversampleGateState, PolySynthFilterType,
            filter::{DIODE_VOICE_HEADROOM, KORG35_VOICE_HEADROOM, MAX_VOICE_FILTER_STATE_F32},
            render::LockstepVoiceSubblock,
        },
    },
    resample::polyphase_iir::{
        HIIR_2X_CAUER4_COEFFS_A0, HIIR_2X_CAUER4_COEFFS_A1, PolyphaseIirDownsampler,
        PolyphaseIirUpsampler, step_allpass_4_simd8,
    },
};

const SIMD_LANES: usize = 8;
const SUBBLOCK_FRAMES: usize = 8;
const MAX_VOICE_SLOTS: usize = MAX_POLY_VOICES + STEAL_HEADROOM_VOICES;
const STEREO_CHANNELS: usize = 2;
const HIIR_ALLPASS_SECTIONS: usize = 4;

#[derive(Clone, Copy)]
pub(super) struct SliceRenderSpec<'a> {
    pub(super) start: usize,
    pub(super) sub_len: usize,
    pub(super) sub_abs_sample: i64,
    pub(super) channels: usize,
    pub(super) cutoff_mod_opt: Option<&'a [f32]>,
}

struct LockstepFilterBank {
    diode_kernels: [DiodeLadderKernel; SIMD_LANES],
    korg_kernels: [Korg35Kernel; SIMD_LANES],
    diode_simd: DiodeLadderSimd8,
    korg_simd: Korg35Simd8,
    svf_ic1: f32x8,
    svf_ic2: f32x8,
    up_a0: [f32x8; HIIR_ALLPASS_SECTIONS],
    up_a1: [f32x8; HIIR_ALLPASS_SECTIONS],
    dn_a0: [f32x8; HIIR_ALLPASS_SECTIONS],
    dn_a1: [f32x8; HIIR_ALLPASS_SECTIONS],
    prev_in: f32x8,
}

#[inline(always)]
fn step_hiir_up_simd8(
    x: f32x8,
    up_a0: &mut [f32x8; HIIR_ALLPASS_SECTIONS],
    up_a1: &mut [f32x8; HIIR_ALLPASS_SECTIONS],
) -> (f32x8, f32x8) {
    let even = step_allpass_4_simd8(x, &HIIR_2X_CAUER4_COEFFS_A0, up_a0);
    let odd = step_allpass_4_simd8(x, &HIIR_2X_CAUER4_COEFFS_A1, up_a1);
    (even, odd)
}

#[inline(always)]
fn step_hiir_down_simd8(
    in_even: f32x8,
    in_odd: f32x8,
    dn_a0: &mut [f32x8; HIIR_ALLPASS_SECTIONS],
    dn_a1: &mut [f32x8; HIIR_ALLPASS_SECTIONS],
) -> f32x8 {
    const HALF_VEC: f32x8 = f32x8::from_array([0.5; SIMD_LANES]);
    let y0 = step_allpass_4_simd8(in_odd, &HIIR_2X_CAUER4_COEFFS_A0, dn_a0);
    let y1 = step_allpass_4_simd8(in_even, &HIIR_2X_CAUER4_COEFFS_A1, dn_a1);
    (y0 + y1) * HALF_VEC
}

#[inline]
#[must_use]
const fn neutral_subblock() -> LockstepVoiceSubblock {
    LockstepVoiceSubblock {
        raw_osc: [0.0; SUBBLOCK_FRAMES],
        post_amp_gain: [0.0; SUBBLOCK_FRAMES],
        sat_in_scale: 1.0,
        sat_out_scale: 0.0,
        filter_out_norm: 0.0,
        fc_sub: 1_000.0,
        k_param: 0.0,
        in_drive: 1.0,
        eff_sr_inv: 1.0 / 48_000.0,
    }
}

#[inline]
fn accumulate_mono_8_to_out(
    out_raw: &mut [f32],
    frame_start: usize,
    count_frames: usize,
    channels: usize,
    samples: &[f32; SUBBLOCK_FRAMES],
    scatter: &mut GraphParameterSmoother,
) {
    if channels == STEREO_CHANNELS {
        let out_slice = &mut out_raw
            [frame_start * STEREO_CHANNELS..(frame_start + count_frames) * STEREO_CHANNELS];
        if scatter.is_settled() {
            let (pan_l, pan_r) = stereo_balance_gains(scatter.current_value);
            let gain_l = pan_l * POLY_HEADROOM_GAIN;
            let gain_r = pan_r * POLY_HEADROOM_GAIN;
            for (f, &mono) in samples.iter().enumerate().take(count_frames) {
                out_slice[f * STEREO_CHANNELS] += mono * gain_l;
                out_slice[f * STEREO_CHANNELS + 1] += mono * gain_r;
            }
        } else {
            for (f, &mono) in samples.iter().enumerate().take(count_frames) {
                let (pan_l, pan_r) = stereo_balance_gains(scatter.next_value());
                let s = mono * POLY_HEADROOM_GAIN;
                out_slice[f * STEREO_CHANNELS] += s * pan_l;
                out_slice[f * STEREO_CHANNELS + 1] += s * pan_r;
            }
        }
    } else {
        let out_slice = &mut out_raw[frame_start..frame_start + count_frames];
        for (slot, &mono) in out_slice.iter_mut().zip(samples.iter()) {
            *slot += mono * POLY_HEADROOM_GAIN;
        }
    }
}

#[inline(always)]
#[must_use]
fn transpose_8x8(rows: [f32x8; SIMD_LANES]) -> [f32x8; SIMD_LANES] {
    use wide::f32x4;
    let parts: [[f32x4; 2]; SIMD_LANES] = rows.map(bytemuck::cast);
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
fn pack_time_steps(subs: &[LockstepVoiceSubblock; SIMD_LANES]) -> [f32x8; SUBBLOCK_FRAMES] {
    transpose_8x8(core::array::from_fn(|lane| {
        f32x8::from_array(subs[lane].raw_osc)
    }))
}

#[inline]
fn filter_8x8_diode(
    bank: &mut LockstepFilterBank,
    subs: &[LockstepVoiceSubblock; SIMD_LANES],
    simd_coeffs: &DiodeLadderSimd8Coeffs,
    oversample_2x: bool,
) -> ([f32x8; SUBBLOCK_FRAMES], [f32x8; SUBBLOCK_FRAMES]) {
    const HEADROOM_VEC: f32x8 = f32x8::from_array([DIODE_VOICE_HEADROOM; SIMD_LANES]);
    let in_steps = pack_time_steps(subs);
    bank.prev_in = in_steps[SUBBLOCK_FRAMES - 1];
    if oversample_2x {
        let mut y0_steps = [f32x8::ZERO; SUBBLOCK_FRAMES];
        let mut y1_steps = [f32x8::ZERO; SUBBLOCK_FRAMES];
        for t in 0..SUBBLOCK_FRAMES {
            let (x_even, x_odd) = step_hiir_up_simd8(in_steps[t], &mut bank.up_a0, &mut bank.up_a1);
            y0_steps[t] = bank
                .diode_simd
                .process_sample(x_even * HEADROOM_VEC, simd_coeffs);
            y1_steps[t] = bank
                .diode_simd
                .process_sample(x_odd * HEADROOM_VEC, simd_coeffs);
        }
        (y0_steps, y1_steps)
    } else {
        let y = core::array::from_fn(|t| {
            bank.diode_simd
                .process_sample(in_steps[t] * HEADROOM_VEC, simd_coeffs)
        });
        (y, y)
    }
}

#[inline]
fn filter_8x8_korg35(
    bank: &mut LockstepFilterBank,
    subs: &[LockstepVoiceSubblock; SIMD_LANES],
    simd_coeffs: &Korg35Simd8Coeffs,
    mode: Korg35Mode,
    oversample_2x: bool,
) -> ([f32x8; SUBBLOCK_FRAMES], [f32x8; SUBBLOCK_FRAMES]) {
    const HEADROOM_VEC: f32x8 = f32x8::from_array([KORG35_VOICE_HEADROOM; SIMD_LANES]);
    let in_steps = pack_time_steps(subs);
    bank.prev_in = in_steps[SUBBLOCK_FRAMES - 1];
    if oversample_2x {
        let mut y0_steps = [f32x8::ZERO; SUBBLOCK_FRAMES];
        let mut y1_steps = [f32x8::ZERO; SUBBLOCK_FRAMES];
        for t in 0..SUBBLOCK_FRAMES {
            let (x_even, x_odd) = step_hiir_up_simd8(in_steps[t], &mut bank.up_a0, &mut bank.up_a1);
            y0_steps[t] = bank
                .korg_simd
                .process_sample(x_even * HEADROOM_VEC, simd_coeffs, mode);
            y1_steps[t] = bank
                .korg_simd
                .process_sample(x_odd * HEADROOM_VEC, simd_coeffs, mode);
        }
        (y0_steps, y1_steps)
    } else {
        let y = core::array::from_fn(|t| {
            bank.korg_simd
                .process_sample(in_steps[t] * HEADROOM_VEC, simd_coeffs, mode)
        });
        (y, y)
    }
}

#[inline(always)]
fn step_svf_lp_simd8(
    ic1eq: &mut f32x8,
    ic2eq: &mut f32x8,
    v0: f32x8,
    (a1, a2, a3): (f32x8, f32x8, f32x8),
) -> f32x8 {
    const TWO_VEC: f32x8 = f32x8::from_array([2.0; SIMD_LANES]);
    const MIN_ST: f32x8 = f32x8::from_array([-MAX_VOICE_FILTER_STATE_F32; SIMD_LANES]);
    const MAX_ST: f32x8 = f32x8::from_array([MAX_VOICE_FILTER_STATE_F32; SIMD_LANES]);
    let v3 = v0 - *ic2eq;
    let v1 = a1.mul_add(*ic1eq, a2 * v3);
    let v2 = *ic2eq + a2.mul_add(*ic1eq, a3 * v3);
    *ic1eq = TWO_VEC.mul_add(v1, -*ic1eq).max(MIN_ST).min(MAX_ST);
    *ic2eq = TWO_VEC.mul_add(v2, -*ic2eq).max(MIN_ST).min(MAX_ST);
    v2
}

#[inline]
fn filter_8x8_svf_lp(
    bank: &mut LockstepFilterBank,
    subs: &[LockstepVoiceSubblock; SIMD_LANES],
    coeffs: (f32x8, f32x8, f32x8),
    oversample_2x: bool,
) -> ([f32x8; SUBBLOCK_FRAMES], [f32x8; SUBBLOCK_FRAMES]) {
    let in_steps = pack_time_steps(subs);
    bank.prev_in = in_steps[SUBBLOCK_FRAMES - 1];
    if oversample_2x {
        let mut y0_steps = [f32x8::ZERO; SUBBLOCK_FRAMES];
        let mut y1_steps = [f32x8::ZERO; SUBBLOCK_FRAMES];
        for t in 0..SUBBLOCK_FRAMES {
            let (x_even, x_odd) = step_hiir_up_simd8(in_steps[t], &mut bank.up_a0, &mut bank.up_a1);
            y0_steps[t] = step_svf_lp_simd8(&mut bank.svf_ic1, &mut bank.svf_ic2, x_even, coeffs);
            y1_steps[t] = step_svf_lp_simd8(&mut bank.svf_ic1, &mut bank.svf_ic2, x_odd, coeffs);
        }
        (y0_steps, y1_steps)
    } else {
        let y = core::array::from_fn(|t| {
            step_svf_lp_simd8(&mut bank.svf_ic1, &mut bank.svf_ic2, in_steps[t], coeffs)
        });
        (y, y)
    }
}

impl LockstepFilterBank {
    fn load(
        voices: &mut [Option<PolyVoice>],
        active_slots: &[usize],
        filter_type: PolySynthFilterType,
        oversample_2x: bool,
    ) -> Self {
        let mut diode_kernels = [DiodeLadderKernel::new(); SIMD_LANES];
        let mut korg_kernels = [Korg35Kernel::new(); SIMD_LANES];
        let mut ic1 = [0.0_f32; SIMD_LANES];
        let mut ic2 = [0.0_f32; SIMD_LANES];
        let mut prev_in = [0.0_f32; SIMD_LANES];
        let mut up_a0_arr = [[0.0_f32; SIMD_LANES]; HIIR_ALLPASS_SECTIONS];
        let mut up_a1_arr = [[0.0_f32; SIMD_LANES]; HIIR_ALLPASS_SECTIONS];
        let mut dn_a0_arr = [[0.0_f32; SIMD_LANES]; HIIR_ALLPASS_SECTIONS];
        let mut dn_a1_arr = [[0.0_f32; SIMD_LANES]; HIIR_ALLPASS_SECTIONS];
        for (lane, &slot) in active_slots.iter().enumerate() {
            if let Some(PolyVoice::Oscillator(v)) = &mut voices[slot] {
                v.svf_state.sync_topology(filter_type);
                prev_in[lane] = v.prev_filter_input;
                match filter_type {
                    PolySynthFilterType::Diode => {
                        diode_kernels[lane] = v.svf_state.diode_kernel;
                    }
                    PolySynthFilterType::SvfLp => {
                        ic1[lane] = v.svf_state.ic1eq;
                        ic2[lane] = v.svf_state.ic2eq;
                    }
                    _ => {
                        korg_kernels[lane] = v.svf_state.korg35_kernel;
                    }
                }
                if oversample_2x {
                    let (ua0, ua1) = v.oversampler_l.up.states();
                    let (da0, da1) = v.oversampler_l.down.states();
                    for sec in 0..HIIR_ALLPASS_SECTIONS {
                        up_a0_arr[sec][lane] = ua0[sec];
                        up_a1_arr[sec][lane] = ua1[sec];
                        dn_a0_arr[sec][lane] = da0[sec];
                        dn_a1_arr[sec][lane] = da1[sec];
                    }
                }
            }
        }
        let diode_simd = if filter_type == PolySynthFilterType::Diode {
            DiodeLadderSimd8::from_kernels(&diode_kernels)
        } else {
            DiodeLadderSimd8::new()
        };
        let korg_simd = if matches!(
            filter_type,
            PolySynthFilterType::Korg35 | PolySynthFilterType::Korg35Hp
        ) {
            Korg35Simd8::from_kernels(&korg_kernels)
        } else {
            Korg35Simd8::new()
        };
        Self {
            diode_simd,
            korg_simd,
            diode_kernels,
            korg_kernels,
            svf_ic1: f32x8::from_array(ic1),
            svf_ic2: f32x8::from_array(ic2),
            up_a0: if oversample_2x {
                up_a0_arr.map(f32x8::from_array)
            } else {
                [f32x8::ZERO; HIIR_ALLPASS_SECTIONS]
            },
            up_a1: if oversample_2x {
                up_a1_arr.map(f32x8::from_array)
            } else {
                [f32x8::ZERO; HIIR_ALLPASS_SECTIONS]
            },
            dn_a0: if oversample_2x {
                dn_a0_arr.map(f32x8::from_array)
            } else {
                [f32x8::ZERO; HIIR_ALLPASS_SECTIONS]
            },
            dn_a1: if oversample_2x {
                dn_a1_arr.map(f32x8::from_array)
            } else {
                [f32x8::ZERO; HIIR_ALLPASS_SECTIONS]
            },
            prev_in: f32x8::from_array(prev_in),
        }
    }

    fn store(
        &mut self,
        voices: &mut [Option<PolyVoice>],
        active_slots: &[usize],
        filter_type: PolySynthFilterType,
        oversample_2x: bool,
    ) {
        match filter_type {
            PolySynthFilterType::Diode => self.diode_simd.store_to_kernels(&mut self.diode_kernels),
            PolySynthFilterType::SvfLp => {}
            _ => self.korg_simd.store_to_kernels(&mut self.korg_kernels),
        }
        let ic1 = self.svf_ic1.to_array();
        let ic2 = self.svf_ic2.to_array();
        let prev_arr = self.prev_in.to_array();
        let (up_a0_arr, up_a1_arr, dn_a0_arr, dn_a1_arr) = if oversample_2x {
            (
                self.up_a0.map(f32x8::to_array),
                self.up_a1.map(f32x8::to_array),
                self.dn_a0.map(f32x8::to_array),
                self.dn_a1.map(f32x8::to_array),
            )
        } else {
            (
                [[0.0_f32; SIMD_LANES]; HIIR_ALLPASS_SECTIONS],
                [[0.0_f32; SIMD_LANES]; HIIR_ALLPASS_SECTIONS],
                [[0.0_f32; SIMD_LANES]; HIIR_ALLPASS_SECTIONS],
                [[0.0_f32; SIMD_LANES]; HIIR_ALLPASS_SECTIONS],
            )
        };
        let gate_state = if oversample_2x {
            OversampleGateState::Rate2x
        } else {
            OversampleGateState::Rate1x
        };
        for (lane, &slot) in active_slots.iter().enumerate() {
            if let Some(PolyVoice::Oscillator(v)) = &mut voices[slot] {
                v.prev_filter_input = prev_arr[lane];
                v.oversample_gate_state = gate_state;
                if oversample_2x {
                    v.oversampler_l.up = PolyphaseIirUpsampler::from_states(
                        core::array::from_fn(|sec| up_a0_arr[sec][lane]),
                        core::array::from_fn(|sec| up_a1_arr[sec][lane]),
                    );
                    v.oversampler_l.down = PolyphaseIirDownsampler::from_states(
                        core::array::from_fn(|sec| dn_a0_arr[sec][lane]),
                        core::array::from_fn(|sec| dn_a1_arr[sec][lane]),
                    );
                    v.oversampler_l.flush_denormals();
                }
                match filter_type {
                    PolySynthFilterType::Diode => {
                        v.svf_state.diode_kernel = self.diode_kernels[lane];
                    }
                    PolySynthFilterType::SvfLp => {
                        v.svf_state.ic1eq = ic1[lane];
                        v.svf_state.ic2eq = ic2[lane];
                    }
                    _ => {
                        v.svf_state.korg35_kernel = self.korg_kernels[lane];
                    }
                }
            }
        }
    }
}

type ParamKey8 = [(u32, u32, u32); SIMD_LANES];

impl PolySynthNode {
    pub(super) fn try_render_lockstep_filter_voices<'a>(
        voices: &mut [Option<PolyVoice>],
        voice_scatter: &mut [GraphParameterSmoother],
        filter_type: PolySynthFilterType,
        out_raw: &mut [f32],
        spec: SliceRenderSpec<'a>,
        context: &'a ProcessContext<'a>,
    ) -> ([bool; MAX_VOICE_SLOTS], bool) {
        let mut handled = [false; MAX_VOICE_SLOTS];
        if spec.sub_len < SUBBLOCK_FRAMES
            || !matches!(
                filter_type,
                PolySynthFilterType::Diode
                    | PolySynthFilterType::Korg35
                    | PolySynthFilterType::Korg35Hp
                    | PolySynthFilterType::SvfLp
            )
        {
            return (handled, false);
        }

        let mut slots_1x = [0_usize; MAX_VOICE_SLOTS];
        let mut count_1x = 0_usize;
        let mut slots_2x = [0_usize; MAX_VOICE_SLOTS];
        let mut count_2x = 0_usize;
        let bound = voices.len().min(MAX_VOICE_SLOTS);
        for (slot, maybe_v) in voices.iter().enumerate().take(bound) {
            if let Some(PolyVoice::Oscillator(osc_v)) = maybe_v
                && osc_v.filter_type == filter_type
                && osc_v.is_simd_lockstep_eligible(spec.sub_abs_sample)
            {
                if osc_v.wants_lockstep_oversample_2x() {
                    slots_2x[count_2x] = slot;
                    count_2x += 1;
                } else {
                    slots_1x[count_1x] = slot;
                    count_1x += 1;
                }
            }
        }
        if count_1x < 2 && count_2x < 2 {
            return (handled, false);
        }

        let mut any_rendered = false;
        for (bucket, oversample_2x) in [
            (&slots_1x[..count_1x], false),
            (&slots_2x[..count_2x], true),
        ] {
            for chunk in bucket.chunks(SIMD_LANES) {
                if chunk.len() < 2 {
                    continue;
                }
                if Self::render_lockstep_chunk_8(
                    voices,
                    voice_scatter,
                    chunk,
                    (filter_type, oversample_2x),
                    out_raw,
                    spec,
                    context,
                ) {
                    for &slot in chunk {
                        handled[slot] = true;
                    }
                    any_rendered = true;
                }
            }
        }
        (handled, any_rendered)
    }

    #[inline]
    fn step_lockstep_subblock_8(
        voices: &mut [Option<PolyVoice>],
        active_slots: &[usize],
        cutoff_slices: &[Option<&[f32]>],
        blk: usize,
        spec: SliceRenderSpec<'_>,
    ) -> [LockstepVoiceSubblock; SIMD_LANES] {
        let mut subs = [neutral_subblock(); SIMD_LANES];
        for (lane, &slot) in active_slots.iter().enumerate() {
            if let Some(PolyVoice::Oscillator(v)) = &mut voices[slot] {
                subs[lane] = v.step_unfiltered_lockstep_subblock_8(
                    blk,
                    spec.sub_abs_sample,
                    cutoff_slices[lane],
                    spec.cutoff_mod_opt,
                    spec.start,
                );
            }
        }
        subs
    }

    #[inline]
    fn eval_lockstep_filter_subblock(
        voices: &[Option<PolyVoice>],
        active_slots: &[usize],
        bank: &mut LockstepFilterBank,
        (filter_type, korg_mode, oversample_2x): (PolySynthFilterType, Korg35Mode, bool),
        subs: &[LockstepVoiceSubblock; SIMD_LANES],
        cached_diode: &mut Option<(ParamKey8, DiodeLadderSimd8Coeffs)>,
        cached_korg: &mut Option<(ParamKey8, Korg35Simd8Coeffs)>,
    ) -> ([f32x8; SUBBLOCK_FRAMES], [f32x8; SUBBLOCK_FRAMES]) {
        match filter_type {
            PolySynthFilterType::Diode => {
                let key: ParamKey8 = core::array::from_fn(|l| {
                    (
                        subs[l].fc_sub.to_bits(),
                        subs[l].k_param.to_bits(),
                        subs[l].in_drive.to_bits(),
                    )
                });
                let simd_c = match cached_diode {
                    Some((prev_key, packed)) if *prev_key == key => packed,
                    slot => {
                        let packed = DiodeLadderSimd8Coeffs::from_voice_params_simd8(
                            f32x8::from_array(subs.map(|s| s.fc_sub)),
                            f32x8::from_array(subs.map(|s| s.k_param)),
                            f32x8::from_array(subs.map(|s| s.in_drive)),
                            DEFAULT_BASS_COMP,
                            subs[0].eff_sr_inv,
                        );
                        &slot.insert((key, packed)).1
                    }
                };
                filter_8x8_diode(bank, subs, simd_c, oversample_2x)
            }
            PolySynthFilterType::SvfLp => {
                let (mut a1, mut a2, mut a3) = (
                    [0.0_f32; SIMD_LANES],
                    [0.0_f32; SIMD_LANES],
                    [0.0_f32; SIMD_LANES],
                );
                for (lane, &slot) in active_slots.iter().enumerate() {
                    if let Some(PolyVoice::Oscillator(v)) = &voices[slot] {
                        a1[lane] = v.svf_state.a1;
                        a2[lane] = v.svf_state.a2;
                        a3[lane] = v.svf_state.a3;
                    }
                }
                filter_8x8_svf_lp(
                    bank,
                    subs,
                    (
                        f32x8::from_array(a1),
                        f32x8::from_array(a2),
                        f32x8::from_array(a3),
                    ),
                    oversample_2x,
                )
            }
            _ => {
                let key: ParamKey8 = core::array::from_fn(|l| {
                    (
                        subs[l].fc_sub.to_bits(),
                        subs[l].k_param.to_bits(),
                        subs[l].in_drive.to_bits(),
                    )
                });
                let simd_c = match cached_korg {
                    Some((prev_key, packed)) if *prev_key == key => packed,
                    slot => {
                        let packed = Korg35Simd8Coeffs::from_voice_params_simd8(
                            f32x8::from_array(subs.map(|s| s.fc_sub)),
                            f32x8::from_array(subs.map(|s| s.k_param)),
                            f32x8::from_array(subs.map(|s| s.in_drive)),
                            subs[0].eff_sr_inv,
                        );
                        &slot.insert((key, packed)).1
                    }
                };
                filter_8x8_korg35(bank, subs, simd_c, korg_mode, oversample_2x)
            }
        }
    }

    fn render_lockstep_chunk_8<'a>(
        voices: &mut [Option<PolyVoice>],
        voice_scatter: &mut [GraphParameterSmoother],
        chunk: &[usize],
        (filter_type, oversample_2x): (PolySynthFilterType, bool),
        out_raw: &mut [f32],
        spec: SliceRenderSpec<'a>,
        context: &'a ProcessContext<'a>,
    ) -> bool {
        let mut active_slots = [0_usize; SIMD_LANES];
        let mut cutoff_slices: [Option<&'a [f32]>; SIMD_LANES] = [None; SIMD_LANES];
        let mut count = 0_usize;
        for &slot in chunk.iter().take(SIMD_LANES) {
            if let Some(PolyVoice::Oscillator(v)) = &mut voices[slot] {
                let (active, c_slice) = v.prepare_for_block(context);
                if active {
                    active_slots[count] = slot;
                    cutoff_slices[count] = c_slice;
                    count += 1;
                }
            }
        }
        if count < 2 {
            return false;
        }

        let mut bank =
            LockstepFilterBank::load(voices, &active_slots[..count], filter_type, oversample_2x);
        let korg_mode = if filter_type == PolySynthFilterType::Korg35Hp {
            Korg35Mode::HighPass12
        } else {
            Korg35Mode::LowPass12
        };
        let simd_len = spec.sub_len & !(SUBBLOCK_FRAMES - 1);
        let mut cached_diode = None;
        let mut cached_korg = None;

        for blk in (0..simd_len).step_by(SUBBLOCK_FRAMES) {
            let subs = Self::step_lockstep_subblock_8(
                voices,
                &active_slots[..count],
                &cutoff_slices[..count],
                blk,
                spec,
            );
            let (by_time_0, by_time_1) = Self::eval_lockstep_filter_subblock(
                voices,
                &active_slots[..count],
                &mut bank,
                (filter_type, korg_mode, oversample_2x),
                &subs,
                &mut cached_diode,
                &mut cached_korg,
            );
            Self::scatter_filtered_subblock_8(
                voices,
                voice_scatter,
                &mut bank,
                (&active_slots[..count], &subs),
                (&by_time_0, &by_time_1, oversample_2x),
                out_raw,
                (spec.start + blk, spec.channels),
            );
        }

        bank.store(voices, &active_slots[..count], filter_type, oversample_2x);
        Self::render_lockstep_tail(
            voices,
            voice_scatter,
            (&active_slots[..count], &cutoff_slices[..count]),
            out_raw,
            spec,
        );
        true
    }

    #[inline]
    fn scatter_filtered_subblock_8(
        voices: &mut [Option<PolyVoice>],
        voice_scatter: &mut [GraphParameterSmoother],
        bank: &mut LockstepFilterBank,
        (active_slots, subs): (&[usize], &[LockstepVoiceSubblock; SIMD_LANES]),
        (by_time_0, by_time_1, os_2x): (&[f32x8; SUBBLOCK_FRAMES], &[f32x8; SUBBLOCK_FRAMES], bool),
        out_raw: &mut [f32],
        (frame_start, channels): (usize, usize),
    ) {
        let norm_vec = f32x8::from_array(core::array::from_fn(|l| subs[l].filter_out_norm));
        let sat_in_vec = f32x8::from_array(core::array::from_fn(|l| subs[l].sat_in_scale));
        let scale_in_vec = norm_vec * sat_in_vec;
        let sat_out_vec = f32x8::from_array(core::array::from_fn(|l| subs[l].sat_out_scale));
        let raw_last_arr = (by_time_1[SUBBLOCK_FRAMES - 1] * norm_vec).to_array();
        let out_by_time: [f32x8; SUBBLOCK_FRAMES] = if os_2x {
            let mut dec = [f32x8::ZERO; SUBBLOCK_FRAMES];
            for t in 0..SUBBLOCK_FRAMES {
                let s0 = crate::dsp::soft_clip_vec(by_time_0[t] * scale_in_vec) * sat_out_vec;
                let s1 = crate::dsp::soft_clip_vec(by_time_1[t] * scale_in_vec) * sat_out_vec;
                dec[t] = step_hiir_down_simd8(s0, s1, &mut bank.dn_a0, &mut bank.dn_a1);
            }
            dec
        } else {
            core::array::from_fn(|t| {
                crate::dsp::soft_clip_vec(by_time_1[t] * scale_in_vec) * sat_out_vec
            })
        };
        let by_lane = transpose_8x8(out_by_time);
        if channels == STEREO_CHANNELS
            && active_slots
                .iter()
                .all(|&slot| voice_scatter[slot].is_settled())
        {
            let mut sum_l = f32x8::ZERO;
            let mut sum_r = f32x8::ZERO;
            for (lane, &slot) in active_slots.iter().enumerate() {
                let sat_8 = by_lane[lane];
                if let Some(PolyVoice::Oscillator(v)) = &mut voices[slot] {
                    v.svf_state.last_output = raw_last_arr[lane];
                    v.prev_filter_output = sat_8.as_array()[SUBBLOCK_FRAMES - 1];
                }
                let final_8 = sat_8 * f32x8::from_array(subs[lane].post_amp_gain);
                let (pan_l, pan_r) = stereo_balance_gains(voice_scatter[slot].current_value);
                sum_l = final_8.mul_add(f32x8::splat(pan_l * POLY_HEADROOM_GAIN), sum_l);
                sum_r = final_8.mul_add(f32x8::splat(pan_r * POLY_HEADROOM_GAIN), sum_r);
            }
            let l_arr = sum_l.to_array();
            let r_arr = sum_r.to_array();
            let out_slice = &mut out_raw
                [frame_start * STEREO_CHANNELS..(frame_start + SUBBLOCK_FRAMES) * STEREO_CHANNELS];
            for f in 0..SUBBLOCK_FRAMES {
                out_slice[f * STEREO_CHANNELS] += l_arr[f];
                out_slice[f * STEREO_CHANNELS + 1] += r_arr[f];
            }
            return;
        }
        for (lane, &slot) in active_slots.iter().enumerate() {
            let sat_8 = by_lane[lane];
            if let Some(PolyVoice::Oscillator(v)) = &mut voices[slot] {
                v.svf_state.last_output = raw_last_arr[lane];
                v.prev_filter_output = sat_8.as_array()[SUBBLOCK_FRAMES - 1];
            }
            let final_8 = (sat_8 * f32x8::from_array(subs[lane].post_amp_gain)).to_array();
            accumulate_mono_8_to_out(
                out_raw,
                frame_start,
                SUBBLOCK_FRAMES,
                channels,
                &final_8,
                &mut voice_scatter[slot],
            );
        }
    }

    fn render_lockstep_tail<'a>(
        voices: &mut [Option<PolyVoice>],
        voice_scatter: &mut [GraphParameterSmoother],
        (active_slots, cutoff_slices): (&[usize], &[Option<&'a [f32]>]),
        out_raw: &mut [f32],
        spec: SliceRenderSpec<'a>,
    ) {
        let simd_len = spec.sub_len & !(SUBBLOCK_FRAMES - 1);
        let tail_frames = spec.sub_len - simd_len;
        if tail_frames == 0 {
            return;
        }
        for (lane, &slot) in active_slots.iter().enumerate() {
            if let Some(PolyVoice::Oscillator(v)) = &mut voices[slot] {
                let mut tail_buf = [0.0_f32; SUBBLOCK_FRAMES];
                for t in 0..tail_frames {
                    v.process_scalar_sample_with_mod(
                        &mut tail_buf,
                        t,
                        spec.sub_abs_sample + (simd_len as i64),
                        cutoff_slices[lane],
                        spec.cutoff_mod_opt,
                        spec.start + simd_len,
                    );
                }
                accumulate_mono_8_to_out(
                    out_raw,
                    spec.start + simd_len,
                    tail_frames,
                    spec.channels,
                    &tail_buf,
                    &mut voice_scatter[slot],
                );
            }
        }
    }
}
