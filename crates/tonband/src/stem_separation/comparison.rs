//! Bar-aligned multi-stem comparator, per-stem envelope correlation, 10-band ISO octave
//! spectral MAE, sub-bar 8th-note pitch-class matching, and `SxS` listening-window suggestion.

use alloc::{format, string::String, vec::Vec};
use core::f32::consts::SQRT_2;

use super::{
    AMP_TO_DB_SCALE, BAR_DRUM_PENALTY_SLOPE, BASS_MIDI_MAX, BASS_MIDI_MIN, BEATS_PER_BAR, DB_FLOOR,
    DEFAULT_STEM_SAMPLE_RATE_HZ, DRUM_ERROR_SPAN_DB, DRUM_ERROR_TOLERANCE_DB, EPSILON,
    HARM_MIDI_MAX, HARM_MIDI_MIN, LEAD_MIDI_MAX, LEAD_MIDI_MIN, MAX_WORST_BARS,
    MIN_ANALYSIS_SAMPLE_RATE_HZ, MIN_BAR_WINDOW_SAMPLES, PAD_MIDI_MAX, PAD_MIDI_MIN,
    PITCH_CLASS_COUNT, PITCH_CLASS_NAMES, POW_TO_DB_SCALE, REST_PITCH_CLASS_NAME,
    SECONDS_PER_MINUTE, SeparatedStems, WEIGHT_BASS, WEIGHT_DRUMS, WEIGHT_HARMONIC, WEIGHT_LEAD,
    WEIGHT_PAD, WEIGHT_SPECTRAL, compute_bar_spectral_profile, compute_goertzel_chroma,
    compute_goertzel_chroma_with_min_win, cosine_similarity, separate_functional_stems,
    types::{
        ACTIVE_LEAD_BAR_REL_GATE_DB, ACTIVE_STEM_ABS_FLOOR_DB, ACTIVE_STEM_REL_GATE_DB,
        ACTIVE_STEP_REL_GATE_DB, BarSampleWindow, BarStemComparison, GEN_LEAD_DROP_LIMIT_DB,
        ISO_OCTAVE_BAND_COUNT, ISO_OCTAVE_CENTERS_HZ, MIN_EIGHTH_STEPS_PER_BAR,
        MIN_SUBSTEP_CQT_SAMPLES, SXS_LABEL_ANCHOR_PREFIX, SXS_LABEL_LOWEST_SCORING,
        StemCompareConfig, StemComparisonReport, SuggestedSxsWindow,
    },
};
use crate::dsp::biquad::{BiquadCoeffs, Df2tBiquadState};

/// One-octave bandpass quality factor (`Q = sqrt(2)`).
const ONE_OCTAVE_BANDPASS_Q: f32 = SQRT_2;
/// Maximum normalized center frequency (`fc / sr`) for octave-band evaluation.
const OCTAVE_MAX_NYQUIST_RATIO: f32 = 0.47;
/// Dynamic range below the loudest ISO octave band included in loudness-matched spectral MAE.
const OCTAVE_ACTIVE_DYNAMIC_RANGE_DB: f32 = 54.0;
/// Clamp span below peak ISO octave band so digital silence in a missing band yields bounded MAE.
const OCTAVE_CLAMP_DYNAMIC_RANGE_DB: f32 = 60.0;
/// Minimum absolute octave-band level (dBFS) required to treat a band as active.
const OCTAVE_ABS_ACTIVE_FLOOR_DB: f32 = -96.0;
/// Minimum normalized chroma bin magnitude to report a pitched note instead of rest.
const MIN_DOMINANT_CHROMA_MAGNITUDE: f32 = 0.05;
/// Coefficient-of-variation threshold below which a bar-RMS envelope is steady/flat.
const STEADY_ENVELOPE_CV_EPS: f32 = 0.02;
/// Minimum active RMS amplitude to treat an envelope as non-silent.
const ACTIVE_ENVELOPE_RMS_FLOOR: f32 = 1e-4;
/// Maximum loudness offset magnitude (dB) compensated during lead active-bar coverage.
const MAX_MIX_GAIN_COMPENSATION_DB: f32 = 24.0;
/// Percentage scale converting `[0.0, 1.0]` scores to `[0.0, 100.0]`.
const SCORE_PERCENT_SCALE: f32 = 100.0;

#[must_use]
const fn sanitize_sample_rate(sample_rate: f32) -> f32 {
    if sample_rate.is_finite() {
        sample_rate.max(MIN_ANALYSIS_SAMPLE_RATE_HZ)
    } else {
        DEFAULT_STEM_SAMPLE_RATE_HZ
    }
}

#[must_use]
fn rms_linear(signal: &[f32]) -> f32 {
    if signal.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = signal.iter().map(|&x| x * x).sum();
    libm::sqrtf(sum_sq / (signal.len() as f32))
}

#[must_use]
fn linear_to_dbfs(rms: f32) -> f32 {
    if rms <= EPSILON {
        DB_FLOOR
    } else {
        AMP_TO_DB_SCALE * libm::log10f(rms)
    }
}

#[must_use]
fn rms_dbfs(signal: &[f32]) -> f32 {
    linear_to_dbfs(rms_linear(signal))
}

#[must_use]
fn dominant_pitch_class_index(chroma: &[f32; PITCH_CLASS_COUNT]) -> Option<usize> {
    let mut best_idx = 0;
    let mut best_val = 0.0_f32;
    for (idx, &val) in chroma.iter().enumerate() {
        if val > best_val {
            best_val = val;
            best_idx = idx;
        }
    }
    if best_val <= MIN_DOMINANT_CHROMA_MAGNITUDE {
        None
    } else {
        Some(best_idx)
    }
}

#[must_use]
fn dominant_pitch_class_name(chroma: &[f32; PITCH_CLASS_COUNT]) -> String {
    dominant_pitch_class_index(chroma).map_or_else(
        || REST_PITCH_CLASS_NAME.into(),
        |idx| PITCH_CLASS_NAMES[idx].into(),
    )
}

/// Computes absolute 10-band ISO octave levels in dBFS (`31.5 Hz .. 16 kHz`) across a mono buffer.
///
/// Bands at or above `0.47 * sample_rate` report `DB_FLOOR` (`-120.0 dBFS`).
#[must_use]
pub fn compute_iso_octave_band_levels_db(
    signal: &[f32],
    sample_rate: f32,
) -> [f32; ISO_OCTAVE_BAND_COUNT] {
    let mut out = [DB_FLOOR; ISO_OCTAVE_BAND_COUNT];
    if signal.is_empty() {
        return out;
    }
    let sr = sanitize_sample_rate(sample_rate);
    let nyquist_cap = OCTAVE_MAX_NYQUIST_RATIO * sr;
    let inv_len = 1.0 / (signal.len() as f64);

    for (idx, &center_hz) in ISO_OCTAVE_CENTERS_HZ.iter().enumerate() {
        if center_hz >= nyquist_cap {
            continue;
        }
        let coeffs = BiquadCoeffs::bandpass(sr, center_hz, ONE_OCTAVE_BANDPASS_Q);
        let mut state = Df2tBiquadState::new();
        let mut energy = 0.0_f64;
        for &sample in signal {
            let y = f64::from(state.process(sample, &coeffs));
            energy += y * y;
        }
        let mean_power = (energy * inv_len) as f32;
        out[idx] = if mean_power <= EPSILON * EPSILON {
            DB_FLOOR
        } else {
            (POW_TO_DB_SCALE * libm::log10f(mean_power)).max(DB_FLOOR)
        };
    }
    out
}

/// Computes loudness-matched 10-band ISO octave spectral MAE in dB (`0.0 dB` for pure gain shifts).
#[must_use]
fn compute_octave_spectral_mae_db(
    ref_mono: &[f32],
    gen_mono: &[f32],
    windows: &[BarSampleWindow],
    sample_rate: f32,
) -> f32 {
    let sr = sanitize_sample_rate(sample_rate);
    let nyquist_cap = OCTAVE_MAX_NYQUIST_RATIO * sr;
    let mut ref_levels = [DB_FLOOR; ISO_OCTAVE_BAND_COUNT];
    let mut gen_levels = [DB_FLOOR; ISO_OCTAVE_BAND_COUNT];
    let mut valid_band = [false; ISO_OCTAVE_BAND_COUNT];

    for (idx, &center_hz) in ISO_OCTAVE_CENTERS_HZ.iter().enumerate() {
        if center_hz >= nyquist_cap {
            continue;
        }
        valid_band[idx] = true;
        let coeffs = BiquadCoeffs::bandpass(sr, center_hz, ONE_OCTAVE_BANDPASS_Q);
        let mut ref_state = Df2tBiquadState::new();
        let mut gen_state = Df2tBiquadState::new();
        let mut ref_energy = 0.0_f64;
        let mut gen_energy = 0.0_f64;
        let mut ref_count = 0_usize;
        let mut gen_count = 0_usize;

        for win in windows {
            let rs = &ref_mono[win.ref_start..win.ref_end];
            for &s in rs {
                let y = f64::from(ref_state.process(s, &coeffs));
                ref_energy += y * y;
            }
            ref_count += rs.len();

            let gs = &gen_mono[win.gen_start..win.gen_end];
            for &s in gs {
                let y = f64::from(gen_state.process(s, &coeffs));
                gen_energy += y * y;
            }
            gen_count += gs.len();
        }

        if ref_count > 0 {
            let p = (ref_energy / (ref_count as f64)) as f32;
            if p > EPSILON * EPSILON {
                ref_levels[idx] = (POW_TO_DB_SCALE * libm::log10f(p)).max(DB_FLOOR);
            }
        }
        if gen_count > 0 {
            let p = (gen_energy / (gen_count as f64)) as f32;
            if p > EPSILON * EPSILON {
                gen_levels[idx] = (POW_TO_DB_SCALE * libm::log10f(p)).max(DB_FLOOR);
            }
        }
    }

    let ref_peak = ref_levels.iter().copied().fold(DB_FLOOR, f32::max);
    let gen_peak = gen_levels.iter().copied().fold(DB_FLOOR, f32::max);
    if ref_peak <= OCTAVE_ABS_ACTIVE_FLOOR_DB && gen_peak <= OCTAVE_ABS_ACTIVE_FLOOR_DB {
        return 0.0;
    }

    let ref_clamp_floor = ref_peak - OCTAVE_CLAMP_DYNAMIC_RANGE_DB;
    let gen_clamp_floor = gen_peak - OCTAVE_CLAMP_DYNAMIC_RANGE_DB;
    let mut active_pairs: Vec<(f32, f32)> = Vec::with_capacity(ISO_OCTAVE_BAND_COUNT);
    for idx in 0..ISO_OCTAVE_BAND_COUNT {
        if !valid_band[idx] {
            continue;
        }
        let r_db = ref_levels[idx];
        let g_db = gen_levels[idx];
        let r_active = r_db > OCTAVE_ABS_ACTIVE_FLOOR_DB
            && (ref_peak - r_db) <= OCTAVE_ACTIVE_DYNAMIC_RANGE_DB;
        let g_active = g_db > OCTAVE_ABS_ACTIVE_FLOOR_DB
            && (gen_peak - g_db) <= OCTAVE_ACTIVE_DYNAMIC_RANGE_DB;
        if r_active || g_active {
            active_pairs.push((r_db.max(ref_clamp_floor), g_db.max(gen_clamp_floor)));
        }
    }

    if active_pairs.is_empty() {
        return 0.0;
    }
    let inv = 1.0 / (active_pairs.len() as f32);
    let ref_mean: f32 = active_pairs.iter().map(|&(r, _)| r).sum::<f32>() * inv;
    let gen_mean: f32 = active_pairs.iter().map(|&(_, g)| g).sum::<f32>() * inv;
    let abs_sum: f32 = active_pairs
        .iter()
        .map(|&(r, g)| ((g - gen_mean) - (r - ref_mean)).abs())
        .sum();
    abs_sum * inv
}

/// Pearson correlation across active bars, handling steady non-silent stems without `0/0` NaNs.
#[must_use]
fn pearson_envelope_correlation(ref_rms: &[f32], gen_rms: &[f32]) -> f32 {
    let n = ref_rms.len().min(gen_rms.len());
    if n == 0 {
        return 0.0;
    }
    let peak_ref_db = ref_rms
        .iter()
        .copied()
        .map(linear_to_dbfs)
        .fold(DB_FLOOR, f32::max);
    let peak_gen_db = gen_rms
        .iter()
        .copied()
        .map(linear_to_dbfs)
        .fold(DB_FLOOR, f32::max);
    if peak_ref_db <= ACTIVE_STEM_ABS_FLOOR_DB && peak_gen_db <= ACTIVE_STEM_ABS_FLOOR_DB {
        return 1.0;
    }
    if peak_ref_db <= ACTIVE_STEM_ABS_FLOOR_DB || peak_gen_db <= ACTIVE_STEM_ABS_FLOOR_DB {
        return 0.0;
    }

    let ref_gate_db = (peak_ref_db - ACTIVE_STEM_REL_GATE_DB).max(ACTIVE_STEM_ABS_FLOOR_DB);
    let gen_gate_db = (peak_gen_db - ACTIVE_STEM_REL_GATE_DB).max(ACTIVE_STEM_ABS_FLOOR_DB);

    let mut xs = Vec::with_capacity(n);
    let mut ys = Vec::with_capacity(n);
    for i in 0..n {
        let r = ref_rms[i];
        let g = gen_rms[i];
        if linear_to_dbfs(r) >= ref_gate_db || linear_to_dbfs(g) >= gen_gate_db {
            xs.push(r);
            ys.push(g);
        }
    }
    if xs.is_empty() {
        return 0.0;
    }
    if xs.len() == 1 {
        return if xs[0] > ACTIVE_ENVELOPE_RMS_FLOOR && ys[0] > ACTIVE_ENVELOPE_RMS_FLOOR {
            1.0
        } else {
            0.0
        };
    }

    let inv_k = 1.0 / (xs.len() as f32);
    let mean_x = xs.iter().sum::<f32>() * inv_k;
    let mean_y = ys.iter().sum::<f32>() * inv_k;
    if mean_x <= EPSILON || mean_y <= EPSILON {
        return 0.0;
    }

    let mut cov = 0.0_f32;
    let mut var_x = 0.0_f32;
    let mut var_y = 0.0_f32;
    for (&x, &y) in xs.iter().zip(&ys) {
        let dx = x - mean_x;
        let dy = y - mean_y;
        cov += dx * dy;
        var_x += dx * dx;
        var_y += dy * dy;
    }
    let std_x = libm::sqrtf(var_x * inv_k);
    let std_y = libm::sqrtf(var_y * inv_k);
    let cv_x = std_x / mean_x;
    let cv_y = std_y / mean_y;

    if cv_x <= STEADY_ENVELOPE_CV_EPS && cv_y <= STEADY_ENVELOPE_CV_EPS {
        return cosine_similarity(&xs, &ys).clamp(-1.0, 1.0);
    }
    if cv_x <= EPSILON || cv_y <= EPSILON {
        return 0.0;
    }
    let denom = libm::sqrtf(var_x * var_y);
    if denom <= EPSILON {
        0.0
    } else {
        (cov / denom).clamp(-1.0, 1.0)
    }
}

struct SubstepPitchSpec<'a> {
    ref_stem: &'a [f32],
    gen_stem: &'a [f32],
    windows: &'a [BarSampleWindow],
    sample_rate: f32,
    midi_min: i32,
    midi_max: i32,
}

/// Computes sub-bar 8th-note dominant pitch-class match rate (`0.0..=1.0`) across active steps.
#[must_use]
fn compute_eighth_note_pitch_match(spec: &SubstepPitchSpec<'_>) -> f32 {
    let mut step_bounds: Vec<(usize, usize, usize, usize, f32, f32)> = Vec::new();
    let mut peak_ref_db = DB_FLOOR;
    let mut peak_gen_db = DB_FLOOR;

    for win in spec.windows {
        let steps = win.eighth_steps.max(MIN_EIGHTH_STEPS_PER_BAR);
        let r_span = win.ref_end.saturating_sub(win.ref_start);
        let g_span = win.gen_end.saturating_sub(win.gen_start);
        for s in 0..steps {
            let rs0 = win.ref_start + (s * r_span) / steps;
            let rs1 = win.ref_start + ((s + 1) * r_span) / steps;
            let gs0 = win.gen_start + (s * g_span) / steps;
            let gs1 = win.gen_start + ((s + 1) * g_span) / steps;
            if rs1.saturating_sub(rs0) < MIN_SUBSTEP_CQT_SAMPLES
                || gs1.saturating_sub(gs0) < MIN_SUBSTEP_CQT_SAMPLES
            {
                continue;
            }
            let r_db = rms_dbfs(&spec.ref_stem[rs0..rs1]);
            let g_db = rms_dbfs(&spec.gen_stem[gs0..gs1]);
            peak_ref_db = peak_ref_db.max(r_db);
            peak_gen_db = peak_gen_db.max(g_db);
            step_bounds.push((rs0, rs1, gs0, gs1, r_db, g_db));
        }
    }

    if step_bounds.is_empty() {
        return 0.0;
    }
    if peak_ref_db <= ACTIVE_STEM_ABS_FLOOR_DB && peak_gen_db <= ACTIVE_STEM_ABS_FLOOR_DB {
        return 1.0;
    }
    if peak_ref_db <= ACTIVE_STEM_ABS_FLOOR_DB || peak_gen_db <= ACTIVE_STEM_ABS_FLOOR_DB {
        return 0.0;
    }

    let ref_gate = (peak_ref_db - ACTIVE_STEP_REL_GATE_DB).max(ACTIVE_STEM_ABS_FLOOR_DB);
    let gen_gate = (peak_gen_db - ACTIVE_STEP_REL_GATE_DB).max(ACTIVE_STEM_ABS_FLOOR_DB);

    let mut active_steps = 0_usize;
    let mut matched_steps = 0_usize;
    for &(rs0, rs1, gs0, gs1, r_db, g_db) in &step_bounds {
        let r_active = r_db >= ref_gate;
        let g_active = g_db >= gen_gate;
        if !r_active && !g_active {
            continue;
        }
        let ref_pc = if r_active {
            let ch = compute_goertzel_chroma_with_min_win(
                &spec.ref_stem[rs0..rs1],
                spec.sample_rate,
                spec.midi_min,
                spec.midi_max,
                MIN_SUBSTEP_CQT_SAMPLES,
            );
            dominant_pitch_class_index(&ch)
        } else {
            None
        };
        let gen_pc = if g_active {
            let ch = compute_goertzel_chroma_with_min_win(
                &spec.gen_stem[gs0..gs1],
                spec.sample_rate,
                spec.midi_min,
                spec.midi_max,
                MIN_SUBSTEP_CQT_SAMPLES,
            );
            dominant_pitch_class_index(&ch)
        } else {
            None
        };
        if ref_pc.is_none() && gen_pc.is_none() {
            continue;
        }
        active_steps += 1;
        if ref_pc.is_some() && ref_pc == gen_pc {
            matched_steps += 1;
        }
    }

    if active_steps == 0 {
        1.0
    } else {
        (matched_steps as f32) / (active_steps as f32)
    }
}

/// Computes fraction of reference-lead-active bars where generated lead is also active (`0.0..=1.0`).
#[must_use]
fn compute_lead_active_bar_coverage(
    ref_lead_rms: &[f32],
    gen_lead_rms: &[f32],
    mix_gain_delta_db: f32,
) -> f32 {
    let n = ref_lead_rms.len().min(gen_lead_rms.len());
    if n == 0 {
        return 0.0;
    }
    let ref_dbs: Vec<f32> = ref_lead_rms.iter().copied().map(linear_to_dbfs).collect();
    let max_ref_db = ref_dbs.iter().copied().fold(DB_FLOOR, f32::max);
    if max_ref_db <= ACTIVE_STEM_ABS_FLOOR_DB {
        return 1.0;
    }
    let ref_gate = (max_ref_db - ACTIVE_LEAD_BAR_REL_GATE_DB).max(ACTIVE_STEM_ABS_FLOOR_DB);
    let comp_db =
        mix_gain_delta_db.clamp(-MAX_MIX_GAIN_COMPENSATION_DB, MAX_MIX_GAIN_COMPENSATION_DB);

    let mut ref_active_count = 0_usize;
    let mut covered_count = 0_usize;
    for i in 0..n {
        let r_db = ref_dbs[i];
        if r_db >= ref_gate {
            ref_active_count += 1;
            let g_db = linear_to_dbfs(gen_lead_rms[i]);
            let min_expected_gen =
                (r_db + comp_db - GEN_LEAD_DROP_LIMIT_DB).max(ACTIVE_STEM_ABS_FLOOR_DB);
            if g_db > ACTIVE_STEM_ABS_FLOOR_DB && g_db >= min_expected_gen {
                covered_count += 1;
            }
        }
    }
    if ref_active_count == 0 {
        1.0
    } else {
        (covered_count as f32) / (ref_active_count as f32)
    }
}

/// Builds suggested contiguous `SxS` listening windows (structural anchors + lowest-scoring span).
#[must_use]
fn build_suggested_sxs_windows(
    windows: &[BarSampleWindow],
    bar_scores_100: &[f32],
    sample_rate: f32,
    sxs_window_bars: usize,
    max_sxs_windows: usize,
) -> Vec<SuggestedSxsWindow> {
    let n_bars = windows.len().min(bar_scores_100.len());
    if n_bars == 0 || max_sxs_windows == 0 {
        return Vec::new();
    }
    let sr_f64 = f64::from(sanitize_sample_rate(sample_rate));
    let win_len = sxs_window_bars.max(1).min(n_bars);
    let max_start = n_bars - win_len;
    let inv_win = 1.0 / (win_len as f32);

    let span_scores: Vec<f32> = (0..=max_start)
        .map(|start| bar_scores_100[start..start + win_len].iter().sum::<f32>() * inv_win)
        .collect();

    let mut worst_start = 0_usize;
    let mut worst_score = span_scores[0];
    for (idx, &score) in span_scores.iter().enumerate().skip(1) {
        if score < worst_score {
            worst_score = score;
            worst_start = idx;
        }
    }

    let mut chosen: Vec<(usize, bool)> = Vec::with_capacity(max_sxs_windows);
    chosen.push((worst_start, true));

    let anchor_slots = max_sxs_windows.saturating_sub(1);
    if anchor_slots > 0 && max_start > 0 {
        let candidate_count = anchor_slots.min(max_start);
        for slot in 0..candidate_count {
            let pos = if candidate_count == 1 {
                if worst_start == 0 { max_start } else { 0 }
            } else {
                (slot * max_start) / (candidate_count - 1)
            };
            if chosen.iter().all(|&(existing, _)| existing != pos) {
                chosen.push((pos, false));
            }
        }
        // Fill any deduplicated anchor slot with the most distant unselected start index.
        while chosen.len() < max_sxs_windows.min(max_start + 1) {
            let mut best_cand = None;
            let mut best_min_dist = 0_usize;
            for cand in 0..=max_start {
                if chosen.iter().any(|&(existing, _)| existing == cand) {
                    continue;
                }
                let min_dist = chosen
                    .iter()
                    .map(|&(existing, _)| cand.abs_diff(existing))
                    .fold(usize::MAX, usize::min);
                if min_dist > best_min_dist || best_cand.is_none() {
                    best_min_dist = min_dist;
                    best_cand = Some(cand);
                }
            }
            let Some(next_pos) = best_cand else {
                break;
            };
            chosen.push((next_pos, false));
        }
    }

    chosen.sort_unstable_by_key(|&(start, _)| start);
    let mut anchor_idx = 0_usize;
    chosen
        .into_iter()
        .map(|(start, is_worst)| {
            let end_idx = start + win_len - 1;
            let label = if is_worst {
                SXS_LABEL_LOWEST_SCORING.into()
            } else {
                anchor_idx += 1;
                format!("{SXS_LABEL_ANCHOR_PREFIX}{anchor_idx}")
            };
            let ref_start_secs = (windows[start].ref_start as f64) / sr_f64;
            let ref_end_secs = (windows[end_idx].ref_end as f64) / sr_f64;
            let gen_start_secs = (windows[start].gen_start as f64) / sr_f64;
            SuggestedSxsWindow {
                label,
                start_bar: start + 1,
                end_bar: end_idx + 1,
                ref_start_secs,
                gen_start_secs,
                duration_secs: (ref_end_secs - ref_start_secs).max(0.0),
                mean_score_100: span_scores[start].clamp(0.0, SCORE_PERCENT_SCALE),
            }
        })
        .collect()
}

struct StemBarEnvelopes {
    ref_drums: Vec<f32>,
    gen_drums: Vec<f32>,
    ref_bass: Vec<f32>,
    gen_bass: Vec<f32>,
    ref_lead: Vec<f32>,
    gen_lead: Vec<f32>,
    ref_pads: Vec<f32>,
    gen_pads: Vec<f32>,
    ref_full_sq: f64,
    gen_full_sq: f64,
    ref_full_len: usize,
    gen_full_len: usize,
}

impl StemBarEnvelopes {
    fn with_capacity(n_bars: usize) -> Self {
        Self {
            ref_drums: Vec::with_capacity(n_bars),
            gen_drums: Vec::with_capacity(n_bars),
            ref_bass: Vec::with_capacity(n_bars),
            gen_bass: Vec::with_capacity(n_bars),
            ref_lead: Vec::with_capacity(n_bars),
            gen_lead: Vec::with_capacity(n_bars),
            ref_pads: Vec::with_capacity(n_bars),
            gen_pads: Vec::with_capacity(n_bars),
            ref_full_sq: 0.0,
            gen_full_sq: 0.0,
            ref_full_len: 0,
            gen_full_len: 0,
        }
    }

    fn push_bar(
        &mut self,
        ref_stems: &SeparatedStems,
        gen_stems: &SeparatedStems,
        w: BarSampleWindow,
    ) {
        self.ref_drums
            .push(rms_linear(&ref_stems.drums[w.ref_start..w.ref_end]));
        self.gen_drums
            .push(rms_linear(&gen_stems.drums[w.gen_start..w.gen_end]));
        self.ref_bass
            .push(rms_linear(&ref_stems.bass[w.ref_start..w.ref_end]));
        self.gen_bass
            .push(rms_linear(&gen_stems.bass[w.gen_start..w.gen_end]));
        self.ref_lead
            .push(rms_linear(&ref_stems.lead[w.ref_start..w.ref_end]));
        self.gen_lead
            .push(rms_linear(&gen_stems.lead[w.gen_start..w.gen_end]));
        self.ref_pads
            .push(rms_linear(&ref_stems.pads[w.ref_start..w.ref_end]));
        self.gen_pads
            .push(rms_linear(&gen_stems.pads[w.gen_start..w.gen_end]));
        for &s in &ref_stems.mono_full[w.ref_start..w.ref_end] {
            self.ref_full_sq += f64::from(s) * f64::from(s);
        }
        for &s in &gen_stems.mono_full[w.gen_start..w.gen_end] {
            self.gen_full_sq += f64::from(s) * f64::from(s);
        }
        self.ref_full_len += w.ref_end - w.ref_start;
        self.gen_full_len += w.gen_end - w.gen_start;
    }

    #[must_use]
    fn mix_gain_delta_db(&self) -> f32 {
        if self.ref_full_len == 0 || self.gen_full_len == 0 {
            return 0.0;
        }
        let r_rms = libm::sqrt(self.ref_full_sq / (self.ref_full_len as f64)) as f32;
        let g_rms = libm::sqrt(self.gen_full_sq / (self.gen_full_len as f64)) as f32;
        if r_rms <= EPSILON || g_rms <= EPSILON {
            0.0
        } else {
            linear_to_dbfs(g_rms) - linear_to_dbfs(r_rms)
        }
    }
}

#[must_use]
fn chroma_similarity(a: &[f32; PITCH_CLASS_COUNT], b: &[f32; PITCH_CLASS_COUNT]) -> f32 {
    let a_silent = a.iter().all(|&v| v <= EPSILON);
    let b_silent = b.iter().all(|&v| v <= EPSILON);
    match (a_silent, b_silent) {
        (true, true) => 1.0,
        (true, false) | (false, true) => 0.0,
        (false, false) => cosine_similarity(a, b).max(0.0),
    }
}

fn evaluate_single_bar(
    bar_index: usize,
    win: BarSampleWindow,
    ref_stems: &SeparatedStems,
    gen_stems: &SeparatedStems,
    sr: f32,
) -> (BarStemComparison, f32, f32) {
    let (r0, r1, g0, g1) = (win.ref_start, win.ref_end, win.gen_start, win.gen_end);
    let ref_harm_ch = compute_goertzel_chroma(
        &ref_stems.mono_full[r0..r1],
        sr,
        HARM_MIDI_MIN,
        HARM_MIDI_MAX,
    );
    let gen_harm_ch = compute_goertzel_chroma(
        &gen_stems.mono_full[g0..g1],
        sr,
        HARM_MIDI_MIN,
        HARM_MIDI_MAX,
    );
    let ref_bass_ch =
        compute_goertzel_chroma(&ref_stems.bass[r0..r1], sr, BASS_MIDI_MIN, BASS_MIDI_MAX);
    let gen_bass_ch =
        compute_goertzel_chroma(&gen_stems.bass[g0..g1], sr, BASS_MIDI_MIN, BASS_MIDI_MAX);
    let ref_pad_ch =
        compute_goertzel_chroma(&ref_stems.pads[r0..r1], sr, PAD_MIDI_MIN, PAD_MIDI_MAX);
    let gen_pad_ch =
        compute_goertzel_chroma(&gen_stems.pads[g0..g1], sr, PAD_MIDI_MIN, PAD_MIDI_MAX);
    let ref_lead_ch =
        compute_goertzel_chroma(&ref_stems.lead[r0..r1], sr, LEAD_MIDI_MIN, LEAD_MIDI_MAX);
    let gen_lead_ch =
        compute_goertzel_chroma(&gen_stems.lead[g0..g1], sr, LEAD_MIDI_MIN, LEAD_MIDI_MAX);
    let ref_spec = compute_bar_spectral_profile(&ref_stems.mono_full[r0..r1], sr);
    let gen_spec = compute_bar_spectral_profile(&gen_stems.mono_full[g0..g1], sr);

    let h_sim = chroma_similarity(&ref_harm_ch, &gen_harm_ch);
    let b_sim = chroma_similarity(&ref_bass_ch, &gen_bass_ch);
    let l_sim = chroma_similarity(&ref_lead_ch, &gen_lead_ch);
    let p_sim = chroma_similarity(&ref_pad_ch, &gen_pad_ch);
    let s_sim = cosine_similarity(&ref_spec, &gen_spec).max(0.0);

    let ref_d_db = rms_dbfs(&ref_stems.drums[r0..r1]);
    let gen_d_db = rms_dbfs(&gen_stems.drums[g0..g1]);
    let drum_err = (gen_d_db - ref_d_db).abs();
    let weighted_pitched = WEIGHT_HARMONIC * h_sim
        + WEIGHT_BASS * b_sim
        + WEIGHT_LEAD * l_sim
        + WEIGHT_PAD * p_sim
        + WEIGHT_SPECTRAL * s_sim;
    let bar_score =
        weighted_pitched - BAR_DRUM_PENALTY_SLOPE * (drum_err - DRUM_ERROR_TOLERANCE_DB).max(0.0);
    let bar_drum_score =
        (1.0 - (drum_err - DRUM_ERROR_TOLERANCE_DB).max(0.0) / DRUM_ERROR_SPAN_DB).clamp(0.0, 1.0);
    let bar_score_100 = SCORE_PERCENT_SCALE * (weighted_pitched + WEIGHT_DRUMS * bar_drum_score);

    (
        BarStemComparison {
            bar_number: bar_index + 1,
            bar_score,
            harmonic_similarity: h_sim,
            bass_similarity: b_sim,
            lead_similarity: l_sim,
            pad_similarity: p_sim,
            spectral_similarity: s_sim,
            ref_drums_db: ref_d_db,
            gen_drums_db: gen_d_db,
            ref_bass_root: dominant_pitch_class_name(&ref_bass_ch),
            gen_bass_root: dominant_pitch_class_name(&gen_bass_ch),
        },
        drum_err,
        bar_score_100,
    )
}

/// Compares pre-sliced aligned bar windows across reference and candidate stereo buffers.
///
/// Used directly by both [`compare_master_buffers_by_bar_with_config`] (constant tempo) and
/// variable-BPM tempo-map slicing (`MasterTempoMap`).
#[must_use]
pub fn compare_master_buffers_by_windows(
    ref_stereo: (&[f32], &[f32]),
    gen_stereo: (&[f32], &[f32]),
    sample_rate: f32,
    windows: &[BarSampleWindow],
    sxs_window_bars: usize,
    max_sxs_windows: usize,
) -> StemComparisonReport {
    let sr = sanitize_sample_rate(sample_rate);
    let ref_stems = separate_functional_stems(ref_stereo.0, ref_stereo.1, sr);
    let gen_stems = separate_functional_stems(gen_stereo.0, gen_stereo.1, sr);

    let valid_windows: Vec<BarSampleWindow> = windows
        .iter()
        .copied()
        .filter_map(|w| {
            let r1 = w.ref_end.min(ref_stems.mono_full.len());
            let g1 = w.gen_end.min(gen_stems.mono_full.len());
            if r1.saturating_sub(w.ref_start) >= MIN_BAR_WINDOW_SAMPLES
                && g1.saturating_sub(w.gen_start) >= MIN_BAR_WINDOW_SAMPLES
            {
                Some(BarSampleWindow {
                    ref_start: w.ref_start,
                    ref_end: r1,
                    gen_start: w.gen_start,
                    gen_end: g1,
                    eighth_steps: w.eighth_steps.max(MIN_EIGHTH_STEPS_PER_BAR),
                })
            } else {
                None
            }
        })
        .collect();

    let n_bars = valid_windows.len();
    if n_bars == 0 {
        return StemComparisonReport::empty();
    }

    let mut bar_reports = Vec::with_capacity(n_bars);
    let mut bar_scores_100 = Vec::with_capacity(n_bars);
    let mut envelopes = StemBarEnvelopes::with_capacity(n_bars);
    let (mut sum_harm, mut sum_bass, mut sum_lead, mut sum_pad, mut sum_spec, mut sum_drum_err) =
        (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);

    for (b, &win) in valid_windows.iter().enumerate() {
        let (bar_cmp, drum_err, score_100) =
            evaluate_single_bar(b, win, &ref_stems, &gen_stems, sr);
        sum_harm += bar_cmp.harmonic_similarity;
        sum_bass += bar_cmp.bass_similarity;
        sum_lead += bar_cmp.lead_similarity;
        sum_pad += bar_cmp.pad_similarity;
        sum_spec += bar_cmp.spectral_similarity;
        sum_drum_err += drum_err;
        envelopes.push_bar(&ref_stems, &gen_stems, win);
        bar_scores_100.push(score_100);
        bar_reports.push(bar_cmp);
    }

    let inv_bars = 1.0 / (n_bars as f32);
    let (mean_harm, mean_bass, mean_lead, mean_pad, mean_spec, mean_drum_err) = (
        sum_harm * inv_bars,
        sum_bass * inv_bars,
        sum_lead * inv_bars,
        sum_pad * inv_bars,
        sum_spec * inv_bars,
        sum_drum_err * inv_bars,
    );
    let drum_score = (1.0
        - (mean_drum_err - DRUM_ERROR_TOLERANCE_DB).max(0.0) / DRUM_ERROR_SPAN_DB)
        .clamp(0.0, 1.0);
    let overall_score_100 = SCORE_PERCENT_SCALE
        * (WEIGHT_HARMONIC * mean_harm
            + WEIGHT_BASS * mean_bass
            + WEIGHT_LEAD * mean_lead
            + WEIGHT_PAD * mean_pad
            + WEIGHT_SPECTRAL * mean_spec
            + WEIGHT_DRUMS * drum_score);

    let octave_spectral_mae_db = compute_octave_spectral_mae_db(
        &ref_stems.mono_full,
        &gen_stems.mono_full,
        &valid_windows,
        sr,
    );
    let bass_eighth_note_match = compute_eighth_note_pitch_match(&SubstepPitchSpec {
        ref_stem: &ref_stems.bass,
        gen_stem: &gen_stems.bass,
        windows: &valid_windows,
        sample_rate: sr,
        midi_min: BASS_MIDI_MIN,
        midi_max: BASS_MIDI_MAX,
    });
    let lead_eighth_note_match = compute_eighth_note_pitch_match(&SubstepPitchSpec {
        ref_stem: &ref_stems.lead,
        gen_stem: &gen_stems.lead,
        windows: &valid_windows,
        sample_rate: sr,
        midi_min: LEAD_MIDI_MIN,
        midi_max: LEAD_MIDI_MAX,
    });
    let lead_active_bar_coverage = compute_lead_active_bar_coverage(
        &envelopes.ref_lead,
        &envelopes.gen_lead,
        envelopes.mix_gain_delta_db(),
    );
    let suggested_sxs_windows = build_suggested_sxs_windows(
        &valid_windows,
        &bar_scores_100,
        sr,
        sxs_window_bars,
        max_sxs_windows,
    );

    bar_reports.sort_unstable_by(|a, b| a.bar_score.total_cmp(&b.bar_score));
    bar_reports.truncate(MAX_WORST_BARS);

    StemComparisonReport {
        bars_compared: n_bars,
        overall_score_100,
        mean_harmonic_similarity: mean_harm,
        mean_bass_similarity: mean_bass,
        mean_lead_similarity: mean_lead,
        mean_pad_similarity: mean_pad,
        mean_spectral_similarity: mean_spec,
        mean_drum_error_db: mean_drum_err,
        drum_envelope_correlation: pearson_envelope_correlation(
            &envelopes.ref_drums,
            &envelopes.gen_drums,
        ),
        bass_envelope_correlation: pearson_envelope_correlation(
            &envelopes.ref_bass,
            &envelopes.gen_bass,
        ),
        lead_envelope_correlation: pearson_envelope_correlation(
            &envelopes.ref_lead,
            &envelopes.gen_lead,
        ),
        pad_envelope_correlation: pearson_envelope_correlation(
            &envelopes.ref_pads,
            &envelopes.gen_pads,
        ),
        octave_spectral_mae_db,
        bass_eighth_note_match,
        lead_eighth_note_match,
        lead_active_bar_coverage,
        suggested_sxs_windows,
        worst_bars: bar_reports,
    }
}

/// Compares a reference stereo buffer against a rendered stereo buffer bar-by-bar using [`StemCompareConfig`].
#[must_use]
pub fn compare_master_buffers_by_bar_with_config(
    ref_left: &[f32],
    ref_right: &[f32],
    gen_left: &[f32],
    gen_right: &[f32],
    sample_rate: f32,
    config: StemCompareConfig,
) -> StemComparisonReport {
    let sr = sanitize_sample_rate(sample_rate);
    let sr_f64 = f64::from(sr);
    let ref_len = ref_left.len().min(ref_right.len());
    let gen_len = gen_left.len().min(gen_right.len());

    let bar_secs = (SECONDS_PER_MINUTE / config.sanitized_bpm()) * config.sanitized_beats_per_bar();
    let bar_samples_f64 = bar_secs * sr_f64;
    let min_bar_f64 = MIN_BAR_WINDOW_SAMPLES as f64;
    let step_samples_f64 = bar_samples_f64.max(min_bar_f64);

    let ref_off_secs = if config.ref_offset_secs.is_finite() {
        config.ref_offset_secs.max(0.0)
    } else {
        0.0
    };
    let gen_off_secs = if config.gen_offset_secs.is_finite() {
        config.gen_offset_secs.max(0.0)
    } else {
        0.0
    };

    let ref_start_base = (libm::round(ref_off_secs * sr_f64) as usize).min(ref_len);
    let gen_start_base = (libm::round(gen_off_secs * sr_f64) as usize).min(gen_len);
    let eighth_steps = config.eighth_steps_per_bar();

    // Use exact cumulative fractional-sample rounding so non-integer bar durations (`3/4`, `7/8`,
    // odd BPMs) never accumulate drift over long arrangements.
    let mut windows = Vec::new();
    let mut b = 0_usize;
    loop {
        let r0 = ref_start_base + (libm::round((b as f64) * step_samples_f64) as usize);
        let r1 = ref_start_base + (libm::round(((b + 1) as f64) * step_samples_f64) as usize);
        let g0 = gen_start_base + (libm::round((b as f64) * step_samples_f64) as usize);
        let g1 = gen_start_base + (libm::round(((b + 1) as f64) * step_samples_f64) as usize);
        if r1 > ref_len || g1 > gen_len {
            break;
        }
        if r1.saturating_sub(r0) < MIN_BAR_WINDOW_SAMPLES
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

    compare_master_buffers_by_windows(
        (ref_left, ref_right),
        (gen_left, gen_right),
        sr,
        &windows,
        config.sxs_window_bars,
        config.max_sxs_windows,
    )
}

/// Convenience alias delegating to [`compare_master_buffers_by_bar_with_config`] for paired stereo slices.
#[must_use]
pub fn compare_master_buffers_by_bar_with_options(
    ref_stereo: (&[f32], &[f32]),
    gen_stereo: (&[f32], &[f32]),
    sample_rate: f32,
    bpm: f64,
    beats_per_bar: f64,
    ref_offset_secs: f64,
    gen_offset_secs: f64,
) -> StemComparisonReport {
    compare_master_buffers_by_bar_with_config(
        ref_stereo.0,
        ref_stereo.1,
        gen_stereo.0,
        gen_stereo.1,
        sample_rate,
        StemCompareConfig::new(bpm)
            .with_beats_per_bar(beats_per_bar)
            .with_ref_offset_secs(ref_offset_secs)
            .with_gen_offset_secs(gen_offset_secs),
    )
}

/// Compares a reference stereo buffer against a rendered stereo buffer bar-by-bar across
/// all 4 separated functional stems (`drums`, `bass`, `lead`, `pads`) in standard `4/4` time.
#[must_use]
pub fn compare_master_buffers_by_bar(
    ref_left: &[f32],
    ref_right: &[f32],
    gen_left: &[f32],
    gen_right: &[f32],
    sample_rate: f32,
    bpm: f64,
    ref_offset_secs: f64,
) -> StemComparisonReport {
    compare_master_buffers_by_bar_with_options(
        (ref_left, ref_right),
        (gen_left, gen_right),
        sample_rate,
        bpm,
        BEATS_PER_BAR,
        ref_offset_secs,
        0.0,
    )
}
