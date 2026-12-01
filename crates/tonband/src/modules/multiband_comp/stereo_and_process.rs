use super::{DynamicsMode, MultibandCompNode};
use crate::{
    buffer_pool::AudioBufferPool,
    dsp::crossover::{Lr4Allpass, Lr4Crossover},
    graph::{DataBatch, DataValue, ProcessContext},
};

#[inline(always)]
fn step_svf_core_pair(
    xl: f32,
    xr: f32,
    a1: f32,
    a2: f32,
    a3: f32,
    st: &mut [f32; 4],
) -> (f32, f32, f32, f32) {
    let v3_l = xl - st[1];
    let v3_r = xr - st[3];
    let v1_l = a1 * st[0] + a2 * v3_l;
    let v1_r = a1 * st[2] + a2 * v3_r;
    let v2_l = st[1] + a2 * st[0] + a3 * v3_l;
    let v2_r = st[3] + a2 * st[2] + a3 * v3_r;
    st[0] = 2.0 * v1_l - st[0];
    st[1] = 2.0 * v2_l - st[1];
    st[2] = 2.0 * v1_r - st[2];
    st[3] = 2.0 * v2_r - st[3];
    (v1_l, v1_r, v2_l, v2_r)
}

#[inline(always)]
fn step_svf_ap_pair(
    xl: f32,
    xr: f32,
    coeffs: (f32, f32, f32, f32),
    st: &mut [f32; 4],
) -> (f32, f32) {
    let (a1, a2, a3, two_k) = coeffs;
    let (v1_l, v1_r, _, _) = step_svf_core_pair(xl, xr, a1, a2, a3, st);
    (xl - two_k * v1_l, xr - two_k * v1_r)
}

#[inline(always)]
fn step_lr4_stereo(
    xl: f32,
    xr: f32,
    coeffs: (f32, f32, f32, f32),
    s_shared: &mut [f32; 4],
    s_lp2: &mut [f32; 4],
    s_hp2: &mut [f32; 4],
) -> (f32, f32, f32, f32) {
    let (a1, a2, a3, k) = coeffs;
    let (v1_l, v1_r, l1_l, l1_r) = step_svf_core_pair(xl, xr, a1, a2, a3, s_shared);
    let (h1_l, h1_r) = (xl - k * v1_l - l1_l, xr - k * v1_r - l1_r);
    let (_, _, low_l, low_r) = step_svf_core_pair(l1_l, l1_r, a1, a2, a3, s_lp2);
    let (hv1_l, hv1_r, hv2_l, hv2_r) = step_svf_core_pair(h1_l, h1_r, a1, a2, a3, s_hp2);
    (
        low_l,
        low_r,
        h1_l - k * hv1_l - hv2_l,
        h1_r - k * hv1_r - hv2_r,
    )
}

#[inline]
const fn pack_svf_stereo(
    l: &crate::dsp::filter::LiteSvf,
    r: &crate::dsp::filter::LiteSvf,
) -> [f32; 4] {
    [
        if l.ic1eq.is_finite() { l.ic1eq } else { 0.0 },
        if l.ic2eq.is_finite() { l.ic2eq } else { 0.0 },
        if r.ic1eq.is_finite() { r.ic1eq } else { 0.0 },
        if r.ic2eq.is_finite() { r.ic2eq } else { 0.0 },
    ]
}

#[inline]
const fn unpack_svf_stereo(
    st: [f32; 4],
    l: &mut crate::dsp::filter::LiteSvf,
    r: &mut crate::dsp::filter::LiteSvf,
) {
    l.ic1eq = crate::dsp::zdf_ladder::flush_denormal(st[0]).clamp(-64.0, 64.0);
    l.ic2eq = crate::dsp::zdf_ladder::flush_denormal(st[1]).clamp(-64.0, 64.0);
    r.ic1eq = crate::dsp::zdf_ladder::flush_denormal(st[2]).clamp(-64.0, 64.0);
    r.ic2eq = crate::dsp::zdf_ladder::flush_denormal(st[3]).clamp(-64.0, 64.0);
}

#[inline]
const fn pack_lr4_stage(l: &Lr4Crossover, r: &Lr4Crossover) -> [[f32; 4]; 3] {
    [
        pack_svf_stereo(&l.lp1, &r.lp1),
        pack_svf_stereo(&l.lp2, &r.lp2),
        pack_svf_stereo(&l.hp2, &r.hp2),
    ]
}

#[inline]
const fn unpack_lr4_stage(st: [[f32; 4]; 3], l: &mut Lr4Crossover, r: &mut Lr4Crossover) {
    unpack_svf_stereo(st[0], &mut l.lp1, &mut r.lp1);
    unpack_svf_stereo(st[0], &mut l.hp1, &mut r.hp1);
    unpack_svf_stereo(st[1], &mut l.lp2, &mut r.lp2);
    unpack_svf_stereo(st[2], &mut l.hp2, &mut r.hp2);
}

#[inline]
const fn lr4_coeffs(x: &Lr4Crossover) -> (f32, f32, f32, f32) {
    (x.lp1.a1, x.lp1.a2, x.lp1.a3, x.hp1.k)
}

#[inline]
const fn ap_coeffs(a: &Lr4Allpass) -> (f32, f32, f32, f32) {
    (a.ap.a1, a.ap.a2, a.ap.a3, 2.0 * a.ap.k)
}

#[inline]
fn step_3way_split_stereo(
    sl: f32,
    sr: f32,
    coeffs: [(f32, f32, f32, f32); 3],
    stages: &mut [[[f32; 4]; 3]; 3],
) -> ([f32; 4], [f32; 4]) {
    let [mut s0, mut s1, mut s2] = stages[0];
    let (b0_l, b0_r, rem1_l, rem1_r) =
        step_lr4_stereo(sl, sr, coeffs[0], &mut s0, &mut s1, &mut s2);
    stages[0] = [s0, s1, s2];

    let [mut m0, mut m1, mut m2] = stages[1];
    let (b1_l, b1_r, rem2_l, rem2_r) =
        step_lr4_stereo(rem1_l, rem1_r, coeffs[1], &mut m0, &mut m1, &mut m2);
    stages[1] = [m0, m1, m2];

    let [mut h0, mut h1, mut h2] = stages[2];
    let (b2_l, b2_r, b3_l, b3_r) =
        step_lr4_stereo(rem2_l, rem2_r, coeffs[2], &mut h0, &mut h1, &mut h2);
    stages[2] = [h0, h1, h2];
    ([b0_l, b1_l, b2_l, b3_l], [b0_r, b1_r, b2_r, b3_r])
}

impl MultibandCompNode {
    fn process_stereo_fast(
        &mut self,
        in_raw: &[f32],
        sc_raw_opt: Option<&[f32]>,
        out_raw: &mut [f32],
        frames: usize,
        ballistics: (&[f32; 4], &[f32; 4]),
    ) {
        let (attack_coefs, release_coefs) = ballistics;
        let mut bypass_below_lin = [-1.0_f32; 4];
        let mut makeup_lin = [1.0_f32; 4];
        for i in 0..4 {
            let b = &self.bands[i];
            makeup_lin[i] = if b.makeup_db.abs() < 1e-6 {
                1.0
            } else {
                crate::fast_math::db_to_linear(b.makeup_db)
            };
            if matches!(
                b.transfer.mode,
                DynamicsMode::Compressor | DynamicsMode::DeEsser
            ) {
                bypass_below_lin[i] = crate::fast_math::db_to_linear(
                    b.transfer.threshold_db - 0.5 * b.transfer.knee_db,
                );
            }
        }

        let ([xl, xr, ..], [scl, scr, ..]) =
            (&mut self.crossovers[..], &mut self.crossovers_sc[..])
        else {
            return;
        };
        let split_coeffs = [
            lr4_coeffs(&xl.stage_low_mid),
            lr4_coeffs(&xl.stage_mid_high),
            lr4_coeffs(&xl.stage_high),
        ];
        let (c_ap_m, c_ap_h) = (ap_coeffs(&xl.b0_ap_mid), ap_coeffs(&xl.b0_ap_high));

        let mut st_main = [
            pack_lr4_stage(&xl.stage_low_mid, &xr.stage_low_mid),
            pack_lr4_stage(&xl.stage_mid_high, &xr.stage_mid_high),
            pack_lr4_stage(&xl.stage_high, &xr.stage_high),
        ];
        let mut st_sc = [
            pack_lr4_stage(&scl.stage_low_mid, &scr.stage_low_mid),
            pack_lr4_stage(&scl.stage_mid_high, &scr.stage_mid_high),
            pack_lr4_stage(&scl.stage_high, &scr.stage_high),
        ];
        let mut st_b0_ap_m = pack_svf_stereo(&xl.b0_ap_mid.ap, &xr.b0_ap_mid.ap);
        let mut st_b0_ap_h = pack_svf_stereo(&xl.b0_ap_high.ap, &xr.b0_ap_high.ap);
        let mut st_b1_ap_h = pack_svf_stereo(&xl.b1_ap_high.ap, &xr.b1_ap_high.ap);

        let atk_vec = wide::f32x4::from(*attack_coefs);
        let rel_vec = wide::f32x4::from(*release_coefs);
        let one_vec = wide::f32x4::ONE;
        let mut env_vec = wide::f32x4::from([
            self.bands[0].envelope,
            self.bands[1].envelope,
            self.bands[2].envelope,
            self.bands[3].envelope,
        ]);
        let mut cur_gains = [
            self.bands[0].eval_gain_from_envelope(bypass_below_lin[0], makeup_lin[0]),
            self.bands[1].eval_gain_from_envelope(bypass_below_lin[1], makeup_lin[1]),
            self.bands[2].eval_gain_from_envelope(bypass_below_lin[2], makeup_lin[2]),
            self.bands[3].eval_gain_from_envelope(bypass_below_lin[3], makeup_lin[3]),
        ];

        let mut f = 0;
        while f < frames {
            let chunk = (frames - f).min(4);
            let mut split_l = [[0.0_f32; 4]; 4];
            let mut split_r = [[0.0_f32; 4]; 4];

            for j in 0..chunk {
                let idx = (f + j) * 2;
                let sl = if in_raw[idx].is_finite() {
                    in_raw[idx]
                } else {
                    0.0
                };
                let sr = if in_raw[idx + 1].is_finite() {
                    in_raw[idx + 1]
                } else {
                    0.0
                };
                let (mut ml, mut mr) = step_3way_split_stereo(sl, sr, split_coeffs, &mut st_main);
                let (low_m_l, low_m_r) = step_svf_ap_pair(ml[0], mr[0], c_ap_m, &mut st_b0_ap_m);
                (ml[0], mr[0]) = step_svf_ap_pair(low_m_l, low_m_r, c_ap_h, &mut st_b0_ap_h);
                (ml[1], mr[1]) = step_svf_ap_pair(ml[1], mr[1], c_ap_h, &mut st_b1_ap_h);
                split_l[j] = ml;
                split_r[j] = mr;

                let (dl, dr) = if let Some(sc_raw) = sc_raw_opt {
                    let scl_in = if sc_raw[idx].is_finite() {
                        sc_raw[idx]
                    } else {
                        0.0
                    };
                    let scr_in = if sc_raw[idx + 1].is_finite() {
                        sc_raw[idx + 1]
                    } else {
                        0.0
                    };
                    step_3way_split_stereo(scl_in, scr_in, split_coeffs, &mut st_sc)
                } else {
                    (ml, mr)
                };
                let peaks_vec = wide::f32x4::from(dl).abs().max(wide::f32x4::from(dr).abs());
                let coef = peaks_vec.simd_gt(env_vec).select(atk_vec, rel_vec);
                env_vec = coef * env_vec + (one_vec - coef) * peaks_vec;
            }

            let env_arr: [f32; 4] = env_vec.into();
            let mut end_gains = [1.0_f32; 4];
            for i in 0..4 {
                self.bands[i].envelope = env_arr[i];
                end_gains[i] =
                    self.bands[i].eval_gain_from_envelope(bypass_below_lin[i], makeup_lin[i]);
            }

            let inv_chunk = 1.0 / (chunk as f32);
            let step_g = [
                (end_gains[0] - cur_gains[0]) * inv_chunk,
                (end_gains[1] - cur_gains[1]) * inv_chunk,
                (end_gains[2] - cur_gains[2]) * inv_chunk,
                (end_gains[3] - cur_gains[3]) * inv_chunk,
            ];
            let mut g = cur_gains;
            for j in 0..chunk {
                for k in 0..4 {
                    g[k] += step_g[k];
                }
                let idx = (f + j) * 2;
                let (bl, br) = (split_l[j], split_r[j]);
                out_raw[idx] = bl[0] * g[0] + bl[1] * g[1] + bl[2] * g[2] + bl[3] * g[3];
                out_raw[idx + 1] = br[0] * g[0] + br[1] * g[1] + br[2] * g[2] + br[3] * g[3];
            }
            cur_gains = end_gains;
            f += chunk;
        }

        unpack_lr4_stage(st_main[0], &mut xl.stage_low_mid, &mut xr.stage_low_mid);
        unpack_lr4_stage(st_main[1], &mut xl.stage_mid_high, &mut xr.stage_mid_high);
        unpack_lr4_stage(st_main[2], &mut xl.stage_high, &mut xr.stage_high);
        unpack_svf_stereo(st_b0_ap_m, &mut xl.b0_ap_mid.ap, &mut xr.b0_ap_mid.ap);
        unpack_svf_stereo(st_b0_ap_h, &mut xl.b0_ap_high.ap, &mut xr.b0_ap_high.ap);
        unpack_svf_stereo(st_b1_ap_h, &mut xl.b1_ap_high.ap, &mut xr.b1_ap_high.ap);
        if sc_raw_opt.is_some() {
            unpack_lr4_stage(st_sc[0], &mut scl.stage_low_mid, &mut scr.stage_low_mid);
            unpack_lr4_stage(st_sc[1], &mut scl.stage_mid_high, &mut scr.stage_mid_high);
            unpack_lr4_stage(st_sc[2], &mut scl.stage_high, &mut scr.stage_high);
        }
    }

    pub fn process_buffer_impl(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        for offset in 0..27_usize {
            let Some(v) = inputs.get(2 + offset).and_then(DataValue::as_control) else {
                continue;
            };
            if !v.is_finite() {
                continue;
            }
            match offset {
                0 => self.crossover_f1 = v,
                1 => self.crossover_f2 = v,
                2 => self.crossover_f3 = v,
                3..=22 => {
                    let b_idx = (offset - 3) / 5;
                    match (offset - 3) % 5 {
                        0 => self.bands[b_idx].transfer.threshold_db = v,
                        1 => self.bands[b_idx].transfer.ratio = v.max(1.0),
                        2 => self.bands[b_idx].attack_ms = v.max(0.1),
                        3 => self.bands[b_idx].release_ms = v.max(1.0),
                        _ => self.bands[b_idx].makeup_db = v,
                    }
                }
                23 => self.set_parameter_impl("mode", DataValue::Control(v)),
                24 => self.set_parameter_impl("threshold", DataValue::Control(v)),
                25 => self.set_parameter_impl("ratio", DataValue::Control(v)),
                _ => self.set_parameter_impl("makeup", DataValue::Control(v)),
            }
        }

        let mut audio_in = match inputs.take_audio(0, pool) {
            Some(a) => a,
            None => pool.get_audio_buffer_zeroed(frames, 2),
        };

        let sidechain_in = inputs.take_audio(1, pool);
        let channels = audio_in.channels();

        if channels == 0 || frames == 0 {
            if let Some(sc) = sidechain_in {
                pool.return_audio_buffer(sc);
            }
            inputs.return_to_pool(pool);
            let mut out_batch = pool.get_data_batch(1);
            out_batch.truncate(0);
            out_batch.push(DataValue::Audio(audio_in));
            return out_batch;
        }

        let sample_rate = ctx.sample_rate as f32;
        let has_sc_input = sidechain_in.is_some();
        let ch_limit = channels.min(8);
        self.ensure_crossovers(ch_limit, sample_rate, has_sc_input);

        // Hoist per-band attack and release smoothing coefficients outside the frame loop.
        let mut attack_coefs = [0.0f32; 4];
        let mut release_coefs = [0.0f32; 4];
        for i in 0..4 {
            attack_coefs[i] =
                crate::fast_math::fast_exp(-1.0 / (self.bands[i].attack_ms * 0.001 * sample_rate));
            release_coefs[i] =
                crate::fast_math::fast_exp(-1.0 / (self.bands[i].release_ms * 0.001 * sample_rate));
        }
        let use_sc = [has_sc_input, has_sc_input, has_sc_input, has_sc_input];
        let any_sc = has_sc_input;

        audio_in.bake_gain();
        let mut out_audio = pool.get_audio_buffer_zeroed(frames, channels);

        let in_raw = audio_in.as_raw();
        let out_raw = out_audio.as_raw_mut();

        if channels == 2
            && in_raw.len() >= frames * 2
            && out_raw.len() >= frames * 2
            && sidechain_in
                .as_ref()
                .is_none_or(|sc| sc.channels() == 2 && sc.as_raw().len() >= frames * 2)
        {
            let sc_slice = sidechain_in.as_ref().map(crate::graph::AudioBuffer::as_raw);
            self.process_stereo_fast(
                in_raw,
                sc_slice,
                out_raw,
                frames,
                (&attack_coefs, &release_coefs),
            );
            pool.return_audio_buffer(audio_in);
            if let Some(sc) = sidechain_in {
                pool.return_audio_buffer(sc);
            }
            inputs.return_to_pool(pool);
            let mut out_batch = pool.get_data_batch(1);
            out_batch.truncate(0);
            out_batch.push(DataValue::Audio(out_audio));
            return out_batch;
        }

        for f in 0..frames {
            let mut split_bands = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 8];
            let mut det_peak = [0.0f32; 4];

            for (ch, slot) in split_bands.iter_mut().enumerate().take(ch_limit) {
                let s_in = in_raw[f * channels + ch];
                let (l0, l1, l2, l3) = self.crossovers[ch].process(s_in);
                *slot = (l0, l1, l2, l3);

                let det_bands = if any_sc {
                    let s_sc = sidechain_in
                        .as_ref()
                        .map_or(0.0, |sc| sc.get(f, ch).unwrap_or(0.0));
                    let (sc0, sc1, sc2, sc3) = self.crossovers_sc[ch].process(s_sc);
                    [
                        if use_sc[0] { sc0 } else { l0 },
                        if use_sc[1] { sc1 } else { l1 },
                        if use_sc[2] { sc2 } else { l2 },
                        if use_sc[3] { sc3 } else { l3 },
                    ]
                } else {
                    [l0, l1, l2, l3]
                };
                for (pk, d) in det_peak.iter_mut().zip(det_bands) {
                    *pk = pk.max(d.abs());
                }
            }

            let mut g = [1.0_f32; 4];
            for i in 0..4 {
                g[i] = self.bands[i].compute_gain_with_coeffs(
                    det_peak[i],
                    attack_coefs[i],
                    release_coefs[i],
                );
            }
            for (ch, &(l0, l1, l2, l3)) in split_bands.iter().enumerate().take(ch_limit) {
                out_raw[f * channels + ch] = l0 * g[0] + l1 * g[1] + l2 * g[2] + l3 * g[3];
            }
        }

        pool.return_audio_buffer(audio_in);
        if let Some(sc) = sidechain_in {
            pool.return_audio_buffer(sc);
        }
        inputs.return_to_pool(pool);

        let mut out_batch = pool.get_data_batch(1);
        out_batch.truncate(0);
        out_batch.push(DataValue::Audio(out_audio));
        out_batch
    }
}
