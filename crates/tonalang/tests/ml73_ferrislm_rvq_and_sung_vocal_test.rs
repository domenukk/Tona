//! `ML.73` `Tona` end-to-end integration tests for `Voice(model: #flm_rvq | #edge0 | #pocket_tts)`:
//! - `ModelNotInstalled` (`SEVERITY_ERROR`) with zero silent downgrade when RVQ or `PocketTTS` is absent
//! - `RemovedSpelling` preservation for `#tts` and `#ferrislm`, and updated `Unknown Voice model` help
//! - Live local `TcpListener` mock `flm-serve` `/v1/audio/speech` receiving `rvq_tokens` JSON and returning WAV
//! - End-to-end `AudioRuntime` 2-octave (`C3 -> G4 -> E4 -> C5`) pitch-conditioned singing accuracy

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

use audio_engine::{
    dsp::vocal_synth::{ENV_FLM_SERVE_URL, ENV_FLM_VOICE_MODEL},
    io::{BitDepth, DitherType, WavWriter},
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};
use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{DiagnosticCode, constants::SEVERITY_ERROR},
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
struct CapturedSpeechPayload {
    model: String,
    input: String,
    voice: String,
    rvq_tokens: Option<Vec<Vec<u32>>>,
}

struct LocalFlmServeMock {
    base_url: String,
    requests: Arc<Mutex<Vec<CapturedSpeechPayload>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl LocalFlmServeMock {
    fn spawn() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock flm-serve");
        listener.set_nonblocking(true).expect("set_nonblocking");
        let addr = listener.local_addr().expect("local_addr");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_bg = Arc::clone(&requests);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).expect("set blocking");
                        stream
                            .set_read_timeout(Some(Duration::from_millis(1_500)))
                            .expect("set read timeout");
                        serve_http_request(&mut stream, &requests_bg);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(err) => panic!("Mock accept failed: {err}"),
                }
            }
        });

        Self {
            base_url: format!("http://{addr}"),
            requests,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for LocalFlmServeMock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            h.join().expect("join mock server");
        }
    }
}

fn serve_http_request(
    stream: &mut std::net::TcpStream,
    requests: &Mutex<Vec<CapturedSpeechPayload>>,
) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut expected_total: Option<usize> = None;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if expected_total.is_none()
                    && let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let hdr = std::str::from_utf8(&buf[..hdr_end]).expect("utf8 headers");
                    let mut body_len = 0usize;
                    for line in hdr.lines() {
                        if let Some(val) = line.to_ascii_lowercase().strip_prefix("content-length:")
                        {
                            body_len = val.trim().parse::<usize>().expect("content-length");
                        }
                    }
                    expected_total = Some(hdr_end + 4 + body_len);
                }
                if let Some(tot) = expected_total
                    && buf.len() >= tot
                {
                    break;
                }
            }
            Err(err) => panic!("Mock HTTP read error: {err}"),
        }
    }
    let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return;
    };
    let head = std::str::from_utf8(&buf[..hdr_end]).expect("utf8 head");
    if head.starts_with("GET /health") {
        let resp = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}";
        stream.write_all(resp).expect("write health");
        return;
    }
    let payload: CapturedSpeechPayload =
        serde_json::from_slice(&buf[hdr_end + 4..]).expect("parse speech request JSON");
    requests.lock().expect("lock requests").push(payload);

    let sr = 24_000_u32;
    let samples: Vec<f32> = (0..4_800)
        .map(|i| {
            let t = (i as f32) / (sr as f32);
            0.45 * (std::f32::consts::TAU * 440.0 * t).sin()
                + 0.35 * (std::f32::consts::TAU * 1_320.0 * t).sin()
        })
        .collect();
    let cursor = audio_engine::io::Cursor::new(Vec::new());
    let mut wav =
        WavWriter::new(cursor, sr, 1, DitherType::None, BitDepth::Pcm16).expect("create WavWriter");
    wav.write_samples(&samples).expect("write wav");
    wav.finalize().expect("finalize wav");
    let wav_bytes = wav.into_inner().into_inner();
    let resp_hdr = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        wav_bytes.len()
    );
    stream.write_all(resp_hdr.as_bytes()).expect("write hdr");
    stream.write_all(&wav_bytes).expect("write body");
}

fn assert_rendered_two_octave_notes(left: &[f32], sr: f32) {
    let expected_notes: &[(u8, f32, f32)] = &[
        (48, 0.0, 0.50),  // C3 = 130.81 Hz
        (67, 0.50, 1.00), // G4 = 392.00 Hz
        (64, 1.00, 1.50), // E4 = 329.63 Hz
        (72, 1.50, 2.00), // C5 = 523.25 Hz
    ];
    for &(midi, t0, t1) in expected_notes {
        let target_hz = 440.0 * 2.0_f32.powf((f32::from(midi) - 69.0) / 12.0);
        let s = ((t0 + 0.10) * sr) as usize;
        let e = ((t1 - 0.08) * sr) as usize;
        let seg = &left[s..e];
        let rms = (seg.iter().map(|&x| x * x).sum::<f32>() / (seg.len() as f32)).sqrt();
        assert!(
            rms > 0.02,
            "Expected audible rendered vocal for MIDI {midi}, got rms={rms:.4}"
        );
        let detected = detect_pitch_yin(seg, sr, 75.0, 750.0, DEFAULT_YIN_THRESHOLD)
            .expect("YIN should detect sung pitch in rendered Tona mix");
        let cents_err = (1_200.0 * (detected / target_hz).log2()).abs();
        assert!(
            cents_err <= 15.0,
            "Rendered MIDI {midi} expected {target_hz:.2} Hz, got {detected:.2} Hz ({cents_err:.2} cents)"
        );
    }
}

#[test]
fn test_voice_model_tags_strict_diagnostics_and_zero_silent_fallback() {
    let _lock = ENV_MUTEX.lock().expect("lock ENV_MUTEX");
    let tmp = tempfile::tempdir().expect("tempdir");
    let empty_dir = tmp.path().join("empty_flm");
    std::fs::create_dir_all(&empty_dir).expect("create empty_dir");
    let empty_str = empty_dir.to_str().expect("utf8");

    let _env = ScopedEnvVars::set(&[
        ("FLM_MODEL_DIR", Some(empty_str)),
        ("FLM_VOICE_CACHE_DIR", Some(empty_str)),
        (ENV_FLM_VOICE_MODEL, None),
        (ENV_FLM_SERVE_URL, None),
    ]);

    for tag in ["#flm_rvq", "#edge0", "#pocket_tts", "#flm"] {
        let src = format!(
            r#"bpm: 120
vox = Voice(voice: #nova, model: {tag})
"#
        );
        let res = compile(&src);
        let has_missing = res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::ModelNotInstalled)
        });
        assert!(
            has_missing,
            "Expected ModelNotInstalled error for Voice(model: {tag}) when unconfigured, got: {:?}",
            res.diagnostics
        );
    }

    let formant_res = compile(
        r#"bpm: 120
vox = Voice(voice: #nova, model: #formant)
"#,
    );
    assert!(
        formant_res.diagnostics.is_empty(),
        "Voice(model: #formant) must compile with 0 diagnostics, got: {:?}",
        formant_res.diagnostics
    );

    for removed_tag in ["#tts", "#ferrislm"] {
        let removed_src = format!(
            r#"bpm: 120
vox = Voice(model: {removed_tag})
"#
        );
        let removed_res = compile(&removed_src);
        let has_removed = removed_res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::RemovedSpelling)
        });
        assert!(
            has_removed,
            "Expected RemovedSpelling error for {removed_tag}, got: {:?}",
            removed_res.diagnostics
        );
    }

    let unknown_res = compile(
        r#"bpm: 120
vox = Voice(model: #nonexistent_vocoder)
"#,
    );
    let has_unknown_msg = unknown_res.diagnostics.iter().any(|d| {
        d.severity == SEVERITY_ERROR
            && d.message.contains("Unknown Voice model")
            && d.message.contains("#flm_rvq")
            && d.message.contains("#edge0")
    });
    assert!(
        has_unknown_msg,
        "Expected updated Unknown Voice model diagnostic listing #flm_rvq and #edge0, got: {:?}",
        unknown_res.diagnostics
    );
}

#[test]
fn test_tona_voice_flm_rvq_and_edge0_via_live_flm_serve_two_octave_singing() {
    let _lock = ENV_MUTEX.lock().expect("lock ENV_MUTEX");
    let tmp = tempfile::tempdir().expect("tempdir");
    let empty_dir = tmp.path().join("empty_flm");
    std::fs::create_dir_all(&empty_dir).expect("create empty_dir");

    let server = LocalFlmServeMock::spawn();
    let _env = ScopedEnvVars::set(&[
        (ENV_FLM_SERVE_URL, Some(&server.base_url)),
        (ENV_FLM_VOICE_MODEL, Some("flm-audio")),
        ("FLM_MODEL_DIR", Some(empty_dir.to_str().expect("utf8"))),
    ]);

    let script = r#"
bpm: 120
automix: false
mastering: #raw
lead = Voice(voice: #nova, model: #flm_rvq, vibrato: 0.0, breath: 0.01)

#verse 1bar {
    lead [C3:4 G4:4 E4:4 C5:4]
        "Walk-ing through light"
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors with live FLM_SERVE_URL, got: {errors:?}"
    );
    let graph = res.graph.expect("compiled graph");
    let lead_node = graph.nodes.get("lead").expect("lead node");
    assert_eq!(
        lead_node.params.get("voice_model").and_then(|v| v.as_str()),
        Some("flm_rvq")
    );

    let captured = server.requests.lock().expect("lock requests").clone();
    assert!(
        captured.len() >= 4,
        "Expected flm-serve /v1/audio/speech requests for conditioned syllables, got {}",
        captured.len()
    );
    for req in &captured {
        assert_eq!(req.model, "flm-audio");
        assert_eq!(req.voice, "azelma");
        let rvq = req
            .rvq_tokens
            .as_ref()
            .expect("rvq_tokens JSON field must be present");
        assert!(!rvq.is_empty() && !rvq[0].is_empty());
    }
    assert!(
        captured.iter().any(|r| r.input.contains("f0_hz=130.81"))
            && captured.iter().any(|r| r.input.contains("f0_hz=523.25")),
        "Expected conditioned C3 (130.81 Hz) and C5 (523.25 Hz) prompts in flm-serve requests"
    );

    let sr = 44_100.0_f32;
    let mut runtime = AudioRuntime::new(sr);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);
    assert!(left.iter().chain(&right).all(|s| s.is_finite()));
    assert_rendered_two_octave_notes(&left, sr);

    let edge0_res = compile(
        r#"bpm: 120
vox = Voice(voice: #echo, model: #edge0, vibrato: 0.0)
"#,
    );
    let edge0_errs: Vec<_> = edge0_res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        edge0_errs.is_empty(),
        "Expected model: #edge0 to compile cleanly with live FLM_SERVE_URL: {edge0_errs:?}"
    );
}

#[cfg(feature = "flm")]
fn write_rvq_safetensors_checkpoint(path: &Path) {
    let vocab = 64_usize;
    let latent = 8_usize;
    let stride = 480_usize;
    let mut cb0 = vec![0.0_f32; vocab * latent];
    for (i, slot) in cb0.iter_mut().enumerate() {
        *slot = 0.45 * (((i as f32) * 0.29).sin() + 1.1);
    }
    let mut conv_w = Vec::with_capacity(stride * latent);
    for s in 0..stride {
        let t = (s as f32) / 24_000.0;
        for d in 0..latent {
            let fh = 220.0 * ((d + 1) as f32);
            conv_w.push(0.32 * (std::f32::consts::TAU * fh * t).sin());
        }
    }
    let conv_b = vec![0.0_f32; stride];
    let tensors: &[(&str, &[usize], &[f32])] = &[
        ("speech_vocoder.rvq.0.weight", &[vocab, latent], &cb0),
        (
            "speech_vocoder.upsample_conv.weight",
            &[stride, latent],
            &conv_w,
        ),
        ("speech_vocoder.upsample_conv.bias", &[stride], &conv_b),
    ];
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
    std::fs::write(path, bytes).expect("write RVQ safetensors checkpoint");
}

#[cfg(feature = "flm")]
#[test]
fn test_tona_in_process_rvq_safetensors_checkpoint_and_flm_upgrade() {
    let _lock = ENV_MUTEX.lock().expect("lock ENV_MUTEX");
    let tmp = tempfile::tempdir().expect("tempdir");
    let st_path = tmp.path().join("edge0_speech_vocoder.safetensors");
    write_rvq_safetensors_checkpoint(&st_path);

    let _env = ScopedEnvVars::set(&[
        (ENV_FLM_VOICE_MODEL, Some(st_path.to_str().expect("utf8"))),
        ("FLM_MODEL_DIR", None),
        (ENV_FLM_SERVE_URL, None),
    ]);

    for model_tag in ["#flm_rvq", "#flm"] {
        let script = format!(
            r#"bpm: 120
automix: false
mastering: #raw
lead = Voice(voice: #shimmer, model: {model_tag}, vibrato: 0.0, breath: 0.01)
#verse 1bar {{
    lead [C3:4 G4:4 E4:4 C5:4]
        "Sing the high note"
}}
"#
        );
        let res = compile(&script);
        let errors: Vec<_> = res
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .collect();
        assert!(
            errors.is_empty(),
            "Expected 0 errors for model: {model_tag} with RVQ safetensors, got: {errors:?}"
        );
        let graph = res.graph.expect("compiled graph");
        let sr = 44_100.0_f32;
        let mut runtime = AudioRuntime::new(sr);
        runtime.load_graph(graph, false);
        let (left, _) = runtime.render_offline(2.0);
        assert_rendered_two_octave_notes(&left, sr);
    }
}
