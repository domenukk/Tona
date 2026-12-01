//! Regression test verifying that `SUNG_PHRASE_CACHE` incorporates
//! `FLM_VOICE_CACHE_DIR` via `active_neural_backend_cache_fingerprint` so switching voice cache
//! directories never returns stale rendered audio from a previous cache directory.

use std::{path::Path, sync::Mutex};

use tonband::{
    dsp::vocal_synth::{
        SungSyllableNote, VoicePreset, VoiceSynthConfig, VoiceSynthModel, synthesize_sung_phrase,
    },
    io::{BitDepth, Cursor, DitherType, WavWriter},
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

const ENV_VOICE_CACHE_DIR: &str = "FLM_VOICE_CACHE_DIR";
const ENV_DISABLE_EXTERNAL_TTS: &str = "FLM_DISABLE_EXTERNAL_TTS";
const ENV_VOICE_MODEL: &str = "FLM_VOICE_MODEL";
const ENV_MODEL_DIR: &str = "FLM_MODEL_DIR";
const ENV_SERVE_URL: &str = "FLM_SERVE_URL";
const DISABLED_EXTERNAL_TTS_VALUE: &str = "1";

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const CACHE_WAV_SAMPLE_RATE_HZ: u32 = 24_000;
const CACHE_WAV_FRAMES: usize = 12_000;
const SOURCE_F0_HZ: f32 = 200.0;
const SOURCE_AMPLITUDE: f32 = 0.6;
const DEFAULT_BASE_MIDI_C4: u8 = 60;
const TARGET_MIDI_A4: u8 = 69;
const NOTE_DURATION_SEC: f32 = 0.45;
const PHRASE_DURATION_SEC: f32 = 0.50;
const NOTE_VELOCITY: f32 = 0.9;
const MIN_AUDIBLE_PEAK: f32 = 0.1;
const MAX_SILENT_PEAK: f32 = 1e-4;
const TEST_LYRIC: &str = "cachedirprobe";

struct ScopedCacheEnv {
    saved: Vec<(&'static str, Option<String>)>,
}

impl ScopedCacheEnv {
    fn activate(cache_dir: &Path) -> Self {
        let dir_str = cache_dir
            .to_str()
            .expect("temporary cache path must be valid UTF-8");
        let pairs: [(&'static str, Option<&str>); 5] = [
            (ENV_VOICE_CACHE_DIR, Some(dir_str)),
            (ENV_DISABLE_EXTERNAL_TTS, Some(DISABLED_EXTERNAL_TTS_VALUE)),
            (ENV_VOICE_MODEL, None),
            (ENV_MODEL_DIR, None),
            (ENV_SERVE_URL, None),
        ];
        let mut saved = Vec::with_capacity(pairs.len());
        for (key, next_val) in pairs {
            let prev = match std::env::var(key) {
                Ok(val) => Some(val),
                Err(std::env::VarError::NotPresent) => None,
                Err(err) => panic!("invalid UTF-8 in {key}: {err}"),
            };
            saved.push((key, prev));
            // SAFETY: Serialized by `ENV_LOCK` across this test binary.
            unsafe {
                match next_val {
                    Some(val) => std::env::set_var(key, val),
                    None => std::env::remove_var(key),
                }
            }
        }
        Self { saved }
    }
}

impl Drop for ScopedCacheEnv {
    fn drop(&mut self) {
        for (key, prev) in self.saved.drain(..) {
            // SAFETY: Serialized by `ENV_LOCK` across this test binary.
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
    let wav_path = cache_dir.join(tonband::dsp::vocal_synth::pocket_tts_cache_wav_filename(
        VoicePreset::Nova,
        text,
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
    .expect("construct WavWriter for vocal cache fixture");
    writer
        .write_samples(mono_24k)
        .expect("write PCM16 samples to vocal cache fixture");
    writer.finalize().expect("finalize vocal cache WAV");
    std::fs::write(&wav_path, writer.into_inner().into_inner())
        .expect("persist vocal cache WAV to temp dir");
}

fn peak_abs(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()))
}

#[test]
fn sung_phrase_cache_invalidates_when_flm_voice_cache_dir_changes() {
    let _lock = match ENV_LOCK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let dir_voiced = tempfile::tempdir().expect("create first temp voice cache dir");
    let dir_silent = tempfile::tempdir().expect("create second temp voice cache dir");

    let sr_24k = CACHE_WAV_SAMPLE_RATE_HZ as f32;
    let voiced_fixture: Vec<f32> = (0..CACHE_WAV_FRAMES)
        .map(|idx| {
            let t = (idx as f32) / sr_24k;
            let f0 = (core::f32::consts::TAU * SOURCE_F0_HZ * t).sin();
            let h2 = 0.5 * (core::f32::consts::TAU * 2.0 * SOURCE_F0_HZ * t).sin();
            (f0 + h2) * SOURCE_AMPLITUDE
        })
        .collect();
    let silent_fixture = vec![0.0_f32; CACHE_WAV_FRAMES];

    let config = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::PocketTts,
        vibrato_depth: 0.0,
        text: String::from(TEST_LYRIC),
        sample_rate: SAMPLE_RATE_HZ,
        base_midi: DEFAULT_BASE_MIDI_C4,
        ..VoiceSynthConfig::default()
    };
    let notes = [SungSyllableNote {
        text: String::from(TEST_LYRIC),
        midi_note: TARGET_MIDI_A4,
        start_sec: 0.0,
        duration_sec: NOTE_DURATION_SEC,
        velocity: NOTE_VELOCITY,
    }];

    let out_voiced = {
        let _env = ScopedCacheEnv::activate(dir_voiced.path());
        write_cached_pocket_wav(
            dir_voiced.path(),
            TEST_LYRIC,
            DEFAULT_BASE_MIDI_C4,
            &voiced_fixture,
        );
        synthesize_sung_phrase(&config, &notes, PHRASE_DURATION_SEC, SAMPLE_RATE_HZ)
    };
    let voiced_peak = peak_abs(&out_voiced.pcm);
    assert!(
        voiced_peak >= MIN_AUDIBLE_PEAK,
        "Expected audible output from populated voice cache dir, got peak={voiced_peak}"
    );

    let out_silent = {
        let _env = ScopedCacheEnv::activate(dir_silent.path());
        write_cached_pocket_wav(
            dir_silent.path(),
            TEST_LYRIC,
            DEFAULT_BASE_MIDI_C4,
            &silent_fixture,
        );
        synthesize_sung_phrase(&config, &notes, PHRASE_DURATION_SEC, SAMPLE_RATE_HZ)
    };
    let silent_peak = peak_abs(&out_silent.pcm);
    assert!(
        silent_peak <= MAX_SILENT_PEAK,
        "Switching FLM_VOICE_CACHE_DIR to a silent fixture returned stale cached audio (silent_peak={silent_peak}, voiced_peak={voiced_peak})"
    );
}
