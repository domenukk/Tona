//! Continuous phrase-level F0/modal-quality tracking, vowel-core detection, and `WORLD`
//! (`CheapTrick` + `D4C`) harmonic-plus-noise singing resynthesis.

use alloc::{vec, vec::Vec};

#[cfg(test)]
use super::formant::UNITY_FORMANT_SCALE;
use super::{
    MAX_VIBRATO_DEPTH_SEMITONES, PhraseNoteTarget,
    psola::polish_rendered_phrase,
    sanitize_vibrato_st,
    tau_warp::{VowelWarpInputs, build_vowel_core_tau_map},
    world_vocoder::{PhraseArticulation, WorldPhraseInputs, synthesize_world_phrase},
};

const MIN_WSOLA_SRC_LEN: usize = 16;
const MIN_PHRASE_SR_HZ: f32 = 8_000.0;
const DEFAULT_PHRASE_SR_HZ: f32 = 24_000.0;
const LF_ENV_WEIGHT: f32 = 0.85;
const VOICED_GATE_LP_HZ: f32 = 55.0;
const VOICED_GATE_NUM_SCALE: f32 = 2.2;
const VOICED_GATE_DENOM_EPS: f32 = 1.0e-5;
const VOICED_GATE_BIAS: f32 = 0.35;

const YIN_PREFILTER_LP_HZ: f32 = 340.0;
const MIN_GLOBAL_LP_ENV: f32 = 1.0e-4;
const YIN_CORR_WIN_SEC: f32 = 0.025;
const YIN_CORR_WIN_MIN: usize = 96;
const YIN_CORR_WIN_MAX: usize = 3_200;
const YIN_CORR_WIN_FLOOR: usize = 8;
const YIN_HOP_SEC: f32 = 0.005;
const YIN_HOP_MIN: usize = 24;
const YIN_HOP_MAX: usize = 640;
const YIN_MIN_F0_HZ: f32 = 70.0;
const YIN_MAX_F0_HZ: f32 = 480.0;
const YIN_MIN_REL_RMS: f32 = 0.032;
const YIN_MIN_ABS_RMS: f32 = 0.003;
const YIN_CMND_THRESH: f32 = 0.25;
const YIN_STRICT_CMND_MAX: f32 = 0.16;
const YIN_STRICT_ENV_FRAC: f32 = 0.14;
const DEFAULT_MEDIAN_F0_HZ: f32 = 205.0;
const SUBHARM_FRY_RATIO: f32 = 0.72;
const SUPERHARM_MAX_RATIO: f32 = 1.52;
const MODAL_CMND_CEIL: f32 = 0.28;
const MODAL_CMND_SPAN: f32 = 0.22;
const MODAL_SMOOTH_LP_HZ: f32 = 28.0;
const YIN_KEEP_ENV_FRAC: f32 = 0.08;
const YIN_FALLBACK_THRESH_SCALE: f32 = 1.35;
const YIN_DENOM_EPS: f32 = 1.0e-9;

const VOWEL_LOCAL_WIN_SEC: f32 = 0.140;
const VOWEL_LOCAL_WIN_MIN: usize = 64;
const VOWEL_LOCAL_HOP_SEC: f32 = 0.0025;
const VOWEL_LOCAL_HOP_MIN: usize = 16;
const VOWEL_EDGE_GUARD_SEC: f32 = 0.018;
const VOWEL_EDGE_GUARD_DIV: usize = 8;
const VOWEL_LOCAL_THRESH_FRAC: f32 = 0.36;
const VOWEL_ERODE_SEC: f32 = 0.008;
const MIN_VOWEL_RUN_SEC: f32 = 0.018;
const MIN_VOWEL_RUN_FLOOR: usize = 8;
const SYL_EDGE_SEC: f32 = 0.014;
const SYL_EDGE_DIV: usize = 5;
const FALLBACK_HALF_WIN_SEC: f32 = 0.022;
const FALLBACK_SPAN_MARGIN: usize = 8;
const FALLBACK_HALF_PAD: usize = 4;

const CORE_F0_ENV_FRAC: f32 = 0.28;
const SPAN_F0_ENV_FRAC: f32 = 0.16;
const TRACK_F0_ENV_FRAC: f32 = 0.14;
const SYL_F0_MIN_MED_RATIO: f32 = 0.74;
const SYL_F0_MAX_MED_RATIO: f32 = 1.32;
const TRACK_F0_MIN_RATIO: f32 = 0.76;
const TRACK_F0_MAX_RATIO: f32 = 1.26;
const F0_CURVE_SMOOTH_LP_HZ: f32 = 12.0;

#[derive(Clone, Copy)]
pub(super) struct WsolaPhraseOptions {
    pub sr: f32,
    pub vibrato_st: f32,
    pub formant_scale: f32,
    pub breathiness: f32,
    pub is_melisma_only: bool,
}

#[cfg(test)]
#[must_use]
pub(super) fn render_continuous_phrase_wsola(
    src: &[f32],
    syl_spans: &[(usize, usize, usize, usize)],
    note_targets: &[PhraseNoteTarget],
    dst_len: usize,
    sr: f32,
    vibrato_st: f32,
    is_melisma_only: bool,
) -> Vec<f32> {
    render_continuous_phrase_wsola_with_options(
        src,
        syl_spans,
        note_targets,
        dst_len,
        WsolaPhraseOptions {
            sr,
            vibrato_st,
            formant_scale: UNITY_FORMANT_SCALE,
            breathiness: 0.0,
            is_melisma_only,
        },
    )
}

struct VowelRunAnalysis {
    vowel_run_id: Vec<u16>,
    run_bounds: Vec<(usize, usize)>,
    syl_run_ids: Vec<usize>,
}

struct PhraseF0Track {
    med_f0: f32,
    f0_pts: Vec<(usize, f32)>,
    modal_curve: Vec<f32>,
}

/// Renders an entire contiguous multi-syllable lyric phrase in a single continuous
/// harmonic-plus-noise singing pass.
#[must_use]
pub(super) fn render_continuous_phrase_wsola_with_options(
    src: &[f32],
    syl_spans: &[(usize, usize, usize, usize)],
    note_targets: &[PhraseNoteTarget],
    dst_len: usize,
    opts: WsolaPhraseOptions,
) -> Vec<f32> {
    let sr = if opts.sr.is_finite() && opts.sr > 0.0 {
        opts.sr.max(MIN_PHRASE_SR_HZ)
    } else {
        DEFAULT_PHRASE_SR_HZ
    };
    let vibrato_st = sanitize_vibrato_st(opts.vibrato_st).min(MAX_VIBRATO_DEPTH_SEMITONES);
    let n_src = src.len();
    if dst_len == 0 || n_src < MIN_WSOLA_SRC_LEN || syl_spans.is_empty() || note_targets.is_empty()
    {
        return vec![0.0_f32; dst_len];
    }

    let (lp_env, lp) = super::super::compute_open_vowel_envelope(src, sr);
    let voiced_gate = compute_voiced_gate(src, &lp, &lp_env, sr);
    let global_max_lp = lp_env.iter().fold(MIN_GLOBAL_LP_ENV, |m, &x| m.max(x));
    let pitch_track =
        estimate_phrase_yin_f0_track(src, &lp, &lp_env, global_max_lp, sr, opts.is_melisma_only);
    let runs =
        detect_acoustic_vowel_runs(&lp_env, syl_spans, global_max_lp, sr, opts.is_melisma_only);
    let (f0_curve, syl_med_f0s) = build_smooth_f0_curve(
        n_src,
        &lp_env,
        syl_spans,
        &runs,
        &pitch_track.f0_pts,
        pitch_track.med_f0,
        sr,
    );

    let articulation = if opts.is_melisma_only {
        PhraseArticulation::MelismaOnly
    } else {
        PhraseArticulation::Normal
    };
    let tau_map = build_vowel_core_tau_map(&VowelWarpInputs {
        n_src,
        lp_env: &lp_env,
        syl_spans,
        syl_med_f0s: &syl_med_f0s,
        syl_run_ids: &runs.syl_run_ids,
        run_bounds: &runs.run_bounds,
        dst_len,
        sr,
        articulation,
    });

    let (raw_out, vel_env) = synthesize_world_phrase(
        &WorldPhraseInputs {
            src,
            f0_curve: &f0_curve,
            modal_curve: &pitch_track.modal_curve,
            voiced_gate: &voiced_gate,
            vowel_run_id: &runs.vowel_run_id,
            tau_map: &tau_map,
            note_targets,
            med_f0: pitch_track.med_f0,
            sr,
            vibrato_st,
            formant_scale: opts.formant_scale,
            breathiness: opts.breathiness,
            articulation,
        },
        dst_len,
    );
    polish_rendered_phrase(raw_out, &vel_env, sr)
}

#[must_use]
fn compute_voiced_gate(src: &[f32], lp: &[f32], lp_env: &[f32], sr: f32) -> Vec<f32> {
    let lf_raw: Vec<f32> = lp
        .iter()
        .zip(lp_env.iter())
        .map(|(&l, &e)| l.abs() + LF_ENV_WEIGHT * e)
        .collect();
    let hf_raw: Vec<f32> = src
        .iter()
        .zip(lp.iter())
        .map(|(&s, &l)| (s - l).abs())
        .collect();
    let lf_smooth = super::super::zero_phase_one_pole_lp(&lf_raw, VOICED_GATE_LP_HZ, sr);
    let hf_smooth = super::super::zero_phase_one_pole_lp(&hf_raw, VOICED_GATE_LP_HZ, sr);
    lf_smooth
        .iter()
        .zip(hf_smooth.iter())
        .map(|(&lf, &hf)| {
            ((VOICED_GATE_NUM_SCALE * lf) / (lf + hf + VOICED_GATE_DENOM_EPS) - VOICED_GATE_BIAS)
                .clamp(0.0, 1.0)
        })
        .collect()
}

#[must_use]
fn estimate_phrase_yin_f0_track(
    src: &[f32],
    lp: &[f32],
    lp_env: &[f32],
    global_max_lp: f32,
    sr: f32,
    is_melisma_only: bool,
) -> PhraseF0Track {
    let n_src = src.len();
    let global_peak = src.iter().fold(MIN_GLOBAL_LP_ENV, |m, &x| m.max(x.abs()));
    let min_rms = (YIN_MIN_REL_RMS * global_peak).max(YIN_MIN_ABS_RMS);
    let lp_yin = super::super::zero_phase_one_pole_lp(
        &super::super::zero_phase_one_pole_lp(lp, YIN_PREFILTER_LP_HZ, sr),
        YIN_PREFILTER_LP_HZ,
        sr,
    );
    let corr_win = ((YIN_CORR_WIN_SEC * sr) as usize)
        .clamp(YIN_CORR_WIN_MIN, YIN_CORR_WIN_MAX)
        .min(n_src / 2)
        .max(YIN_CORR_WIN_FLOOR);
    let hop_f0 = ((YIN_HOP_SEC * sr) as usize)
        .clamp(YIN_HOP_MIN, YIN_HOP_MAX)
        .max(1);
    let min_tau = ((sr / YIN_MAX_F0_HZ) as usize).max(2);
    let max_tau = ((sr / YIN_MIN_F0_HZ) as usize)
        .min(n_src.saturating_sub(corr_win + 2))
        .max(min_tau + 2);
    let seg_len = (corr_win + max_tau + 2).min(n_src);

    let mut raw_f0_pts: Vec<(usize, f32, f32)> = Vec::new();
    let mut f0_vals: Vec<f32> = Vec::new();
    let mut d_buf = vec![0.0_f32; max_tau + 2];
    let mut cmnd_buf = vec![1.0_f32; max_tau + 2];

    for start in (0..=n_src.saturating_sub(seg_len)).step_by(hop_f0) {
        let seg_raw = &src[start..start + corr_win];
        let rms = libm::sqrtf(seg_raw.iter().map(|&x| x * x).sum::<f32>() / corr_win as f32);
        if rms < min_rms {
            continue;
        }
        let seg_lp = &lp_yin[start..start + seg_len];
        if let Some((f0, cmnd_val)) = estimate_strict_yin_f0(
            seg_lp,
            corr_win,
            sr,
            (min_tau, max_tau),
            &mut d_buf,
            &mut cmnd_buf,
            YIN_CMND_THRESH,
        ) {
            let f0_clamped = f0.clamp(YIN_MIN_F0_HZ, YIN_MAX_F0_HZ);
            let est_tau = libm::roundf(sr / f0_clamped) as usize;
            let center = (start + usize::midpoint(corr_win, est_tau)).min(n_src - 1);
            raw_f0_pts.push((center, f0_clamped, cmnd_val));
            if lp_env[center] >= YIN_STRICT_ENV_FRAC * global_max_lp
                && cmnd_val <= YIN_STRICT_CMND_MAX
            {
                f0_vals.push(f0_clamped);
            }
        }
    }
    if f0_vals.is_empty() {
        f0_vals = raw_f0_pts.iter().map(|&(_, f, _)| f).collect();
    }
    let med_f0 = if f0_vals.is_empty() {
        DEFAULT_MEDIAN_F0_HZ
    } else {
        f0_vals.sort_unstable_by(f32::total_cmp);
        f0_vals[f0_vals.len() / 2]
    };

    let mut raw_modal = vec![0.0_f32; n_src];
    let mut f0_pts = Vec::with_capacity(raw_f0_pts.len());
    for &(center, f0, cmnd) in &raw_f0_pts {
        let in_modal_range = f0 >= SUBHARM_FRY_RATIO * med_f0 && f0 <= SUPERHARM_MAX_RATIO * med_f0;
        let q = if in_modal_range {
            ((MODAL_CMND_CEIL - cmnd) / MODAL_CMND_SPAN).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fill_lo = center.saturating_sub(hop_f0);
        let fill_hi = (center + hop_f0).min(n_src - 1);
        for slot in &mut raw_modal[fill_lo..=fill_hi] {
            *slot = slot.max(q);
        }
        if in_modal_range
            && (is_melisma_only || lp_env[center] >= YIN_KEEP_ENV_FRAC * global_max_lp)
        {
            f0_pts.push((center, f0));
        }
    }
    let modal_curve = super::super::zero_phase_one_pole_lp(&raw_modal, MODAL_SMOOTH_LP_HZ, sr);
    PhraseF0Track {
        med_f0,
        f0_pts,
        modal_curve,
    }
}

#[must_use]
fn compute_eroded_vowel_distances(
    lp_env: &[f32],
    global_max_lp: f32,
    sr: f32,
    is_melisma_only: bool,
) -> Vec<usize> {
    let n_src = lp_env.len();
    let win_local = (libm::roundf(VOWEL_LOCAL_WIN_SEC * sr) as usize).max(VOWEL_LOCAL_WIN_MIN);
    let hop_local = (libm::roundf(VOWEL_LOCAL_HOP_SEC * sr) as usize).max(VOWEL_LOCAL_HOP_MIN);
    let edge_guard = if is_melisma_only {
        0
    } else {
        (libm::roundf(VOWEL_EDGE_GUARD_SEC * sr) as usize).min(n_src / VOWEL_EDGE_GUARD_DIV)
    };
    let mut raw_vowel = vec![false; n_src];
    for k in edge_guard..n_src.saturating_sub(edge_guard) {
        let w_lo = k.saturating_sub(win_local);
        let w_hi = (k + win_local).min(n_src - 1);
        let mut loc_max = YIN_KEEP_ENV_FRAC * global_max_lp;
        for idx in (w_lo..=w_hi).step_by(hop_local) {
            loc_max = loc_max.max(lp_env[idx]);
        }
        loc_max = loc_max.max(lp_env[k]);
        if lp_env[k] >= VOWEL_LOCAL_THRESH_FRAC * loc_max {
            raw_vowel[k] = true;
        }
    }
    let mut dist_to_non_vowel = vec![0_usize; n_src];
    let mut run = 0_usize;
    for k in 0..n_src {
        run = if raw_vowel[k] { run + 1 } else { 0 };
        dist_to_non_vowel[k] = run;
    }
    run = 0;
    for k in (0..n_src).rev() {
        run = if raw_vowel[k] { run + 1 } else { 0 };
        dist_to_non_vowel[k] = dist_to_non_vowel[k].min(run);
    }
    dist_to_non_vowel
}

#[must_use]
fn detect_acoustic_vowel_runs(
    lp_env: &[f32],
    syl_spans: &[(usize, usize, usize, usize)],
    global_max_lp: f32,
    sr: f32,
    is_melisma_only: bool,
) -> VowelRunAnalysis {
    let n_src = lp_env.len();
    let dist_to_non_vowel =
        compute_eroded_vowel_distances(lp_env, global_max_lp, sr, is_melisma_only);
    let erode_samples = if is_melisma_only {
        0
    } else {
        (libm::roundf(VOWEL_ERODE_SEC * sr) as usize).max(1)
    };
    let min_run_len = (libm::roundf(MIN_VOWEL_RUN_SEC * sr) as usize).max(MIN_VOWEL_RUN_FLOOR);
    let mut vowel_run_id = vec![0_u16; n_src];
    let mut run_bounds: Vec<(usize, usize)> = vec![(0, 0)];
    let mut syl_run_ids = vec![0_usize; syl_spans.len()];

    for (s_idx, &(s0, s1, _, _)) in syl_spans.iter().enumerate() {
        let s0_c = s0.min(n_src.saturating_sub(1));
        let s1_c = s1.max(s0_c + 1).min(n_src.saturating_sub(1));
        let src_span = s1_c.saturating_sub(s0_c).max(1);
        let syl_edge = if is_melisma_only {
            0
        } else {
            (libm::roundf(SYL_EDGE_SEC * sr) as usize).min(src_span / SYL_EDGE_DIV)
        };
        let scan_lo = s0_c + syl_edge;
        let scan_hi = s1_c.saturating_sub(syl_edge).max(scan_lo);
        let chosen = select_syllable_vowel_run(
            lp_env,
            &dist_to_non_vowel,
            (s0_c, s1_c, syl_edge, scan_lo, scan_hi),
            (erode_samples, min_run_len),
            sr,
        );
        if let Some((r_lo, r_hi)) = chosen
            && run_bounds.len() < usize::from(u16::MAX)
        {
            let id = run_bounds.len() as u16;
            run_bounds.push((r_lo, r_hi));
            for slot in &mut vowel_run_id[r_lo..=r_hi] {
                *slot = id;
            }
            syl_run_ids[s_idx] = usize::from(id);
        }
    }
    VowelRunAnalysis {
        vowel_run_id,
        run_bounds,
        syl_run_ids,
    }
}

#[must_use]
fn select_syllable_vowel_run(
    lp_env: &[f32],
    dist_to_non_vowel: &[usize],
    (s0_c, s1_c, syl_edge, scan_lo, scan_hi): (usize, usize, usize, usize, usize),
    (erode_samples, min_run_len): (usize, usize),
    sr: f32,
) -> Option<(usize, usize)> {
    let mut best_run: Option<(usize, usize, f32)> = None;
    let mut idx_scan = scan_lo;
    while idx_scan <= scan_hi {
        if dist_to_non_vowel[idx_scan] > erode_samples {
            let r_lo = idx_scan;
            let mut e_sum = 0.0_f32;
            while idx_scan <= scan_hi && dist_to_non_vowel[idx_scan] > erode_samples {
                e_sum += lp_env[idx_scan];
                idx_scan += 1;
            }
            let r_hi = idx_scan.saturating_sub(1);
            if r_hi.saturating_sub(r_lo) >= min_run_len
                && best_run.is_none_or(|(_, _, best_e)| e_sum > best_e)
            {
                best_run = Some((r_lo, r_hi, e_sum));
            }
        } else {
            idx_scan += 1;
        }
    }
    if let Some((lo, hi, _)) = best_run {
        return Some((lo, hi));
    }
    let src_span = s1_c.saturating_sub(s0_c).max(1);
    if src_span <= min_run_len + FALLBACK_SPAN_MARGIN {
        return None;
    }
    let mut pk_idx = s0_c + src_span / 2;
    let mut pk_v = -1.0_f32;
    for (idx, &env_v) in lp_env.iter().enumerate().take(scan_hi + 1).skip(scan_lo) {
        if env_v > pk_v {
            pk_v = env_v;
            pk_idx = idx;
        }
    }
    let half = (libm::roundf(FALLBACK_HALF_WIN_SEC * sr) as usize)
        .max(min_run_len / 2 + FALLBACK_HALF_PAD)
        .min(src_span / 3);
    let r_lo = pk_idx.saturating_sub(half).max(s0_c + syl_edge / 2);
    let r_hi = (pk_idx + half).min(s1_c.saturating_sub(syl_edge / 2));
    (r_hi > r_lo + min_run_len).then_some((r_lo, r_hi))
}

#[must_use]
fn build_smooth_f0_curve(
    n_src: usize,
    lp_env: &[f32],
    syl_spans: &[(usize, usize, usize, usize)],
    runs: &VowelRunAnalysis,
    f0_pts: &[(usize, f32)],
    med_f0: f32,
    sr: f32,
) -> (Vec<f32>, Vec<f32>) {
    let mut raw_f0_curve = vec![med_f0; n_src];
    let mut syl_med_f0s = Vec::with_capacity(syl_spans.len());
    for (s_idx, &(s0, s1, _, _)) in syl_spans.iter().enumerate() {
        let s0_c = s0.min(n_src.saturating_sub(1));
        let s1_c = s1.max(s0_c + 1).min(n_src.saturating_sub(1));
        let r_id = runs.syl_run_ids[s_idx];
        let (core_lo, core_hi) = if r_id > 0 {
            runs.run_bounds[r_id]
        } else {
            (s0_c, s1_c)
        };
        let max_syl_lp = lp_env[core_lo..=core_hi]
            .iter()
            .fold(MIN_GLOBAL_LP_ENV, |m, &x| m.max(x.abs()));
        let mut vals: Vec<f32> = f0_pts
            .iter()
            .filter(|&&(p, _)| {
                p >= core_lo && p <= core_hi && lp_env[p] >= CORE_F0_ENV_FRAC * max_syl_lp
            })
            .map(|&(_, f)| f)
            .collect();
        if vals.is_empty() {
            vals = f0_pts
                .iter()
                .filter(|&&(p, _)| {
                    p >= s0_c && p <= s1_c && lp_env[p] >= SPAN_F0_ENV_FRAC * max_syl_lp
                })
                .map(|&(_, f)| f)
                .collect();
        }
        let syl_f0 = if vals.is_empty() {
            med_f0
        } else {
            vals.sort_unstable_by(f32::total_cmp);
            vals[vals.len() / 2].clamp(SYL_F0_MIN_MED_RATIO * med_f0, SYL_F0_MAX_MED_RATIO * med_f0)
        };
        syl_med_f0s.push(syl_f0);
        let s_pts: Vec<(usize, f32)> = f0_pts
            .iter()
            .copied()
            .filter(|&(p, f)| {
                p >= s0_c
                    && p <= s1_c
                    && lp_env[p] >= TRACK_F0_ENV_FRAC * max_syl_lp
                    && f >= TRACK_F0_MIN_RATIO * syl_f0
                    && f <= TRACK_F0_MAX_RATIO * syl_f0
            })
            .collect();
        fill_syllable_f0_segment(&mut raw_f0_curve, (s0_c, s1_c), &s_pts, syl_f0);
    }
    let f0_curve = super::super::zero_phase_one_pole_lp(&raw_f0_curve, F0_CURVE_SMOOTH_LP_HZ, sr);
    (f0_curve, syl_med_f0s)
}

fn fill_syllable_f0_segment(
    raw_f0_curve: &mut [f32],
    (s0_c, s1_c): (usize, usize),
    s_pts: &[(usize, f32)],
    syl_f0: f32,
) {
    if s_pts.len() >= 2 {
        let (first_p, first_f) = s_pts[0];
        let (last_p, last_f) = s_pts[s_pts.len() - 1];
        for slot in &mut raw_f0_curve[s0_c..=first_p.min(s1_c)] {
            *slot = first_f;
        }
        for win in s_pts.windows(2) {
            let (p0, f0_v) = win[0];
            let (p1, f1_v) = win[1];
            let span = p1.saturating_sub(p0).max(1) as f32;
            for (offset, slot) in raw_f0_curve[p0..=p1.min(s1_c)].iter_mut().enumerate() {
                let frac = (offset as f32 / span).clamp(0.0, 1.0);
                *slot = f0_v + frac * (f1_v - f0_v);
            }
        }
        for slot in &mut raw_f0_curve[last_p.min(s1_c)..=s1_c] {
            *slot = last_f;
        }
    } else {
        let fill_f0 = s_pts.first().map_or(syl_f0, |&(_, f)| f);
        for slot in &mut raw_f0_curve[s0_c..=s1_c] {
            *slot = fill_f0;
        }
    }
}

#[must_use]
fn estimate_strict_yin_f0(
    seg: &[f32],
    corr_win: usize,
    sr: f32,
    (min_tau, max_tau): (usize, usize),
    d: &mut [f32],
    cmnd: &mut [f32],
    thresh: f32,
) -> Option<(f32, f32)> {
    if seg.len() <= corr_win + max_tau
        || d.len() <= max_tau
        || cmnd.len() <= max_tau
        || max_tau <= min_tau
    {
        return None;
    }
    crate::pitch_detection::compute_yin_difference_into(seg, corr_win, max_tau, d);
    let mut running = 0.0_f32;
    cmnd[0] = 1.0;
    for tau in 1..=max_tau {
        running += d[tau];
        cmnd[tau] = if running > YIN_DENOM_EPS {
            d[tau] * (tau as f32) / running
        } else {
            1.0
        };
    }
    let mut best_tau = min_tau;
    let mut best_val = f32::MAX;
    for tau in min_tau..max_tau {
        if cmnd[tau] < best_val {
            best_val = cmnd[tau];
            best_tau = tau;
        }
        if cmnd[tau] < thresh && cmnd[tau] <= cmnd[tau - 1] && cmnd[tau] <= cmnd[tau + 1] {
            return Some(parabolic_yin_peak(cmnd, tau, sr));
        }
    }
    if best_val <= thresh * YIN_FALLBACK_THRESH_SCALE && best_tau > min_tau && best_tau < max_tau {
        return Some(parabolic_yin_peak(cmnd, best_tau, sr));
    }
    None
}

#[inline]
#[must_use]
fn parabolic_yin_peak(cmnd: &[f32], tau: usize, sr: f32) -> (f32, f32) {
    let s0 = cmnd[tau - 1];
    let s1 = cmnd[tau];
    let s2 = cmnd[tau + 1];
    let denom = s0 + s2 - 2.0 * s1;
    let refined = if denom.abs() > YIN_DENOM_EPS {
        tau as f32 + (s0 - s2) / (2.0 * denom)
    } else {
        tau as f32
    };
    (sr / refined.max(1.0), s1)
}
