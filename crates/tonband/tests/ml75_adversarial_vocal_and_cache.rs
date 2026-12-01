//! Round-2 adversarial QA tests (`ML.75-T`) for [`tonband::dsp::vocal_synth::synthesize_sung_phrase`],
//! covering sample-rate edges (`22_050` Hz and `96_000` Hz), `formant_shift` behavior on `PocketTts`
//! (`td_psola`), overlapping polyphonic soft-limiting vs brickwall clipping, `SUNG_PHRASE_CACHE`
//! key-framing and `XDG_CACHE_HOME` invalidation, and multi-threaded determinism.

use std::{path::Path, sync::Mutex, thread};

use tonband::{
    dsp::vocal_synth::{
        SungSyllableNote, VoicePreset, VoiceSynthConfig, VoiceSynthModel, synthesize_sung_phrase,
    },
    io::{BitDepth, Cursor, DitherType, WavWriter},
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

const ENV_VOICE_CACHE_DIR: &str = "FLM_VOICE_CACHE_DIR";
const ENV_DISABLE_EXTERNAL_TTS: &str = "FLM_DISABLE_EXTERNAL_TTS";
const ENV_VOICE_MODEL: &str = "FLM_VOICE_MODEL";
const ENV_MODEL_DIR: &str = "FLM_MODEL_DIR";
const ENV_SERVE_URL: &str = "FLM_SERVE_URL";
const ENV_XDG_CACHE_HOME: &str = "XDG_CACHE_HOME";
const DISABLED_TTS_VALUE: &str = "1";
const TONBAND_CACHE_SUBDIR: &str = "tona";
const FLM_VOICE_CACHE_SUBDIR: &str = "flm_voice_cache";

const SAMPLE_RATE_22K_HZ: f32 = 22_050.0;
const SAMPLE_RATE_44K_HZ: f32 = 44_100.0;
const SAMPLE_RATE_96K_HZ: f32 = 96_000.0;
const CACHE_WAV_SAMPLE_RATE_HZ: u32 = 24_000;
const CACHE_WAV_DURATION_SEC: f32 = 0.60;
const SPOKEN_SOURCE_F0_HZ: f32 = 185.0;
const SPOKEN_SOURCE_PEAK: f32 = 0.62;
const SPOKEN_FADE_SEC: f32 = 0.020;
const MAX_SPOKEN_HARMONIC_HZ: f32 = 5_000.0;
const MAX_HARMONIC_INDEX: u32 = 64;
const OPEN_A_FORMANTS: [(f32, f32); 3] = [(800.0, 80.0), (1_200.0, 100.0), (2_500.0, 150.0)];

const DEFAULT_BASE_MIDI_C4: u8 = 60;
const MIDI_A2_110HZ: u8 = 45;
const MIDI_E4_330HZ: u8 = 64;
const MIDI_A4_440HZ: u8 = 69;
const MIDI_E5_659HZ: u8 = 76;
const FREQ_A2_HZ: f32 = 110.0;
const FREQ_A4_HZ: f32 = 440.0;
const FREQ_E5_HZ: f32 = 659.255_1;

const CENTS_PER_OCTAVE: f32 = 1_200.0;
const MAX_PITCH_ERROR_CENTS: f32 = 25.0;
const MAX_ALLOWED_UNIT_PEAK: f32 = 1.0;
const MIN_AUDIBLE_PEAK: f32 = 0.08;
const MAX_SILENT_PEAK: f32 = 1e-4;
const NOTE_DURATION_SEC: f32 = 0.50;
const PHRASE_DURATION_SEC: f32 = 0.56;
const DEFAULT_NOTE_VELOCITY: f32 = 0.90;
const FORMANT_SHIFT_UP_ST: f32 = 8.0;
const FORMANT_SHIFT_DOWN_ST: f32 = -8.0;
const MIN_FORMANT_L2_DELTA: f32 = 0.02;
const OVERLAP_PAIR_VELOCITY: f32 = 0.68;
const HARD_CLAMP_RAIL_VALUE: f32 = 0.98;
const HARD_CLAMP_RAIL_EPSILON: f32 = 1e-6;
const MAX_ALLOWED_RAIL_PINNED_SAMPLES: usize = 2;
const CACHE_EVICTION_BURST: usize = 68;
const SHORT_EVICT_DURATION_SEC: f32 = 0.010;
const SHORT_EVICT_PHRASE_SEC: f32 = 0.020;
const CONCURRENT_WORKER_THREADS: usize = 4;

const LYRIC_SR_PROBE: &str = "rateprobe";
const LYRIC_FORMANT_PROBE: &str = "tractprobe";
const LYRIC_CHORD_DYAD: &str = "one two";
const LYRIC_CHORD_A: &str = "one";
const LYRIC_CHORD_B: &str = "two";
const LYRIC_XDG_PROBE: &str = "xdgprobe";
const LYRIC_THREAD_PROBE: &str = "threadprobe";
const VOWEL_OOH: &str = "ooh";
const VOWEL_AAH: &str = "aah";
const COMBINED_VOWEL_TEXT: &str = "oohaah";
const EMPTY_TEXT: &str = "";

fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    match ENV_LOCK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

struct ScopedEnvVars {
    saved: Vec<(&'static str, Option<String>)>,
}

impl ScopedEnvVars {
    fn set(pairs: &[(&'static str, Option<&str>)]) -> Self {
        let mut saved = Vec::with_capacity(pairs.len());
        for &(key, next_val) in pairs {
            let prev = match std::env::var(key) {
                Ok(val) => Some(val),
                Err(std::env::VarError::NotPresent) => None,
                Err(err) => panic!("invalid UTF-8 in {key}: {err}"),
            };
            saved.push((key, prev));
            // SAFETY: Protected across the entire test binary by `ENV_LOCK`.
            unsafe {
                match next_val {
                    Some(val) => std::env::set_var(key, val),
                    None => std::env::remove_var(key),
                }
            }
        }
        Self { saved }
    }

    fn vocal_cache_dir(cache_dir: &Path) -> Self {
        let dir_str = cache_dir
            .to_str()
            .expect("temporary vocal cache path must be valid UTF-8");
        Self::set(&[
            (ENV_VOICE_CACHE_DIR, Some(dir_str)),
            (ENV_DISABLE_EXTERNAL_TTS, Some(DISABLED_TTS_VALUE)),
            (ENV_VOICE_MODEL, None),
            (ENV_MODEL_DIR, None),
            (ENV_SERVE_URL, None),
        ])
    }
}

impl Drop for ScopedEnvVars {
    fn drop(&mut self) {
        for (key, prev) in self.saved.drain(..) {
            // SAFETY: Protected across the entire test binary by `ENV_LOCK`.
            unsafe {
                match prev {
                    Some(val) => std::env::set_var(key, val),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}

fn write_cached_pocket_wav(cache_dir: &Path, text: &str, base_midi: u8, mono_24k: &[f32]) {
    std::fs::create_dir_all(cache_dir).expect("create vocal cache directory");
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
    .expect("construct WavWriter for vocal fixture");
    writer
        .write_samples(mono_24k)
        .expect("write PCM16 vocal fixture");
    writer.finalize().expect("finalize vocal fixture WAV");
    std::fs::write(&wav_path, writer.into_inner().into_inner())
        .expect("write vocal fixture WAV to disk");
}

#[must_use]
fn synth_spoken_vowel_24k() -> Vec<f32> {
    let sr = CACHE_WAV_SAMPLE_RATE_HZ as f32;
    let frames = (CACHE_WAV_DURATION_SEC * sr) as usize;
    let fade = (SPOKEN_FADE_SEC * sr) as usize;
    let harmonics: Vec<(f32, f32)> = (1..=MAX_HARMONIC_INDEX)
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
        .map(|idx| {
            let t = (idx as f32) / sr;
            harmonics
                .iter()
                .map(|&(f, a)| a * (core::f32::consts::TAU * f * t).sin())
                .sum::<f32>()
        })
        .collect();
    let peak = out.iter().fold(1e-9_f32, |m, &s| m.max(s.abs()));
    for (idx, sample) in out.iter_mut().enumerate() {
        let edge = idx.min(frames - 1 - idx);
        let env = if edge < fade {
            0.5 * (1.0 - (core::f32::consts::PI * (edge as f32) / (fade as f32)).cos())
        } else {
            1.0
        };
        *sample *= SPOKEN_SOURCE_PEAK * env / peak;
    }
    out
}

#[must_use]
fn assert_finite_and_bounded(label: &str, samples: &[f32]) -> f32 {
    let mut peak = 0.0_f32;
    for (idx, &sample) in samples.iter().enumerate() {
        assert!(
            sample.is_finite(),
            "{label}: non-finite sample {sample} at index {idx}"
        );
        peak = peak.max(sample.abs());
    }
    assert!(
        peak <= MAX_ALLOWED_UNIT_PEAK,
        "{label}: peak {peak:.4} exceeded unit ceiling {MAX_ALLOWED_UNIT_PEAK:.2}"
    );
    peak
}

#[must_use]
fn rms_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len(), "buffer lengths must match for rms_diff");
    let sum_sq: f64 = a
        .iter()
        .zip(b.iter())
        .map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2))
        .sum();
    ((sum_sq / (a.len().max(1) as f64)).sqrt()) as f32
}

fn evict_sung_phrase_cache(tag: &str) {
    for idx in 0..CACHE_EVICTION_BURST {
        let note = [SungSyllableNote {
            text: format!("{tag}_{idx}"),
            midi_note: DEFAULT_BASE_MIDI_C4,
            start_sec: 0.0,
            duration_sec: SHORT_EVICT_DURATION_SEC,
            velocity: DEFAULT_NOTE_VELOCITY,
        }];
        let cfg = VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::Formant,
            vibrato_depth: 0.0,
            text: format!("{tag}_cfg_{idx}"),
            sample_rate: SAMPLE_RATE_44K_HZ,
            base_midi: DEFAULT_BASE_MIDI_C4,
            ..VoiceSynthConfig::default()
        };
        let out = synthesize_sung_phrase(&cfg, &note, SHORT_EVICT_PHRASE_SEC, SAMPLE_RATE_44K_HZ);
        assert!(!out.is_empty(), "cache eviction probe must render frames");
    }
}

#[test]
fn vocal_dsp_sample_rates_22050_and_96000_pitch_accuracy_and_bounds() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp vocal cache dir");
    let _env = ScopedEnvVars::vocal_cache_dir(temp.path());
    let spoken = synth_spoken_vowel_24k();
    write_cached_pocket_wav(temp.path(), LYRIC_SR_PROBE, DEFAULT_BASE_MIDI_C4, &spoken);

    let targets = [
        (MIDI_A2_110HZ, FREQ_A2_HZ, 65.0_f32, 220.0_f32),
        (MIDI_A4_440HZ, FREQ_A4_HZ, 220.0_f32, 700.0_f32),
        (MIDI_E5_659HZ, FREQ_E5_HZ, 350.0_f32, 950.0_f32),
    ];

    for sr in [SAMPLE_RATE_22K_HZ, SAMPLE_RATE_96K_HZ] {
        let expected_frames = (PHRASE_DURATION_SEC * sr).ceil() as usize;
        for &(midi, target_hz, yin_min, yin_max) in &targets {
            let notes = [SungSyllableNote {
                text: String::from(LYRIC_SR_PROBE),
                midi_note: midi,
                start_sec: 0.0,
                duration_sec: NOTE_DURATION_SEC,
                velocity: DEFAULT_NOTE_VELOCITY,
            }];
            for model in [VoiceSynthModel::Formant, VoiceSynthModel::PocketTts] {
                let cfg = VoiceSynthConfig {
                    voice: VoicePreset::Nova,
                    model,
                    vibrato_depth: 0.0,
                    text: String::from(LYRIC_SR_PROBE),
                    sample_rate: sr,
                    base_midi: DEFAULT_BASE_MIDI_C4,
                    ..VoiceSynthConfig::default()
                };
                let out = synthesize_sung_phrase(&cfg, &notes, PHRASE_DURATION_SEC, sr);
                assert_eq!(
                    out.len(),
                    expected_frames,
                    "frame count mismatch at {sr} Hz"
                );
                let peak = assert_finite_and_bounded(model.as_str(), &out.pcm);
                assert!(peak >= MIN_AUDIBLE_PEAK, "inaudible output at {sr} Hz");

                let win_lo = (0.12 * sr) as usize;
                let win_hi = (0.42 * sr) as usize;
                let detected = detect_pitch_yin(
                    &out.left[win_lo..win_hi],
                    sr,
                    yin_min,
                    yin_max,
                    DEFAULT_YIN_THRESHOLD,
                )
                .expect("YIN must detect steady pitch at 22.05k/96k sample rates");
                let cents_err = (CENTS_PER_OCTAVE * (detected / target_hz).log2()).abs();
                assert!(
                    cents_err <= MAX_PITCH_ERROR_CENTS,
                    "{} at sr={sr} Hz, MIDI {midi} ({target_hz:.2} Hz): detected {detected:.2} Hz ({cents_err:.2} cents)",
                    model.as_str()
                );
            }
        }
    }
}

#[test]
fn td_psola_formant_shift_semitones_alters_rendered_timbre() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp vocal cache dir");
    let _env = ScopedEnvVars::vocal_cache_dir(temp.path());
    let spoken = synth_spoken_vowel_24k();
    write_cached_pocket_wav(
        temp.path(),
        LYRIC_FORMANT_PROBE,
        DEFAULT_BASE_MIDI_C4,
        &spoken,
    );

    let notes = [SungSyllableNote {
        text: String::from(LYRIC_FORMANT_PROBE),
        midi_note: MIDI_A4_440HZ,
        start_sec: 0.0,
        duration_sec: NOTE_DURATION_SEC,
        velocity: DEFAULT_NOTE_VELOCITY,
    }];

    for model in [VoiceSynthModel::Formant, VoiceSynthModel::PocketTts] {
        let make_shifted = |shift_st: f32| VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model,
            vibrato_depth: 0.0,
            formant_shift: shift_st,
            formant_shift_semitones: shift_st,
            text: String::from(LYRIC_FORMANT_PROBE),
            sample_rate: SAMPLE_RATE_44K_HZ,
            base_midi: DEFAULT_BASE_MIDI_C4,
            ..VoiceSynthConfig::default()
        };
        let down = synthesize_sung_phrase(
            &make_shifted(FORMANT_SHIFT_DOWN_ST),
            &notes,
            PHRASE_DURATION_SEC,
            SAMPLE_RATE_44K_HZ,
        );
        let neutral = synthesize_sung_phrase(
            &make_shifted(0.0),
            &notes,
            PHRASE_DURATION_SEC,
            SAMPLE_RATE_44K_HZ,
        );
        let up = synthesize_sung_phrase(
            &make_shifted(FORMANT_SHIFT_UP_ST),
            &notes,
            PHRASE_DURATION_SEC,
            SAMPLE_RATE_44K_HZ,
        );

        let diff_down = rms_diff(&down.left, &neutral.left);
        let diff_up = rms_diff(&up.left, &neutral.left);
        assert!(
            diff_down >= MIN_FORMANT_L2_DELTA && diff_up >= MIN_FORMANT_L2_DELTA,
            "{}: Voice(formant: {FORMANT_SHIFT_DOWN_ST}/{FORMANT_SHIFT_UP_ST} st) was ignored and produced identical PCM to 0 st (diff_down={diff_down:.6}, diff_up={diff_up:.6})",
            model.as_str()
        );
    }
}

#[test]
fn td_psola_overlapping_polyphonic_notes_avoid_hard_brickwall_clipping() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp vocal cache dir");
    let _env = ScopedEnvVars::vocal_cache_dir(temp.path());
    let spoken = synth_spoken_vowel_24k();
    write_cached_pocket_wav(temp.path(), LYRIC_CHORD_DYAD, DEFAULT_BASE_MIDI_C4, &spoken);

    let dyad = [
        SungSyllableNote {
            text: String::from(LYRIC_CHORD_A),
            midi_note: DEFAULT_BASE_MIDI_C4,
            start_sec: 0.0,
            duration_sec: NOTE_DURATION_SEC,
            velocity: OVERLAP_PAIR_VELOCITY,
        },
        SungSyllableNote {
            text: String::from(LYRIC_CHORD_B),
            midi_note: MIDI_E4_330HZ,
            start_sec: 0.0,
            duration_sec: NOTE_DURATION_SEC,
            velocity: OVERLAP_PAIR_VELOCITY,
        },
    ];

    for model in [VoiceSynthModel::Formant, VoiceSynthModel::PocketTts] {
        let cfg = VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model,
            vibrato_depth: 0.0,
            text: String::from(LYRIC_CHORD_DYAD),
            sample_rate: SAMPLE_RATE_44K_HZ,
            base_midi: DEFAULT_BASE_MIDI_C4,
            ..VoiceSynthConfig::default()
        };
        let out = synthesize_sung_phrase(&cfg, &dyad, PHRASE_DURATION_SEC, SAMPLE_RATE_44K_HZ);
        let peak = assert_finite_and_bounded(model.as_str(), &out.pcm);
        assert!(peak >= MIN_AUDIBLE_PEAK);

        let max_rail_run = out
            .left
            .iter()
            .fold((0_usize, 0_usize), |(cur_run, best_run), &s| {
                if (s.abs() - HARD_CLAMP_RAIL_VALUE).abs() <= HARD_CLAMP_RAIL_EPSILON {
                    let next = cur_run + 1;
                    (next, best_run.max(next))
                } else {
                    (0, best_run)
                }
            })
            .1;
        assert!(
            max_rail_run <= MAX_ALLOWED_RAIL_PINNED_SAMPLES,
            "{}: overlapping polyphonic notes hit flat-top brickwall clamp (±{HARD_CLAMP_RAIL_VALUE}) for {max_rail_run} consecutive samples instead of smooth soft-limiting",
            model.as_str()
        );
    }
}

#[test]
fn sung_phrase_cache_separates_vowel_and_text_fields_without_collision() {
    let notes = [SungSyllableNote {
        text: String::from(EMPTY_TEXT),
        midi_note: MIDI_A4_440HZ,
        start_sec: 0.0,
        duration_sec: NOTE_DURATION_SEC,
        velocity: DEFAULT_NOTE_VELOCITY,
    }];

    // Config A: vowel = Some("ooh"), text = "aah" (sings #ooh when note text is empty).
    let cfg_ooh = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::Formant,
        vowel: Some(String::from(VOWEL_OOH)),
        vibrato_depth: 0.0,
        text: String::from(VOWEL_AAH),
        sample_rate: SAMPLE_RATE_44K_HZ,
        base_midi: DEFAULT_BASE_MIDI_C4,
        ..VoiceSynthConfig::default()
    };
    // Config B: vowel = None (defaults to #aah), text = "oohaah" (concatenation collides if unframed).
    let cfg_aah = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::Formant,
        vowel: None,
        vibrato_depth: 0.0,
        text: String::from(COMBINED_VOWEL_TEXT),
        sample_rate: SAMPLE_RATE_44K_HZ,
        base_midi: DEFAULT_BASE_MIDI_C4,
        ..VoiceSynthConfig::default()
    };

    evict_sung_phrase_cache("pre_aah");
    let uncached_aah =
        synthesize_sung_phrase(&cfg_aah, &notes, PHRASE_DURATION_SEC, SAMPLE_RATE_44K_HZ);

    evict_sung_phrase_cache("pre_ooh");
    let cached_ooh =
        synthesize_sung_phrase(&cfg_ooh, &notes, PHRASE_DURATION_SEC, SAMPLE_RATE_44K_HZ);
    assert!(
        rms_diff(&uncached_aah.left, &cached_ooh.left) >= MIN_FORMANT_L2_DELTA,
        "Uncached #aah vs #ooh formants must be acoustically distinct"
    );

    // Query cfg_aah immediately while cfg_ooh is hot in SUNG_PHRASE_CACHE.
    let queried_aah =
        synthesize_sung_phrase(&cfg_aah, &notes, PHRASE_DURATION_SEC, SAMPLE_RATE_44K_HZ);
    let cache_err_rms = rms_diff(&queried_aah.left, &uncached_aah.left);
    assert!(
        cache_err_rms <= 1e-6,
        "SUNG_PHRASE_CACHE collided `(vowel: Some(\"ooh\"), text: \"aah\")` with `(vowel: None, text: \"oohaah\")` and returned stale #ooh audio (rms_diff={cache_err_rms:.5})"
    );
}

#[test]
fn sung_phrase_cache_invalidates_when_xdg_cache_home_switches() {
    let _guard = lock_env();
    let xdg_voiced = tempfile::tempdir().expect("create first XDG_CACHE_HOME dir");
    let xdg_silent = tempfile::tempdir().expect("create second XDG_CACHE_HOME dir");

    let voiced_cache_dir = xdg_voiced
        .path()
        .join(TONBAND_CACHE_SUBDIR)
        .join(FLM_VOICE_CACHE_SUBDIR);
    let silent_cache_dir = xdg_silent
        .path()
        .join(TONBAND_CACHE_SUBDIR)
        .join(FLM_VOICE_CACHE_SUBDIR);

    let spoken = synth_spoken_vowel_24k();
    let silence = vec![0.0_f32; spoken.len()];

    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::PocketTts,
        vibrato_depth: 0.0,
        text: String::from(LYRIC_XDG_PROBE),
        sample_rate: SAMPLE_RATE_44K_HZ,
        base_midi: DEFAULT_BASE_MIDI_C4,
        ..VoiceSynthConfig::default()
    };
    let notes = [SungSyllableNote {
        text: String::from(LYRIC_XDG_PROBE),
        midi_note: MIDI_A4_440HZ,
        start_sec: 0.0,
        duration_sec: NOTE_DURATION_SEC,
        velocity: DEFAULT_NOTE_VELOCITY,
    }];

    let voiced_out = {
        let xdg_str = xdg_voiced.path().to_str().expect("valid UTF-8 XDG path");
        let _env = ScopedEnvVars::set(&[
            (ENV_VOICE_CACHE_DIR, None),
            (ENV_XDG_CACHE_HOME, Some(xdg_str)),
            (ENV_DISABLE_EXTERNAL_TTS, Some(DISABLED_TTS_VALUE)),
            (ENV_VOICE_MODEL, None),
            (ENV_MODEL_DIR, None),
            (ENV_SERVE_URL, None),
        ]);
        write_cached_pocket_wav(
            &voiced_cache_dir,
            LYRIC_XDG_PROBE,
            DEFAULT_BASE_MIDI_C4,
            &spoken,
        );
        synthesize_sung_phrase(&cfg, &notes, PHRASE_DURATION_SEC, SAMPLE_RATE_44K_HZ)
    };
    let voiced_peak = assert_finite_and_bounded("xdg_voiced", &voiced_out.pcm);
    assert!(
        voiced_peak >= MIN_AUDIBLE_PEAK,
        "Expected audible output from voiced XDG_CACHE_HOME, got peak={voiced_peak}"
    );

    let silent_out = {
        let xdg_str = xdg_silent.path().to_str().expect("valid UTF-8 XDG path");
        let _env = ScopedEnvVars::set(&[
            (ENV_VOICE_CACHE_DIR, None),
            (ENV_XDG_CACHE_HOME, Some(xdg_str)),
            (ENV_DISABLE_EXTERNAL_TTS, Some(DISABLED_TTS_VALUE)),
            (ENV_VOICE_MODEL, None),
            (ENV_MODEL_DIR, None),
            (ENV_SERVE_URL, None),
        ]);
        write_cached_pocket_wav(
            &silent_cache_dir,
            LYRIC_XDG_PROBE,
            DEFAULT_BASE_MIDI_C4,
            &silence,
        );
        synthesize_sung_phrase(&cfg, &notes, PHRASE_DURATION_SEC, SAMPLE_RATE_44K_HZ)
    };
    let silent_peak = assert_finite_and_bounded("xdg_silent", &silent_out.pcm);
    assert!(
        silent_peak <= MAX_SILENT_PEAK,
        "Switching XDG_CACHE_HOME (with FLM_VOICE_CACHE_DIR unset) returned stale SUNG_PHRASE_CACHE audio: silent_peak={silent_peak}, voiced_peak={voiced_peak}"
    );
}

#[test]
fn vocal_dsp_multithreaded_concurrent_determinism() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("create temp vocal cache dir");
    let _env = ScopedEnvVars::vocal_cache_dir(temp.path());
    let spoken = synth_spoken_vowel_24k();
    write_cached_pocket_wav(
        temp.path(),
        LYRIC_THREAD_PROBE,
        DEFAULT_BASE_MIDI_C4,
        &spoken,
    );

    let notes = [SungSyllableNote {
        text: String::from(LYRIC_THREAD_PROBE),
        midi_note: MIDI_A4_440HZ,
        start_sec: 0.0,
        duration_sec: NOTE_DURATION_SEC,
        velocity: DEFAULT_NOTE_VELOCITY,
    }];
    let psola_cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::PocketTts,
        vibrato_depth: 0.6,
        text: String::from(LYRIC_THREAD_PROBE),
        sample_rate: SAMPLE_RATE_44K_HZ,
        base_midi: DEFAULT_BASE_MIDI_C4,
        ..VoiceSynthConfig::default()
    };

    evict_sung_phrase_cache("thread_ref");
    let reference =
        synthesize_sung_phrase(&psola_cfg, &notes, PHRASE_DURATION_SEC, SAMPLE_RATE_44K_HZ);

    let worker_outputs: Vec<Vec<f32>> = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(CONCURRENT_WORKER_THREADS);
        for worker_id in 0..CONCURRENT_WORKER_THREADS {
            let cfg_ref = &psola_cfg;
            let notes_ref = &notes;
            handles.push(scope.spawn(move || {
                evict_sung_phrase_cache(&format!("worker_{worker_id}"));
                synthesize_sung_phrase(cfg_ref, notes_ref, PHRASE_DURATION_SEC, SAMPLE_RATE_44K_HZ)
                    .pcm
            }));
        }
        let mut results = Vec::with_capacity(handles.len());
        for handle in handles {
            results.push(handle.join().expect("vocal worker thread must not panic"));
        }
        results
    });

    for (worker_id, pcm) in worker_outputs.iter().enumerate() {
        assert_eq!(pcm.len(), reference.pcm.len());
        assert!(
            pcm.iter()
                .zip(&reference.pcm)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "Worker {worker_id} produced non-deterministic TD-PSOLA output under concurrent cache eviction"
        );
    }
}
