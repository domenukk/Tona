//! First-class bar-aligned reference audio comparison (`tona-measure --reference` & `tona-render`).
//!
//! Decodes arbitrary reference audio files (`.wav`, `.flac`, `.ogg`, `.mp3`, `.aiff`), resamples
//! to match the candidate's sample rate, aligns via exact offset or automatic musical onset +
//! envelope correlation search, supports both constant-tempo meters (`4/4`, `3/4`, `7/8`, ...) and
//! variable-BPM [`MasterTempoMap`] curves, and produces structured JSON and Markdown reports.

use std::{path::Path, string::String, vec, vec::Vec};

use audio_engine::stem_separation::{
    BEATS_PER_BAR, BarSampleWindow, DEFAULT_COMPARE_BPM, DEFAULT_MAX_SXS_WINDOWS,
    DEFAULT_SXS_WINDOW_BARS, EIGHTH_NOTES_PER_BEAT, ISO_OCTAVE_BAND_COUNT, ISO_OCTAVE_CENTERS_HZ,
    MIN_BAR_WINDOW_SAMPLES, StemCompareConfig, StemComparisonReport,
    compare_master_buffers_by_bar_with_config, compare_master_buffers_by_windows,
    compute_iso_octave_band_levels_db,
};
use serde::{Deserialize, Serialize};

use super::{
    device_translation::{DeliveryTarget, rms_f64},
    file_gate::decode_audio_file,
    streaming::{SILENCE_DB, StreamingMasterMeter},
};
use crate::{runtime::subsystems_and_video::MasterTempoMap, types::CompiledGraph};

/// Default maximum search span (seconds) for [`ReferenceAlignMode::AutoOnset`].
pub const DEFAULT_AUTO_ALIGN_MAX_SEARCH_SECS: f64 = 15.0;

const ONSET_BLOCK_SECS: f64 = 0.005;
const ONSET_REL_PEAK_RATIO: f64 = 0.12;
const ONSET_ATTACK_FOOT_RATIO: f64 = 0.025;
const ONSET_SAMPLE_REFINE_RATIO: f64 = 0.03;
const ONSET_ABS_FLOOR: f64 = 1e-3;
const ONSET_BACKTRACK_BLOCKS: usize = 6;
const CORR_WINDOW_SECS: f64 = 8.0;
const CORR_REFINE_RADIUS_SECS: f64 = 0.25;
const CORR_IMPROVEMENT_MARGIN: f64 = 0.04;
const CORR_EPS: f64 = 1e-12;
const ISO_1KHZ_INDEX: usize = 5;
const BAND_ACTIVE_FLOOR_DB: f32 = -96.0;
const STEREO_WIDTH_CAP: f32 = 2.0;
const MID_SILENCE_FLOOR: f64 = 1e-6;
const MIN_EIGHTH_STEPS: usize = 1;
const MAX_EIGHTH_STEPS: usize = 64;

/// Reference start-time alignment strategy.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "value", rename_all = "snake_case")]
pub enum ReferenceAlignMode {
    /// Slice bar 1 of the reference at an exact user-supplied timestamp in seconds.
    ExactOffsetSecs(f64),
    /// Automatically locate the first musical onset within `0.0..=max_search_secs` and align it
    /// against the candidate opening.
    AutoOnset { max_search_secs: f64 },
}

impl Default for ReferenceAlignMode {
    fn default() -> Self {
        Self::ExactOffsetSecs(0.0)
    }
}

/// Request configuration for [`compare_rendered_to_reference_file`] and [`compare_audio_files`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReferenceCompareRequest {
    pub bpm: f64,
    pub beats_per_bar: f64,
    pub align_mode: ReferenceAlignMode,
    pub candidate_offset_secs: f64,
    pub sxs_window_bars: usize,
    pub max_sxs_windows: usize,
    pub target: DeliveryTarget,
}

impl Default for ReferenceCompareRequest {
    fn default() -> Self {
        Self::new(DEFAULT_COMPARE_BPM)
    }
}

impl ReferenceCompareRequest {
    /// Constructs a default `4/4` comparison request at `bpm` with zero offsets.
    #[must_use]
    pub const fn new(bpm: f64) -> Self {
        Self {
            bpm,
            beats_per_bar: BEATS_PER_BAR,
            align_mode: ReferenceAlignMode::ExactOffsetSecs(0.0),
            candidate_offset_secs: 0.0,
            sxs_window_bars: DEFAULT_SXS_WINDOW_BARS,
            max_sxs_windows: DEFAULT_MAX_SXS_WINDOWS,
            target: DeliveryTarget::Auto,
        }
    }

    #[must_use]
    pub const fn with_bpm(mut self, bpm: f64) -> Self {
        self.bpm = bpm;
        self
    }

    #[must_use]
    pub const fn with_beats_per_bar(mut self, beats_per_bar: f64) -> Self {
        self.beats_per_bar = beats_per_bar;
        self
    }

    #[must_use]
    pub const fn with_align_mode(mut self, align_mode: ReferenceAlignMode) -> Self {
        self.align_mode = align_mode;
        self
    }

    #[must_use]
    pub const fn with_candidate_offset_secs(mut self, secs: f64) -> Self {
        self.candidate_offset_secs = secs;
        self
    }

    #[must_use]
    pub const fn with_sxs_window_bars(mut self, bars: usize) -> Self {
        self.sxs_window_bars = bars;
        self
    }

    #[must_use]
    pub const fn with_max_sxs_windows(mut self, max_windows: usize) -> Self {
        self.max_sxs_windows = max_windows;
        self
    }

    #[must_use]
    pub const fn with_target(mut self, target: DeliveryTarget) -> Self {
        self.target = target;
        self
    }
}

/// Loudness-normalized ISO octave-band level delta between reference and candidate (`gen - ref`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TonalBandDelta {
    pub center_hz: f32,
    pub ref_rel_db: f32,
    pub gen_rel_db: f32,
    pub delta_db: f32,
}

/// Complete master + bar-by-bar multi-stem reference comparison report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReferenceComparisonReport {
    pub reference_path: String,
    pub sample_rate: u32,
    pub bpm: f64,
    pub beats_per_bar: f64,
    pub variable_tempo: bool,
    pub applied_ref_offset_secs: f64,
    pub applied_gen_offset_secs: f64,
    pub ref_lufs: f32,
    pub gen_lufs: f32,
    pub lufs_delta_db: f32,
    pub ref_true_peak_dbtp: f32,
    pub gen_true_peak_dbtp: f32,
    pub ref_crest_db: f32,
    pub gen_crest_db: f32,
    pub ref_stereo_width: f32,
    pub gen_stereo_width: f32,
    pub tonal_band_deltas_db: Vec<TonalBandDelta>,
    pub stem_comparison: StemComparisonReport,
}

#[must_use]
fn envelope_5ms(left: &[f32], right: &[f32], block_samples: usize) -> Vec<f64> {
    let n = left.len().min(right.len());
    if n == 0 || block_samples == 0 {
        return Vec::new();
    }
    (0..n.div_ceil(block_samples))
        .map(|b| {
            let (i0, i1) = (b * block_samples, ((b + 1) * block_samples).min(n));
            let sum: f64 = left[i0..i1]
                .iter()
                .zip(&right[i0..i1])
                .map(|(&l, &r)| {
                    let m = f64::midpoint(f64::from(l), f64::from(r));
                    m * m
                })
                .sum();
            (sum / ((i1 - i0).max(1) as f64)).sqrt()
        })
        .collect()
}

#[must_use]
fn first_onset_sample(
    left: &[f32],
    right: &[f32],
    env: &[f64],
    block: usize,
    max_blocks: usize,
) -> usize {
    let (n, limit) = (left.len().min(right.len()), max_blocks.min(env.len()));
    if limit == 0 || n == 0 {
        return 0;
    }
    let peak = env[..limit].iter().copied().fold(0.0_f64, f64::max);
    if peak <= ONSET_ABS_FLOOR {
        return 0;
    }
    let thresh = (peak * ONSET_REL_PEAK_RATIO).max(ONSET_ABS_FLOOR);
    let Some(hit) = env[..limit].iter().position(|&v| v >= thresh) else {
        return 0;
    };
    let foot = (peak * ONSET_ATTACK_FOOT_RATIO).max(ONSET_ABS_FLOOR * 0.5);
    let mut onset = hit;
    while onset > hit.saturating_sub(ONSET_BACKTRACK_BLOCKS) && env[onset - 1] >= foot {
        onset -= 1;
    }
    let s_thresh = (peak * ONSET_SAMPLE_REFINE_RATIO).max(ONSET_ABS_FLOOR * 0.5);
    for idx in (onset.saturating_sub(1) * block)..((hit + 1) * block).min(n) {
        if f64::midpoint(f64::from(left[idx]), f64::from(right[idx])).abs() >= s_thresh {
            return idx;
        }
    }
    (onset * block).min(n)
}

#[must_use]
fn envelope_corr_at_lag(ref_env: &[f64], gen_env: &[f64], lag: usize, win_blocks: usize) -> f64 {
    if lag >= ref_env.len() {
        return -1.0;
    }
    let k = win_blocks.min(ref_env.len() - lag).min(gen_env.len());
    if k < 4 {
        return -1.0;
    }
    let (r, g) = (&ref_env[lag..lag + k], &gen_env[..k]);
    let inv = 1.0 / (k as f64);
    let (mr, mg) = (r.iter().sum::<f64>() * inv, g.iter().sum::<f64>() * inv);
    let (mut cov, mut vr, mut vg) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (&x, &y) in r.iter().zip(g) {
        let (dx, dy) = (x - mr, y - mg);
        cov += dx * dy;
        vr += dx * dx;
        vg += dy * dy;
    }
    let denom = (vr * vg).sqrt();
    if denom <= CORR_EPS { 0.0 } else { cov / denom }
}

#[must_use]
fn refine_offset_sample_accurate(
    ref_stereo: (&[f32], &[f32]),
    gen_stereo: (&[f32], &[f32]),
    base_lag: usize,
    max_lag: usize,
) -> usize {
    const FINE_SAMPLE_REFINE_RADIUS: usize = 16;
    const FINE_SAMPLE_CORR_WINDOW: usize = 4096;
    const FINE_SAMPLE_MIN_CORR: f64 = 0.95;

    let r_len = ref_stereo.0.len().min(ref_stereo.1.len());
    let g_len = gen_stereo.0.len().min(gen_stereo.1.len());
    let lo = base_lag.saturating_sub(FINE_SAMPLE_REFINE_RADIUS);
    let hi = base_lag
        .saturating_add(FINE_SAMPLE_REFINE_RADIUS)
        .min(max_lag);
    if hi >= r_len || g_len < 64 {
        return base_lag;
    }
    let corr_at = |lag: usize| -> f64 {
        let win = FINE_SAMPLE_CORR_WINDOW
            .min(r_len.saturating_sub(lag))
            .min(g_len);
        if win < 64 {
            return -1.0;
        }
        let (mut dot, mut er, mut eg) = (0.0_f64, 0.0_f64, 0.0_f64);
        for i in 0..win {
            let rm = f64::midpoint(
                f64::from(ref_stereo.0[lag + i]),
                f64::from(ref_stereo.1[lag + i]),
            );
            let gm = f64::midpoint(f64::from(gen_stereo.0[i]), f64::from(gen_stereo.1[i]));
            dot += rm * gm;
            er += rm * rm;
            eg += gm * gm;
        }
        let denom = (er * eg).sqrt();
        if denom <= CORR_EPS { 0.0 } else { dot / denom }
    };
    let mut best_lag = base_lag;
    let mut best_corr = corr_at(base_lag);
    for lag in lo..=hi {
        let c = corr_at(lag);
        if c > best_corr {
            best_corr = c;
            best_lag = lag;
        }
    }
    if best_corr >= FINE_SAMPLE_MIN_CORR {
        best_lag
    } else {
        base_lag
    }
}

/// Estimates the reference start offset (seconds) aligning reference bar 1 to candidate bar 1.
#[must_use]
pub fn detect_auto_reference_offset_secs(
    ref_stereo: (&[f32], &[f32]),
    gen_stereo: (&[f32], &[f32]),
    sample_rate: u32,
    max_search_secs: f64,
) -> f64 {
    if sample_rate == 0 {
        return 0.0;
    }
    let sr = f64::from(sample_rate);
    let max_s = if max_search_secs.is_finite() {
        max_search_secs.max(0.0)
    } else {
        DEFAULT_AUTO_ALIGN_MAX_SEARCH_SECS
    };
    let block = ((sr * ONSET_BLOCK_SECS).round() as usize).max(16);
    let max_blocks = ((max_s / ONSET_BLOCK_SECS).ceil() as usize).max(1);
    let corr_blocks = ((CORR_WINDOW_SECS / ONSET_BLOCK_SECS).round() as usize).max(8);

    let r_cap = ((max_blocks + corr_blocks + 8) * block)
        .min(ref_stereo.0.len())
        .min(ref_stereo.1.len());
    let g_cap = ((corr_blocks + 8) * block)
        .min(gen_stereo.0.len())
        .min(gen_stereo.1.len());
    if r_cap == 0 || g_cap == 0 {
        return 0.0;
    }
    let ref_env = envelope_5ms(&ref_stereo.0[..r_cap], &ref_stereo.1[..r_cap], block);
    let gen_env = envelope_5ms(&gen_stereo.0[..g_cap], &gen_stereo.1[..g_cap], block);
    let ref_first = first_onset_sample(
        &ref_stereo.0[..r_cap],
        &ref_stereo.1[..r_cap],
        &ref_env,
        block,
        max_blocks + corr_blocks / 2,
    );
    let gen_first = first_onset_sample(
        &gen_stereo.0[..g_cap],
        &gen_stereo.1[..g_cap],
        &gen_env,
        block,
        corr_blocks / 2,
    );
    let max_samples = (max_s * sr).round() as usize;
    let init_sample = ref_first.saturating_sub(gen_first).min(max_samples);

    let init_blk = init_sample / block;
    let rad = (CORR_REFINE_RADIUS_SECS / ONSET_BLOCK_SECS).round() as usize;
    let base_c = envelope_corr_at_lag(&ref_env, &gen_env, init_blk, corr_blocks);
    let (mut best_blk, mut best_c) = (init_blk, base_c);
    for lag in init_blk.saturating_sub(rad)..=(init_blk + rad).min(max_blocks) {
        let c = envelope_corr_at_lag(&ref_env, &gen_env, lag, corr_blocks);
        if c > best_c {
            best_c = c;
            best_blk = lag;
        }
    }
    let coarse_chosen = if best_blk != init_blk && best_c > base_c + CORR_IMPROVEMENT_MARGIN {
        (best_blk * block).min(max_samples)
    } else {
        init_sample
    };
    let chosen = refine_offset_sample_accurate(
        (&ref_stereo.0[..r_cap], &ref_stereo.1[..r_cap]),
        (&gen_stereo.0[..g_cap], &gen_stereo.1[..g_cap]),
        coarse_chosen,
        max_samples,
    );
    (chosen as f64) / sr
}

#[must_use]
fn measure_stereo_width(left: &[f32], right: &[f32]) -> f32 {
    let n = left.len().min(right.len());
    let mid: Vec<f32> = left[..n]
        .iter()
        .zip(&right[..n])
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect();
    let side: Vec<f32> = left[..n]
        .iter()
        .zip(&right[..n])
        .map(|(&l, &r)| 0.5 * (l - r))
        .collect();
    let mid_r = rms_f64(&mid);
    if mid_r <= MID_SILENCE_FLOOR {
        0.0
    } else {
        ((rms_f64(&side) / mid_r) as f32).min(STEREO_WIDTH_CAP)
    }
}

#[must_use]
fn compute_tonal_deltas(
    rl: &[f32],
    rr: &[f32],
    gl: &[f32],
    gr: &[f32],
    sr: f32,
) -> Vec<TonalBandDelta> {
    let r_mono: Vec<f32> = rl
        .iter()
        .zip(rr)
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect();
    let g_mono: Vec<f32> = gl
        .iter()
        .zip(gr)
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect();
    let r_abs = compute_iso_octave_band_levels_db(&r_mono, sr);
    let g_abs = compute_iso_octave_band_levels_db(&g_mono, sr);
    let anchor = |lvls: &[f32; ISO_OCTAVE_BAND_COUNT]| -> f32 {
        if lvls[ISO_1KHZ_INDEX] > BAND_ACTIVE_FLOOR_DB {
            lvls[ISO_1KHZ_INDEX]
        } else {
            let act: Vec<f32> = lvls
                .iter()
                .copied()
                .filter(|&v| v > BAND_ACTIVE_FLOOR_DB)
                .collect();
            if act.is_empty() {
                0.0
            } else {
                act.iter().sum::<f32>() / (act.len() as f32)
            }
        }
    };
    let (ra, ga, cap) = (anchor(&r_abs), anchor(&g_abs), 0.47 * sr);
    (0..ISO_OCTAVE_BAND_COUNT)
        .filter(|&i| ISO_OCTAVE_CENTERS_HZ[i] < cap)
        .map(|i| {
            let ref_rel_db = if r_abs[i] > BAND_ACTIVE_FLOOR_DB {
                r_abs[i] - ra
            } else {
                SILENCE_DB
            };
            let gen_rel_db = if g_abs[i] > BAND_ACTIVE_FLOOR_DB {
                g_abs[i] - ga
            } else {
                SILENCE_DB
            };
            let delta_db = if ref_rel_db > BAND_ACTIVE_FLOOR_DB && gen_rel_db > BAND_ACTIVE_FLOOR_DB
            {
                gen_rel_db - ref_rel_db
            } else {
                0.0
            };
            TonalBandDelta {
                center_hz: ISO_OCTAVE_CENTERS_HZ[i],
                ref_rel_db,
                gen_rel_db,
                delta_db,
            }
        })
        .collect()
}

#[must_use]
fn build_tempo_map_bar_windows(
    tm: &MasterTempoMap,
    bpb: f64,
    sr: u32,
    ref_off: f64,
    gen_off: f64,
    ref_len: usize,
    gen_len: usize,
) -> Vec<BarSampleWindow> {
    let sr_f = f64::from(sr);
    let eighth_steps =
        ((bpb * EIGHTH_NOTES_PER_BEAT).round() as usize).clamp(MIN_EIGHTH_STEPS, MAX_EIGHTH_STEPS);
    let (mut windows, mut b) = (Vec::new(), 0_usize);
    loop {
        let (t0, t1) = (
            tm.seconds_at_beat((b as f64) * bpb),
            tm.seconds_at_beat(((b + 1) as f64) * bpb),
        );
        let (r0, r1) = (
            ((ref_off + t0) * sr_f).round() as usize,
            ((ref_off + t1) * sr_f).round() as usize,
        );
        let (g0, g1) = (
            ((gen_off + t0) * sr_f).round() as usize,
            ((gen_off + t1) * sr_f).round() as usize,
        );
        if r1 > ref_len
            || g1 > gen_len
            || r1.saturating_sub(r0) < MIN_BAR_WINDOW_SAMPLES
            || g1.saturating_sub(g0) < MIN_BAR_WINDOW_SAMPLES
        {
            break;
        }
        windows.push(BarSampleWindow {
            ref_start: r0,
            ref_end: r1,
            gen_start: g0,
            gen_end: g1,
            eighth_steps,
        });
        b += 1;
    }
    windows
}

/// Compares already-resampled reference and candidate stereo buffers with an optional [`MasterTempoMap`].
#[must_use]
pub fn compare_stereo_buffers_to_reference(
    reference_label: &str,
    ref_stereo: (&[f32], &[f32]),
    gen_stereo: (&[f32], &[f32]),
    sample_rate: u32,
    request: &ReferenceCompareRequest,
    tempo_map: Option<&MasterTempoMap>,
) -> ReferenceComparisonReport {
    let sr = sample_rate.max(8000);
    let (sr_f32, sr_f64) = (sr as f32, f64::from(sr));
    let (ref_len, gen_len) = (
        ref_stereo.0.len().min(ref_stereo.1.len()),
        gen_stereo.0.len().min(gen_stereo.1.len()),
    );
    let gen_off = if request.candidate_offset_secs.is_finite() {
        request.candidate_offset_secs.max(0.0)
    } else {
        0.0
    };
    let gen_start = ((gen_off * sr_f64).round() as usize).min(gen_len);
    let ref_off = match request.align_mode {
        ReferenceAlignMode::ExactOffsetSecs(s) if s.is_finite() => s.max(0.0),
        ReferenceAlignMode::ExactOffsetSecs(_) => 0.0,
        ReferenceAlignMode::AutoOnset { max_search_secs } => detect_auto_reference_offset_secs(
            (&ref_stereo.0[..ref_len], &ref_stereo.1[..ref_len]),
            (
                &gen_stereo.0[gen_start..gen_len],
                &gen_stereo.1[gen_start..gen_len],
            ),
            sr,
            max_search_secs,
        ),
    };
    let ref_start = ((ref_off * sr_f64).round() as usize).min(ref_len);
    let bpb = if request.beats_per_bar.is_finite() && request.beats_per_bar >= 0.5 {
        request.beats_per_bar.min(32.0)
    } else {
        BEATS_PER_BAR
    };
    let bpm = if request.bpm.is_finite() && request.bpm >= 20.0 {
        request.bpm
    } else {
        DEFAULT_COMPARE_BPM
    };

    let (variable_tempo, stem_comparison) = match tempo_map {
        Some(tm) if !tm.is_constant() => {
            let wins = build_tempo_map_bar_windows(tm, bpb, sr, ref_off, gen_off, ref_len, gen_len);
            (
                true,
                compare_master_buffers_by_windows(
                    (&ref_stereo.0[..ref_len], &ref_stereo.1[..ref_len]),
                    (&gen_stereo.0[..gen_len], &gen_stereo.1[..gen_len]),
                    sr_f32,
                    &wins,
                    request.sxs_window_bars,
                    request.max_sxs_windows,
                ),
            )
        }
        _ => (
            false,
            compare_master_buffers_by_bar_with_config(
                &ref_stereo.0[..ref_len],
                &ref_stereo.1[..ref_len],
                &gen_stereo.0[..gen_len],
                &gen_stereo.1[..gen_len],
                sr_f32,
                StemCompareConfig::new(bpm)
                    .with_beats_per_bar(bpb)
                    .with_ref_offset_secs(ref_off)
                    .with_gen_offset_secs(gen_off)
                    .with_sxs_window_bars(request.sxs_window_bars)
                    .with_max_sxs_windows(request.max_sxs_windows),
            ),
        ),
    };

    let ov = ref_len
        .saturating_sub(ref_start)
        .min(gen_len.saturating_sub(gen_start));
    let (rl, rr) = (
        &ref_stereo.0[ref_start..ref_start + ov],
        &ref_stereo.1[ref_start..ref_start + ov],
    );
    let (gl, gr) = (
        &gen_stereo.0[gen_start..gen_start + ov],
        &gen_stereo.1[gen_start..gen_start + ov],
    );
    let (mut rm, mut gm) = (
        StreamingMasterMeter::new(sr_f32),
        StreamingMasterMeter::new(sr_f32),
    );
    rm.push(rl, rr);
    gm.push(gl, gr);
    let (ref_m, gen_m) = (rm.report(), gm.report());
    let lufs_delta_db = if ref_m.integrated_lufs > -100.0 && gen_m.integrated_lufs > -100.0 {
        gen_m.integrated_lufs - ref_m.integrated_lufs
    } else {
        0.0
    };

    ReferenceComparisonReport {
        reference_path: reference_label.into(),
        sample_rate: sr,
        bpm,
        beats_per_bar: bpb,
        variable_tempo,
        applied_ref_offset_secs: ref_off,
        applied_gen_offset_secs: gen_off,
        ref_lufs: ref_m.integrated_lufs,
        gen_lufs: gen_m.integrated_lufs,
        lufs_delta_db,
        ref_true_peak_dbtp: ref_m.true_peak_dbtp,
        gen_true_peak_dbtp: gen_m.true_peak_dbtp,
        ref_crest_db: ref_m.crest_factor_db,
        gen_crest_db: gen_m.crest_factor_db,
        ref_stereo_width: measure_stereo_width(rl, rr),
        gen_stereo_width: measure_stereo_width(gl, gr),
        tonal_band_deltas_db: compute_tonal_deltas(rl, rr, gl, gr, sr_f32),
        stem_comparison,
    }
}

/// Compares rendered stereo buffers against an on-disk reference file (using [`MasterTempoMap`] when present).
///
/// # Errors
///
/// Returns an error string if `ref_path` cannot be decoded or `gen_sample_rate == 0`.
pub fn compare_rendered_to_reference_file(
    ref_path: &Path,
    gen_left: &[f32],
    gen_right: &[f32],
    gen_sample_rate: u32,
    request: &ReferenceCompareRequest,
    graph: Option<&CompiledGraph>,
) -> Result<ReferenceComparisonReport, String> {
    if gen_sample_rate == 0 {
        return Err("candidate sample rate must be non-zero".into());
    }
    let ref_decoded = decode_audio_file(ref_path)?;
    let (ref_l, ref_r) = ref_decoded.resample_stereo_to(gen_sample_rate);
    let tempo_map = graph.map(MasterTempoMap::from_graph);
    Ok(compare_stereo_buffers_to_reference(
        &ref_path.display().to_string(),
        (&ref_l, &ref_r),
        (gen_left, gen_right),
        gen_sample_rate,
        request,
        tempo_map.as_ref(),
    ))
}

/// Decodes `ref_path` and `cand_path`, resamples to match, and computes a [`ReferenceComparisonReport`].
///
/// # Errors
///
/// Returns an error string if either audio file cannot be opened or decoded.
pub fn compare_audio_files(
    ref_path: &Path,
    cand_path: &Path,
    request: &ReferenceCompareRequest,
) -> Result<ReferenceComparisonReport, String> {
    let cand = decode_audio_file(cand_path)?;
    let (gl, gr) = cand.to_stereo();
    compare_rendered_to_reference_file(ref_path, &gl, &gr, cand.sample_rate, request, None)
}

/// Formats a [`ReferenceComparisonReport`] as a structured Markdown comparison report.
#[must_use]
pub fn format_reference_comparison_markdown(r: &ReferenceComparisonReport) -> String {
    let sc = &r.stem_comparison;
    let mode = if r.variable_tempo {
        "variable MasterTempoMap"
    } else {
        "constant"
    };
    let out = format!(
        "# Reference Audio Comparison Report\n\n\
         - **Reference**: `{}`\n\
         - **Grid**: {:.2} BPM ({mode}) | {:.2} beats/bar | {} bars compared @ {} Hz\n\
         - **Alignment**: ref offset `{:.3}s` | candidate offset `{:.3}s`\n\
         - **Overall Similarity Score**: **{:.1} / 100.0**\n\n\
         ### Master Loudness & Stereo Dynamics\n\n\
         | Metric | Reference | Candidate | Delta |\n| :--- | ---: | ---: | ---: |\n\
         | Integrated Loudness (LUFS) | {:.2} | {:.2} | {:+.2} dB |\n\
         | True Peak (dBTP) | {:.2} | {:.2} | {:+.2} dB |\n\
         | Crest Factor (dB) | {:.2} | {:.2} | {:+.2} dB |\n\
         | Stereo Width (S/M) | {:.2} | {:.2} | {:+.2} |\n\n\
         ### Multi-Stem & Sub-Bar Fidelity\n\n\
         | Dimension | Value |\n| :--- | ---: |\n\
         | Harmonic Chroma Similarity | {:.3} |\n\
         | Bass Chroma Similarity | {:.3} |\n\
         | Lead Chroma Similarity | {:.3} |\n\
         | Pad Chroma Similarity | {:.3} |\n\
         | Spectral Profile Similarity | {:.3} |\n\
         | Mean Drum Level Error | {:.2} dB |\n\
         | ISO Octave Spectral MAE | {:.2} dB |\n\
         | Bass 8th-Note Pitch Match | {:.1}% |\n\
         | Lead 8th-Note Pitch Match | {:.1}% |\n\
         | Lead Active-Bar Coverage | {:.1}% |\n\
         | Stem Envelope Correlations (D/B/L/P) | {:.2} / {:.2} / {:.2} / {:.2} |\n",
        r.reference_path,
        r.bpm,
        r.beats_per_bar,
        sc.bars_compared,
        r.sample_rate,
        r.applied_ref_offset_secs,
        r.applied_gen_offset_secs,
        sc.overall_score_100,
        r.ref_lufs,
        r.gen_lufs,
        r.lufs_delta_db,
        r.ref_true_peak_dbtp,
        r.gen_true_peak_dbtp,
        r.gen_true_peak_dbtp - r.ref_true_peak_dbtp,
        r.ref_crest_db,
        r.gen_crest_db,
        r.gen_crest_db - r.ref_crest_db,
        r.ref_stereo_width,
        r.gen_stereo_width,
        r.gen_stereo_width - r.ref_stereo_width,
        sc.mean_harmonic_similarity,
        sc.mean_bass_similarity,
        sc.mean_lead_similarity,
        sc.mean_pad_similarity,
        sc.mean_spectral_similarity,
        sc.mean_drum_error_db,
        sc.octave_spectral_mae_db,
        sc.bass_eighth_note_match * 100.0,
        sc.lead_eighth_note_match * 100.0,
        sc.lead_active_bar_coverage * 100.0,
        sc.drum_envelope_correlation,
        sc.bass_envelope_correlation,
        sc.lead_envelope_correlation,
        sc.pad_envelope_correlation,
    );
    let mut parts: Vec<String> = vec![out];
    if !r.tonal_band_deltas_db.is_empty() {
        parts.push("\n### ISO Octave Tonal Deltas (vs 1 kHz)\n\n| Band (Hz) | Ref (dB) | Cand (dB) | Delta (dB) |\n| ---: | ---: | ---: | ---: |\n".into());
        parts.extend(r.tonal_band_deltas_db.iter().map(|b| {
            format!(
                "| {:.1} | {:+.1} | {:+.1} | {:+.1} |\n",
                b.center_hz, b.ref_rel_db, b.gen_rel_db, b.delta_db
            )
        }));
    }
    if !sc.worst_bars.is_empty() {
        parts.push("\n### Lowest-Scoring Bars\n\n| Bar | Score | Harm | Bass | Lead | Pad | Spec | Bass Root (Ref/Cand) | Drums dB (Ref/Cand) |\n| ---: | ---: | ---: | ---: | ---: | ---: | ---: | :---: | :---: |\n".into());
        parts.extend(sc.worst_bars.iter().map(|wb| {
            format!(
                "| {} | {:.3} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | `{}` / `{}` | {:.1} / {:.1} |\n",
                wb.bar_number, wb.bar_score, wb.harmonic_similarity, wb.bass_similarity,
                wb.lead_similarity, wb.pad_similarity, wb.spectral_similarity,
                wb.ref_bass_root, wb.gen_bass_root, wb.ref_drums_db, wb.gen_drums_db,
            )
        }));
    }
    if !sc.suggested_sxs_windows.is_empty() {
        parts.push("\n### Suggested SxS Listening Windows\n\n| Label | Bars | Ref Start (s) | Cand Start (s) | Duration (s) | Mean Score |\n| :--- | :---: | ---: | ---: | ---: | ---: |\n".into());
        parts.extend(sc.suggested_sxs_windows.iter().map(|w| {
            format!(
                "| `{}` | {}–{} | {:.2} | {:.2} | {:.2} | {:.1} |\n",
                w.label,
                w.start_bar,
                w.end_bar,
                w.ref_start_secs,
                w.gen_start_secs,
                w.duration_secs,
                w.mean_score_100,
            )
        }));
    }
    parts.concat()
}
