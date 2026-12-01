//! Vowel-core dwell integration (`tau_map`) mapping sung output frames onto spoken source samples.
//!
//! Each syllable's destination time is split between non-core consonants/transitions (capped to a
//! bounded share of the note) and the holdable vowel core, with contiguous legato anticipation and
//! strictly monotonic gap-free coverage across float-rounding boundaries and micro-rests.

use alloc::{vec, vec::Vec};

use super::world_vocoder::PhraseArticulation;

const SYL_F0_CLAMP_MIN_HZ: f32 = 85.0;
const SYL_F0_CLAMP_MAX_HZ: f32 = 360.0;
const EDGE_GUARD_SEC: f32 = 0.020;
const CONSONANT_DWELL_MAX: f32 = 1.0;
const MIN_CONSONANT_SEC: f32 = 0.035;
const MAX_CONSONANT_FRAC: f32 = 0.25;
const HARD_MAX_CONSONANT_FRAC: f32 = 0.50;
const CORE_UNIFORM_SHARE: f32 = 0.50;
const CORE_WEIGHT_EPSILON: f32 = 1.0e-4;
const MAX_ANTICIPATION_SEC: f32 = 0.060;
const MAX_ANTICIPATION_PREV_FRAC: f32 = 0.35;
const ANTICIPATION_CONTIGUITY_SAMPLES: usize = 2;

/// Inputs for constructing the phrase-level vowel-core time-warping curve `tau_map`.
pub(super) struct VowelWarpInputs<'a> {
    pub n_src: usize,
    pub lp_env: &'a [f32],
    pub syl_spans: &'a [(usize, usize, usize, usize)],
    pub syl_med_f0s: &'a [f32],
    pub syl_run_ids: &'a [usize],
    pub run_bounds: &'a [(usize, usize)],
    pub dst_len: usize,
    pub sr: f32,
    pub articulation: PhraseArticulation,
}

/// Builds a continuous, strictly monotonic vowel-core time-warping curve `tau_map[0..dst_len]`.
#[must_use]
pub(super) fn build_vowel_core_tau_map(inputs: &VowelWarpInputs<'_>) -> Vec<f32> {
    let n_src = inputs.n_src;
    let dst_len = inputs.dst_len;
    if dst_len == 0 || n_src == 0 {
        return vec![0.0_f32; dst_len];
    }
    let mut tau_map = vec![0.0_f32; dst_len];
    let edge_samples = if inputs.articulation == PhraseArticulation::MelismaOnly {
        0
    } else {
        (libm::roundf(EDGE_GUARD_SEC * inputs.sr) as usize).max(1)
    };

    let layouts: Vec<SyllableLayout> = inputs
        .syl_spans
        .iter()
        .enumerate()
        .map(|(s_idx, &span)| layout_syllable(inputs, s_idx, span, edge_samples))
        .collect();
    let leads = anticipation_leads(&layouts, inputs.sr);

    let mut prev_written_end: usize = 0;
    let mut last_tau_val: f32 = layouts.first().map_or(0.0, |l| l.s0 as f32);

    for (s_idx, layout) in layouts.iter().enumerate() {
        let lead_in = leads[s_idx];
        let lead_out = leads[s_idx + 1];
        let raw_start = layout.d0.saturating_sub(lead_in);
        let out_end = layout.d1.saturating_sub(lead_out).min(dst_len);
        let is_contiguous = s_idx > 0
            && layout.d0.abs_diff(layouts[s_idx - 1].d1) <= ANTICIPATION_CONTIGUITY_SAMPLES;
        let out_start = if is_contiguous {
            prev_written_end.min(out_end)
        } else {
            raw_start.max(prev_written_end).min(out_end)
        };

        if out_start > prev_written_end {
            tau_map[prev_written_end..out_start].fill(last_tau_val);
        }
        if out_end <= out_start {
            prev_written_end = out_start;
            continue;
        }

        let src_span = layout.cum_dst.len() - 1;
        let mut src_k = 0_usize;
        for (i, tau_slot) in tau_map.iter_mut().enumerate().take(out_end).skip(out_start) {
            let out_f = i as f32;
            while src_k + 1 < src_span
                && layout.remap(layout.cum_dst[src_k + 1], lead_in, lead_out) < out_f
            {
                src_k += 1;
            }
            let c0 = layout.remap(layout.cum_dst[src_k], lead_in, lead_out);
            let c1 = layout.remap(layout.cum_dst[(src_k + 1).min(src_span)], lead_in, lead_out);
            let frac = if c1 > c0 + 1.0e-6 {
                ((out_f - c0) / (c1 - c0)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let val = ((layout.s0 + src_k) as f32 + frac)
                .max(last_tau_val)
                .min((n_src - 1) as f32);
            *tau_slot = val;
            last_tau_val = val;
        }
        prev_written_end = out_end;
    }

    if prev_written_end < dst_len {
        tau_map[prev_written_end..dst_len].fill(last_tau_val);
    }
    if let Some(last) = tau_map.last_mut() {
        *last = ((n_src - 1) as f32).max(last_tau_val);
    }
    tau_map
}

struct SyllableLayout {
    s0: usize,
    d0: usize,
    d1: usize,
    cum_dst: Vec<f32>,
    onset_end: f32,
}

impl SyllableLayout {
    const fn dst_span(&self) -> usize {
        self.d1 - self.d0
    }

    #[inline]
    fn remap(&self, c: f32, lead_in: usize, lead_out: usize) -> f32 {
        let lead_in_f = lead_in as f32;
        if c <= self.onset_end {
            return c - lead_in_f;
        }
        let new_lo = self.onset_end - lead_in_f;
        let new_hi = (self.d1 as f32 - lead_out as f32).max(new_lo);
        let old_span = (self.d1 as f32 - self.onset_end).max(1.0e-5);
        new_lo + (c - self.onset_end) * (new_hi - new_lo) / old_span
    }
}

fn layout_syllable(
    inputs: &VowelWarpInputs<'_>,
    s_idx: usize,
    (s0, s1, d0, d1): (usize, usize, usize, usize),
    edge_samples: usize,
) -> SyllableLayout {
    let n_src = inputs.n_src;
    let dst_len = inputs.dst_len;
    let s0_c = s0.min(n_src.saturating_sub(1));
    let s1_c = s1.max(s0_c + 1).min(n_src.saturating_sub(1));
    let d0_c = d0.min(dst_len.saturating_sub(1));
    let d1_c = d1.max(d0_c + 1).min(dst_len);
    let dst_span = d1_c - d0_c;
    let vowel_core = syllable_core_weights(inputs, s_idx, s0_c, s1_c, edge_samples);
    let dwell = syllable_dwell(&vowel_core, dst_span as f32, inputs.sr);
    let cum_dst = cumulative_destination(&dwell, d0_c, dst_span);
    let onset_end = vowel_core
        .iter()
        .position(|&w| w > 0.0)
        .map_or(d0_c as f32, |k| cum_dst[k]);
    SyllableLayout {
        s0: s0_c,
        d0: d0_c,
        d1: d1_c,
        cum_dst,
        onset_end,
    }
}

fn anticipation_leads(layouts: &[SyllableLayout], sr: f32) -> Vec<usize> {
    let max_lead = (MAX_ANTICIPATION_SEC * sr) as usize;
    let mut leads = vec![0_usize; layouts.len() + 1];
    for (idx, pair) in layouts.windows(2).enumerate() {
        let (prev, next) = (&pair[0], &pair[1]);
        if next.d0.abs_diff(prev.d1) > ANTICIPATION_CONTIGUITY_SAMPLES {
            continue;
        }
        let onset = libm::roundf(next.onset_end - next.d0 as f32).max(0.0) as usize;
        let prev_room = (MAX_ANTICIPATION_PREV_FRAC * prev.dst_span() as f32) as usize;
        // Guarantee `prev.new_hi = prev.d1 - leads[idx + 1] >= prev.new_lo = prev.onset_end - leads[idx]`
        // so short back-to-back syllables never invert remap slope into a frozen sample run.
        let prev_new_lo = prev.onset_end - (leads[idx] as f32);
        let max_nonneg_slope = libm::floorf((prev.d1 as f32) - prev_new_lo).max(0.0) as usize;
        leads[idx + 1] = onset
            .min(max_lead)
            .min(prev_room)
            .min(next.d0)
            .min(max_nonneg_slope);
    }
    leads
}

fn syllable_core_weights(
    inputs: &VowelWarpInputs<'_>,
    s_idx: usize,
    s0_c: usize,
    s1_c: usize,
    edge_samples: usize,
) -> Vec<f32> {
    let src_span = s1_c.saturating_sub(s0_c).max(1);
    let f0_syl = inputs.syl_med_f0s[s_idx].clamp(SYL_F0_CLAMP_MIN_HZ, SYL_F0_CLAMP_MAX_HZ);
    let min_period = (inputs.sr / SYL_F0_CLAMP_MAX_HZ).max(16.0);
    let max_period = (inputs.sr / SYL_F0_CLAMP_MIN_HZ).max(min_period + 1.0);
    let t_syl = (inputs.sr / f0_syl).clamp(min_period, max_period);
    let best_r_id = inputs.syl_run_ids[s_idx];
    let max_lf = inputs.lp_env[s0_c..=s1_c]
        .iter()
        .fold(1.0e-4_f32, |m, &x| m.max(x.abs()));
    let mut vowel_core = vec![0.0_f32; src_span + 1];
    let mut core_sum = 0.0_f32;
    if best_r_id > 0 {
        let (r_lo, r_hi) = inputs.run_bounds[best_r_id];
        let run_span = r_hi.saturating_sub(r_lo);
        let margin_lo = (libm::ceilf(0.88 * t_syl) as usize)
            .min(run_span / 4)
            .max(8);
        let margin_hi = (libm::ceilf(0.95 * t_syl) as usize)
            .min(run_span / 4)
            .max(10);
        let hold_lo = r_lo + margin_lo;
        let hold_hi = r_hi.saturating_sub(margin_hi);
        if hold_hi > hold_lo {
            let hold_span = (hold_hi - hold_lo).max(1) as f32;
            for (k, slot) in vowel_core.iter_mut().enumerate() {
                let idx = s0_c + k;
                if idx >= hold_lo && idx <= hold_hi {
                    let u = (idx - hold_lo) as f32 / hold_span;
                    let w_win = libm::sinf(u * core::f32::consts::PI);
                    let v = (inputs.lp_env[idx] / max_lf).clamp(0.25, 1.0);
                    *slot = v * (0.32 + 0.68 * w_win * w_win);
                    core_sum += *slot;
                }
            }
        }
    }
    if core_sum <= CORE_WEIGHT_EPSILON {
        let edge = edge_samples.min(src_span / 4);
        for (k, slot) in vowel_core.iter_mut().enumerate() {
            if k >= edge && k + edge <= src_span {
                let norm = (inputs.lp_env[s0_c + k] / max_lf - 0.35) / 0.40;
                let v = norm.clamp(0.0, 1.0);
                *slot = v * v;
            }
        }
    }
    vowel_core
}

fn syllable_dwell(vowel_core: &[f32], dst_span: f32, sr: f32) -> Vec<f32> {
    let core_sum: f32 = vowel_core.iter().sum();
    let n_core = vowel_core.iter().filter(|&&w| w > 0.0).count();
    let n_cons = vowel_core.len() - n_core;
    if core_sum <= CORE_WEIGHT_EPSILON || n_core == 0 {
        return vec![1.0; vowel_core.len()];
    }
    let consonant_cap = (MIN_CONSONANT_SEC * sr)
        .max(MAX_CONSONANT_FRAC * dst_span)
        .min(HARD_MAX_CONSONANT_FRAC * dst_span);
    let consonant_budget = (n_cons as f32 * CONSONANT_DWELL_MAX).min(consonant_cap);
    let consonant_dwell = if n_cons > 0 {
        consonant_budget / n_cons as f32
    } else {
        0.0
    };
    let vowel_budget = dst_span - consonant_budget;
    let uniform_dwell = vowel_budget * CORE_UNIFORM_SHARE / n_core as f32;
    let weighted_budget = vowel_budget * (1.0 - CORE_UNIFORM_SHARE);
    vowel_core
        .iter()
        .map(|&w| {
            if w > 0.0 {
                uniform_dwell + weighted_budget * (w / core_sum)
            } else {
                consonant_dwell
            }
        })
        .collect()
}

fn cumulative_destination(dwell: &[f32], d0: usize, dst_span: usize) -> Vec<f32> {
    let mut cum_dst = Vec::with_capacity(dwell.len());
    let mut acc = 0.0_f32;
    let mut last_pos = 0.0_f32;
    for &d in dwell {
        cum_dst.push(acc);
        last_pos = acc;
        acc += d;
    }
    let total = last_pos.max(1.0e-5);
    for val in &mut cum_dst {
        *val = d0 as f32 + (*val / total) * (dst_span as f32);
    }
    cum_dst
}
