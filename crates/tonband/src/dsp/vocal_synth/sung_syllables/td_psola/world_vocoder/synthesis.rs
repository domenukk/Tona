//! Minimum-phase Fant-LF periodic excitation, full-range `0..1` glottal-modulated breath OLA,
//! pitch-invariant formant-warped consonant OLA, and equal-power syllable blending.

use alloc::{vec, vec::Vec};

use fast_rands::{Rand, StdRand};

use super::{
    AnalyzedFrame, FftScratch, LOG_MAG_CLAMP_MAX, LOG_MAG_CLAMP_MIN, PhraseArticulation,
    RenderConfig, WorldPhraseInputs, sanitize_formant_scale,
};
use crate::dsp::{
    microfft_wrapper::{Complex, FftImpl},
    vocal_synth::sung_syllables::td_psola::{
        formant::UNITY_FORMANT_SCALE,
        psola::{PitchMark, sample_linear},
    },
};

const FORMANT_UNITY_EPS: f32 = 1.0e-5;
const SOPRANO_TRACK_START_HZ: f32 = 480.0;
const SOPRANO_TRACK_SPAN_HZ: f32 = 520.0;
const SOPRANO_MAX_TRACT_LIFT: f32 = 0.24;
const SOPRANO_LOW_LIMIT_HZ: f32 = 1_800.0;
const WARP_ROLLOFF_START_FRAC: f32 = 0.86;
const WARP_ROLLOFF_SPAN_FRAC: f32 = 0.14;
const WARP_NYQUIST_ATTEN_LOG: f32 = -12.0;

const BREATH_SHELF_START_HZ: f32 = 1_650.0;
const BREATH_SHELF_SPAN_HZ: f32 = 3_200.0;
const MAX_BREATH_BONUS: f32 = 0.94;
const BREATH_ASPIRATION_GAIN: f32 = 0.24;
const BREATH_CURVE_EXP: f32 = 0.72;
const CHEST_WARMTH_LIMIT_HZ: f32 = 650.0;
const CHEST_WARMTH_PEAK_HZ: f32 = 260.0;
const CHEST_WARMTH_WIDTH_HZ: f32 = 140.0;
const CHEST_WARMTH_MAX_GAIN_LOG: f32 = 0.16;
const AP_WARP_HARMONIC_FLOOR_HZ: f32 = 580.0;

const MIN_POWER_NORM_HZ: f32 = 55.0;
const MIN_IR_RMS: f32 = 1.0e-8;
const MIN_ACTIVE_RMS: f32 = 1.0e-6;
const HIGH_F0_DISCRETE_START_HZ: f32 = 280.0;
const HIGH_F0_DISCRETE_SPAN_HZ: f32 = 260.0;
const MAX_DISCRETE_POWER_WEIGHT: f32 = 0.65;
const HF_NORM_TAPER_START_HZ: f32 = 3_400.0;
const HF_NORM_TAPER_SPAN_HZ: f32 = 1_000.0;

const GLOTTAL_AP1_F0_MULT: f32 = 1.40;
const GLOTTAL_AP1_MIN_HZ: f32 = 120.0;
const GLOTTAL_AP1_DAMP: f32 = 0.88;
const GLOTTAL_AP2_HZ: f32 = 2_700.0;
const GLOTTAL_AP2_DAMP: f32 = 0.72;
const GLOTTAL_AP2_WEIGHT: f32 = 0.50;

const IR_PRECURSOR_SEC: f32 = 0.001_0;
const IR_MIN_PRECURSOR: usize = 16;
const IR_MIN_TAIL_SAMPLES: usize = 192;
const IR_GUARD_MARGIN: usize = 16;
const IR_TAIL_FADE_DIV: usize = 6;

const AP_SYNTH_WIN_DIV: usize = 4;
const MIN_AP_WIN_SAMPLES: usize = 32;
/// Compensates `GLOTTAL_BREATH_BASE + GLOTTAL_BREATH_MOD * sin` RMS (`~0.91`) on coherent COLA OLA.
const AP_SYNTH_GAIN: f32 = 1.08;
const GLOTTAL_BREATH_BASE: f32 = 0.74;
const GLOTTAL_BREATH_MOD: f32 = 0.26;
const NOISE_PRNG_SEED: u64 = 0x574F_524C_445F_4434;
const GAUSSIAN_SUM_TERMS: usize = 4;
const GAUSSIAN_MEAN_OFFSET: f64 = 2.0;
const GAUSSIAN_NORM: f32 = 1.732_050_8;

const VOICED_SYNTH_MIN_GATE: f32 = 0.04;
const VOICED_AP_MIN_GATE: f32 = 0.08;
const CONSONANT_OLA_WIN_SEC: f32 = 0.011;
const MIN_CONSONANT_WIN_SAMPLES: usize = 64;
const MAX_CONSONANT_WIN_SAMPLES: usize = 1_536;
const CONSONANT_HPF_MIN_HZ: f32 = 520.0;
const CONSONANT_HPF_F0_MULT: f32 = 1.85;
const CONSONANT_XFADE_LP_HZ: f32 = 72.0;
const VOICED_BLEND_GAIN: f32 = 1.12;
const UNVOICED_ARTIC_GAIN: f32 = 1.08;
const LEGATO_VEL_SMOOTH_SEC: f32 = 0.006;
const NOTE_GATE_SMOOTH_HZ: f32 = 95.0;
const MIN_SMOOTH_SR_HZ: f32 = 8_000.0;

pub(super) fn fill_interpolated_frame(
    frames: &[AnalyzedFrame],
    frame_pos: f32,
    scale: f32,
    f0_dst: f32,
    breathiness: f32,
    sr: f32,
    (out_log_mag, out_ap): (&mut [f32], &mut [f32]),
) -> (f32, f32) {
    let last_f = frames.len() - 1;
    let clamped = frame_pos.clamp(0.0, last_f as f32);
    let i0 = (clamped as usize).min(last_f);
    let i1 = (i0 + 1).min(last_f);
    let alpha = clamped - (i0 as f32);
    let (fa, fb) = (&frames[i0], &frames[i1]);
    let voiced = fa.voiced + alpha * (fb.voiced - fa.voiced);
    let target_rms = fa.rms + alpha * (fb.rms - fa.rms);

    let half_n = out_log_mag.len() - 1;
    let half_n_f = half_n as f32;
    let bin_hz = sr / ((half_n * 2) as f32);
    let soprano_lift = if f0_dst > SOPRANO_TRACK_START_HZ {
        SOPRANO_MAX_TRACT_LIFT
            * ((f0_dst - SOPRANO_TRACK_START_HZ) / SOPRANO_TRACK_SPAN_HZ).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let breath_clamped = breathiness.clamp(0.0, 1.0);
    let breath_curve = if breath_clamped > 0.0 {
        libm::powf(breath_clamped, BREATH_CURVE_EXP)
    } else {
        0.0
    };

    for b in 0..=half_n {
        let freq = (b as f32) * bin_hz;
        let lift = if soprano_lift > 0.0 && freq < SOPRANO_LOW_LIMIT_HZ {
            1.0 + soprano_lift * (1.0 - freq / SOPRANO_LOW_LIMIT_HZ)
        } else {
            UNITY_FORMANT_SCALE
        };
        let eff_scale = scale * lift;
        let is_unity = (eff_scale - UNITY_FORMANT_SCALE).abs() <= FORMANT_UNITY_EPS;

        let (lm, base_ap) = if is_unity {
            (
                fa.log_mag[b] + alpha * (fb.log_mag[b] - fa.log_mag[b]),
                fa.aperiodicity[b] + alpha * (fb.aperiodicity[b] - fa.aperiodicity[b]),
            )
        } else {
            let raw_src_b = (b as f32) / eff_scale;
            let src_b = raw_src_b.clamp(0.0, half_n_f);
            let sb0 = (src_b as usize).min(half_n);
            let sb1 = (sb0 + 1).min(half_n);
            let sf = src_b - (sb0 as f32);
            let v0 = fa.log_mag[sb0] + alpha * (fb.log_mag[sb0] - fa.log_mag[sb0]);
            let v1 = fa.log_mag[sb1] + alpha * (fb.log_mag[sb1] - fa.log_mag[sb1]);
            let rolloff = if raw_src_b > WARP_ROLLOFF_START_FRAC * half_n_f {
                let u = ((raw_src_b / half_n_f - WARP_ROLLOFF_START_FRAC) / WARP_ROLLOFF_SPAN_FRAC)
                    .clamp(0.0, 1.5);
                WARP_NYQUIST_ATTEN_LOG * u
            } else {
                0.0
            };
            let ap0 = fa.aperiodicity[sb0] + alpha * (fb.aperiodicity[sb0] - fa.aperiodicity[sb0]);
            let ap1 = fa.aperiodicity[sb1] + alpha * (fb.aperiodicity[sb1] - fa.aperiodicity[sb1]);
            let hp_guard = (freq / AP_WARP_HARMONIC_FLOOR_HZ).clamp(0.0, 1.0);
            let warped_ap = (ap0 + sf * (ap1 - ap0)) * (voiced * hp_guard + (1.0 - voiced));
            (
                (v0 + sf * (v1 - v0) + rolloff).max(LOG_MAG_CLAMP_MIN),
                warped_ap,
            )
        };

        let nyq_guard =
            (1.0 - ((freq - 0.40 * sr) / (0.07 * sr).max(200.0)).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        let shelf = if breath_curve > 0.0 && freq > BREATH_SHELF_START_HZ {
            ((freq - BREATH_SHELF_START_HZ) / BREATH_SHELF_SPAN_HZ).clamp(0.0, 1.0) * nyq_guard
        } else {
            0.0
        };
        let chest_boost = if breath_curve > 0.0 && freq < CHEST_WARMTH_LIMIT_HZ {
            let d = (freq - CHEST_WARMTH_PEAK_HZ) / CHEST_WARMTH_WIDTH_HZ;
            CHEST_WARMTH_MAX_GAIN_LOG * breath_curve * libm::expf(-0.5 * d * d)
        } else {
            0.0
        };
        out_log_mag[b] = (lm + chest_boost).clamp(LOG_MAG_CLAMP_MIN, LOG_MAG_CLAMP_MAX);

        let mut ap = base_ap.clamp(0.0, 1.0);
        if shelf > 0.0 {
            let bonus = (MAX_BREATH_BONUS * breath_curve * shelf).clamp(0.0, MAX_BREATH_BONUS);
            ap = 1.0 - (1.0 - ap) * (1.0 - bonus);
        }
        out_ap[b] = ap.clamp(0.0, 1.0);
    }
    (voiced, target_rms)
}

fn compute_minimum_phase_spectrum<F: FftImpl>(
    log_mag: &[f32],
    ap: &[f32],
    target_rms: f32,
    (sr, f0_dst): (f32, f32),
    buf: &mut [Complex<f32>],
    out_spec: &mut [Complex<f32>],
) {
    let n_fft = F::SIZE;
    let half_n = n_fft / 2;
    let bin_hz = sr / (n_fft as f32);
    for (b, &lm) in log_mag.iter().enumerate().take(half_n + 1) {
        buf[b] = Complex::new(lm, 0.0);
    }
    for b in 1..half_n {
        buf[n_fft - b] = buf[b];
    }
    F::inverse(buf);

    buf[0] = Complex::new(buf[0].re, 0.0);
    for c in &mut buf[1..half_n] {
        *c = Complex::new(2.0 * c.re, 0.0);
    }
    buf[half_n] = Complex::new(buf[half_n].re, 0.0);
    buf[(half_n + 1)..n_fft].fill(Complex::new(0.0, 0.0));
    F::forward(buf);

    let mut spec_power_sum = 0.0_f64;
    for (b, slot) in out_spec.iter_mut().enumerate().take(half_n + 1) {
        let c = buf[b];
        let mag = libm::expf(c.re.clamp(LOG_MAG_CLAMP_MIN, LOG_MAG_CLAMP_MAX));
        let freq = (b as f32) * bin_hz;
        if b > 0 && freq >= MIN_POWER_NORM_HZ {
            let mult = if b == half_n { 1.0 } else { 2.0 };
            spec_power_sum += mult * f64::from(mag) * f64::from(mag);
        }
        let (sin_p, cos_p) = libm::sincosf(c.im);
        *slot = Complex::new(mag * cos_p, mag * sin_p);
    }
    out_spec[0] = Complex::new(0.0, 0.0);

    let continuum_pow = spec_power_sum / (n_fft as f64);
    let eff_pow = if f0_dst > HIGH_F0_DISCRETE_START_HZ {
        let w_disc = f64::from(
            ((f0_dst - HIGH_F0_DISCRETE_START_HZ) / HIGH_F0_DISCRETE_SPAN_HZ).clamp(0.0, 1.0)
                * MAX_DISCRETE_POWER_WEIGHT,
        );
        let mut harm_sum = 0.0_f64;
        let max_h = ((0.47 * sr) / f0_dst) as usize;
        for h in 1..=max_h.max(1) {
            let b_pos = ((h as f32) * f0_dst / bin_hz).clamp(1.0, half_n as f32);
            let b0 = (b_pos as usize).min(half_n);
            let b1 = (b0 + 1).min(half_n);
            let bf = b_pos - (b0 as f32);
            let m0 = libm::hypotf(out_spec[b0].re, out_spec[b0].im);
            let m1 = libm::hypotf(out_spec[b1].re, out_spec[b1].im);
            let mag_h = f64::from(m0 + bf * (m1 - m0));
            let ap_h = f64::from((ap[b0] + bf * (ap[b1] - ap[b0])).clamp(0.0, 0.92));
            harm_sum += 2.0 * mag_h * mag_h * (1.0 - ap_h * ap_h).max(0.15);
        }
        let discrete_pow = harm_sum * f64::from(f0_dst / sr);
        (1.0 - w_disc) * continuum_pow + w_disc * discrete_pow.max(0.25 * continuum_pow)
    } else {
        continuum_pow
    };

    let ir_rms = libm::sqrt(eff_pow) as f32;
    let cont_rms = libm::sqrt(continuum_pow) as f32;
    let rms_scale = if ir_rms > MIN_IR_RMS && target_rms > 0.0 {
        target_rms / ir_rms
    } else {
        0.0
    };
    let hf_scale = if cont_rms > MIN_IR_RMS && target_rms > 0.0 {
        (target_rms / cont_rms).min(rms_scale)
    } else {
        rms_scale
    };
    for (b, slot) in out_spec.iter_mut().enumerate().take(half_n + 1) {
        let freq = (b as f32) * bin_hz;
        let t = ((freq - HF_NORM_TAPER_START_HZ) / HF_NORM_TAPER_SPAN_HZ).clamp(0.0, 1.0);
        *slot *= rms_scale + t * (hf_scale - rms_scale);
    }
}

#[inline]
#[must_use]
fn glottal_allpass_phase(freq_hz: f32, f0_hz: f32) -> f32 {
    let f_pole1 = (GLOTTAL_AP1_F0_MULT * f0_hz).max(GLOTTAL_AP1_MIN_HZ);
    let w1 = freq_hz / f_pole1;
    let ph1 = -2.0 * libm::atan2f(GLOTTAL_AP1_DAMP * w1, 1.0 - w1 * w1);
    let w2 = freq_hz / GLOTTAL_AP2_HZ;
    let ph2 = -2.0 * libm::atan2f(GLOTTAL_AP2_DAMP * w2, 1.0 - w2 * w2);
    ph1 + GLOTTAL_AP2_WEIGHT * ph2
}

#[must_use]
pub(super) fn render_periodic_excitation<F: FftImpl>(
    frames: &[AnalyzedFrame],
    tau_map: &[f32],
    marks: &[PitchMark],
    cfg: &RenderConfig,
    scratch: &mut FftScratch,
) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let n_fft = F::SIZE;
    let half_n = n_fft / 2;
    let bin_hz = cfg.sr / (n_fft as f32);
    let omega_step = core::f32::consts::TAU / (n_fft as f32);
    let pre_len = (libm::roundf(IR_PRECURSOR_SEC * cfg.sr) as usize)
        .clamp(IR_MIN_PRECURSOR, (n_fft / 8).max(IR_MIN_PRECURSOR));
    let inv_hop = 1.0 / (cfg.hop as f32);

    let mut y_harm = vec![0.0_f32; cfg.dst_len + n_fft];
    let mut glottal_mod = vec![GLOTTAL_BREATH_BASE; cfg.dst_len];
    let mut f0_dst_track = vec![0.0_f32; cfg.dst_len];
    let mut log_mag = vec![0.0_f32; half_n + 1];
    let mut ap = vec![0.0_f32; half_n + 1];
    let mut h_min = vec![Complex::new(0.0_f32, 0.0_f32); half_n + 1];

    for mark in marks {
        let di = mark.pos as usize;
        if di >= cfg.dst_len {
            break;
        }
        let frac = mark.pos - (di as f32);
        let f0_dst = cfg.sr / mark.period_samples.max(1.0);
        let fill_end =
            (libm::ceilf(mark.pos + mark.period_samples.max(0.0)) as usize).min(cfg.dst_len);
        if fill_end > di {
            f0_dst_track[di..fill_end].fill(f0_dst);
        }
        let period_i = (mark.period_samples as usize).min(cfg.dst_len - di);
        if period_i > 2 {
            let inv_p = core::f32::consts::PI / (period_i as f32);
            for k in 0..period_i {
                glottal_mod[di + k] =
                    GLOTTAL_BREATH_BASE + GLOTTAL_BREATH_MOD * libm::sinf((k as f32) * inv_p);
            }
        }

        let (voiced, target_rms) = fill_interpolated_frame(
            frames,
            tau_map[di] * inv_hop,
            cfg.formant_scale,
            f0_dst,
            cfg.breathiness,
            cfg.sr,
            (&mut log_mag, &mut ap),
        );
        if voiced < VOICED_SYNTH_MIN_GATE || target_rms <= MIN_ACTIVE_RMS {
            continue;
        }

        compute_minimum_phase_spectrum::<F>(
            &log_mag,
            &ap,
            target_rms,
            (cfg.sr, f0_dst),
            &mut scratch.buf_a,
            &mut h_min,
        );
        scratch.buf_b[0] = Complex::new(0.0, 0.0);
        for b in 1..half_n {
            let harm_w = libm::sqrtf((1.0 - ap[b] * ap[b]).clamp(0.0, 1.0));
            let ph =
                glottal_allpass_phase((b as f32) * bin_hz, f0_dst) - omega_step * (b as f32) * frac;
            let (sin_p, cos_p) = libm::sincosf(ph);
            let val = h_min[b] * Complex::new(cos_p, sin_p) * harm_w;
            scratch.buf_b[b] = val;
            scratch.buf_b[n_fft - b] = val.conj();
        }
        scratch.buf_b[half_n] = Complex::new(0.0, 0.0);
        F::inverse(&mut scratch.buf_b);

        let gain = libm::sqrtf(mark.period_samples) * mark.shimmer_gain;
        let inv_pre = core::f32::consts::PI / (pre_len as f32);
        for m in 0..pre_len {
            let out_i = (di as isize) - (pre_len as isize) + (m as isize);
            if out_i >= 0 && (out_i as usize) < cfg.dst_len {
                let w = 0.5 * (1.0 - libm::cosf((m as f32) * inv_pre));
                y_harm[out_i as usize] += gain * w * scratch.buf_b[n_fft - pre_len + m].re;
            }
        }
        let tail_len = n_fft
            .saturating_sub(pre_len + IR_GUARD_MARGIN)
            .max(IR_MIN_TAIL_SAMPLES)
            .min(n_fft);
        let fade_len = (tail_len / IR_TAIL_FADE_DIV).max(1);
        let steady_end = tail_len - fade_len;
        for k in 0..steady_end {
            y_harm[di + k] += gain * scratch.buf_b[k].re;
        }
        let inv_fade = core::f32::consts::PI / (fade_len as f32);
        for k in 0..fade_len {
            let w = f32::midpoint(1.0, libm::cosf((k as f32) * inv_fade));
            y_harm[di + steady_end + k] += gain * w * scratch.buf_b[steady_end + k].re;
        }
    }
    y_harm.truncate(cfg.dst_len);
    (y_harm, glottal_mod, f0_dst_track)
}

#[must_use]
pub(super) fn render_aperiodic_breath<F: FftImpl>(
    frames: &[AnalyzedFrame],
    tau_map: &[f32],
    glottal_mod: &[f32],
    f0_dst_track: &[f32],
    cfg: &RenderConfig,
    scratch: &mut FftScratch,
) -> Vec<f32> {
    let n_fft = F::SIZE;
    let half_n = n_fft / 2;
    let ap_win = (n_fft / AP_SYNTH_WIN_DIV).max(MIN_AP_WIN_SAMPLES);
    let ap_hop = ap_win / 2;
    let max_linear_len = n_fft - ap_win;
    let inv_hop = 1.0 / (cfg.hop as f32);

    let hann: Vec<f32> = (0..ap_win)
        .map(|i| 0.5 * (1.0 - libm::cosf(core::f32::consts::TAU * (i as f32) / (ap_win as f32))))
        .collect();
    let mut rng = StdRand::with_seed(NOISE_PRNG_SEED);
    let mut white = vec![0.0_f32; cfg.dst_len + ap_win];
    for slot in &mut white {
        let mut sum = 0.0_f64;
        for _ in 0..GAUSSIAN_SUM_TERMS {
            sum += rng.next_float();
        }
        *slot = ((sum - GAUSSIAN_MEAN_OFFSET) as f32) * GAUSSIAN_NORM;
    }

    let mut y_ap = vec![0.0_f32; cfg.dst_len + n_fft];
    let mut log_mag = vec![0.0_f32; half_n + 1];
    let mut ap = vec![0.0_f32; half_n + 1];
    let mut h_min = vec![Complex::new(0.0_f32, 0.0_f32); half_n + 1];

    let mut start = 0_usize;
    while start < cfg.dst_len {
        let mid = (start + ap_hop).min(cfg.dst_len - 1);
        let (voiced, target_rms) = fill_interpolated_frame(
            frames,
            tau_map[mid] * inv_hop,
            cfg.formant_scale,
            f0_dst_track[mid],
            cfg.breathiness,
            cfg.sr,
            (&mut log_mag, &mut ap),
        );
        if voiced >= VOICED_AP_MIN_GATE && target_rms > MIN_ACTIVE_RMS {
            compute_minimum_phase_spectrum::<F>(
                &log_mag,
                &ap,
                target_rms,
                (cfg.sr, 0.0),
                &mut scratch.buf_a,
                &mut h_min,
            );
            scratch.buf_b.fill(Complex::new(0.0, 0.0));
            for k in 0..ap_win {
                scratch.buf_b[k] = Complex::new(white[start + k] * hann[k], 0.0);
            }
            F::forward(&mut scratch.buf_b);
            let bin_hz = cfg.sr / (n_fft as f32);
            let breath_curve = if cfg.breathiness > 0.0 {
                libm::powf(cfg.breathiness.clamp(0.0, 1.0), BREATH_CURVE_EXP)
            } else {
                0.0
            };
            let asp_amp = target_rms * BREATH_ASPIRATION_GAIN * breath_curve * voiced;
            scratch.buf_b[0] = Complex::new(0.0, 0.0);
            for b in 1..half_n {
                let freq = (b as f32) * bin_hz;
                let asp_shelf = if asp_amp > 0.0 && freq > BREATH_SHELF_START_HZ {
                    let nyq_g = (1.0
                        - ((freq - 0.39 * cfg.sr) / (0.08 * cfg.sr).max(200.0)).clamp(0.0, 1.0))
                    .clamp(0.0, 1.0);
                    ((freq - BREATH_SHELF_START_HZ) / BREATH_SHELF_SPAN_HZ).clamp(0.0, 1.0) * nyq_g
                } else {
                    0.0
                };
                let shaped =
                    scratch.buf_b[b] * (h_min[b] * ap[b] + Complex::new(asp_amp * asp_shelf, 0.0));
                scratch.buf_b[b] = shaped;
                scratch.buf_b[n_fft - b] = shaped.conj();
            }
            scratch.buf_b[half_n] = Complex::new(0.0, 0.0);
            F::inverse(&mut scratch.buf_b);
            let fade_tail = (max_linear_len / 6).max(8);
            let linear_steady = max_linear_len - fade_tail;
            for k in 0..linear_steady {
                y_ap[start + k] += scratch.buf_b[k].re * AP_SYNTH_GAIN;
            }
            let inv_fade = core::f32::consts::PI / (fade_tail as f32);
            for k in 0..fade_tail {
                let w = f32::midpoint(1.0, libm::cosf((k as f32) * inv_fade));
                y_ap[start + linear_steady + k] +=
                    scratch.buf_b[linear_steady + k].re * AP_SYNTH_GAIN * w;
            }
        }
        start += ap_hop;
    }
    y_ap.truncate(cfg.dst_len);
    for (sample, &g_mod) in y_ap.iter_mut().zip(glottal_mod.iter()) {
        *sample *= g_mod;
    }
    y_ap
}

/// Synthesizes the unvoiced consonant stream via 10 ms 50%-overlap Hann COLA grains advancing at
/// `1.0 * formant_scale` inside each grain — preserving natural fricative/plosive centroids without
/// `2.5–5×` varispeed chipmunking on fast notes or slow-motion smearing on sustained whispers.
#[must_use]
pub(super) fn render_consonant_ola(
    inputs: &WorldPhraseInputs<'_>,
    formant_scale: f32,
    dst_len: usize,
) -> Vec<f32> {
    if dst_len == 0 || inputs.src.is_empty() {
        return vec![0.0_f32; dst_len];
    }
    let scale = sanitize_formant_scale(formant_scale);
    let src_aa = if scale > UNITY_FORMANT_SCALE + FORMANT_UNITY_EPS {
        let aa_hz = (0.45 * inputs.sr / scale).max(2_400.0);
        Some(super::super::super::zero_phase_one_pole_lp(
            inputs.src, aa_hz, inputs.sr,
        ))
    } else {
        None
    };
    let src_ref = src_aa.as_deref().unwrap_or(inputs.src);

    let half = ((libm::roundf(0.5 * CONSONANT_OLA_WIN_SEC * inputs.sr) as usize)
        .clamp(MIN_CONSONANT_WIN_SAMPLES / 2, MAX_CONSONANT_WIN_SAMPLES / 2))
    .max(16);
    let win_len = 2 * half;
    let hop = half;
    let hann: Vec<f32> = (0..win_len)
        .map(|k| 0.5 * (1.0 - libm::cosf(core::f32::consts::TAU * (k as f32) / (win_len as f32))))
        .collect();

    let mut out = vec![0.0_f32; dst_len + win_len];
    let mut center_dst = 0_isize;
    let last_dst = (dst_len - 1) as isize;
    while center_dst - (half as isize) < dst_len as isize {
        let c_clamped = center_dst.clamp(0, last_dst) as usize;
        let c_src = inputs.tau_map[c_clamped];
        for (k, &w) in hann.iter().enumerate() {
            let dst_i = center_dst - (half as isize) + (k as isize);
            if dst_i >= 0 && (dst_i as usize) < dst_len {
                let off = (k as isize - half as isize) as f32;
                out[dst_i as usize] += w * sample_linear(src_ref, c_src + off * scale);
            }
        }
        center_dst += hop as isize;
    }
    out.truncate(dst_len);
    out
}

#[must_use]
pub(super) fn blend_voiced_and_consonants(
    inputs: &WorldPhraseInputs<'_>,
    harm_pcm: &[f32],
    breath_pcm: &[f32],
    cons_pcm: &[f32],
    dst_len: usize,
) -> (Vec<f32>, Vec<f32>) {
    let last_src = inputs.src.len() - 1;
    let raw_blend: Vec<f32> = (0..dst_len)
        .map(|i| {
            let p_idx = (libm::roundf(inputs.tau_map[i].clamp(0.0, last_src as f32)) as usize)
                .min(last_src);
            if inputs.articulation == PhraseArticulation::MelismaOnly
                || inputs.vowel_run_id[p_idx] > 0
            {
                1.0
            } else {
                let g = inputs.voiced_gate[p_idx].max(inputs.modal_curve[p_idx]);
                (g * VOICED_BLEND_GAIN).clamp(0.0, 1.0)
            }
        })
        .collect();
    let smooth_blend =
        super::super::super::zero_phase_one_pole_lp(&raw_blend, CONSONANT_XFADE_LP_HZ, inputs.sr);

    // High-pass consonant stream above spoken fundamental wherever voiced harmonics are active so
    // transitions (`/v, z, m, n, l/`) never superimpose `f0_spoken` onto `f0_sung`.
    let hpf_hz = (CONSONANT_HPF_F0_MULT * inputs.med_f0).max(CONSONANT_HPF_MIN_HZ);
    let cons_lp = super::super::super::zero_phase_one_pole_lp(cons_pcm, hpf_hz, inputs.sr);

    let mut raw_note_gate = vec![0.0_f32; dst_len];
    for nt in inputs.note_targets {
        let g0 = nt.d0.min(dst_len);
        let g1 = nt.d1.min(dst_len);
        raw_note_gate[g0..g1].fill(1.0);
    }
    let note_gate = if raw_note_gate.iter().all(|&g| g > 0.5) {
        raw_note_gate
    } else {
        super::super::super::zero_phase_one_pole_lp(&raw_note_gate, NOTE_GATE_SMOOTH_HZ, inputs.sr)
    };

    let mut note_cursor = 0_usize;
    let init_vel = inputs.note_targets.first().map_or(1.0, |n| n.velocity);
    let mut vel_s1 = init_vel;
    let mut vel_s2 = init_vel;
    let vel_alpha =
        1.0 - libm::expf(-1.0 / (LEGATO_VEL_SMOOTH_SEC * inputs.sr.max(MIN_SMOOTH_SR_HZ)));

    let mut out = Vec::with_capacity(dst_len);
    let mut vel_env = Vec::with_capacity(dst_len);
    for i in 0..dst_len {
        while note_cursor + 1 < inputs.note_targets.len()
            && i >= inputs.note_targets[note_cursor].d1
        {
            note_cursor += 1;
        }
        let target_vel = inputs.note_targets[note_cursor].velocity;
        vel_s1 += vel_alpha * (target_vel - vel_s1);
        vel_s2 += vel_alpha * (vel_s1 - vel_s2);

        let w = smooth_blend[i].clamp(0.0, 1.0);
        let (w_unvoiced, w_voiced) = libm::sincosf(w * core::f32::consts::FRAC_PI_2);
        // `sincosf(w * pi/2)` returns `(sin = voiced_w, cos = unvoiced_w)` equal-power weights!
        let (voiced_w, unvoiced_w) = (w_unvoiced, w_voiced);
        let voiced = harm_pcm[i] + breath_pcm[i];
        let cons_hp = cons_pcm[i] - w * cons_lp[i];
        let unvoiced = cons_hp * UNVOICED_ARTIC_GAIN;
        let active_vel = vel_s2 * note_gate[i].clamp(0.0, 1.0);
        let sample = (voiced * voiced_w + unvoiced * unvoiced_w) * active_vel;
        out.push(if sample.is_finite() { sample } else { 0.0 });
        vel_env.push(vel_s2.max(0.10));
    }
    (out, vel_env)
}
