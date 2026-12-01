//! Adversarial regression tests verifying natural, artifact-free human singing resynthesis,
//! phonological DP syllable alignment, dry studio imaging, and warm multi-singer choir voicing.

use alloc::{string::String, vec, vec::Vec};

use super::{
    PhraseNoteTarget, SungSyllableNote, VoiceSynthConfig, render_continuous_phrase_wsola,
    render_notes_with_ferrislm_td_psola,
};
use crate::{
    dsp::vocal_synth::{
        VoicePreset, VoiceSynthModel, sung_syllables::slice_speech_for_syllables,
        synthesize_sung_phrase,
    },
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

const TEST_SR: f32 = 24_000.0;
const CENTS_PER_OCTAVE: f32 = 1_200.0;
const YIN_MIN_HZ: f32 = 80.0;
const YIN_MAX_HZ: f32 = 900.0;
const MAX_PITCH_ERROR_CENTS: f32 = 15.0;
const MAX_HARMONIC_HZ: f32 = 9_500.0;

const VOWEL_AH_FORMANTS: [(f32, f32); 3] = [(720.0, 85.0), (1_180.0, 110.0), (2_520.0, 155.0)];

#[must_use]
fn formant_mag(freq_hz: f32, formants: &[(f32, f32)]) -> f32 {
    formants
        .iter()
        .map(|&(fc, bw)| {
            let r = freq_hz / fc;
            let d = freq_hz * bw / (fc * fc);
            let a = 1.0 - r * r;
            1.0 / libm::sqrtf(a * a + d * d)
        })
        .product()
}

#[must_use]
fn dft_power_db(window: &[f32], freq_hz: f32, sr: f32) -> f32 {
    let n = window.len().max(1) as f32;
    let (re, im) = window
        .iter()
        .enumerate()
        .fold((0.0_f32, 0.0_f32), |(re, im), (i, &x)| {
            let hann = 0.5 * (1.0 - libm::cosf(core::f32::consts::TAU * (i as f32) / n));
            let ph = core::f32::consts::TAU * freq_hz * (i as f32) / sr;
            (
                re + x * hann * libm::cosf(ph),
                im - x * hann * libm::sinf(ph),
            )
        });
    let norm = 2.0 / n.max(1.0);
    let power = (re * re + im * im) * norm * norm;
    10.0 * libm::log10f(power.max(1.0e-18))
}

#[must_use]
fn highpass_above(samples: &[f32], cutoff_hz: f32, sr: f32) -> Vec<f32> {
    let lp1 = super::super::zero_phase_one_pole_lp(samples, cutoff_hz, sr);
    let lp2 = super::super::zero_phase_one_pole_lp(&lp1, cutoff_hz, sr);
    samples.iter().zip(&lp2).map(|(&s, &l)| s - l).collect()
}

#[must_use]
fn normalized_autocorr_at_lag(samples: &[f32], lag: usize) -> f32 {
    if samples.len() <= lag + 16 || lag == 0 {
        return 0.0;
    }
    let span = samples.len() - lag;
    let (mut dot, mut e0, mut e1) = (0.0_f64, 0.0_f64, 0.0_f64);
    for i in 0..span {
        let a = f64::from(samples[i]);
        let b = f64::from(samples[i + lag]);
        dot += a * b;
        e0 += a * a;
        e1 += b * b;
    }
    let denom = libm::sqrt(e0 * e1).max(1.0e-15);
    (dot / denom) as f32
}

#[test]
fn sustained_breathy_vowel_keeps_hf_aspiration_decorrelated_not_metallic_buzz() {
    use fast_rands::{Rand, StdRand};

    const SRC_DUR_SEC: f32 = 0.22;
    const DST_DUR_SEC: f32 = 1.10;
    const SRC_F0_HZ: f32 = 215.0;
    const DST_F0_HZ: f32 = 261.63;
    const MAX_HF_PERIODIC_BUZZ_CORR: f32 = 0.55;
    const MIN_LF_HARMONIC_CORR: f32 = 0.90;

    let n_src = (SRC_DUR_SEC * TEST_SR) as usize;
    let fade = (0.020 * TEST_SR) as usize;
    let mut rng = StdRand::with_seed(0xB4EA_7711_5EED_0001);
    let mut raw_noise = vec![0.0_f32; n_src];
    for slot in &mut raw_noise {
        *slot = (rng.next_float() * 2.0 - 1.0) as f32;
    }
    let hf_breath = highpass_above(&raw_noise, 3_600.0, TEST_SR);

    let mut src = vec![0.0_f32; n_src];
    for h in 1..=20_u32 {
        let f = (h as f32) * SRC_F0_HZ;
        if f >= 3_800.0 {
            break;
        }
        let amp = formant_mag(f, &VOWEL_AH_FORMANTS) / libm::powf(h as f32, 1.25);
        for (i, s) in src.iter_mut().enumerate() {
            *s += amp * libm::sinf(core::f32::consts::TAU * f * (i as f32) / TEST_SR);
        }
    }
    let harm_pk = src.iter().fold(1.0e-9_f32, |m, &x| m.max(x.abs()));
    for (i, s) in src.iter_mut().enumerate() {
        let edge = i.min(n_src - 1 - i);
        let w = if edge < fade {
            0.5 * (1.0 - libm::cosf(core::f32::consts::PI * (edge as f32) / (fade as f32)))
        } else {
            1.0
        };
        *s = ((*s / harm_pk) * 0.52 + hf_breath[i] * 0.14) * w;
    }

    let dst_len = (DST_DUR_SEC * TEST_SR) as usize;
    let target = PhraseNoteTarget {
        d0: 0,
        d1: dst_len,
        start_hz: DST_F0_HZ,
        target_hz: DST_F0_HZ,
        glide_dur_sec: 0.0,
        velocity: 0.9,
    };
    let sung = render_continuous_phrase_wsola(
        &src,
        &[(0, n_src, 0, dst_len)],
        &[target],
        dst_len,
        TEST_SR,
        0.0,
        false,
    );

    let lo = (0.25 * dst_len as f32) as usize;
    let hi = (0.80 * dst_len as f32) as usize;
    let steady = &sung[lo..hi];
    let f0 = detect_pitch_yin(
        steady,
        TEST_SR,
        YIN_MIN_HZ,
        YIN_MAX_HZ,
        DEFAULT_YIN_THRESHOLD,
    )
    .expect("sustained breathy vowel must have clear sung pitch");
    let cents_err = (CENTS_PER_OCTAVE * libm::log2f(f0 / DST_F0_HZ)).abs();
    assert!(
        cents_err <= MAX_PITCH_ERROR_CENTS,
        "pitch error {cents_err:.2} cents exceeds {MAX_PITCH_ERROR_CENTS}"
    );

    let lag = libm::roundf(TEST_SR / DST_F0_HZ) as usize;
    let lf = super::super::zero_phase_one_pole_lp(steady, 1_800.0, TEST_SR);
    let hf = highpass_above(steady, 4_200.0, TEST_SR);
    let lf_corr = normalized_autocorr_at_lag(&lf, lag);
    let hf_corr = normalized_autocorr_at_lag(&hf, lag);
    assert!(
        lf_corr >= MIN_LF_HARMONIC_CORR,
        "harmonic body periodicity {lf_corr:.3} dropped below {MIN_LF_HARMONIC_CORR}"
    );
    assert!(
        hf_corr <= MAX_HF_PERIODIC_BUZZ_CORR,
        "5x stretched breath noise froze into periodic metallic buzz: HF lag-T0 autocorr = {hf_corr:.3} (must be <= {MAX_HF_PERIODIC_BUZZ_CORR})"
    );
}

#[test]
fn downward_pitch_shift_preserves_speaker_formants_without_pulse_gap_croak() {
    const SRC_HZ: f32 = 240.0;
    const DST_HZ: f32 = 174.61; // F3 (-5.5 st below soprano spoken F0)
    const MAX_ENV_RMS_ERR_DB: f32 = 3.2;

    let n_src = (0.42 * TEST_SR) as usize;
    let fade = (0.022 * TEST_SR) as usize;
    let mut src = vec![0.0_f32; n_src];
    for h in 1..=40_u32 {
        let f = (h as f32) * SRC_HZ;
        if f >= MAX_HARMONIC_HZ {
            break;
        }
        let amp = formant_mag(f, &VOWEL_AH_FORMANTS) / (h as f32);
        for (i, s) in src.iter_mut().enumerate() {
            *s += amp * libm::sinf(core::f32::consts::TAU * f * (i as f32) / TEST_SR);
        }
    }
    let pk = src.iter().fold(1.0e-9_f32, |m, &x| m.max(x.abs()));
    for (i, s) in src.iter_mut().enumerate() {
        let edge = i.min(n_src - 1 - i);
        let w = if edge < fade {
            0.5 * (1.0 - libm::cosf(core::f32::consts::PI * (edge as f32) / (fade as f32)))
        } else {
            1.0
        };
        *s = (*s / pk) * 0.58 * w;
    }

    let dst_len = (0.65 * TEST_SR) as usize;
    let target = PhraseNoteTarget {
        d0: 0,
        d1: dst_len,
        start_hz: DST_HZ,
        target_hz: DST_HZ,
        glide_dur_sec: 0.0,
        velocity: 0.9,
    };
    let sung = render_continuous_phrase_wsola(
        &src,
        &[(0, n_src, 0, dst_len)],
        &[target],
        dst_len,
        TEST_SR,
        0.0,
        false,
    );
    let win = &sung[(0.25 * dst_len as f32) as usize..(0.75 * dst_len as f32) as usize];
    let f0 = detect_pitch_yin(win, TEST_SR, YIN_MIN_HZ, YIN_MAX_HZ, DEFAULT_YIN_THRESHOLD)
        .expect("downward-shifted vowel must stay cleanly pitched");
    let cents_err = (CENTS_PER_OCTAVE * libm::log2f(f0 / DST_HZ)).abs();
    assert!(
        cents_err <= MAX_PITCH_ERROR_CENTS,
        "downward shift pitch error {cents_err:.2} cents > {MAX_PITCH_ERROR_CENTS}"
    );

    let mut sung_db = Vec::new();
    let mut true_db = Vec::new();
    for h in 1..=12_u32 {
        let f = (h as f32) * DST_HZ;
        sung_db.push(dft_power_db(win, f, TEST_SR));
        let mag = formant_mag(f, &VOWEL_AH_FORMANTS) / (f / SRC_HZ);
        true_db.push(20.0 * libm::log10f(mag.max(1.0e-9)));
    }
    let m_s = sung_db.iter().sum::<f32>() / sung_db.len() as f32;
    let m_t = true_db.iter().sum::<f32>() / true_db.len() as f32;
    let rms_err = libm::sqrtf(
        sung_db
            .iter()
            .zip(&true_db)
            .map(|(&s, &t)| {
                let d = (s - m_s) - (t - m_t);
                d * d
            })
            .sum::<f32>()
            / sung_db.len() as f32,
    );
    assert!(
        rms_err <= MAX_ENV_RMS_ERR_DB,
        "downward -5.5 st formant envelope error {rms_err:.2} dB exceeds {MAX_ENV_RMS_ERR_DB} dB"
    );
}

#[test]
fn phrase_final_vocal_fry_is_healed_without_subharmonic_croak() {
    const MODAL_F0_HZ: f32 = 220.0;
    const FRY_SUBHARM_HZ: f32 = 110.0;
    const DST_F0_HZ: f32 = 261.63;
    const MIN_SUBHARM_REJECTION_DB: f32 = 24.0;

    let n_src = (0.44 * TEST_SR) as usize;
    let fry_onset = (0.55 * n_src as f32) as usize;
    let mut src = vec![0.0_f32; n_src];
    for (i, s) in src.iter_mut().enumerate() {
        let t = (i as f32) / TEST_SR;
        let mut val = 0.0_f32;
        for h in 1..=16_u32 {
            let f = (h as f32) * MODAL_F0_HZ;
            let amp = formant_mag(f, &VOWEL_AH_FORMANTS) / (h as f32);
            val += amp * libm::sinf(core::f32::consts::TAU * f * t);
        }
        if i >= fry_onset {
            let fry_mix = ((i - fry_onset) as f32 / (0.04 * TEST_SR)).clamp(0.0, 1.0);
            let mut sub = 0.0_f32;
            for sh in (1..=15_u32).step_by(2) {
                let f = (sh as f32) * FRY_SUBHARM_HZ;
                let amp = formant_mag(f, &VOWEL_AH_FORMANTS) / (sh as f32);
                sub += amp * libm::sinf(core::f32::consts::TAU * f * t);
            }
            val += 0.85 * fry_mix * sub;
        }
        *s = val;
    }
    let pk = src.iter().fold(1.0e-9_f32, |m, &x| m.max(x.abs()));
    for s in &mut src {
        *s = (*s / pk) * 0.58;
    }

    let dst_len = (0.85 * TEST_SR) as usize;
    let target = PhraseNoteTarget {
        d0: 0,
        d1: dst_len,
        start_hz: DST_F0_HZ,
        target_hz: DST_F0_HZ,
        glide_dur_sec: 0.0,
        velocity: 0.9,
    };
    let sung = render_continuous_phrase_wsola(
        &src,
        &[(0, n_src, 0, dst_len)],
        &[target],
        dst_len,
        TEST_SR,
        0.0,
        false,
    );
    let tail_win = &sung[(0.58 * dst_len as f32) as usize..(0.85 * dst_len as f32) as usize];
    let head_win = &sung[(0.18 * dst_len as f32) as usize..(0.42 * dst_len as f32) as usize];
    let f0_db = dft_power_db(tail_win, DST_F0_HZ, TEST_SR);
    let sub_db = dft_power_db(tail_win, 0.5 * DST_F0_HZ, TEST_SR);
    let rejection = f0_db - sub_db;
    assert!(
        rejection >= MIN_SUBHARM_REJECTION_DB,
        "vocal-fry tail leaked subharmonic croak into held note: f0={f0_db:.1} dB vs f0/2={sub_db:.1} dB (rejection {rejection:.1} dB < {MIN_SUBHARM_REJECTION_DB} dB)"
    );
    let mut env_sq_err = 0.0_f32;
    let mut count = 0_usize;
    for h in 1..=10_u32 {
        let f = (h as f32) * DST_F0_HZ;
        let d = (dft_power_db(tail_win, f, TEST_SR) - f0_db)
            - (dft_power_db(head_win, f, TEST_SR) - dft_power_db(head_win, DST_F0_HZ, TEST_SR));
        env_sq_err += d * d;
        count += 1;
    }
    let env_rms_db = libm::sqrtf(env_sq_err / (count.max(1) as f32));
    assert!(
        env_rms_db <= 3.5,
        "healed vocal-fry tail distorted modal formant envelope vs clean head: {env_rms_db:.2} dB > 3.5 dB"
    );
}

#[test]
fn dry_rendered_phrase_is_centered_without_baked_bathroom_slapback() {
    let n_src = (0.35 * TEST_SR) as usize;
    let src: Vec<f32> = (0..n_src)
        .map(|i| 0.5 * libm::sinf(core::f32::consts::TAU * 210.0 * (i as f32) / TEST_SR))
        .collect();
    let cfg = VoiceSynthConfig {
        vibrato_depth: 0.0,
        sample_rate: TEST_SR,
        text: String::from("la"),
        ..VoiceSynthConfig::default()
    };
    let notes = [SungSyllableNote {
        text: String::from("la"),
        midi_note: 60,
        start_sec: 0.0,
        duration_sec: 0.50,
        velocity: 0.9,
    }];
    let total = (0.55 * TEST_SR) as usize;
    let mut left = vec![0.0_f32; total];
    let mut right = vec![0.0_f32; total];
    let mut slices = Vec::new();
    let mut syllables = Vec::new();
    render_notes_with_ferrislm_td_psola(
        &cfg,
        &notes,
        &[src],
        TEST_SR,
        (&mut left, &mut right),
        (&mut slices, &mut syllables),
    );
    let max_side_diff = left
        .iter()
        .zip(&right)
        .fold(0.0_f32, |m, (&l, &r)| m.max((l - r).abs()));
    assert!(
        max_side_diff <= 1.0e-6,
        "dry sung vocal leaked baked out-of-phase comb slapback (max |L - R| = {max_side_diff:.5})"
    );
}

#[test]
fn phonological_dp_slicer_keeps_every_syllable_nucleus_intact() {
    // Realistic 5-syllable timing for "Feel the gold-en flame":
    // long vowel, very short unstressed "the", stressed "gold", short schwa "en",
    // fricative+liquid onset + long phrase-final diphthong "flame".
    let syllable_specs: [(&str, f32, f32, f32); 5] = [
        ("Feel", 0.04, 0.24, 0.03),
        ("the", 0.02, 0.07, 0.02),
        ("gold", 0.03, 0.22, 0.04),
        ("en", 0.01, 0.08, 0.03),
        ("flame", 0.09, 0.34, 0.05),
    ];
    let mut mono = Vec::new();
    let mut true_vowel_ranges = Vec::new();
    for &(_, onset_s, vowel_s, coda_s) in &syllable_specs {
        let onset_n = (onset_s * TEST_SR) as usize;
        let vowel_n = (vowel_s * TEST_SR) as usize;
        let coda_n = (coda_s * TEST_SR) as usize;
        for i in 0..onset_n {
            mono.push(0.03 * libm::sinf(core::f32::consts::TAU * 4_400.0 * (i as f32) / TEST_SR));
        }
        let v0 = mono.len();
        for i in 0..vowel_n {
            let u = (i as f32) / (vowel_n.max(1) as f32);
            let env = libm::sinf(core::f32::consts::PI * u);
            let t = (i as f32) / TEST_SR;
            let sig = 0.35 * libm::sinf(core::f32::consts::TAU * 210.0 * t)
                + 0.45 * libm::sinf(core::f32::consts::TAU * 680.0 * t)
                + 0.28 * libm::sinf(core::f32::consts::TAU * 1_350.0 * t);
            mono.push(env * sig);
        }
        let v1 = mono.len();
        true_vowel_ranges.push((v0, v1));
        mono.extend(core::iter::repeat_n(0.0_f32, coda_n));
    }

    let labels: Vec<&str> = syllable_specs.iter().map(|&(w, ..)| w).collect();
    let slices = slice_speech_for_syllables(&mono, TEST_SR, &labels);
    assert_eq!(slices.len(), syllable_specs.len());
    for (idx, (&(s0, s1), &(v0, v1))) in slices.iter().zip(&true_vowel_ranges).enumerate() {
        let overlap = s1.min(v1).saturating_sub(s0.max(v0));
        let recall = (overlap as f32) / ((v1 - v0).max(1) as f32);
        assert!(
            recall >= 0.75,
            "syllable {idx} ({:?}) captured only {:.1}% of its true vowel [{v0}..{v1}] inside slice [{s0}..{s1}]",
            labels[idx],
            recall * 100.0
        );
    }
}

#[test]
fn choir_preset_produces_warm_decorrelated_mono_safe_ensemble() {
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Choir,
        model: VoiceSynthModel::Formant,
        vowel: Some(String::from("aah")),
        vibrato_depth: 0.12,
        breathiness: 0.05,
        sample_rate: TEST_SR,
        base_midi: 60,
        ..VoiceSynthConfig::default()
    };
    let notes = [SungSyllableNote {
        text: String::from("aah"),
        midi_note: 60,
        start_sec: 0.0,
        duration_sec: 0.90,
        velocity: 0.85,
    }];
    let out = synthesize_sung_phrase(&cfg, &notes, 0.95, TEST_SR);
    let lo = (0.20 * TEST_SR) as usize;
    let hi = (0.75 * TEST_SR) as usize;

    let mut mid_e = 0.0_f64;
    let mut side_e = 0.0_f64;
    let mut dot_lr = 0.0_f64;
    let mut l_e = 0.0_f64;
    let mut r_e = 0.0_f64;
    let mut mid_sig = Vec::with_capacity(hi - lo);
    for i in lo..hi {
        let l = f64::from(out.left[i]);
        let r = f64::from(out.right[i]);
        let m = f64::midpoint(l, r);
        let s = 0.5 * (l - r);
        mid_e += m * m;
        side_e += s * s;
        dot_lr += l * r;
        l_e += l * l;
        r_e += r * r;
        mid_sig.push(m as f32);
    }
    let width = libm::sqrt(side_e / mid_e.max(1.0e-12));
    let corr = dot_lr / libm::sqrt(l_e * r_e).max(1.0e-12);
    assert!(
        width >= 0.12,
        "choir ensemble lacks genuine multi-singer stereo width (side/mid = {width:.3} < 0.12)"
    );
    assert!(
        corr >= 0.45,
        "choir ensemble stereo spread lost mono compatibility (corr = {corr:.3} < 0.45)"
    );

    let hf = highpass_above(&mid_sig, 3_200.0, TEST_SR);
    let body = super::super::zero_phase_one_pole_lp(&mid_sig, 1_600.0, TEST_SR);
    let hf_rms =
        libm::sqrtf(hf.iter().map(|&x| x * x).sum::<f32>() / hf.len().max(1) as f32).max(1.0e-9);
    let body_rms = libm::sqrtf(body.iter().map(|&x| x * x).sum::<f32>() / body.len().max(1) as f32)
        .max(1.0e-9);
    let hf_rel_db = 20.0 * libm::log10f(hf_rms / body_rms);
    assert!(
        hf_rel_db <= -16.0,
        "choir voicing has harsh upper-harmonic buzz (HF/body = {hf_rel_db:.1} dB, must be <= -16.0 dB)"
    );
}

#[test]
fn sanitize_lyric_text_strips_melisma_underscores_and_hyphens_preserving_words() {
    use super::sanitize_lyric_text_for_tts;

    assert_eq!(
        sanitize_lyric_text_for_tts("Hold the mid-night light"),
        "Hold the midnight light"
    );
    assert_eq!(
        sanitize_lyric_text_for_tts("Hold the mid-night light _ _"),
        "Hold the midnight light"
    );
    assert_eq!(sanitize_lyric_text_for_tts("de _ sa _ _"), "de sa");
    assert_eq!(sanitize_lyric_text_for_tts("_ _ - _"), "");
}

#[must_use]
fn synth_harmonic_vowel_at_sr(sr: f32, dur_sec: f32, f0_start: f32, f0_end: f32) -> Vec<f32> {
    let n = (dur_sec * sr) as usize;
    let fade = (0.020 * sr) as usize;
    let mut out = vec![0.0_f32; n];
    let mut phase = 0.0_f64;
    for (i, slot) in out.iter_mut().enumerate() {
        let u = (i as f32) / (n.max(1) as f32);
        let inst_f0 = f0_start + (f0_end - f0_start) * u;
        phase += f64::from(inst_f0) / f64::from(sr);
        let mut acc = 0.0_f32;
        for h in 1..=36_u32 {
            let f = (h as f32) * inst_f0;
            if f >= (0.44 * sr).min(MAX_HARMONIC_HZ) {
                break;
            }
            let amp = formant_mag(f, &VOWEL_AH_FORMANTS) / (h as f32);
            acc += amp * libm::sin(core::f64::consts::TAU * phase * f64::from(h)) as f32;
        }
        *slot = acc;
    }
    let pk = out.iter().fold(1.0e-9_f32, |m, &x| m.max(x.abs()));
    for (i, slot) in out.iter_mut().enumerate() {
        let edge = i.min(n - 1 - i);
        let w = if edge < fade {
            0.5 * (1.0 - libm::cosf(core::f32::consts::PI * (edge as f32) / (fade as f32)))
        } else {
            1.0
        };
        *slot = (*slot / pk) * 0.56 * w;
    }
    out
}

#[must_use]
fn rms_of(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    libm::sqrtf(samples.iter().map(|&x| x * x).sum::<f32>() / (samples.len() as f32))
}

#[test]
fn dc_offset_is_strictly_bounded_across_world_choir_and_formant_voices() {
    const MAX_DC_ABS: f32 = 0.006;

    for &sr in &[24_000.0_f32, 48_000.0_f32, 96_000.0_f32] {
        let src = synth_harmonic_vowel_at_sr(sr, 0.36, 205.0, 205.0);
        let dst_len = (0.55 * sr) as usize;
        let target = PhraseNoteTarget {
            d0: 0,
            d1: dst_len,
            start_hz: 261.63,
            target_hz: 261.63,
            glide_dur_sec: 0.0,
            velocity: 0.9,
        };
        let sung = render_continuous_phrase_wsola(
            &src,
            &[(0, src.len(), 0, dst_len)],
            &[target],
            dst_len,
            sr,
            0.0,
            false,
        );
        let steady = &sung[(0.20 * dst_len as f32) as usize..(0.80 * dst_len as f32) as usize];
        let dc = (steady.iter().sum::<f32>() / steady.len().max(1) as f32).abs();
        assert!(
            dc <= MAX_DC_ABS,
            "WORLD vocoder at {sr} Hz leaked unipolar DC offset {dc:.5} > {MAX_DC_ABS}"
        );
    }

    for preset in [VoicePreset::Choir, VoicePreset::Nova, VoicePreset::Robot] {
        let cfg = VoiceSynthConfig {
            voice: preset,
            model: VoiceSynthModel::Formant,
            vowel: Some(String::from("aah")),
            sample_rate: 44_100.0,
            ..VoiceSynthConfig::default()
        };
        let notes = [SungSyllableNote {
            text: String::from("aah"),
            midi_note: 60,
            start_sec: 0.0,
            duration_sec: 0.60,
            velocity: 0.9,
        }];
        let out = synthesize_sung_phrase(&cfg, &notes, 0.65, 44_100.0);
        let steady = &out.left[8_820..22_050];
        let dc = (steady.iter().sum::<f32>() / steady.len() as f32).abs();
        assert!(
            dc <= MAX_DC_ABS,
            "Formant preset {preset:?} leaked DC offset {dc:.5} > {MAX_DC_ABS}"
        );
    }
}

#[test]
fn sample_rates_24k_32k_48k_96k_preserve_formants_and_clean_harmonic_glides() {
    const DST_F0_HZ: f32 = 261.63;
    let mut ref_rel_f2_db: Option<f32> = None;

    for &sr in &[24_000.0_f32, 32_000.0_f32, 48_000.0_f32, 96_000.0_f32] {
        let src = synth_harmonic_vowel_at_sr(sr, 0.40, 185.0, 245.0);
        let dst_len = (0.60 * sr) as usize;
        let target = PhraseNoteTarget {
            d0: 0,
            d1: dst_len,
            start_hz: DST_F0_HZ,
            target_hz: DST_F0_HZ,
            glide_dur_sec: 0.0,
            velocity: 0.9,
        };
        let sung = render_continuous_phrase_wsola(
            &src,
            &[(0, src.len(), 0, dst_len)],
            &[target],
            dst_len,
            sr,
            0.0,
            false,
        );
        let win = &sung[(0.25 * dst_len as f32) as usize..(0.78 * dst_len as f32) as usize];
        let f0 = detect_pitch_yin(win, sr, YIN_MIN_HZ, YIN_MAX_HZ, DEFAULT_YIN_THRESHOLD)
            .expect("glided source must stay pitched across all sample rates");
        let cents_err = (CENTS_PER_OCTAVE * libm::log2f(f0 / DST_F0_HZ)).abs();
        assert!(
            cents_err <= MAX_PITCH_ERROR_CENTS,
            "sr={sr}: pitch error {cents_err:.2}c > {MAX_PITCH_ERROR_CENTS}c"
        );
        // Clean harmonic source with glide must NOT be misclassified as hoarse hiss in 2-4 kHz
        let lag = libm::roundf(sr / DST_F0_HZ) as usize;
        let upper_mid =
            super::super::zero_phase_one_pole_lp(&highpass_above(win, 2_000.0, sr), 4_200.0, sr);
        let um_corr = normalized_autocorr_at_lag(&upper_mid, lag);
        assert!(
            um_corr >= 0.72,
            "sr={sr}: glided harmonic vowel degraded into hoarse hiss (2-4 kHz lag-T0 corr = {um_corr:.3} < 0.72)"
        );

        let f1_db = dft_power_db(win, 3.0 * DST_F0_HZ, sr);
        let f2_db = dft_power_db(win, 5.0 * DST_F0_HZ, sr);
        let rel = f2_db - f1_db;
        if let Some(ref_rel) = ref_rel_f2_db {
            assert!(
                (rel - ref_rel).abs() <= 3.5,
                "sr={sr}: formant F2/F1 tilt {rel:.2} dB drifted > 3.5 dB from 24 kHz reference {ref_rel:.2} dB"
            );
        } else {
            ref_rel_f2_db = Some(rel);
        }
    }
}

#[test]
fn phrase_velocity_dynamics_plosive_spike_immunity_and_quiet_speaker_recovery() {
    let base_src = synth_harmonic_vowel_at_sr(TEST_SR, 0.36, 210.0, 210.0);
    let dst_len = (0.50 * TEST_SR) as usize;

    let loud = render_continuous_phrase_wsola(
        &base_src,
        &[(0, base_src.len(), 0, dst_len)],
        &[PhraseNoteTarget {
            d0: 0,
            d1: dst_len,
            start_hz: 261.63,
            target_hz: 261.63,
            glide_dur_sec: 0.0,
            velocity: 0.95,
        }],
        dst_len,
        TEST_SR,
        0.0,
        false,
    );
    let soft = render_continuous_phrase_wsola(
        &base_src,
        &[(0, base_src.len(), 0, dst_len)],
        &[PhraseNoteTarget {
            d0: 0,
            d1: dst_len,
            start_hz: 261.63,
            target_hz: 261.63,
            glide_dur_sec: 0.0,
            velocity: 0.45,
        }],
        dst_len,
        TEST_SR,
        0.0,
        false,
    );
    let win = (0.25 * dst_len as f32) as usize..(0.75 * dst_len as f32) as usize;
    let vel_diff_db =
        20.0 * libm::log10f(rms_of(&loud[win.clone()]) / rms_of(&soft[win.clone()]).max(1.0e-9));
    assert!(
        (4.8..=8.5).contains(&vel_diff_db),
        "phrase peak normalization erased note velocity dynamics: vel 0.95 vs 0.45 differed by {vel_diff_db:.2} dB (expected ~6.5 dB)"
    );

    // Injecting an isolated 0.96 unvoiced plosive burst at onset must NOT crush vowel RMS by 6 dB
    let mut spiked_src = base_src.clone();
    spiked_src[8] = 0.96;
    spiked_src[9] = -0.94;
    let spiked_sung = render_continuous_phrase_wsola(
        &spiked_src,
        &[(0, spiked_src.len(), 0, dst_len)],
        &[PhraseNoteTarget {
            d0: 0,
            d1: dst_len,
            start_hz: 261.63,
            target_hz: 261.63,
            glide_dur_sec: 0.0,
            velocity: 0.95,
        }],
        dst_len,
        TEST_SR,
        0.0,
        false,
    );
    let spike_vowel_drop_db = (20.0
        * libm::log10f(rms_of(&loud[win.clone()]) / rms_of(&spiked_sung[win.clone()]).max(1.0e-9)))
    .abs();
    assert!(
        spike_vowel_drop_db <= 1.5,
        "single plosive transient changed phrase vowel loudness by {spike_vowel_drop_db:.2} dB > 1.5 dB"
    );

    // Quiet speaker embedding (like PocketTTS cosette at -12 dB) must match standard speaker level within 2 dB
    let quiet_src: Vec<f32> = base_src.iter().map(|&x| x * 0.22).collect();
    let quiet_sung = render_continuous_phrase_wsola(
        &quiet_src,
        &[(0, quiet_src.len(), 0, dst_len)],
        &[PhraseNoteTarget {
            d0: 0,
            d1: dst_len,
            start_hz: 261.63,
            target_hz: 261.63,
            glide_dur_sec: 0.0,
            velocity: 0.95,
        }],
        dst_len,
        TEST_SR,
        0.0,
        false,
    );
    let speaker_mismatch_db = (20.0
        * libm::log10f(rms_of(&loud[win.clone()]) / rms_of(&quiet_sung[win]).max(1.0e-9)))
    .abs();
    assert!(
        speaker_mismatch_db <= 2.0,
        "quiet speaker embedding stayed {speaker_mismatch_db:.2} dB quieter than standard speaker (> 2.0 dB)"
    );
}

#[test]
fn high_register_formant_sweep_loudness_stability_and_d6_e6_pitch_ceiling() {
    let src = synth_harmonic_vowel_at_sr(44_100.0, 0.36, 220.0, 220.0);
    let dst_len = (0.42 * 44_100.0) as usize;
    let mut note_dbs = Vec::new();
    for midi in 72..=79_u8 {
        let hz = 440.0 * libm::powf(2.0, (f32::from(midi) - 69.0) / 12.0);
        let sung = render_continuous_phrase_wsola(
            &src,
            &[(0, src.len(), 0, dst_len)],
            &[PhraseNoteTarget {
                d0: 0,
                d1: dst_len,
                start_hz: hz,
                target_hz: hz,
                glide_dur_sec: 0.0,
                velocity: 0.9,
            }],
            dst_len,
            44_100.0,
            0.0,
            false,
        );
        let steady = &sung[(0.25 * dst_len as f32) as usize..(0.75 * dst_len as f32) as usize];
        note_dbs.push(20.0 * libm::log10f(rms_of(steady).max(1.0e-9)));
    }
    let min_db = note_dbs.iter().copied().fold(f32::INFINITY, f32::min);
    let max_db = note_dbs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_db - min_db <= 3.8,
        "high-register C5..G5 sweep pumped {min_db:.1}..{max_db:.1} dB ({:.2} dB > 3.8 dB)",
        max_db - min_db
    );

    // D6 (MIDI 86 = 1174.66 Hz) and E6 (MIDI 88 = 1318.51 Hz) must NOT be clamped at 1100 Hz
    for (midi, target_hz) in [(86_u8, 1_174.66_f32), (88_u8, 1_318.51_f32)] {
        let cfg = VoiceSynthConfig {
            voice: VoicePreset::Shimmer,
            model: VoiceSynthModel::Formant,
            vowel: Some(String::from("aah")),
            vibrato_depth: 0.0,
            sample_rate: 44_100.0,
            ..VoiceSynthConfig::default()
        };
        let notes = [SungSyllableNote {
            text: String::from("aah"),
            midi_note: midi,
            start_sec: 0.0,
            duration_sec: 0.45,
            velocity: 0.9,
        }];
        let out = synthesize_sung_phrase(&cfg, &notes, 0.50, 44_100.0);
        let win = &out.left[4_410..15_435];
        let detected = detect_pitch_yin(win, 44_100.0, 400.0, 1_800.0, DEFAULT_YIN_THRESHOLD)
            .expect("D6/E6 soprano note must be cleanly pitched");
        let cents_err = (CENTS_PER_OCTAVE * libm::log2f(detected / target_hz)).abs();
        assert!(
            cents_err <= 20.0,
            "MIDI {midi} ({target_hz:.1} Hz) clamped to {detected:.1} Hz ({cents_err:.1}c > 20c)"
        );
    }
}

#[test]
fn compressed_sibilant_preserves_centroid_and_tau_map_is_monotonic_without_holes() {
    use super::tau_warp::{VowelWarpInputs, build_vowel_core_tau_map};

    let sr = 44_100.0_f32;
    // 95 ms /sh/ (~3.0 kHz bandpass) + 220 ms vowel compressed onto a 220 ms eighth note
    let n_fric = (0.095 * sr) as usize;
    let n_vow = (0.220 * sr) as usize;
    let mut src = Vec::with_capacity(n_fric + n_vow);
    let mut res = crate::dsp::vocal_synth::FormantResonator::default();
    let mut rng = fast_rands::StdRand::with_seed(0x51B1_1A47_0001);
    for i in 0..n_fric {
        let u = (i as f32) / (n_fric as f32);
        let w = libm::sinf(core::f32::consts::PI * u);
        let white = (fast_rands::Rand::next_float(&mut rng) * 2.0 - 1.0) as f32;
        src.push(res.process(white, 3_000.0, 600.0, sr) * 0.55 * w);
    }
    src.extend_from_slice(&synth_harmonic_vowel_at_sr(sr, 0.220, 220.0, 220.0));

    let dst_len = (0.210 * sr) as usize;
    let sung = render_continuous_phrase_wsola(
        &src,
        &[(0, src.len(), 0, dst_len)],
        &[PhraseNoteTarget {
            d0: 0,
            d1: dst_len,
            start_hz: 261.63,
            target_hz: 261.63,
            glide_dur_sec: 0.0,
            velocity: 0.9,
        }],
        dst_len,
        sr,
        0.0,
        false,
    );
    let onset_slice = &sung[(0.008 * sr) as usize..(0.042 * sr) as usize];
    let e_3k = libm::powf(10.0, 0.1 * dft_power_db(onset_slice, 3_000.0, sr));
    let e_8k = libm::powf(10.0, 0.1 * dft_power_db(onset_slice, 8_200.0, sr));
    assert!(
        e_3k >= 2.0 * e_8k,
        "compressed /sh/ sibilant varispeed-chipmunked to 8.2 kHz (e_3k={e_3k:.3e} vs e_8k={e_8k:.3e})"
    );

    // Exact 124 BPM @ 44.1 kHz rounding reproduction (bar 1 of midnight_signal_vocal_anthem.tona)
    let beat_sec = 60.0 / 124.0;
    let step_sec = 0.25 * beat_sec;
    let step_lens = [3_usize, 2, 2, 2, 5];
    let mut beat_acc = 0_usize;
    let total_dst = libm::roundf(14.0 * step_sec * sr) as usize;
    let n_phrase_src = 20_000_usize;
    let lp_env = vec![0.4_f32; n_phrase_src];
    let mut spans = Vec::new();
    for (idx, &sl) in step_lens.iter().enumerate() {
        let d0 = libm::roundf((beat_acc as f32) * step_sec * sr) as usize;
        let dur = libm::roundf((sl as f32) * step_sec * sr) as usize;
        let d1 = (d0 + dur).min(total_dst);
        spans.push((idx * 4_000, (idx + 1) * 4_000, d0, d1));
        beat_acc += sl;
    }
    let tau = build_vowel_core_tau_map(&VowelWarpInputs {
        n_src: n_phrase_src,
        lp_env: &lp_env,
        syl_spans: &spans,
        syl_med_f0s: &[220.0; 5],
        syl_run_ids: &[1, 2, 3, 4, 5],
        run_bounds: &[
            (0, 0),
            (400, 3_600),
            (4_400, 7_600),
            (8_400, 11_600),
            (12_400, 15_600),
            (16_400, 19_600),
        ],
        dst_len: total_dst,
        sr,
        articulation: super::world_vocoder::PhraseArticulation::Normal,
    });
    for w in tau.windows(2) {
        assert!(
            w[1] + 1.0 >= w[0],
            "tau_map teleported backward ({:.1} -> {:.1}) due to float-rounding hole",
            w[0],
            w[1]
        );
    }
}

#[test]
fn downward_formant_shift_rolls_off_nyquist_and_vibrato_continues_across_melisma() {
    use super::wsola_phrase::{WsolaPhraseOptions, render_continuous_phrase_wsola_with_options};

    let sr = 22_050.0_f32;
    let src = synth_harmonic_vowel_at_sr(sr, 0.40, 220.0, 220.0);
    let dst_len = (0.55 * sr) as usize;
    let down = render_continuous_phrase_wsola_with_options(
        &src,
        &[(0, src.len(), 0, dst_len)],
        &[PhraseNoteTarget {
            d0: 0,
            d1: dst_len,
            start_hz: 196.0,
            target_hz: 196.0,
            glide_dur_sec: 0.0,
            velocity: 0.9,
        }],
        dst_len,
        WsolaPhraseOptions {
            sr,
            vibrato_st: 0.0,
            formant_scale: crate::fast_math::semitone_ratio(-7.0),
            breathiness: 0.0,
            is_melisma_only: false,
        },
    );
    let steady = &down[(0.25 * dst_len as f32) as usize..(0.75 * dst_len as f32) as usize];
    let body_rms = rms_of(&super::super::zero_phase_one_pole_lp(steady, 2_000.0, sr)).max(1.0e-9);
    let top_rms = rms_of(&highpass_above(steady, 8_200.0, sr));
    let top_rel_db = 20.0 * libm::log10f(top_rms.max(1.0e-9) / body_rms);
    assert!(
        top_rel_db <= -24.0,
        "-7 st formant shift at 22.05 kHz extruded flat Nyquist shelf ({top_rel_db:.1} dB > -24.0 dB)"
    );

    // Melisma continuation ("la _") must NOT reset vibrato to 0 for 75 ms after the `_` boundary
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::Formant,
        vibrato_depth: 0.50,
        sample_rate: TEST_SR,
        ..VoiceSynthConfig::default()
    };
    let notes = [
        SungSyllableNote {
            text: String::from("aah"),
            midi_note: 60,
            start_sec: 0.0,
            duration_sec: 0.45,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("_"),
            midi_note: 60,
            start_sec: 0.45,
            duration_sec: 0.45,
            velocity: 0.9,
        },
    ];
    let out = synthesize_sung_phrase(&cfg, &notes, 0.92, TEST_SR);
    let boundary = (0.45 * TEST_SR) as usize;
    let win_len = (0.045 * TEST_SR) as usize;
    let mut f0s = Vec::new();
    for step in 0..5_usize {
        let s0 = boundary + step * (win_len / 3);
        if let Some(f) = detect_pitch_yin(
            &out.left[s0..s0 + win_len],
            TEST_SR,
            150.0,
            400.0,
            DEFAULT_YIN_THRESHOLD,
        ) {
            f0s.push(f);
        }
    }
    let min_f = f0s.iter().copied().fold(f32::INFINITY, f32::min);
    let max_f = f0s.iter().copied().fold(0.0_f32, f32::max);
    let span_cents = CENTS_PER_OCTAVE * libm::log2f(max_f / min_f.max(1.0));
    assert!(
        span_cents >= 18.0,
        "melisma `_` reset vibrato to dead flat ({span_cents:.1}c < 18.0c) across boundary"
    );
}

#[test]
fn phonology_handles_utf8_accents_cv_morae_and_unstressed_function_nuclei() {
    // 1. Short unstressed vowel 'a' right before 'flame' must NOT lose its nucleus via off-by-one credit
    let specs: [(&str, f32, f32, f32); 4] = [
        ("Reach", 0.03, 0.22, 0.03),
        ("ing", 0.01, 0.09, 0.02),
        ("a", 0.01, 0.065, 0.015),
        ("flame", 0.08, 0.30, 0.04),
    ];
    let mut mono = Vec::new();
    let mut vowels = Vec::new();
    for &(_, on_s, vow_s, cod_s) in &specs {
        mono.extend(core::iter::repeat_n(0.01_f32, (on_s * TEST_SR) as usize));
        let v0 = mono.len();
        let vn = (vow_s * TEST_SR) as usize;
        for i in 0..vn {
            let env = libm::sinf(core::f32::consts::PI * (i as f32) / (vn.max(1) as f32));
            let t = (i as f32) / TEST_SR;
            mono.push(
                env * (0.42 * libm::sinf(core::f32::consts::TAU * 220.0 * t)
                    + 0.38 * libm::sinf(core::f32::consts::TAU * 720.0 * t)),
            );
        }
        vowels.push((v0, mono.len()));
        mono.extend(core::iter::repeat_n(0.0_f32, (cod_s * TEST_SR) as usize));
    }
    let labels: Vec<&str> = specs.iter().map(|&(w, ..)| w).collect();
    let slices = slice_speech_for_syllables(&mono, TEST_SR, &labels);
    for (idx, (&(s0, s1), &(v0, v1))) in slices.iter().zip(&vowels).enumerate() {
        let overlap = s1.min(v1).saturating_sub(s0.max(v0));
        let recall = (overlap as f32) / ((v1 - v0).max(1) as f32);
        assert!(
            recall >= 0.70,
            "syllable {idx} ({:?}) lost its vowel nucleus (recall {:.1}%)",
            labels[idx],
            recall * 100.0
        );
    }

    // 2. Accented Latin vowels ("tú", "corazón", "für") must be treated as full vowel-bearing syllables
    let w_tu = super::super::phonology::syllable_spoken_duration_weight("tú", 0, 2);
    let w_cons = super::super::phonology::syllable_spoken_duration_weight("t", 0, 2);
    assert!(
        w_tu > w_cons + 0.15,
        "UTF-8 accented vowel 'tú' ({w_tu:.3}) was stripped to consonant-only 't' ({w_cons:.3})"
    );

    // 3. Leading neural vocoder warmup hiss (720 ms at ~0.0028 RMS) must NOT be absorbed into Syllable 0
    let lead_hiss_samples = (0.720 * TEST_SR) as usize;
    let mut padded_mono = Vec::with_capacity(lead_hiss_samples + mono.len());
    for i in 0..lead_hiss_samples {
        let t = (i as f32) / TEST_SR;
        padded_mono.push(
            0.0028 * libm::sinf(core::f32::consts::TAU * 3_400.0 * t)
                + 0.0018 * libm::sinf(core::f32::consts::TAU * 420.0 * t),
        );
    }
    padded_mono.extend_from_slice(&mono);
    let padded_slices = slice_speech_for_syllables(&padded_mono, TEST_SR, &labels);
    let min_expected_start = lead_hiss_samples.saturating_sub((0.065 * TEST_SR) as usize);
    assert!(
        padded_slices[0].0 >= min_expected_start,
        "leading 720 ms neural vocoder warmup hiss was absorbed into syllable 0 (started at sample {} < {min_expected_start}, delaying downbeat onset)",
        padded_slices[0].0
    );
}

#[test]
fn breath_knob_spans_full_0_to_1_monotonically_and_cascade_nyquist_is_bounded() {
    use super::wsola_phrase::{WsolaPhraseOptions, render_continuous_phrase_wsola_with_options};

    let src = synth_harmonic_vowel_at_sr(TEST_SR, 0.36, 210.0, 210.0);
    let dst_len = (0.50 * TEST_SR) as usize;
    let mut hf_ratios = Vec::new();
    for &b in &[0.0_f32, 0.15, 0.45, 0.85] {
        let out = render_continuous_phrase_wsola_with_options(
            &src,
            &[(0, src.len(), 0, dst_len)],
            &[PhraseNoteTarget {
                d0: 0,
                d1: dst_len,
                start_hz: 261.63,
                target_hz: 261.63,
                glide_dur_sec: 0.0,
                velocity: 0.9,
            }],
            dst_len,
            WsolaPhraseOptions {
                sr: TEST_SR,
                vibrato_st: 0.0,
                formant_scale: 1.0,
                breathiness: b,
                is_melisma_only: false,
            },
        );
        let win = &out[(0.25 * dst_len as f32) as usize..(0.75 * dst_len as f32) as usize];
        let hf = highpass_above(win, 3_600.0, TEST_SR);
        let lag = libm::roundf(TEST_SR / 261.63) as usize;
        // Higher breathiness reduces HF inter-period correlation monotonically across 0..1
        hf_ratios.push(1.0 - normalized_autocorr_at_lag(&hf, lag));
    }
    assert!(
        hf_ratios[3] > hf_ratios[2] + 0.03 && hf_ratios[2] > hf_ratios[1] + 0.03,
        "breathiness saturated early above 0.09 instead of spanning 0..1 monotonically: {hf_ratios:?}"
    );

    // Shimmer +8 st "ee" at 24 kHz must NOT whistle/saturate from CascadeResonator Nyquist pileup
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Shimmer,
        model: VoiceSynthModel::Formant,
        vowel: Some(String::from("ee")),
        formant_shift: 8.0,
        formant_shift_semitones: 8.0,
        sample_rate: 24_000.0,
        ..VoiceSynthConfig::default()
    };
    let out = synthesize_sung_phrase(
        &cfg,
        &[SungSyllableNote {
            text: String::from("ee"),
            midi_note: 67,
            start_sec: 0.0,
            duration_sec: 0.45,
            velocity: 0.9,
        }],
        0.50,
        24_000.0,
    );
    let steady = &out.left[2_400..8_400];
    let body = rms_of(&super::super::zero_phase_one_pole_lp(
        steady, 3_500.0, 24_000.0,
    ))
    .max(1.0e-9);
    let nyq = rms_of(&highpass_above(steady, 9_200.0, 24_000.0));
    assert!(
        nyq <= 1.2 * body,
        "CascadeResonator Nyquist pileup caused whistle/saturation: nyq={nyq:.4} vs body={body:.4}"
    );
}
