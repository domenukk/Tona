//! `ML.73` integration tests for `tonband::dsp::vocal_synth`:
//! - Strongly-typed `VoiceSynthModel` (`Formant`, `FerrisLm`, `PocketTts`, `FerrisLmRvq`)
//! - Safetensors RVQ header probing (`speech_vocoder.rvq.0.weight` + `speech_vocoder.upsample_conv.weight`)
//! - Live `flm-serve` HTTP `/v1/audio/speech` RVQ token conditioning & WAV decoding
//! - In-process `flm_model::modules::audio::AudioSpeechDecoder` (`synthesize_rvq_tokens`) timbre conditioning
//! - Native per-syllable `(f0_hz, duration_sec, vowel)` 2-octave (`C3..C5`) pitch accuracy without WSOLA clamping

use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use tonband::{
    dsp::vocal_synth::{
        ENV_FLM_SERVE_URL, ENV_FLM_VOICE_MODEL, SungSyllableNote, SyllableVocalConditioning,
        VoicePreset, VoiceSynthConfig, VoiceSynthModel, is_ferrislm_available,
        is_ferrislm_rvq_available, synthesize_sung_phrase,
    },
    io::{BitDepth, DitherType, WavWriter},
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

static ENV_MUTEX: Mutex<()> = Mutex::new(());

struct ScopedEnvVars {
    saved: Vec<(&'static str, Option<String>)>,
}

impl ScopedEnvVars {
    fn set(pairs: &[(&'static str, Option<&str>)]) -> Self {
        let mut saved = Vec::with_capacity(pairs.len());
        for &(key, val_opt) in pairs {
            let prev = match std::env::var(key) {
                Ok(v) => Some(v),
                Err(std::env::VarError::NotPresent) => None,
                Err(err) => panic!("invalid UTF-8 in {key}: {err}"),
            };
            saved.push((key, prev));
            // SAFETY: Serialized across all tests in this binary via `ENV_MUTEX`.
            unsafe {
                match val_opt {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
        Self { saved }
    }
}

impl Drop for ScopedEnvVars {
    fn drop(&mut self) {
        for (key, prev) in self.saved.drain(..) {
            // SAFETY: Serialized across all tests in this binary via `ENV_MUTEX`.
            unsafe {
                match prev {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
struct CapturedSpeechRequest {
    model: String,
    input: String,
    voice: String,
    response_format: Option<String>,
    rvq_tokens: Option<Vec<Vec<u32>>>,
}

struct MockFlmServeServer {
    base_url: String,
    captured: Arc<Mutex<Vec<CapturedSpeechRequest>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockFlmServeServer {
    fn spawn(harmonic_hz: f32) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock flm-serve");
        listener
            .set_nonblocking(true)
            .expect("set_nonblocking on mock listener");
        let addr = listener.local_addr().expect("mock listener local_addr");
        let captured = Arc::new(Mutex::new(Vec::new()));
        let captured_bg = Arc::clone(&captured);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream
                            .set_nonblocking(false)
                            .expect("set blocking on accepted stream");
                        stream
                            .set_read_timeout(Some(Duration::from_millis(1_500)))
                            .expect("set read timeout");
                        handle_mock_http_conn(&mut stream, harmonic_hz, &captured_bg);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(err) => panic!("Mock flm-serve accept failed: {err}"),
                }
            }
        });

        Self {
            base_url: format!("http://{addr}"),
            captured,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for MockFlmServeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            h.join().expect("join mock flm-serve thread");
        }
    }
}

fn encode_test_wav_mono_24k(harmonic_hz: f32, frames: usize) -> Vec<u8> {
    let sr = 24_000_u32;
    let mut samples = Vec::with_capacity(frames);
    for i in 0..frames {
        let t = (i as f32) / (sr as f32);
        samples.push(0.65 * (std::f32::consts::TAU * harmonic_hz * t).sin());
    }
    let cursor = tonband::io::Cursor::new(Vec::new());
    let mut writer =
        WavWriter::new(cursor, sr, 1, DitherType::None, BitDepth::Pcm16).expect("WavWriter");
    writer.write_samples(&samples).expect("write wav samples");
    writer.finalize().expect("finalize wav");
    writer.into_inner().into_inner()
}

fn handle_mock_http_conn(
    stream: &mut std::net::TcpStream,
    harmonic_hz: f32,
    captured: &Mutex<Vec<CapturedSpeechRequest>>,
) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut expected_total: Option<usize> = None;
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if expected_total.is_none()
                    && let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let hdr = std::str::from_utf8(&buf[..hdr_end]).expect("valid utf8 headers");
                    let mut content_len = 0usize;
                    for line in hdr.lines() {
                        if let Some(val) = line.to_ascii_lowercase().strip_prefix("content-length:")
                        {
                            content_len =
                                val.trim().parse::<usize>().expect("parse content-length");
                        }
                    }
                    expected_total = Some(hdr_end + 4 + content_len);
                }
                if let Some(tot) = expected_total
                    && buf.len() >= tot
                {
                    break;
                }
            }
            Err(err) => panic!("Mock flm-serve read error: {err}"),
        }
    }
    let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return;
    };
    let req_head = std::str::from_utf8(&buf[..hdr_end]).expect("utf8 head");
    if req_head.starts_with("GET /health") {
        let resp = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}";
        stream.write_all(resp).expect("write health response");
        return;
    }
    assert!(
        req_head.starts_with("POST /v1/audio/speech"),
        "Unexpected request line: {req_head}"
    );
    let body = &buf[hdr_end + 4..];
    let parsed: CapturedSpeechRequest =
        serde_json::from_slice(body).expect("deserialize speech JSON body");
    captured
        .lock()
        .expect("lock captured requests")
        .push(parsed);

    let wav_bytes = encode_test_wav_mono_24k(harmonic_hz, 4_800);
    let hdr = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        wav_bytes.len()
    );
    stream.write_all(hdr.as_bytes()).expect("write wav header");
    stream.write_all(&wav_bytes).expect("write wav body");
}

fn write_f32_safetensors(path: &Path, tensors: &[(&str, &[usize], &[f32])]) {
    let mut payload = Vec::new();
    let mut entries = Vec::with_capacity(tensors.len());
    for &(name, shape, values) in tensors {
        let start = payload.len();
        for &v in values {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        let end = payload.len();
        let shape_csv = shape
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(",");
        entries.push(format!(
            "\"{name}\":{{\"dtype\":\"F32\",\"shape\":[{shape_csv}],\"data_offsets\":[{start},{end}]}}"
        ));
    }
    let header_json = format!("{{{}}}", entries.join(","));
    let header_len = header_json.len() as u64;
    let mut bytes = Vec::with_capacity(8 + header_json.len() + payload.len());
    bytes.extend_from_slice(&header_len.to_le_bytes());
    bytes.extend_from_slice(header_json.as_bytes());
    bytes.extend_from_slice(&payload);
    std::fs::write(path, bytes).expect("write safetensors fixture");
}

fn hf_brightness_ratio(samples: &[f32]) -> f32 {
    let e_sig: f32 = samples.iter().map(|&s| s * s).sum::<f32>().max(1e-9);
    let e_diff: f32 = samples
        .windows(2)
        .map(|w| {
            let d = w[1] - w[0];
            d * d
        })
        .sum();
    (e_diff / e_sig).sqrt()
}

fn two_octave_phrase_notes() -> Vec<SungSyllableNote> {
    vec![
        SungSyllableNote {
            text: String::from("Walk"),
            midi_note: 48, // C3 = 130.81 Hz
            start_sec: 0.0,
            duration_sec: 0.45,
            velocity: 0.92,
        },
        SungSyllableNote {
            text: String::from("ing"),
            midi_note: 67, // G4 = 392.00 Hz (+19 semitones!)
            start_sec: 0.45,
            duration_sec: 0.45,
            velocity: 0.90,
        },
        SungSyllableNote {
            text: String::from("through"),
            midi_note: 64, // E4 = 329.63 Hz
            start_sec: 0.90,
            duration_sec: 0.45,
            velocity: 0.88,
        },
        SungSyllableNote {
            text: String::from("light"),
            midi_note: 72, // C5 = 523.25 Hz (2 full octaves above C3!)
            start_sec: 1.35,
            duration_sec: 0.45,
            velocity: 0.94,
        },
    ]
}

fn assert_two_octave_pitch_accuracy(left: &[f32], notes: &[SungSyllableNote], sr: f32) {
    assert!(
        left.iter().all(|s| s.is_finite()),
        "Synthesized vocal must contain zero NaN/Inf samples"
    );
    let max_delta = left
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_delta < 0.48,
        "Expected click-free vocal waveform across note transitions, got max_delta={max_delta:.4}"
    );
    for note in notes {
        let target_hz = 440.0 * 2.0_f32.powf((f32::from(note.midi_note) - 69.0) / 12.0);
        let win_start = ((note.start_sec + 0.09) * sr) as usize;
        let win_end = ((note.start_sec + note.duration_sec - 0.07) * sr) as usize;
        let seg = &left[win_start..win_end];
        let rms = (seg.iter().map(|&s| s * s).sum::<f32>() / (seg.len() as f32)).sqrt();
        assert!(
            rms > 0.05,
            "Expected audible sung vowel for '{}' (midi {}), got rms={rms:.4}",
            note.text,
            note.midi_note
        );
        let detected = detect_pitch_yin(seg, sr, 75.0, 750.0, DEFAULT_YIN_THRESHOLD)
            .expect("YIN should detect fundamental pitch for conditioned syllable");
        let cents_err = (1_200.0 * (detected / target_hz).log2()).abs();
        assert!(
            cents_err <= 12.0,
            "Syllable '{}' (MIDI {}) expected {target_hz:.2} Hz, got {detected:.2} Hz ({cents_err:.2} cents)",
            note.text,
            note.midi_note
        );
    }
}

#[test]
fn test_voice_synth_model_strong_typing_and_canonical_roundtrip() {
    assert_eq!(
        VoiceSynthModel::from_name("#formant"),
        VoiceSynthModel::Formant
    );
    assert_eq!(
        VoiceSynthModel::from_name("klatt"),
        VoiceSynthModel::Formant
    );
    assert_eq!(
        VoiceSynthModel::from_name("#flm"),
        VoiceSynthModel::FerrisLm
    );
    assert_eq!(
        VoiceSynthModel::from_name("#pocket_tts"),
        VoiceSynthModel::PocketTts
    );
    assert_eq!(
        VoiceSynthModel::from_name("pocket-tts"),
        VoiceSynthModel::PocketTts
    );
    assert_eq!(
        VoiceSynthModel::from_name("#flm_rvq"),
        VoiceSynthModel::FerrisLmRvq
    );
    assert_eq!(
        VoiceSynthModel::from_name("#edge0"),
        VoiceSynthModel::FerrisLmRvq
    );
    assert_eq!(
        VoiceSynthModel::from_name("rvq"),
        VoiceSynthModel::FerrisLmRvq
    );

    assert_eq!(VoiceSynthModel::Formant.as_str(), "formant");
    assert_eq!(VoiceSynthModel::FerrisLm.as_str(), "flm");
    assert_eq!(VoiceSynthModel::PocketTts.as_str(), "pocket_tts");
    assert_eq!(VoiceSynthModel::FerrisLmRvq.as_str(), "flm_rvq");
    assert!(!VoiceSynthModel::Formant.is_neural());
    assert!(VoiceSynthModel::FerrisLmRvq.is_neural());
    assert!(VoiceSynthModel::PocketTts.is_neural());

    let cond = SyllableVocalConditioning {
        syllable_text: "la",
        f0_hz: 261.63,
        target_end_f0_hz: 261.63,
        glide_dur_sec: 0.0,
        duration_sec: 0.40,
        vowel_hint: Some("aah"),
        velocity: 0.9,
    };
    assert_eq!(cond.syllable_text, "la");
    assert_eq!(cond.vowel_hint, Some("aah"));
}

#[test]
fn test_ferrislm_rvq_availability_rejects_text_only_safetensors_and_empty_dirs() {
    let _lock = ENV_MUTEX.lock().expect("lock ENV_MUTEX");
    let tmp = tempfile::tempdir().expect("create tempdir");
    let text_only_st = tmp.path().join("text_only_llm.safetensors");
    write_f32_safetensors(
        &text_only_st,
        &[("model.embed_tokens.weight", &[16, 8], &[0.1_f32; 128])],
    );
    let empty_dir = tmp.path().join("empty_models");
    std::fs::create_dir_all(&empty_dir).expect("create empty_dir");

    let _env = ScopedEnvVars::set(&[
        (
            ENV_FLM_VOICE_MODEL,
            Some(text_only_st.to_str().expect("utf8 path")),
        ),
        (
            "FLM_MODEL_DIR",
            Some(empty_dir.to_str().expect("utf8 path")),
        ),
        (ENV_FLM_SERVE_URL, None),
        (
            "FLM_VOICE_CACHE_DIR",
            Some(empty_dir.to_str().expect("utf8 path")),
        ),
    ]);

    assert!(
        !is_ferrislm_rvq_available(),
        "Text-only safetensors without speech_vocoder.rvq.0.weight must not report RVQ available"
    );
    assert!(
        !is_ferrislm_available(),
        "Empty model/cache dir must report ferrisLM unavailable"
    );
}

#[test]
fn test_live_flm_serve_http_endpoint_conditions_rvq_tokens_and_sings_two_octaves() {
    let _lock = ENV_MUTEX.lock().expect("lock ENV_MUTEX");
    let tmp = tempfile::tempdir().expect("create tempdir");
    let empty_dir = tmp.path().join("no_local_weights");
    std::fs::create_dir_all(&empty_dir).expect("create empty_dir");

    let warm_server = MockFlmServeServer::spawn(240.0);
    let sr = 44_100.0_f32;
    let notes = two_octave_phrase_notes();
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::FerrisLmRvq,
        vibrato_depth: 0.0,
        vowel: Some(String::from("aah")),
        text: String::from("Walk-ing through light"),
        sample_rate: sr,
        ..VoiceSynthConfig::default()
    };

    let warm_out = {
        let _env = ScopedEnvVars::set(&[
            (ENV_FLM_SERVE_URL, Some(&warm_server.base_url)),
            (ENV_FLM_VOICE_MODEL, Some("edge0-8b")),
            ("FLM_MODEL_DIR", Some(empty_dir.to_str().expect("utf8"))),
        ]);
        assert!(
            is_ferrislm_rvq_available(),
            "Reachable FLM_SERVE_URL must make FerrisLmRvq available"
        );
        synthesize_sung_phrase(&cfg, &notes, 1.80, sr)
    };

    let reqs = warm_server.captured.lock().expect("lock captured").clone();
    assert_eq!(
        reqs.len(),
        4,
        "Expected 1 conditioned /v1/audio/speech call per syllable"
    );
    assert_eq!(reqs[0].model, "edge0-8b");
    assert_eq!(reqs[0].voice, "azelma");
    assert_eq!(reqs[0].response_format.as_deref(), Some("wav"));
    assert!(reqs[0].input.contains("f0_hz=130.81"));
    assert!(reqs[3].input.contains("f0_hz=523.25"));
    for r in &reqs {
        let rvq = r.rvq_tokens.as_ref().expect("rvq_tokens must be populated");
        assert!(!rvq.is_empty() && !rvq[0].is_empty());
    }

    assert_eq!(warm_out.len(), (1.80_f32 * sr).ceil() as usize);
    assert_two_octave_pitch_accuracy(&warm_out.left, &notes, sr);

    let bright_server = MockFlmServeServer::spawn(1_680.0);
    let bright_out = {
        let _env = ScopedEnvVars::set(&[
            (ENV_FLM_SERVE_URL, Some(&bright_server.base_url)),
            (ENV_FLM_VOICE_MODEL, Some("edge0-8b")),
            ("FLM_MODEL_DIR", Some(empty_dir.to_str().expect("utf8"))),
        ]);
        synthesize_sung_phrase(&cfg, &notes, 1.80, sr)
    };
    assert_two_octave_pitch_accuracy(&bright_out.left, &notes, sr);

    let warm_hf = hf_brightness_ratio(&warm_out.left);
    let bright_hf = hf_brightness_ratio(&bright_out.left);
    assert!(
        bright_hf > warm_hf * 1.35,
        "Expected flm-serve harmonic spectrum to shape vocal brightness: bright_hf={bright_hf:.4} vs warm_hf={warm_hf:.4}"
    );
}

#[cfg(feature = "flm")]
fn build_rvq_safetensors_fixture(path: &Path, emphasize_high_harmonics: bool) {
    let vocab = 64_usize;
    let latent = 8_usize;
    let stride = 480_usize;
    let sr_f = 24_000.0_f32;
    let mut cb0 = vec![0.0_f32; vocab * latent];
    let mut cb1 = vec![0.0_f32; vocab * latent];
    for row in 0..vocab {
        for d in 0..latent {
            let band_boost = if emphasize_high_harmonics {
                if d >= 5 { 0.85 } else { 0.03 }
            } else if d <= 1 {
                0.85
            } else {
                0.03
            };
            let phase = ((row * latent + d) as f32) * 0.37;
            cb0[row * latent + d] = band_boost * (0.65 + 0.35 * phase.sin());
            cb1[row * latent + d] = band_boost * 0.20 * phase.cos();
        }
    }
    let mut conv_w = Vec::with_capacity(stride * latent);
    for s in 0..stride {
        let t = (s as f32) / sr_f;
        for d in 0..latent {
            let fh = 220.0 * ((d + 1) as f32);
            conv_w.push((std::f32::consts::TAU * fh * t).sin() * 0.35);
        }
    }
    let conv_b = vec![0.0_f32; stride];
    write_f32_safetensors(
        path,
        &[
            ("speech_vocoder.rvq.0.weight", &[vocab, latent], &cb0),
            ("speech_vocoder.rvq.1.weight", &[vocab, latent], &cb1),
            (
                "speech_vocoder.upsample_conv.weight",
                &[stride, latent],
                &conv_w,
            ),
            ("speech_vocoder.upsample_conv.bias", &[stride], &conv_b),
        ],
    );
}

#[cfg(feature = "flm")]
#[test]
fn test_in_process_audio_speech_decoder_safetensors_shapes_timbre_and_locks_two_octave_pitch() {
    let _lock = ENV_MUTEX.lock().expect("lock ENV_MUTEX");
    let tmp = tempfile::tempdir().expect("create tempdir");
    let warm_st = tmp.path().join("warm_rvq.safetensors");
    let bright_st = tmp.path().join("bright_rvq.safetensors");
    build_rvq_safetensors_fixture(&warm_st, false);
    build_rvq_safetensors_fixture(&bright_st, true);

    let sr = 44_100.0_f32;
    let notes = two_octave_phrase_notes();
    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Shimmer,
        model: VoiceSynthModel::FerrisLmRvq,
        vibrato_depth: 0.0,
        text: String::from("Walk-ing through light"),
        sample_rate: sr,
        ..VoiceSynthConfig::default()
    };

    let warm_out = {
        let _env = ScopedEnvVars::set(&[
            (ENV_FLM_VOICE_MODEL, Some(warm_st.to_str().expect("utf8"))),
            ("FLM_MODEL_DIR", None),
            (ENV_FLM_SERVE_URL, None),
        ]);
        assert!(is_ferrislm_rvq_available());
        synthesize_sung_phrase(&cfg, &notes, 1.80, sr)
    };
    assert_two_octave_pitch_accuracy(&warm_out.left, &notes, sr);

    let bright_out = {
        let _env = ScopedEnvVars::set(&[
            (ENV_FLM_VOICE_MODEL, Some(bright_st.to_str().expect("utf8"))),
            ("FLM_MODEL_DIR", None),
            (ENV_FLM_SERVE_URL, None),
        ]);
        assert!(is_ferrislm_rvq_available());
        synthesize_sung_phrase(&cfg, &notes, 1.80, sr)
    };
    assert_two_octave_pitch_accuracy(&bright_out.left, &notes, sr);

    let warm_hf = hf_brightness_ratio(&warm_out.left);
    let bright_hf = hf_brightness_ratio(&bright_out.left);
    assert!(
        bright_hf > warm_hf * 1.40,
        "Changing AudioSpeechDecoder RVQ codebook weights must measurably change output vocal spectrum: bright_hf={bright_hf:.4} vs warm_hf={warm_hf:.4}"
    );
}
