//! Regression tests for the epoch-synchronous TD-PSOLA singing resynthesis in
//! `render_continuous_phrase_wsola` and `render_notes_with_ferrislm_td_psola`.

use alloc::{string::String, vec, vec::Vec};

use super::{
    PhraseNoteTarget, SungSyllableNote, VoiceSynthConfig,
    psola::{PSOLA_JITTER_MAX_FRAC, PSOLA_SHIMMER_MAX_DB, schedule_phrase_pitch_marks},
    render_continuous_phrase_wsola, render_notes_with_ferrislm_td_psola,
    tau_warp::{VowelWarpInputs, build_vowel_core_tau_map},
};
use crate::pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin};

const TEST_SR: f32 = 24_000.0;
const SPOKEN_F0_HZ: f32 = 195.0;
const SUNG_F0_HZ: f32 = 440.0;
const SUNG_MIDI_A4: u8 = 69;
const SPEECH_DURATION_SEC: f32 = 0.45;
const SUNG_DURATION_SEC: f32 = 0.60;
const SPEECH_FADE_SEC: f32 = 0.025;
const SPEECH_PEAK: f32 = 0.6;
const MAX_HARMONIC_HZ: f32 = 5_000.0;
/// `(centre Hz, bandwidth Hz)` of an open `/a/` vowel.
const VOWEL_A_FORMANTS: [(f32, f32); 3] = [(800.0, 80.0), (1_200.0, 100.0), (2_500.0, 150.0)];
const ANALYSIS_START_FRAC: f32 = 0.3;
const ANALYSIS_END_FRAC: f32 = 0.7;
const YIN_MIN_HZ: f32 = 80.0;
const YIN_MAX_HZ: f32 = 1_000.0;
const MAX_PITCH_ERROR_CENTS: f32 = 20.0;
const CENTS_PER_OCTAVE: f32 = 1_200.0;
const SEMITONES_PER_OCTAVE: f32 = 12.0;
/// The `/a/` envelope puts harmonic 2 (880 Hz, on F1) about 9.6 dB above harmonic 1 (440 Hz).
const MIN_F1_HARMONIC_LEAD_DB: f32 = 3.0;
/// Energy left at the spoken pitch must sit far below the sung fundamental.
const MIN_SPOKEN_PITCH_REJECTION_DB: f32 = 20.0;

const VIBRATO_NOTE_DURATION_SEC: f32 = 0.85;
const VIBRATO_MEASURE_START_SEC: f32 = 0.22;
const VIBRATO_MEASURE_END_SEC: f32 = 0.76;
const SHORT_YIN_WIN_SAMPLES: usize = 480;
const SHORT_YIN_HOP_SAMPLES: usize = 120;
const SHORT_YIN_MIN_HZ: f32 = 250.0;
const SHORT_YIN_MAX_HZ: f32 = 700.0;
const VIBRATO_DEPTH_HALF_ST: f32 = 0.5;
const VIBRATO_DEPTH_WIDE_ST: f32 = 1.2;
const MAX_ZERO_VIBRATO_EXCURSION_ST: f32 = 0.25;
const VIBRATO_EXCURSION_TOLERANCE_FRAC: f32 = 0.30;

const MIN_PERIOD_JITTER_STD_FRAC: f32 = 0.0015;
const MAX_PERIOD_JITTER_BOUND_FRAC: f32 = PSOLA_JITTER_MAX_FRAC;
const MIN_GRAIN_SHIMMER_STD_DB: f32 = 0.15;
const MAX_GRAIN_SHIMMER_BOUND_DB: f32 = PSOLA_SHIMMER_MAX_DB;

fn resonance_magnitude(freq: f32, centre: f32, bandwidth: f32) -> f32 {
    let ratio = freq / centre;
    let damping = freq * bandwidth / (centre * centre);
    1.0 / ((1.0 - ratio * ratio).powi(2) + damping * damping).sqrt()
}

fn vowel_envelope(freq: f32) -> f32 {
    VOWEL_A_FORMANTS
        .iter()
        .map(|&(centre, bandwidth)| resonance_magnitude(freq, centre, bandwidth))
        .product()
}

/// Additive model of a spoken `/a/`: glottal `1/h` source shaped by the vowel formant envelope.
fn synth_spoken_vowel() -> Vec<f32> {
    let n = (SPEECH_DURATION_SEC * TEST_SR) as usize;
    let fade = (SPEECH_FADE_SEC * TEST_SR) as usize;
    let harmonics: Vec<(f32, f32)> = (1..=128)
        .map(|h| (h as f32, h as f32 * SPOKEN_F0_HZ))
        .take_while(|&(_, f)| f < MAX_HARMONIC_HZ)
        .map(|(h, f)| (f, vowel_envelope(f) / h))
        .collect();
    let mut out: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / TEST_SR;
            harmonics
                .iter()
                .map(|&(f, a)| a * libm::sinf(core::f32::consts::TAU * f * t))
                .sum::<f32>()
        })
        .collect();
    let peak = out.iter().fold(1e-9f32, |m, &x| m.max(x.abs()));
    for (i, sample) in out.iter_mut().enumerate() {
        let edge = i.min(n - 1 - i);
        let env = if edge < fade {
            0.5 * (1.0 - libm::cosf(core::f32::consts::PI * edge as f32 / fade as f32))
        } else {
            1.0
        };
        *sample *= SPEECH_PEAK * env / peak;
    }
    out
}

fn render_sung_vowel() -> Vec<f32> {
    let src = synth_spoken_vowel();
    let dst_len = (SUNG_DURATION_SEC * TEST_SR) as usize;
    let target = PhraseNoteTarget {
        d0: 0,
        d1: dst_len,
        start_hz: SUNG_F0_HZ,
        target_hz: SUNG_F0_HZ,
        glide_dur_sec: 0.0,
        velocity: 1.0,
    };
    render_continuous_phrase_wsola(
        &src,
        &[(0, src.len(), 0, dst_len)],
        &[target],
        dst_len,
        TEST_SR,
        0.0,
        false,
    )
}

fn render_note_mono_with_vibrato(src: &[f32], vibrato_depth: f32) -> Vec<f32> {
    let total_frames = (VIBRATO_NOTE_DURATION_SEC * TEST_SR).round() as usize;
    let config = VoiceSynthConfig {
        vibrato_depth,
        sample_rate: TEST_SR,
        text: String::from("aah"),
        ..VoiceSynthConfig::default()
    };
    let notes = [SungSyllableNote {
        text: String::from("aah"),
        midi_note: SUNG_MIDI_A4,
        start_sec: 0.0,
        duration_sec: VIBRATO_NOTE_DURATION_SEC,
        velocity: 1.0,
    }];
    let raw_slices = [src.to_vec()];
    let mut left = vec![0.0f32; total_frames];
    let mut right = vec![0.0f32; total_frames];
    let mut slices = Vec::new();
    let mut syllables = Vec::new();
    render_notes_with_ferrislm_td_psola(
        &config,
        &notes,
        &raw_slices,
        TEST_SR,
        (&mut left, &mut right),
        (&mut slices, &mut syllables),
    );
    left.iter()
        .zip(&right)
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect()
}

fn measure_short_window_f0_excursion_st(mono: &[f32]) -> f32 {
    let start_idx = (VIBRATO_MEASURE_START_SEC * TEST_SR).round() as usize;
    let end_idx = ((VIBRATO_MEASURE_END_SEC * TEST_SR).round() as usize).min(mono.len());
    let mut f0_estimates = Vec::new();
    let mut pos = start_idx;
    while pos + SHORT_YIN_WIN_SAMPLES <= end_idx {
        let f0 = detect_pitch_yin(
            &mono[pos..pos + SHORT_YIN_WIN_SAMPLES],
            TEST_SR,
            SHORT_YIN_MIN_HZ,
            SHORT_YIN_MAX_HZ,
            DEFAULT_YIN_THRESHOLD,
        )
        .expect("sustained vowel frame must be pitched");
        f0_estimates.push(f0);
        pos += SHORT_YIN_HOP_SAMPLES;
    }
    assert!(
        f0_estimates.len() >= 16,
        "expected >= 16 short-window YIN frames, got {}",
        f0_estimates.len()
    );
    let min_f0 = f0_estimates.iter().copied().fold(f32::MAX, f32::min);
    let max_f0 = f0_estimates.iter().copied().fold(0.0f32, f32::max);
    SEMITONES_PER_OCTAVE * libm::log2f(max_f0 / min_f0)
}

fn analysis_window(out: &[f32]) -> &[f32] {
    let lo = (out.len() as f32 * ANALYSIS_START_FRAC) as usize;
    let hi = (out.len() as f32 * ANALYSIS_END_FRAC) as usize;
    &out[lo..hi]
}

/// Hann-windowed single-bin DFT magnitude in dB.
fn tone_level_db(window: &[f32], freq: f32) -> f32 {
    let n = window.len() as f32;
    let (re, im) = window
        .iter()
        .enumerate()
        .fold((0.0f32, 0.0f32), |(re, im), (i, &x)| {
            let hann = 0.5 * (1.0 - libm::cosf(core::f32::consts::TAU * i as f32 / n));
            let phase = core::f32::consts::TAU * freq * i as f32 / TEST_SR;
            (
                re + x * hann * libm::cosf(phase),
                im - x * hann * libm::sinf(phase),
            )
        });
    20.0 * libm::log10f(libm::hypotf(re, im).max(1e-12))
}

#[test]
fn sung_vowel_lands_on_target_pitch() {
    let out = render_sung_vowel();
    let f0 = detect_pitch_yin(
        analysis_window(&out),
        TEST_SR,
        YIN_MIN_HZ,
        YIN_MAX_HZ,
        DEFAULT_YIN_THRESHOLD,
    )
    .expect("sung vowel must be pitched");
    let cents = CENTS_PER_OCTAVE * libm::log2f(f0 / SUNG_F0_HZ);
    assert!(
        cents.abs() <= MAX_PITCH_ERROR_CENTS,
        "sung f0 {f0:.1} Hz is {cents:.1} cents off {SUNG_F0_HZ} Hz"
    );
}

#[test]
fn sung_vowel_keeps_speaker_formant_envelope() {
    let out = render_sung_vowel();
    let window = analysis_window(&out);
    let h1 = tone_level_db(window, SUNG_F0_HZ);
    let h2 = tone_level_db(window, 2.0 * SUNG_F0_HZ);
    assert!(
        h2 - h1 >= MIN_F1_HARMONIC_LEAD_DB,
        "harmonic on F1 must lead the fundamental like the spoken /a/ does: h1 {h1:.1} dB, h2 {h2:.1} dB"
    );
}

#[test]
fn sung_vowel_has_no_spoken_pitch_residue() {
    let out = render_sung_vowel();
    let window = analysis_window(&out);
    let sung = tone_level_db(window, SUNG_F0_HZ);
    let spoken = tone_level_db(window, SPOKEN_F0_HZ);
    assert!(
        sung - spoken >= MIN_SPOKEN_PITCH_REJECTION_DB,
        "spoken pitch leaks into the sung note: sung {sung:.1} dB, spoken {spoken:.1} dB"
    );
}

#[test]
fn sung_vowel_vibrato_excursion_scales_with_depth() {
    let src = synth_spoken_vowel();
    let mono_zero = render_note_mono_with_vibrato(&src, 0.0);
    let mono_half = render_note_mono_with_vibrato(&src, VIBRATO_DEPTH_HALF_ST);
    let mono_wide = render_note_mono_with_vibrato(&src, VIBRATO_DEPTH_WIDE_ST);

    let excursion_zero = measure_short_window_f0_excursion_st(&mono_zero);
    let excursion_half = measure_short_window_f0_excursion_st(&mono_half);
    let excursion_wide = measure_short_window_f0_excursion_st(&mono_wide);

    assert!(
        excursion_zero <= MAX_ZERO_VIBRATO_EXCURSION_ST,
        "0.0 st vibrato excursion {excursion_zero:.3} st exceeded {MAX_ZERO_VIBRATO_EXCURSION_ST} st"
    );

    let expected_half_p2p = 2.0 * VIBRATO_DEPTH_HALF_ST;
    assert!(
        (excursion_half - expected_half_p2p).abs()
            <= VIBRATO_EXCURSION_TOLERANCE_FRAC * expected_half_p2p,
        "0.5 st vibrato peak-to-peak excursion {excursion_half:.3} st outside +-30% of {expected_half_p2p:.2} st"
    );

    let expected_wide_p2p = 2.0 * VIBRATO_DEPTH_WIDE_ST;
    assert!(
        (excursion_wide - expected_wide_p2p).abs()
            <= VIBRATO_EXCURSION_TOLERANCE_FRAC * expected_wide_p2p,
        "1.2 st vibrato peak-to-peak excursion {excursion_wide:.3} st outside +-30% of {expected_wide_p2p:.2} st"
    );
}

#[test]
fn synthesis_periods_have_bounded_micro_variation() {
    let dst_len = (SUNG_DURATION_SEC * TEST_SR) as usize;
    let note_targets = [PhraseNoteTarget {
        d0: 0,
        d1: dst_len,
        start_hz: SUNG_F0_HZ,
        target_hz: SUNG_F0_HZ,
        glide_dur_sec: 0.0,
        velocity: 1.0,
    }];
    let marks = schedule_phrase_pitch_marks(&note_targets, dst_len, TEST_SR, 0.0);
    assert!(marks.len() >= 100, "expected >= 100 synthesis pitch marks");

    let nominal_period = TEST_SR / SUNG_F0_HZ;
    let periods: Vec<f32> = marks.windows(2).map(|w| w[1].pos - w[0].pos).collect();
    let mean_period = periods.iter().sum::<f32>() / periods.len() as f32;
    let var_period = periods
        .iter()
        .map(|&p| (p - mean_period) * (p - mean_period))
        .sum::<f32>()
        / periods.len() as f32;
    let rel_std = var_period.sqrt() / mean_period;
    let max_rel_dev = periods.iter().fold(0.0f32, |m, &p| {
        m.max((p - nominal_period).abs() / nominal_period)
    });

    assert!(
        (MIN_PERIOD_JITTER_STD_FRAC..=MAX_PERIOD_JITTER_BOUND_FRAC).contains(&rel_std),
        "period relative std dev {rel_std:.5} must lie in [{MIN_PERIOD_JITTER_STD_FRAC}, {MAX_PERIOD_JITTER_BOUND_FRAC}]"
    );
    assert!(
        max_rel_dev <= MAX_PERIOD_JITTER_BOUND_FRAC + 1e-4,
        "max fractional period jitter {max_rel_dev:.5} exceeded bound {MAX_PERIOD_JITTER_BOUND_FRAC}"
    );

    let mean_gain = marks.iter().map(|g| g.shimmer_gain).sum::<f32>() / marks.len() as f32;
    let shimmer_dbs: Vec<f32> = marks
        .iter()
        .map(|g| 20.0 * libm::log10f((g.shimmer_gain / mean_gain).max(1e-6)))
        .collect();
    let mean_db = shimmer_dbs.iter().sum::<f32>() / shimmer_dbs.len() as f32;
    let shimmer_std_db = (shimmer_dbs
        .iter()
        .map(|&d| (d - mean_db) * (d - mean_db))
        .sum::<f32>()
        / shimmer_dbs.len() as f32)
        .sqrt();
    assert!(
        (MIN_GRAIN_SHIMMER_STD_DB..=MAX_GRAIN_SHIMMER_BOUND_DB).contains(&shimmer_std_db),
        "grain shimmer std {shimmer_std_db:.3} dB must lie in [{MIN_GRAIN_SHIMMER_STD_DB}, {MAX_GRAIN_SHIMMER_BOUND_DB}] dB"
    );
}

/// Spoken consonant+vowel syllable used by the syllable time-allocation tests.
const ALLOC_CONSONANT_SEC: f32 = 0.090;
const ALLOC_SYLLABLE_SEC: f32 = 0.200;
/// An eighth note at 167 BPM.
const ALLOC_SHORT_NOTE_SEC: f32 = 0.180;
const ALLOC_LONG_NOTE_SEC: f32 = 1.0;
const ALLOC_CONSONANT_ENV: f32 = 0.1;
const ALLOC_VOWEL_ENV: f32 = 1.0;
/// Short sung notes must be carried by the vowel, not by the spoken consonant.
const MIN_SHORT_NOTE_VOWEL_SHARE: f32 = 0.75;
/// The onset consonant must stay audible (at least 30 ms) after compression.
const MIN_KEPT_CONSONANT_SEC: f32 = 0.030;
/// Long notes keep the consonant near its natural spoken length.
const LONG_NOTE_CONSONANT_RATIO_RANGE: core::ops::RangeInclusive<f32> = 0.9..=1.15;

/// Returns how many output samples map onto the spoken consonant for one syllable sung over
/// `note_sec`.
fn consonant_output_samples(note_sec: f32) -> usize {
    let n_src = (ALLOC_SYLLABLE_SEC * TEST_SR) as usize;
    let consonant_end = (ALLOC_CONSONANT_SEC * TEST_SR) as usize;
    let dst_len = (note_sec * TEST_SR) as usize;
    let lp_env: Vec<f32> = (0..n_src)
        .map(|i| {
            if i < consonant_end {
                ALLOC_CONSONANT_ENV
            } else {
                ALLOC_VOWEL_ENV
            }
        })
        .collect();
    let tau_map = build_vowel_core_tau_map(&VowelWarpInputs {
        n_src,
        lp_env: &lp_env,
        syl_spans: &[(0, n_src - 1, 0, dst_len)],
        syl_med_f0s: &[SPOKEN_F0_HZ],
        syl_run_ids: &[1],
        run_bounds: &[(0, 0), (consonant_end, n_src - 1)],
        dst_len,
        sr: TEST_SR,
        articulation: super::world_vocoder::PhraseArticulation::Normal,
    });
    assert!(
        tau_map.windows(2).all(|w| w[1] >= w[0]),
        "tau_map must be monotonic"
    );
    tau_map
        .iter()
        .filter(|&&tau| tau < consonant_end as f32)
        .count()
}

#[test]
fn short_note_gives_most_of_its_time_to_the_vowel() {
    let dst_len = (ALLOC_SHORT_NOTE_SEC * TEST_SR) as usize;
    let consonant_samples = consonant_output_samples(ALLOC_SHORT_NOTE_SEC);
    let vowel_share = 1.0 - consonant_samples as f32 / dst_len as f32;
    assert!(
        vowel_share >= MIN_SHORT_NOTE_VOWEL_SHARE,
        "vowel share {vowel_share:.3} of a short note must be >= {MIN_SHORT_NOTE_VOWEL_SHARE}"
    );
    let kept_consonant_sec = consonant_samples as f32 / TEST_SR;
    assert!(
        kept_consonant_sec >= MIN_KEPT_CONSONANT_SEC,
        "consonant kept {kept_consonant_sec:.3} s must be >= {MIN_KEPT_CONSONANT_SEC} s"
    );
}

#[test]
fn long_note_keeps_consonant_near_spoken_length() {
    let consonant_samples = consonant_output_samples(ALLOC_LONG_NOTE_SEC);
    let ratio = consonant_samples as f32 / (ALLOC_CONSONANT_SEC * TEST_SR);
    assert!(
        LONG_NOTE_CONSONANT_RATIO_RANGE.contains(&ratio),
        "long-note consonant length ratio {ratio:.3} must lie in {LONG_NOTE_CONSONANT_RATIO_RANGE:?}"
    );
}

/// Inside the second note's scored window, the vowel must carry the note.
const MIN_ANTICIPATED_VOWEL_SHARE: f32 = 0.85;
/// The second consonant must start before the second note's onset by at least this much.
const MIN_CONSONANT_LEAD_SEC: f32 = 0.020;

#[test]
fn legato_consonant_is_sung_before_the_beat() {
    let syllable_len = (ALLOC_SYLLABLE_SEC * TEST_SR) as usize;
    let consonant_len = (ALLOC_CONSONANT_SEC * TEST_SR) as usize;
    let note_len = (ALLOC_SHORT_NOTE_SEC * TEST_SR) as usize;
    let n_src = 2 * syllable_len;
    let lp_env: Vec<f32> = (0..n_src)
        .map(|i| {
            if i % syllable_len < consonant_len {
                ALLOC_CONSONANT_ENV
            } else {
                ALLOC_VOWEL_ENV
            }
        })
        .collect();
    let second_vowel = (syllable_len + consonant_len, n_src - 1);
    let tau_map = build_vowel_core_tau_map(&VowelWarpInputs {
        n_src,
        lp_env: &lp_env,
        syl_spans: &[
            (0, syllable_len, 0, note_len),
            (syllable_len, n_src - 1, note_len, 2 * note_len),
        ],
        syl_med_f0s: &[SPOKEN_F0_HZ, SPOKEN_F0_HZ],
        syl_run_ids: &[1, 2],
        run_bounds: &[(0, 0), (consonant_len, syllable_len - 1), second_vowel],
        dst_len: 2 * note_len,
        sr: TEST_SR,
        articulation: super::world_vocoder::PhraseArticulation::Normal,
    });
    assert!(
        tau_map.windows(2).all(|w| w[1] >= w[0]),
        "tau_map must be monotonic"
    );
    let second_note = &tau_map[note_len..2 * note_len];
    let vowel_frames = second_note
        .iter()
        .filter(|&&tau| tau >= second_vowel.0 as f32)
        .count();
    let vowel_share = vowel_frames as f32 / note_len as f32;
    assert!(
        vowel_share >= MIN_ANTICIPATED_VOWEL_SHARE,
        "second-note vowel share {vowel_share:.3} must be >= {MIN_ANTICIPATED_VOWEL_SHARE}"
    );
    let consonant_onset = tau_map
        .iter()
        .position(|&tau| tau >= syllable_len as f32)
        .expect("second syllable must be rendered");
    let lead_sec = (note_len as f32 - consonant_onset as f32) / TEST_SR;
    assert!(
        lead_sec >= MIN_CONSONANT_LEAD_SEC,
        "second consonant leads the beat by {lead_sec:.3} s, must be >= {MIN_CONSONANT_LEAD_SEC} s"
    );
}

#[test]
fn sung_vowel_resynthesis_is_deterministic() {
    let out_a = render_sung_vowel();
    let out_b = render_sung_vowel();
    assert_eq!(out_a.len(), out_b.len());
    assert!(
        out_a
            .iter()
            .zip(&out_b)
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "repeated TD-PSOLA renders must be bit-identical"
    );
}

#[test]
fn ml85_vibrato_depth_scales_smoothly_up_to_full_two_semitones() {
    let src = synth_spoken_vowel();
    let depths = [0.0_f32, 0.2, 1.0, 1.8, 2.0];
    let mut excursions = [0.0_f32; 5];
    for (idx, &depth) in depths.iter().enumerate() {
        let mono = render_note_mono_with_vibrato(&src, depth);
        excursions[idx] = measure_short_window_f0_excursion_st(&mono);
    }
    assert!(
        excursions[0] < excursions[1]
            && excursions[1] < excursions[2]
            && excursions[2] < excursions[3]
            && excursions[3] < excursions[4],
        "vibrato F0 excursion must scale monotonically across 0.0..=2.0 st: {excursions:?}"
    );
    assert!(
        excursions[4] >= 2.8,
        "2.0 st vibrato peak-to-peak excursion ({:.3} st) must reach full ~4.0 st swing without hidden low ceiling",
        excursions[4]
    );
}

#[test]
fn ml85_upward_7st_shift_preserves_dispersed_vowel_spectral_envelope() {
    const SRC_HZ: f32 = 185.0;
    const DST_PLUS_7_HZ: f32 = SRC_HZ * 1.498_307_1;
    const VOWEL_O_FORMANTS: [(f32, f32); 3] = [(450.0, 70.0), (850.0, 90.0), (2_400.0, 140.0)];

    let n = (SPEECH_DURATION_SEC * TEST_SR) as usize;
    let mut src = vec![0.0_f32; n];
    for h in 1..=64_u32 {
        let f = (h as f32) * SRC_HZ;
        if f >= MAX_HARMONIC_HZ {
            break;
        }
        let (mut re, mut im) = (1.0_f32, 0.0_f32);
        for &(fc, bw) in &VOWEL_O_FORMANTS {
            let r = f / fc;
            let d = f * bw / (fc * fc);
            let a = 1.0 - r * r;
            let denom = a * a + d * d;
            let (nr, ni) = (re * a + im * d, im * a - re * d);
            re = nr / denom;
            im = ni / denom;
        }
        let mag = libm::hypotf(re, im) / (h as f32);
        let ph = libm::atan2f(im, re) - 0.35 * (h as f32);
        for (i, s) in src.iter_mut().enumerate() {
            let t = i as f32 / TEST_SR;
            *s += mag * libm::cosf(core::f32::consts::TAU * f * t + ph);
        }
    }
    let fade = (SPEECH_FADE_SEC * TEST_SR) as usize;
    let pk = src.iter().fold(1e-9_f32, |m, &x| m.max(x.abs()));
    for (i, s) in src.iter_mut().enumerate() {
        let edge = i.min(n - 1 - i);
        let w = if edge < fade {
            0.5 * (1.0 - libm::cosf(core::f32::consts::PI * (edge as f32) / (fade as f32)))
        } else {
            1.0
        };
        *s = (*s / pk) * SPEECH_PEAK * w;
    }

    let dst_len = (SUNG_DURATION_SEC * TEST_SR) as usize;
    let target = PhraseNoteTarget {
        d0: 0,
        d1: dst_len,
        start_hz: DST_PLUS_7_HZ,
        target_hz: DST_PLUS_7_HZ,
        glide_dur_sec: 0.0,
        velocity: 1.0,
    };
    let sung = render_continuous_phrase_wsola(
        &src,
        &[(0, src.len(), 0, dst_len)],
        &[target],
        dst_len,
        TEST_SR,
        0.0,
        false,
    );
    let win = analysis_window(&sung);

    let mut sung_dbs = Vec::new();
    let mut true_dbs = Vec::new();
    let mut varispeed_dbs = Vec::new();
    let ratio = DST_PLUS_7_HZ / SRC_HZ;
    for h in 1..=10_u32 {
        let f = (h as f32) * DST_PLUS_7_HZ;
        sung_dbs.push(tone_level_db(win, f));
        let env_mag: f32 = VOWEL_O_FORMANTS
            .iter()
            .map(|&(fc, bw)| resonance_magnitude(f, fc, bw))
            .product();
        true_dbs.push(20.0 * libm::log10f((env_mag / (f / SRC_HZ)).max(1e-9)));
        let f_uncomp = f / ratio;
        let var_mag: f32 = VOWEL_O_FORMANTS
            .iter()
            .map(|&(fc, bw)| resonance_magnitude(f_uncomp, fc, bw))
            .product();
        varispeed_dbs.push(20.0 * libm::log10f((var_mag / (f_uncomp / SRC_HZ)).max(1e-9)));
    }
    let center = |v: &[f32]| -> Vec<f32> {
        let m = v.iter().sum::<f32>() / (v.len() as f32);
        v.iter().map(|&x| x - m).collect()
    };
    let (s_c, t_c, v_c) = (center(&sung_dbs), center(&true_dbs), center(&varispeed_dbs));
    let rms_err_psola = (s_c
        .iter()
        .zip(&t_c)
        .map(|(a, b)| (a - b) * (a - b))
        .sum::<f32>()
        / s_c.len() as f32)
        .sqrt();
    let rms_err_uncomp = (v_c
        .iter()
        .zip(&t_c)
        .map(|(a, b)| (a - b) * (a - b))
        .sum::<f32>()
        / v_c.len() as f32)
        .sqrt();
    assert!(
        rms_err_psola < 3.2 && rms_err_psola * 3.0 < rms_err_uncomp,
        "LP-PSOLA +7 st envelope error ({rms_err_psola:.2} dB) must stay < 3.2 dB and >3x better than uncompensated shift ({rms_err_uncomp:.2} dB)"
    );
}

#[test]
fn ml85_short_source_slices_across_sample_rates_never_panic_and_stay_finite() {
    for &sr in &[24_000.0_f32, 48_000.0, 96_000.0] {
        for &src_len in &[16_usize, 28, 35, 63] {
            let src: Vec<f32> = (0..src_len)
                .map(|i| 0.5 * libm::sinf(core::f32::consts::TAU * 180.0 * (i as f32) / sr))
                .collect();
            let dst_len = 256_usize;
            let target = PhraseNoteTarget {
                d0: 0,
                d1: dst_len,
                start_hz: 360.0,
                target_hz: 360.0,
                glide_dur_sec: 0.0,
                velocity: 0.9,
            };
            let out = render_continuous_phrase_wsola(
                &src,
                &[(0, src_len, 0, dst_len)],
                &[target],
                dst_len,
                sr,
                0.5,
                false,
            );
            assert_eq!(out.len(), dst_len);
            assert!(
                out.iter().all(|s| s.is_finite() && s.abs() <= 1.0),
                "sr={sr}, src_len={src_len} must render finite bounded audio without panicking"
            );
        }
    }
}

#[test]
fn ml85_non_finite_vibrato_and_formant_produce_finite_output_on_short_and_long_slices() {
    use super::{TdPsolaSyllableParams, td_psola_single_pass_syllable};

    for &src_len in &[32_usize, 512] {
        let src: Vec<f32> = (0..src_len)
            .map(|i| 0.5 * libm::sinf(core::f32::consts::TAU * 195.0 * (i as f32) / TEST_SR))
            .collect();
        let single = td_psola_single_pass_syllable(&TdPsolaSyllableParams {
            src_slice: &src,
            syllable_text: "la",
            is_melisma: false,
            dst_frames: 1_200,
            sr: TEST_SR,
            start_hz: f32::NAN,
            target_hz: SUNG_F0_HZ,
            glide_dur_sec: f32::NAN,
            vibrato_st: f32::NAN,
            tract_scale: f32::NAN,
            velocity_gain: f32::NAN,
        });
        assert_eq!(single.len(), 1_200);
        assert!(
            single.iter().all(|s| s.is_finite()),
            "td_psola_single_pass_syllable(src_len={src_len}) produced non-finite output on NaN params"
        );

        let cfg = VoiceSynthConfig {
            vibrato_depth: f32::NAN,
            formant_shift: f32::NAN,
            formant_shift_semitones: f32::NAN,
            sample_rate: TEST_SR,
            text: String::from("la"),
            ..VoiceSynthConfig::default()
        };
        let notes = [SungSyllableNote {
            text: String::from("la"),
            midi_note: SUNG_MIDI_A4,
            start_sec: 0.0,
            duration_sec: 0.10,
            velocity: f32::NAN,
        }];
        let total_frames = (0.12 * TEST_SR) as usize;
        let mut left = vec![0.0_f32; total_frames];
        let mut right = vec![0.0_f32; total_frames];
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
        assert!(
            left.iter().chain(&right).all(|s| s.is_finite()),
            "render_notes_with_ferrislm_td_psola(src_len={src_len}) produced non-finite output on NaN config"
        );
    }
}
