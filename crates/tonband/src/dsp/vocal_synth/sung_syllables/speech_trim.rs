//! Active-window speech boundary trimming, internal pause compaction, and sentence-final coda
//! leveling for neural TTS singing slice preparation (`std` feature).

use alloc::vec::Vec;

use super::{compute_open_vowel_envelope, zero_phase_one_pole_lp};

pub(in crate::dsp::vocal_synth) fn trim_speech_active_window(mono: &[f32], sr: f32) -> Vec<f32> {
    const FRICATIVE_HP_CUTOFF_HZ: f32 = 2_200.0;
    const MIN_FRICATIVE_HF_RMS: f32 = 0.0032;

    let win = ((0.015 * sr) as usize).clamp(64, 1024);
    if mono.len() <= win * 2 {
        return mono.to_vec();
    }
    let hop = (win / 2).max(1);
    let lp_fric = zero_phase_one_pole_lp(mono, FRICATIVE_HP_CUTOFF_HZ, sr);
    let rms_frames: Vec<f32> = (0..mono.len().saturating_sub(win))
        .step_by(hop)
        .map(|s| (mono[s..s + win].iter().map(|&x| x * x).sum::<f32>() / win as f32).sqrt())
        .collect();
    let hf_rms_frames: Vec<f32> = (0..mono.len().saturating_sub(win))
        .step_by(hop)
        .map(|s| {
            let e: f32 = mono[s..s + win]
                .iter()
                .zip(&lp_fric[s..s + win])
                .map(|(&x, &l)| {
                    let h = x - l;
                    h * h
                })
                .sum();
            (e / win as f32).sqrt()
        })
        .collect();
    if rms_frames.is_empty() {
        return mono.to_vec();
    }
    let max_rms = rms_frames.iter().copied().fold(0.0f32, f32::max);
    let max_hf = hf_rms_frames.iter().copied().fold(0.0f32, f32::max);
    let anchor_thresh = (max_rms * 0.08).max(0.008);
    let lead_thresh = (max_rms * 0.052).max(0.0046);
    let hf_lead_thresh = (max_hf * 0.045).max(MIN_FRICATIVE_HF_RMS);
    let tail_thresh = (max_rms * 0.028).max(0.0038);
    let hf_tail_thresh = (max_hf * 0.038).max(MIN_FRICATIVE_HF_RMS * 0.85);
    let max_bridge = ((0.095 * sr) as usize / hop).clamp(2, 14);
    let max_pre_anchor_frames = ((0.145 * sr) as usize / hop).max(2);
    let Some(anchor_fi) = rms_frames.iter().position(|&r| r >= anchor_thresh) else {
        return mono.to_vec();
    };
    let mut fi = anchor_fi;
    let min_lead_fi = anchor_fi.saturating_sub(max_pre_anchor_frames);
    let mut li = rms_frames
        .iter()
        .enumerate()
        .rposition(|(k, &r)| r >= tail_thresh * 1.25 || hf_rms_frames[k] >= hf_lead_thresh)
        .unwrap_or(fi)
        .max(fi);
    while fi > min_lead_fi {
        let max_step = max_bridge.min(fi - min_lead_fi);
        let prev_hit = (1..=max_step).find(|&d| {
            rms_frames[fi - d] >= lead_thresh || hf_rms_frames[fi - d] >= hf_lead_thresh
        });
        if let Some(d) = prev_hit {
            fi -= d;
        } else {
            break;
        }
    }
    while li + 1 < rms_frames.len() {
        let rem = rms_frames.len() - 1 - li;
        let next_hit = (1..=max_bridge.min(rem)).find(|&d| {
            rms_frames[li + d] >= tail_thresh || hf_rms_frames[li + d] >= hf_tail_thresh
        });
        if let Some(d) = next_hit {
            li += d;
        } else {
            break;
        }
    }
    let pad_lead = ((0.042 * sr) as usize).max(hop);
    let pad_tail = ((0.045 * sr) as usize).max(hop);
    let first = (fi * hop).saturating_sub(pad_lead);
    let last = (li * hop + win + pad_tail).min(mono.len());
    let slice = if first < last {
        &mono[first..last]
    } else {
        mono
    };
    let compacted = compact_internal_pauses_and_coda(slice, sr);
    level_and_cap_coda(&compacted, sr)
}

fn compact_internal_pauses_and_coda(slice: &[f32], sr: f32) -> Vec<f32> {
    const FRICATIVE_HP_CUTOFF_HZ: f32 = 2_200.0;
    const MIN_INTERNAL_HF_GUARD: f32 = 0.0020;

    let n = slice.len();
    if n < 512 {
        return slice.to_vec();
    }
    let abs_x: Vec<f32> = slice.iter().map(|&x| x.abs()).collect();
    let env = zero_phase_one_pole_lp(&abs_x, 42.0, sr);
    let lp_s = zero_phase_one_pole_lp(slice, FRICATIVE_HP_CUTOFF_HZ, sr);
    let hf_s_abs: Vec<f32> = slice
        .iter()
        .zip(&lp_s)
        .map(|(&s, &l)| (s - l).abs())
        .collect();
    let hf_env = zero_phase_one_pole_lp(&hf_s_abs, 55.0, sr);
    let (venv, _) = compute_open_vowel_envelope(slice, sr);
    let max_e = env.iter().copied().fold(1e-5f32, f32::max);
    let max_hf = hf_env.iter().copied().fold(1e-5f32, f32::max);
    let max_v = venv.iter().copied().fold(1e-5f32, f32::max);
    let hf_coda_floor = (0.042 * max_hf).max(MIN_INTERNAL_HF_GUARD);

    let mut work = slice.to_vec();
    if let Some(last_v) = venv.iter().rposition(|&v| v >= 0.035 * max_v) {
        let mut gap_start = None;
        let mut run = 0usize;
        let min_post_gap = ((0.085 * sr) as usize).max(16);
        for (idx, &e) in env.iter().enumerate().skip(last_v) {
            if e < 0.018 * max_e && hf_env[idx] < hf_coda_floor {
                run += 1;
                if run >= min_post_gap {
                    gap_start = Some(idx + 1 - run);
                    break;
                }
            } else {
                run = 0;
            }
        }
        if let Some(gs) = gap_start {
            let mut gap_end = gs;
            while gap_end < n && env[gap_end] < 0.018 * max_e && hf_env[gap_end] < hf_coda_floor {
                gap_end += 1;
            }
            let keep_stop = ((0.024 * sr) as usize).min(gap_end.saturating_sub(gs));
            let burst_len = ((0.045 * sr) as usize).min(n.saturating_sub(gap_end));
            let mut trimmed = work[..gs + keep_stop].to_vec();
            for k in 0..burst_len {
                let fade = f32::midpoint(
                    1.0,
                    libm::cosf((k as f32 / burst_len.max(1) as f32) * core::f32::consts::PI),
                );
                trimmed.push(work[gap_end + k] * 0.55 * fade);
            }
            work = trimmed;
        }
    }

    let wn = work.len();
    let abs_w: Vec<f32> = work.iter().map(|&x| x.abs()).collect();
    let w_env = zero_phase_one_pole_lp(&abs_w, 42.0, sr);
    let w_lp = zero_phase_one_pole_lp(&work, FRICATIVE_HP_CUTOFF_HZ, sr);
    let w_hf_abs: Vec<f32> = work
        .iter()
        .zip(&w_lp)
        .map(|(&s, &l)| (s - l).abs())
        .collect();
    let w_hf_env = zero_phase_one_pole_lp(&w_hf_abs, 55.0, sr);
    let (w_venv, _) = compute_open_vowel_envelope(&work, sr);
    let max_pause = ((0.048 * sr) as usize).max(24);
    let keep_half = ((0.018 * sr) as usize).max(12);
    let xfade = ((0.006 * sr) as usize).clamp(4, keep_half);
    let hf_pause_floor = (0.045 * max_hf).max(MIN_INTERNAL_HF_GUARD);

    let is_quiet_pause = |idx: usize| -> bool {
        w_env[idx] < 0.032 * max_e && w_venv[idx] < 0.03 * max_v && w_hf_env[idx] < hf_pause_floor
    };

    let mut out = Vec::with_capacity(wn);
    let mut i = 0usize;
    while i < wn {
        if is_quiet_pause(i) {
            let g0 = i;
            while i < wn && is_quiet_pause(i) {
                i += 1;
            }
            let g1 = i;
            let gap_len = g1 - g0;
            if g0 > 0 && g1 < wn && gap_len > max_pause {
                out.extend_from_slice(&work[g0..g0 + keep_half]);
                let tail_start = g1 - keep_half;
                for k in 0..xfade {
                    let a = (k + 1) as f32 / (xfade + 1) as f32;
                    let idx_out = out.len() - xfade + k;
                    out[idx_out] = out[idx_out] * (1.0 - a) + work[tail_start + k] * a;
                }
                out.extend_from_slice(&work[tail_start + xfade..g1]);
            } else {
                out.extend_from_slice(&work[g0..g1]);
            }
        } else {
            out.push(work[i]);
            i += 1;
        }
    }
    out
}

fn level_and_cap_coda(mono: &[f32], sr: f32) -> Vec<f32> {
    let n = mono.len();
    if n < 256 {
        return mono.to_vec();
    }
    let abs_x: Vec<f32> = mono.iter().map(|&x| x.abs()).collect();
    let env = zero_phase_one_pole_lp(&abs_x, 30.0, sr);
    let max_e = env.iter().copied().fold(1e-5f32, f32::max);
    let win_rad = ((0.180 * sr) as usize).max(1);
    let hop = ((0.008 * sr) as usize).max(1);
    let step_inner = (hop / 2).max(1);
    let mut coarse = Vec::with_capacity(n / hop + 2);
    let mut pos = 0usize;
    while pos < n {
        let lo = pos.saturating_sub(win_rad);
        let hi = (pos + win_rad).min(n);
        let mut loc_mx = 0.0f32;
        let mut idx = lo;
        while idx < hi {
            loc_mx = loc_mx.max(env[idx]);
            idx += step_inner;
        }
        coarse.push(loc_mx);
        pos += hop;
    }
    let target_e = 0.72 * max_e;
    let floor_e = 0.075 * max_e;
    let noise_gate_ref = (0.050 * max_e).max(0.0046);
    let mut gains = Vec::with_capacity(n);
    for (i, &env_v) in env.iter().enumerate().take(n) {
        let c_idx = (i / hop).min(coarse.len().saturating_sub(1));
        let loc_e = coarse[c_idx].max(floor_e);
        let raw_g = libm::powf(target_e / loc_e, 0.72).clamp(0.82, 2.85);
        let active_w = ((env_v / noise_gate_ref) - 0.55).clamp(0.0, 1.0);
        gains.push(if raw_g > 1.0 {
            1.0 + active_w * (raw_g - 1.0)
        } else {
            raw_g
        });
    }
    let smooth_g = zero_phase_one_pole_lp(&gains, 4.5, sr);
    mono.iter()
        .zip(smooth_g.iter())
        .map(|(&x, &g)| x * g)
        .collect()
}
