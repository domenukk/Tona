//! Adversarial QA tests (`ML.74-D1`) for [`tonband::dsp::vocal_synth::synthesize_sung_phrase`],
//! covering both `VoiceSynthModel::Formant` and `VoiceSynthModel::PocketTts` (`td_psola`).
//!
//! `td_psola` is private (`mod td_psola;` in `sung_syllables/mod.rs:8`), and is exercised
//! hermetically through its public caller `synthesize_sung_phrase` by seeding pre-rendered
//! 24 kHz mono WAV fixtures in a temporary `FLM_VOICE_CACHE_DIR` with `FLM_DISABLE_EXTERNAL_TTS=1`.

use std::{path::Path, sync::Mutex};

use fast_rands::{Rand, StdRand};
use tonband::{
    dsp::vocal_synth::{
        SungSyllableNote, VoicePreset, VoiceSynthConfig, VoiceSynthModel, synthesize_sung_phrase,
    },
    io::{BitDepth, Cursor, DitherType, WavWriter},
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    match ENV_LOCK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

const ENV_VOICE_CACHE_DIR: &str = "FLM_VOICE_CACHE_DIR";
const ENV_DISABLE_EXTERNAL_TTS: &str = "FLM_DISABLE_EXTERNAL_TTS";
const ENV_VOICE_MODEL: &str = "FLM_VOICE_MODEL";
const ENV_MODEL_DIR: &str = "FLM_MODEL_DIR";
const ENV_SERVE_URL: &str = "FLM_SERVE_URL";

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const CACHE_WAV_SAMPLE_RATE_HZ: u32 = 24_000;
const CACHE_WAV_DURATION_SEC: f32 = 0.55;
const SPOKEN_SOURCE_F0_HZ: f32 = 190.0;
const SPOKEN_SOURCE_PEAK: f32 = 0.62;
const SPOKEN_FADE_SEC: f32 = 0.020;
const MAX_SPOKEN_HARMONIC_HZ: f32 = 5_000.0;
const OPEN_A_FORMANTS: [(f32, f32); 3] = [(800.0, 80.0), (1_200.0, 100.0), (2_500.0, 150.0)];

const DEFAULT_BASE_MIDI_C4: u8 = 60;
const MIDI_C2_65HZ: u8 = 36;
const MIDI_E2_82HZ: u8 = 40;
const MIDI_A4_440HZ: u8 = 69;
const MIDI_E5_659HZ: u8 = 76;
const MIDI_G5_784HZ: u8 = 79;
const FREQ_C2_HZ: f32 = 65.406_39;
const FREQ_A4_HZ: f32 = 440.0;
const FREQ_E5_HZ: f32 = 659.255_1;
const FREQ_G5_HZ: f32 = 783.990_9;

const VERY_SHORT_NOTE_10MS: f32 = 0.010;
const VERY_SHORT_NOTE_25MS: f32 = 0.025;
const VERY_LONG_NOTE_SEC: f32 = 5.0;
const LONG_TAIL_CHECK_START_SEC: f32 = 4.20;
const LONG_TAIL_CHECK_END_SEC: f32 = 4.70;
const MIN_SUSTAINED_RMS: f32 = 0.03;
const MAX_ALLOWED_PEAK: f32 = 1.0;
const MAX_VIBRATO_ST: f32 = 2.0;
const EXPECTED_FULL_VIBRATO_P2P_ST: f32 = 4.0;
const VIBRATO_EXCURSION_TOLERANCE_FRAC: f32 = 0.30;
const MAX_PITCH_ERROR_CENTS: f32 = 25.0;
const CENTS_PER_OCTAVE: f32 = 1_200.0;
const SEMITONES_PER_OCTAVE: f32 = 12.0;
const MAX_BOUNDARY_STEP_DELTA: f32 = 0.35;
const NOISE_RNG_SEED: u64 = 0x4D4C_3734_4E4F_4953;
const CACHE_EVICTION_COUNT: usize = 68;

struct ScopedVocalCacheEnv {
    saved: Vec<(&'static str, Option<String>)>,
}

impl ScopedVocalCacheEnv {
    fn activate(cache_dir: &Path) -> Self {
        let dir_str = cache_dir
            .to_str()
            .expect("temporary cache path must be valid UTF-8");
        let pairs: [(&'static str, Option<&str>); 5] = [
            (ENV_VOICE_CACHE_DIR, Some(dir_str)),
            (ENV_DISABLE_EXTERNAL_TTS, Some("1")),
            (ENV_VOICE_MODEL, None),
            (ENV_MODEL_DIR, None),
            (ENV_SERVE_URL, None),
        ];
        let mut saved = Vec::with_capacity(pairs.len());
        for (key, next_val) in pairs {
            let prev = match std::env::var(key) {
                Ok(v) => Some(v),
                Err(std::env::VarError::NotPresent) => None,
                Err(err) => panic!("invalid UTF-8 in {key}: {err}"),
            };
            saved.push((key, prev));
            // SAFETY: Protected by module-wide `ENV_LOCK` across all tests in this binary.
            unsafe {
                match next_val {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
        Self { saved }
    }
}

impl Drop for ScopedVocalCacheEnv {
    fn drop(&mut self) {
        for (key, prev) in self.saved.drain(..) {
            // SAFETY: Protected by module-wide `ENV_LOCK` across all tests in this binary.
            unsafe {
                match prev {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}

fn write_cached_pocket_wav(cache_dir: &Path, text: &str, base_midi: u8, mono_24k: &[f32]) {
    let cleaned = text.replace('-', "");
    let wav_path = cache_dir.join(tonband::dsp::vocal_synth::pocket_tts_cache_wav_filename(
        VoicePreset::Nova,
        &cleaned,
        base_midi,
    ));
    let cursor = Cursor::new(Vec::new());
    let mut writer = WavWriter::new(
        cursor,
        CACHE_WAV_SAMPLE_RATE_HZ,
        1,
        DitherType::None,
        BitDepth::Pcm16,
    )
    .expect("construct WavWriter for cached vocal fixture");
    writer
        .write_samples(mono_24k)
        .expect("write PCM16 samples to cached vocal fixture");
    writer.finalize().expect("finalize cached vocal WAV");
    std::fs::write(&wav_path, writer.into_inner().into_inner())
        .expect("persist cached vocal WAV to temp dir");
}

fn synth_spoken_vowel_24k() -> Vec<f32> {
    let sr = CACHE_WAV_SAMPLE_RATE_HZ as f32;
    let frames = (CACHE_WAV_DURATION_SEC * sr) as usize;
    let fade = (SPOKEN_FADE_SEC * sr) as usize;
    let harmonics: Vec<(f32, f32)> = (1..=64)
        .map(|h| (h as f32, (h as f32) * SPOKEN_SOURCE_F0_HZ))
        .take_while(|&(_, f)| f < MAX_SPOKEN_HARMONIC_HZ)
        .map(|(h, f)| {
            let env: f32 = OPEN_A_FORMANTS
                .iter()
                .map(|&(c, bw)| {
                    let r = f / c;
                    let d = f * bw / (c * c);
                    1.0 / ((1.0 - r * r).powi(2) + d * d).sqrt()
                })
                .product();
            (f, env / h)
        })
        .collect();
    let mut out: Vec<f32> = (0..frames)
        .map(|i| {
            let t = (i as f32) / sr;
            harmonics
                .iter()
                .map(|&(f, a)| a * (core::f32::consts::TAU * f * t).sin())
                .sum::<f32>()
        })
        .collect();
    let peak = out.iter().fold(1e-9_f32, |m, &s| m.max(s.abs()));
    for (i, sample) in out.iter_mut().enumerate() {
        let edge = i.min(frames - 1 - i);
        let env = if edge < fade {
            0.5 * (1.0 - (core::f32::consts::PI * (edge as f32) / (fade as f32)).cos())
        } else {
            1.0
        };
        *sample *= SPOKEN_SOURCE_PEAK * env / peak;
    }
    out
}

fn assert_finite_and_peak_bounded(label: &str, samples: &[f32]) -> f32 {
    let mut peak = 0.0_f32;
    for (idx, &s) in samples.iter().enumerate() {
        assert!(s.is_finite(), "{label}: non-finite sample {s} at {idx}");
        peak = peak.max(s.abs());
    }
    assert!(
        peak <= MAX_ALLOWED_PEAK,
        "{label}: peak {peak:.4} exceeded hard bound {MAX_ALLOWED_PEAK:.2}"
    );
    peak
}

fn rms_slice(samples: &[f32]) -> f32 {
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / (samples.len().max(1) as f32)).sqrt()
}

fn make_config(model: VoiceSynthModel, text: &str, vibrato_depth: f32) -> VoiceSynthConfig {
    VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model,
        vibrato_depth,
        text: String::from(text),
        sample_rate: SAMPLE_RATE_HZ,
        base_midi: DEFAULT_BASE_MIDI_C4,
        ..VoiceSynthConfig::default()
    }
}

#[test]
fn td_psola_public_pocket_tts_cache_route_engages_and_differs_from_formant() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp voice cache dir");
    let _env = ScopedVocalCacheEnv::activate(temp.path());
    let spoken = synth_spoken_vowel_24k();
    let phrase_text = "probe";
    write_cached_pocket_wav(temp.path(), phrase_text, DEFAULT_BASE_MIDI_C4, &spoken);

    let notes = [SungSyllableNote {
        text: String::from(phrase_text),
        midi_note: MIDI_A4_440HZ,
        start_sec: 0.0,
        duration_sec: 0.50,
        velocity: 0.9,
    }];
    let psola_out = synthesize_sung_phrase(
        &make_config(VoiceSynthModel::PocketTts, phrase_text, 0.0),
        &notes,
        0.55,
        SAMPLE_RATE_HZ,
    );
    let formant_out = synthesize_sung_phrase(
        &make_config(VoiceSynthModel::Formant, phrase_text, 0.0),
        &notes,
        0.55,
        SAMPLE_RATE_HZ,
    );

    assert_ne!(
        psola_out.left, formant_out.left,
        "PocketTts with populated FLM_VOICE_CACHE_DIR must execute TD-PSOLA rather than Formant fallback"
    );
    let win = &psola_out.left[(0.10 * SAMPLE_RATE_HZ) as usize..(0.40 * SAMPLE_RATE_HZ) as usize];
    let f0 = detect_pitch_yin(win, SAMPLE_RATE_HZ, 120.0, 700.0, DEFAULT_YIN_THRESHOLD)
        .expect("TD-PSOLA output must be pitched");
    let cents = (CENTS_PER_OCTAVE * (f0 / FREQ_A4_HZ).log2()).abs();
    assert!(
        cents <= MAX_PITCH_ERROR_CENTS,
        "TD-PSOLA public route expected {FREQ_A4_HZ} Hz, got {f0:.2} Hz ({cents:.2} cents)"
    );
}

#[test]
fn vocal_dsp_short_notes_under_30ms_are_finite_and_bounded() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp voice cache dir");
    let _env = ScopedVocalCacheEnv::activate(temp.path());
    let spoken = synth_spoken_vowel_24k();
    let text = "la ti";
    write_cached_pocket_wav(temp.path(), text, DEFAULT_BASE_MIDI_C4, &spoken);

    let notes = [
        SungSyllableNote {
            text: String::from("la"),
            midi_note: MIDI_A4_440HZ,
            start_sec: 0.0,
            duration_sec: VERY_SHORT_NOTE_10MS,
            velocity: 0.95,
        },
        SungSyllableNote {
            text: String::from("ti"),
            midi_note: MIDI_E5_659HZ,
            start_sec: 0.015,
            duration_sec: VERY_SHORT_NOTE_25MS,
            velocity: 0.95,
        },
    ];
    for model in [VoiceSynthModel::Formant, VoiceSynthModel::PocketTts] {
        let out =
            synthesize_sung_phrase(&make_config(model, text, 0.2), &notes, 0.05, SAMPLE_RATE_HZ);
        assert!(!out.is_empty(), "short-note output must not be empty");
        let peak_pcm = assert_finite_and_peak_bounded(model.as_str(), &out.pcm);
        assert!(
            peak_pcm > 0.0,
            "{}: expected non-zero short-note output",
            model.as_str()
        );
    }
}

#[test]
fn vocal_dsp_long_notes_over_4s_sustain_past_four_seconds_finite_and_bounded() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp voice cache dir");
    let _env = ScopedVocalCacheEnv::activate(temp.path());
    let spoken = synth_spoken_vowel_24k();
    let text = "sustain";
    write_cached_pocket_wav(temp.path(), text, DEFAULT_BASE_MIDI_C4, &spoken);

    let notes = [SungSyllableNote {
        text: String::from(text),
        midi_note: DEFAULT_BASE_MIDI_C4,
        start_sec: 0.0,
        duration_sec: VERY_LONG_NOTE_SEC,
        velocity: 0.9,
    }];
    let tail_lo = (LONG_TAIL_CHECK_START_SEC * SAMPLE_RATE_HZ) as usize;
    let tail_hi = (LONG_TAIL_CHECK_END_SEC * SAMPLE_RATE_HZ) as usize;
    for model in [VoiceSynthModel::Formant, VoiceSynthModel::PocketTts] {
        let out =
            synthesize_sung_phrase(&make_config(model, text, 0.3), &notes, 5.1, SAMPLE_RATE_HZ);
        let peak = assert_finite_and_peak_bounded(model.as_str(), &out.pcm);
        assert!(peak > 0.1);
        let tail_rms = rms_slice(&out.left[tail_lo..tail_hi]);
        assert!(
            tail_rms >= MIN_SUSTAINED_RMS,
            "{}: 5.0 s note cut out before 4.7 s (tail_rms={tail_rms:.5} < {MIN_SUSTAINED_RMS})",
            model.as_str()
        );
    }
}

#[test]
fn vocal_dsp_extreme_targets_65hz_and_784hz_land_on_target_pitch() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp voice cache dir");
    let _env = ScopedVocalCacheEnv::activate(temp.path());
    let spoken = synth_spoken_vowel_24k();
    let text = "extreme";
    write_cached_pocket_wav(temp.path(), text, DEFAULT_BASE_MIDI_C4, &spoken);

    for (midi, target_hz, yin_min_hz, yin_max_hz) in [
        (MIDI_C2_65HZ, FREQ_C2_HZ, 45.0_f32, 160.0_f32),
        (MIDI_G5_784HZ, FREQ_G5_HZ, 400.0_f32, 1_100.0_f32),
    ] {
        let notes = [SungSyllableNote {
            text: String::from(text),
            midi_note: midi,
            start_sec: 0.0,
            duration_sec: 0.65,
            velocity: 0.9,
        }];
        for model in [VoiceSynthModel::Formant, VoiceSynthModel::PocketTts] {
            let out = synthesize_sung_phrase(
                &make_config(model, text, 0.0),
                &notes,
                0.70,
                SAMPLE_RATE_HZ,
            );
            let peak = assert_finite_and_peak_bounded(model.as_str(), &out.pcm);
            assert!(peak > 0.05);
            let seg = &out.left[(0.12 * SAMPLE_RATE_HZ) as usize..(0.52 * SAMPLE_RATE_HZ) as usize];
            let detected = detect_pitch_yin(
                seg,
                SAMPLE_RATE_HZ,
                yin_min_hz,
                yin_max_hz,
                DEFAULT_YIN_THRESHOLD,
            )
            .expect("YIN should detect extreme target pitch");
            let cents_err = (CENTS_PER_OCTAVE * (detected / target_hz).log2()).abs();
            assert!(
                cents_err <= MAX_PITCH_ERROR_CENTS,
                "{} at MIDI {midi} ({target_hz:.2} Hz): got {detected:.2} Hz ({cents_err:.2} cents)",
                model.as_str()
            );
        }
    }
}

#[test]
fn td_psola_high_note_800hz_with_max_2st_vibrato_preserves_full_excursion_and_center() {
    const MEASURE_START_SEC: f32 = 0.22;
    const MEASURE_END_SEC: f32 = 0.80;
    const WIN_SAMPLES: usize = 882;
    const HOP_SAMPLES: usize = 220;

    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp voice cache dir");
    let _env = ScopedVocalCacheEnv::activate(temp.path());
    let spoken = synth_spoken_vowel_24k();
    let text = "highvib";
    write_cached_pocket_wav(temp.path(), text, DEFAULT_BASE_MIDI_C4, &spoken);

    let notes = [SungSyllableNote {
        text: String::from(text),
        midi_note: MIDI_G5_784HZ,
        start_sec: 0.0,
        duration_sec: 0.90,
        velocity: 0.9,
    }];
    let out = synthesize_sung_phrase(
        &make_config(VoiceSynthModel::PocketTts, text, MAX_VIBRATO_ST),
        &notes,
        0.95,
        SAMPLE_RATE_HZ,
    );
    let peak = assert_finite_and_peak_bounded("td_psola_high_vibrato", &out.pcm);
    assert!(peak > 0.05);

    let mono: Vec<f32> = out
        .left
        .iter()
        .zip(&out.right)
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect();
    let start_idx = (MEASURE_START_SEC * SAMPLE_RATE_HZ) as usize;
    let end_idx = (MEASURE_END_SEC * SAMPLE_RATE_HZ) as usize;
    let mut f0_frames = Vec::new();
    let mut pos = start_idx;
    while pos + WIN_SAMPLES <= end_idx {
        let f0 = detect_pitch_yin(
            &mono[pos..pos + WIN_SAMPLES],
            SAMPLE_RATE_HZ,
            500.0,
            1_100.0,
            DEFAULT_YIN_THRESHOLD,
        )
        .expect("high note vibrato window must remain pitched");
        f0_frames.push(f0);
        pos += HOP_SAMPLES;
    }
    let min_f0 = f0_frames.iter().copied().fold(f32::MAX, f32::min);
    let max_f0 = f0_frames.iter().copied().fold(0.0_f32, f32::max);
    let excursion_st = SEMITONES_PER_OCTAVE * (max_f0 / min_f0).log2();
    let geom_center_hz = (min_f0 * max_f0).sqrt();
    let center_cents = (CENTS_PER_OCTAVE * (geom_center_hz / FREQ_G5_HZ).log2()).abs();

    assert!(
        (excursion_st - EXPECTED_FULL_VIBRATO_P2P_ST).abs()
            <= VIBRATO_EXCURSION_TOLERANCE_FRAC * EXPECTED_FULL_VIBRATO_P2P_ST,
        "G5 (784 Hz) with 2.0 st vibrato must swing ~{EXPECTED_FULL_VIBRATO_P2P_ST:.1} st peak-to-peak without clipping at 800 Hz; got {excursion_st:.2} st (min_f0={min_f0:.1} Hz, max_f0={max_f0:.1} Hz)"
    );
    assert!(
        center_cents <= MAX_PITCH_ERROR_CENTS,
        "G5 vibrato geometric center must stay within {MAX_PITCH_ERROR_CENTS} cents of {FREQ_G5_HZ:.1} Hz; got {geom_center_hz:.1} Hz ({center_cents:.1} cents)"
    );
}

#[test]
fn vocal_dsp_large_three_octave_legato_glide_is_finite_bounded_and_reaches_target() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp voice cache dir");
    let _env = ScopedVocalCacheEnv::activate(temp.path());
    let spoken = synth_spoken_vowel_24k();
    let text = "glide";
    write_cached_pocket_wav(temp.path(), text, DEFAULT_BASE_MIDI_C4, &spoken);

    let notes = [
        SungSyllableNote {
            text: String::from(text),
            midi_note: MIDI_E2_82HZ,
            start_sec: 0.0,
            duration_sec: 0.40,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("_"),
            midi_note: MIDI_E5_659HZ,
            start_sec: 0.40,
            duration_sec: 0.45,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("_"),
            midi_note: MIDI_E2_82HZ,
            start_sec: 0.85,
            duration_sec: 0.40,
            velocity: 0.9,
        },
    ];
    for model in [VoiceSynthModel::Formant, VoiceSynthModel::PocketTts] {
        let out =
            synthesize_sung_phrase(&make_config(model, text, 0.0), &notes, 1.30, SAMPLE_RATE_HZ);
        let peak = assert_finite_and_peak_bounded(model.as_str(), &out.pcm);
        assert!(peak > 0.05);

        let mid_seg = &out.left[(0.50 * SAMPLE_RATE_HZ) as usize..(0.78 * SAMPLE_RATE_HZ) as usize];
        let detected =
            detect_pitch_yin(mid_seg, SAMPLE_RATE_HZ, 300.0, 950.0, DEFAULT_YIN_THRESHOLD)
                .expect("melisma target E5 must be pitched");
        let cents_err = (CENTS_PER_OCTAVE * (detected / FREQ_E5_HZ).log2()).abs();
        assert!(
            cents_err <= MAX_PITCH_ERROR_CENTS,
            "{}: 3-octave glide expected {FREQ_E5_HZ:.1} Hz, got {detected:.1} Hz ({cents_err:.1} cents)",
            model.as_str()
        );

        let max_step = out
            .left
            .windows(2)
            .fold(0.0_f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(
            max_step <= MAX_BOUNDARY_STEP_DELTA,
            "{}: sample-to-sample discontinuity {max_step:.4} exceeded {MAX_BOUNDARY_STEP_DELTA}",
            model.as_str()
        );
    }
}

#[test]
fn vocal_dsp_overlapping_notes_stay_within_unit_peak_bound() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp voice cache dir");
    let _env = ScopedVocalCacheEnv::activate(temp.path());
    let spoken = synth_spoken_vowel_24k();
    let text = "over lap";
    write_cached_pocket_wav(temp.path(), text, DEFAULT_BASE_MIDI_C4, &spoken);

    let overlapping = [
        SungSyllableNote {
            text: String::from("over"),
            midi_note: DEFAULT_BASE_MIDI_C4,
            start_sec: 0.0,
            duration_sec: 0.50,
            velocity: 1.0,
        },
        SungSyllableNote {
            text: String::from("lap"),
            midi_note: MIDI_A4_440HZ,
            start_sec: 0.15,
            duration_sec: 0.50,
            velocity: 1.0,
        },
    ];
    for model in [VoiceSynthModel::Formant, VoiceSynthModel::PocketTts] {
        let out = synthesize_sung_phrase(
            &make_config(model, text, 0.1),
            &overlapping,
            0.70,
            SAMPLE_RATE_HZ,
        );
        let peak = assert_finite_and_peak_bounded(model.as_str(), &out.pcm);
        assert!(peak > 0.05);
    }
}

#[test]
fn td_psola_silence_and_noise_only_inputs_are_finite_and_bounded() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp voice cache dir");
    let _env = ScopedVocalCacheEnv::activate(temp.path());

    let frames = (CACHE_WAV_DURATION_SEC * (CACHE_WAV_SAMPLE_RATE_HZ as f32)) as usize;
    let silence = vec![0.0_f32; frames];
    let mut rng = StdRand::with_seed(NOISE_RNG_SEED);
    let white_noise: Vec<f32> = (0..frames)
        .map(|_| ((rng.next_float() * 2.0 - 1.0) * 0.85) as f32)
        .collect();

    write_cached_pocket_wav(temp.path(), "silent", DEFAULT_BASE_MIDI_C4, &silence);
    write_cached_pocket_wav(temp.path(), "noisy", DEFAULT_BASE_MIDI_C4, &white_noise);

    for text in ["silent", "noisy"] {
        let notes = [SungSyllableNote {
            text: String::from(text),
            midi_note: MIDI_A4_440HZ,
            start_sec: 0.0,
            duration_sec: 0.45,
            velocity: 1.0,
        }];
        let out = synthesize_sung_phrase(
            &make_config(VoiceSynthModel::PocketTts, text, 1.0),
            &notes,
            0.50,
            SAMPLE_RATE_HZ,
        );
        let peak = assert_finite_and_peak_bounded(text, &out.pcm);
        if text == "silent" {
            assert!(
                peak <= 1e-4,
                "Pure-silence TD-PSOLA source must render silent output, got peak={peak}"
            );
        } else {
            assert!(
                peak > 1e-3,
                "Noise-only TD-PSOLA source should produce bounded non-zero output"
            );
        }
    }
}

#[test]
fn vocal_dsp_legato_velocity_step_has_no_click_discontinuity_across_phases() {
    const BASE_BOUNDARY_SEC: f32 = 0.45;
    const QUARTER_PERIOD_440HZ_SEC: f32 = 0.25 / FREQ_A4_HZ;
    const HIGH_VELOCITY: f32 = 1.0;
    const LOW_VELOCITY: f32 = 0.15;
    const BOUNDARY_RADIUS_SAMPLES: usize = 6;
    const STEADY_WINDOW_SAMPLES: usize = 4_410;
    const MAX_BOUNDARY_SLOPE_RATIO: f32 = 2.5;

    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp voice cache dir");
    let _env = ScopedVocalCacheEnv::activate(temp.path());
    let spoken = synth_spoken_vowel_24k();
    let text = "velstep";
    write_cached_pocket_wav(temp.path(), text, DEFAULT_BASE_MIDI_C4, &spoken);

    for model in [VoiceSynthModel::PocketTts, VoiceSynthModel::Formant] {
        for phase_quarter in 0_u8..4 {
            let boundary_sec =
                BASE_BOUNDARY_SEC + f32::from(phase_quarter) * QUARTER_PERIOD_440HZ_SEC;
            let notes = [
                SungSyllableNote {
                    text: String::from(text),
                    midi_note: MIDI_A4_440HZ,
                    start_sec: 0.0,
                    duration_sec: boundary_sec,
                    velocity: HIGH_VELOCITY,
                },
                SungSyllableNote {
                    text: String::from("_"),
                    midi_note: MIDI_A4_440HZ,
                    start_sec: boundary_sec,
                    duration_sec: BASE_BOUNDARY_SEC,
                    velocity: LOW_VELOCITY,
                },
            ];
            let out =
                synthesize_sung_phrase(&make_config(model, text, 0.0), &notes, 1.0, SAMPLE_RATE_HZ);
            let boundary_idx = (boundary_sec * SAMPLE_RATE_HZ).round() as usize;
            let steady_lo = boundary_idx - STEADY_WINDOW_SAMPLES;
            let steady_hi = boundary_idx - BOUNDARY_RADIUS_SAMPLES * 4;
            let steady_max_step = out.left[steady_lo..steady_hi]
                .windows(2)
                .fold(1e-6_f32, |m, w| m.max((w[1] - w[0]).abs()));
            let boundary_max_step = out.left
                [boundary_idx - BOUNDARY_RADIUS_SAMPLES..boundary_idx + BOUNDARY_RADIUS_SAMPLES]
                .windows(2)
                .fold(0.0_f32, |m, w| m.max((w[1] - w[0]).abs()));
            let ratio = boundary_max_step / steady_max_step;
            assert!(
                ratio <= MAX_BOUNDARY_SLOPE_RATIO,
                "{} (quarter={phase_quarter}): legato velocity step (1.0 -> 0.15) produced a {ratio:.2}x sample-to-sample click spike at note boundary (boundary_step={boundary_max_step:.4} vs steady_step={steady_max_step:.4})",
                model.as_str()
            );
        }
    }
}

#[test]
fn vocal_dsp_determinism_across_cache_evicted_reruns() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp voice cache dir");
    let _env = ScopedVocalCacheEnv::activate(temp.path());
    let spoken = synth_spoken_vowel_24k();
    let text = "determ";
    write_cached_pocket_wav(temp.path(), text, DEFAULT_BASE_MIDI_C4, &spoken);

    let notes = [SungSyllableNote {
        text: String::from(text),
        midi_note: MIDI_A4_440HZ,
        start_sec: 0.0,
        duration_sec: 0.45,
        velocity: 0.9,
    }];
    let formant_a = synthesize_sung_phrase(
        &make_config(VoiceSynthModel::Formant, text, 0.5),
        &notes,
        0.50,
        SAMPLE_RATE_HZ,
    );
    let psola_a = synthesize_sung_phrase(
        &make_config(VoiceSynthModel::PocketTts, text, 0.5),
        &notes,
        0.50,
        SAMPLE_RATE_HZ,
    );

    // Overflow the 64-entry SUNG_PHRASE_CACHE so the second calls genuinely re-execute DSP + PRNG.
    for idx in 0..CACHE_EVICTION_COUNT {
        let evict_note = [SungSyllableNote {
            text: format!("evict{idx}"),
            midi_note: DEFAULT_BASE_MIDI_C4,
            start_sec: 0.0,
            duration_sec: VERY_SHORT_NOTE_10MS,
            velocity: 0.5,
        }];
        let evicted = synthesize_sung_phrase(
            &make_config(VoiceSynthModel::Formant, "evict", 0.0),
            &evict_note,
            0.02,
            SAMPLE_RATE_HZ,
        );
        assert!(!evicted.is_empty());
    }

    let formant_b = synthesize_sung_phrase(
        &make_config(VoiceSynthModel::Formant, text, 0.5),
        &notes,
        0.50,
        SAMPLE_RATE_HZ,
    );
    let psola_b = synthesize_sung_phrase(
        &make_config(VoiceSynthModel::PocketTts, text, 0.5),
        &notes,
        0.50,
        SAMPLE_RATE_HZ,
    );

    assert!(
        formant_a
            .pcm
            .iter()
            .zip(&formant_b.pcm)
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "Formant engine must be bit-identical across uncached runs"
    );
    assert!(
        psola_a
            .pcm
            .iter()
            .zip(&psola_b.pcm)
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "TD-PSOLA engine (with seeded jitter/shimmer) must be bit-identical across uncached runs"
    );
}

#[test]
fn pocket_tts_leading_vocoder_warmup_hiss_is_trimmed_for_immediate_downbeat_attack() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp voice cache dir");
    let _env = ScopedVocalCacheEnv::activate(temp.path());

    // Simulate 720 ms of realistic SEANet neural vocoder warmup hiss (~0.0026 RMS, peak ~0.011 > 0.008)
    // before a 4-syllable spoken line ("Reaching for flame").
    let sr_24k = 24_000_usize;
    let hiss_len = (0.720 * sr_24k as f32) as usize;
    let mut raw_24k = Vec::with_capacity(hiss_len + sr_24k);
    for i in 0..hiss_len {
        let t = (i as f32) / (sr_24k as f32);
        raw_24k.push(
            0.0038 * (core::f32::consts::TAU * 3_400.0 * t).sin()
                + 0.0024 * (core::f32::consts::TAU * 420.0 * t).sin()
                + if i == 960 { 0.011 } else { 0.0 },
        );
    }
    for _ in 0..4 {
        for &s in &synth_spoken_vowel_24k()[..4_200] {
            raw_24k.push(s * 0.16);
        }
        raw_24k.extend(core::iter::repeat_n(0.0_f32, 480));
    }
    let phrase_text = "Reaching for flame";
    write_cached_pocket_wav(temp.path(), phrase_text, DEFAULT_BASE_MIDI_C4, &raw_24k);

    let notes = [
        SungSyllableNote {
            text: String::from("Reach"),
            midi_note: 61,
            start_sec: 0.0,
            duration_sec: 0.36,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("ing"),
            midi_note: 60,
            start_sec: 0.36,
            duration_sec: 0.24,
            velocity: 0.85,
        },
        SungSyllableNote {
            text: String::from("for"),
            midi_note: 58,
            start_sec: 0.60,
            duration_sec: 0.24,
            velocity: 0.85,
        },
        SungSyllableNote {
            text: String::from("flame"),
            midi_note: 56,
            start_sec: 0.84,
            duration_sec: 0.60,
            velocity: 0.92,
        },
    ];
    let out = synthesize_sung_phrase(
        &make_config(VoiceSynthModel::PocketTts, phrase_text, 0.0),
        &notes,
        1.50,
        SAMPLE_RATE_HZ,
    );
    // Downbeat 16th-note onset window [25 ms .. 135 ms] must already carry strong sung vocal energy,
    // NOT 240 ms of dead SEANet warmup silence!
    let early_win = &out.left[(0.025 * SAMPLE_RATE_HZ) as usize..(0.135 * SAMPLE_RATE_HZ) as usize];
    let late_win = &out.left[(0.900 * SAMPLE_RATE_HZ) as usize..(1.250 * SAMPLE_RATE_HZ) as usize];
    let early_rms =
        (early_win.iter().map(|&x| x * x).sum::<f32>() / (early_win.len() as f32)).sqrt();
    let late_rms = (late_win.iter().map(|&x| x * x).sum::<f32>() / (late_win.len() as f32)).sqrt();
    assert!(
        early_rms >= 0.35 * late_rms,
        "720 ms neural vocoder warmup hiss delayed downbeat note 0 onset: early_rms={early_rms:.5} < 0.35 * late_rms={late_rms:.5}"
    );
}
