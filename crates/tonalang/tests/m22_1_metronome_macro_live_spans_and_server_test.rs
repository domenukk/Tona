//! Integration tests for `M22.1`:
//! 1. Audible `MetronomeClickGenerator` in `AudioRuntime` (and `runtime/` `< 1,050`-line modularization),
//! 2. Live `macro` target range scrubbing (`LogHz`, `Decibels`, `Linear`) without recompilation,
//! 3. $O(\log E + K)$ `active_source_spans_at_beat` segment-tree index & zero redundant FFTs in `persistence.rs`,
//! 4. Explicit `recorded_input_pcm` take recording (never bouncing synth audio as fake mic input),
//!    checked `RegisterSampleCasAsset` I/O, and zero fabricated 220 Hz sine wave in `ffi_extended_commands.rs`,
//! 5. `tona-server` `..` path-traversal `403`, checked body reads `400`, `--help`, updated 404 tip,
//!    complete startup banner, and bounded 16-worker HTTP pool.

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use tonalang::{
    compile,
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_studio_events::push_take_input_pcm_to_studio,
    ffi_studio_state::StudioDomainEvent,
    runtime::AudioRuntime,
    types::MacroScalingKind,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("tonalang manifest must sit two levels below repo root")
        .to_path_buf()
}

fn rms_window(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

fn peak_abs(samples: &[f32]) -> f32 {
    samples
        .iter()
        .copied()
        .fold(0.0_f32, |acc, s| acc.max(s.abs()))
}

fn high_freq_diff_rms(samples: &[f32]) -> f32 {
    if samples.len() < 2 {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .windows(2)
        .map(|w| {
            let d = f64::from(w[1]) - f64::from(w[0]);
            d * d
        })
        .sum();
    (sum_sq / ((samples.len() - 1) as f64)).sqrt() as f32
}

#[test]
fn test_m22_1_runtime_modular_line_caps_and_audible_metronome_click_generator() {
    let root = repo_root();
    for rel in [
        "crates/tonalang/src/runtime/mod.rs",
        "crates/tonalang/src/runtime/graph_loader.rs",
    ] {
        let src = fs::read_to_string(root.join(rel)).expect("read runtime file");
        let lines = src.lines().count();
        assert!(
            lines < 1050,
            "{rel} must be strictly < 1,050 lines, got {lines}"
        );
        assert!(
            !src.contains("#[path"),
            "{rel} must contain zero `#[path]` attributes"
        );
    }

    // 48 kHz @ 120 BPM -> 1 quarter-note beat = 24,000 samples; 1 bar (4 beats) = 96,000 samples.
    let graph_4_4 = compile(
        r#"bpm: 120
meter: 4/4
"#,
    )
    .graph
    .expect("compile 4/4 graph");
    assert_eq!(graph_4_4.meter(), (4, 4));

    let mut rt = AudioRuntime::new(48_000.0);
    rt.load_graph(graph_4_4, false);
    assert!(!rt.is_metronome_enabled());

    // Disabled metronome on empty graph renders exact silence.
    let (silent_l, silent_r) = rt.render_live_block(48_000);
    assert_eq!(peak_abs(&silent_l), 0.0);
    assert_eq!(peak_abs(&silent_r), 0.0);

    // Enable metronome at -3 dB and render 1 full bar (96,000 samples) from beat 0.0.
    rt.stop();
    rt.set_metronome_enabled(true);
    rt.set_metronome_volume_db(-3.0);
    assert!(rt.is_metronome_enabled());
    let (click_l, click_r) = rt.render_live_block(96_000);

    // Beat 1 downbeat click at sample 0..2400 must be accented and louder than Beat 2 at 24000..26400.
    let beat1_peak = peak_abs(&click_l[0..2_400]);
    let mid_beat1_peak = peak_abs(&click_l[10_000..20_000]);
    let beat2_peak = peak_abs(&click_l[24_000..26_400]);
    let beat3_peak = peak_abs(&click_l[48_000..50_400]);
    let beat4_peak = peak_abs(&click_l[72_000..74_400]);
    assert!(
        beat1_peak > 0.45,
        "Expected audible downbeat click > 0.45, got {beat1_peak}"
    );
    assert_eq!(
        mid_beat1_peak, 0.0,
        "Expected silence between metronome clicks, got {mid_beat1_peak}"
    );
    assert!(
        beat2_peak > 0.30 && beat1_peak > beat2_peak * 1.15,
        "Downbeat ({beat1_peak}) must be accented above beat 2 ({beat2_peak})"
    );
    assert!(beat3_peak > 0.30 && beat4_peak > 0.30);
    assert_eq!(
        click_l[..2_400],
        click_r[..2_400],
        "Click must be centered stereo"
    );

    // Verify 7/8 time signature syncs exact (7, 8) meter (eighth-note click every 12,000 samples).
    let graph_7_8 = compile(
        r#"bpm: 120
meter: 7/8
"#,
    )
    .graph
    .expect("compile 7/8 graph");
    assert_eq!(graph_7_8.meter(), (7, 8));
    let mut rt_7_8 = AudioRuntime::new(48_000.0);
    rt_7_8.load_graph(graph_7_8, false);
    rt_7_8.set_metronome_enabled(true);
    rt_7_8.play();
    let (l78, _) = rt_7_8.process_block(20_000);
    assert!(
        peak_abs(&l78[12_000..13_500]) > 0.30,
        "7/8 meter must trigger second eighth-note beat click at sample 12,000"
    );
}

#[test]
fn test_m22_1_live_macro_target_range_scrubbing_updates_dsp_without_recompile() {
    // Declare macro ABOVE tracks (canonical tona-fmt ordering!) covering LogHz, Linear, and Decibels.
    let src = "\
bpm: 120
automix: off
mastering: raw

macro squelch = 0 {
    lead.lpf.cutoff: 220hz..9khz,
    lead.lpf.res: 0.1..0.7,
    trim.gain: -24db..0db,
}

lead = PolySynth(waveform: #saw, cutoff: 14khz, sustain: 1, release: 200ms).lpf(cutoff: 220hz, res: 0.1)
trim = Amplifier(gain: 0.1)
lead > trim > out

#loop 2bars {
    lead [C3:2bars]@0.9
}
";
    let res = compile(src);
    assert!(
        res.diagnostics.is_empty(),
        "Macro script must compile cleanly: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let bindings_map = graph.macro_bindings();
    let squelch_bindings = bindings_map
        .get("squelch")
        .expect("CompiledGraph::macro_bindings must contain `squelch`");
    assert_eq!(squelch_bindings.len(), 3);
    assert_eq!(squelch_bindings[0].scaling, MacroScalingKind::LogHz);
    assert_eq!(squelch_bindings[1].scaling, MacroScalingKind::Linear);
    assert_eq!(squelch_bindings[2].scaling, MacroScalingKind::Decibels);

    // Midpoint log-Hz check: sqrt(220 * 9000) = 1407.1247 Hz
    let mid_hz = squelch_bindings[0].eval_at(0.5);
    assert!(
        (mid_hz - 1407.1247).abs() < 0.5,
        "LogHz midpoint of 220hz..9khz must be ~1407.12 Hz, got {mid_hz}"
    );

    let mut rt = AudioRuntime::new(48_000.0);
    rt.load_graph(graph, false);
    rt.play();

    // Render first 8,192 frames at macro squelch = 0.0 (220 Hz LPF, -24 dB gain)
    let (low_l, _) = rt.process_block(8_192);
    let low_rms = rms_window(&low_l[2_048..]);
    let low_hf = high_freq_diff_rms(&low_l[2_048..]);

    // Scrub macro live to 1.0 (9 kHz LPF, 0 dB gain) WITHOUT recompiling or reloading!
    rt.update_parameter_live("squelch", "squelch", 1.0);
    let (high_l, _) = rt.process_block(8_192);
    let high_rms = rms_window(&high_l[2_048..]);
    let high_hf = high_freq_diff_rms(&high_l[2_048..]);

    assert!(
        high_rms > low_rms * 6.0,
        "Live macro scrub 0.0 -> 1.0 (-24dB -> 0dB + 220Hz -> 9kHz) must increase RMS >= 6x: low={low_rms}, high={high_rms}"
    );
    assert!(
        high_hf > low_hf * 12.0,
        "Live macro scrub 0.0 -> 1.0 must open LPF high-frequency content >= 12x: low_hf={low_hf}, high_hf={high_hf}"
    );
}

#[test]
fn test_m22_1_active_source_spans_segment_tree_and_zero_persistence_fft() {
    let persistence_src =
        fs::read_to_string(repo_root().join("crates/tonalang/src/ffi_studio_state/persistence.rs"))
            .expect("read persistence.rs");
    let fn_start = persistence_src
        .find("fn extract_session_env_from_state")
        .expect("extract_session_env_from_state exists");
    let fn_slice = &persistence_src[fn_start..fn_start + 1200];
    assert!(
        !fn_slice.contains("capture_telemetry_frame"),
        "extract_session_env_from_state must not call capture_telemetry_frame (redundant 64-bin FFT)"
    );

    // Combine a long 4-bar sustained drone at beat 0 with sixteenth-note steps across 4 bars.
    let src = "\
bpm: 128
pad  = PolySynth(waveform: #saw, cutoff: 900hz)
lead = PolySynth(waveform: #saw, cutoff: 1800hz)

#main 4bars {
    pad  [C3:4bars]
    lead [C4 D4 Eb4 F4  G4 Ab4 Bb4 C5  Bb4 Ab4 G4 F4  Eb4 D4 C4 G3]*4
}
";
    let graph = compile(src).graph.expect("compiled graph");

    // At beat 14.0 (step 8 -> `Bb4`) and beat 15.0 (step 12 -> `Eb4`), BOTH the sustained `C3:4bars` drone from beat 0 AND the active step must be returned!
    let spans_14 = graph.active_source_spans_at_beat(14.0);
    let texts_14: Vec<&str> = spans_14
        .iter()
        .map(|s| &src[s.start_byte..s.end_byte])
        .collect();
    assert!(
        texts_14.contains(&"C3:4bars") && texts_14.contains(&"Bb4"),
        "Beat 14.0 must contain sustained `C3:4bars` and step `Bb4`: {texts_14:?}"
    );

    let spans_15 = graph.active_source_spans_at_beat(15.0);
    let texts_15: Vec<&str> = spans_15
        .iter()
        .map(|s| &src[s.start_byte..s.end_byte])
        .collect();
    assert!(
        texts_15.contains(&"C3:4bars") && texts_15.contains(&"Eb4"),
        "Beat 15.0 must contain sustained `C3:4bars` and step `Eb4`: {texts_15:?}"
    );

    // Round-trip through serde_json and verify 5,000 queries stay fast and identical.
    let json = serde_json::to_string(&graph).expect("serialize graph");
    let roundtripped: tonalang::types::CompiledGraph =
        serde_json::from_str(&json).expect("deserialize graph");
    let t0 = Instant::now();
    for step in 0..5_000 {
        let beat = (step as f64 * 0.125) % 16.0;
        let q = roundtripped.active_source_spans_at_beat(beat);
        assert!(!q.is_empty(), "expected non-empty");
    }
    assert!(
        t0.elapsed() < Duration::from_secs(1),
        "5,000 indexed active_source_spans_at_beat queries took {:?}",
        t0.elapsed()
    );
}

#[test]
fn test_m22_1_take_recording_explicit_input_pcm_cas_error_and_remote_vst_silence() {
    let clean_dir = |p: &std::path::Path| match fs::remove_dir_all(p) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", p.display()),
    };
    let assert_studio_ok = |resp: StudioBridgeResponse| {
        assert!(
            !matches!(resp, StudioBridgeResponse::Error { .. }),
            "unexpected StudioBridgeResponse::Error: {resp:?}"
        );
    };
    let temp_dir = repo_root()
        .join("target")
        .join(format!("tona_m22_1_take_and_cas_{}", std::process::id()));
    clean_dir(&temp_dir);
    fs::create_dir_all(&temp_dir).expect("create temp dir");

    // Loud internal synth playing continuously while `vox` is armed for mic recording.
    let src = "\
bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 4khz, gain: 1.2)
vox  = Audio(in: 1)

#loop 4bars {
    lead [C4 E4 G4 C5  G4 E4 C4 G3]*4
}

song {
    #loop
}
";
    let studio = TonaNativeStudioInstance::new(48_000.0, temp_dir.clone()).expect("studio");
    assert_studio_ok(studio.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(src),
        quantized: false,
    }));
    assert_studio_ok(
        studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::SetTrackArm {
                track_id: String::from("vox"),
                armed: true,
            },
        }),
    );

    // 1. Take 1 WITHOUT pushing hardware input PCM must write zeroed silence, NOT internal synth audio!
    assert_studio_ok(
        studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::StartTakeRecording {
                timestamp_ms: 1_000,
            },
        }),
    );
    assert_studio_ok(
        studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::StopTakeRecording {
                timestamp_ms: 1_500,
            },
        }),
    );
    let take1_bytes =
        fs::read(temp_dir.join("audio/rec/vox_take1.wav")).expect("read vox_take1.wav");
    assert!(take1_bytes.len() > 44);
    let take1_pcm_all_zero = take1_bytes[44..].iter().all(|&b| b == 0);
    assert!(
        take1_pcm_all_zero,
        "Un-fed take recording must write pure silence rather than faking mic input with internal synth output"
    );

    // 2. Take 2 WITH explicit pushed stereo input PCM must persist the exact captured input signal!
    assert_studio_ok(
        studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::StartTakeRecording {
                timestamp_ms: 2_000,
            },
        }),
    );
    let input_frames: Vec<(f32, f32)> = (0..2_048)
        .map(|i| {
            let ph = (i as f32) * 0.05;
            (0.6 * ph.sin(), -0.6 * ph.sin())
        })
        .collect();
    let push_resp = push_take_input_pcm_to_studio(&studio, &input_frames);
    assert!(
        matches!(push_resp, StudioBridgeResponse::Ok),
        "push_take_input_pcm_to_studio must succeed during active take, got: {push_resp:?}"
    );
    assert_studio_ok(
        studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::StopTakeRecording {
                timestamp_ms: 2_500,
            },
        }),
    );
    let take2_bytes =
        fs::read(temp_dir.join("audio/rec/vox_take2.wav")).expect("read vox_take2.wav");
    let non_zero_pcm_bytes = take2_bytes[44..].iter().filter(|&&b| b != 0).count();
    assert!(
        non_zero_pcm_bytes > 1_000,
        "Take 2 WAV must contain the pushed non-zero input PCM samples, got {non_zero_pcm_bytes} non-zero bytes"
    );

    // 3. RegisterSampleCasAsset must propagate filesystem errors when `assets` is blocked by a file.
    let assets_blocker = temp_dir.join("assets");
    clean_dir(&assets_blocker);
    fs::write(&assets_blocker, b"not_a_directory").expect("create file blocker");
    let cas_err_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::RegisterSampleCasAsset {
            logical_path: String::from("samples/test.wav"),
            sha256_hex: String::new(),
            byte_data: Some(vec![1, 2, 3, 4]),
        },
    });
    assert!(
        matches!(cas_err_resp, StudioBridgeResponse::Error { .. }),
        "RegisterSampleCasAsset must propagate directory creation failure as Error, got: {cas_err_resp:?}"
    );
    fs::remove_file(&assets_blocker).expect("remove assets file blocker");

    // 4. Verify ffi_extended_commands/*.rs contains zero fabricated 220 Hz quadrature tone in remote VST idle/freeze.
    let ext_dir = repo_root().join("crates/tonalang/src/ffi_extended_commands");
    let mut checked_ext_files = 0_usize;
    for entry in fs::read_dir(&ext_dir).expect("read ffi_extended_commands dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            let ext_src = fs::read_to_string(&path).expect("read ffi_extended_commands module");
            assert!(
                !ext_src.contains("220.0 * (i as f32)"),
                "{} must not fabricate a 220 Hz sine/cosine wave",
                path.display()
            );
            checked_ext_files += 1;
        }
    }
    assert!(
        checked_ext_files >= 2,
        "expected modularized ffi_extended_commands/*.rs files"
    );

    clean_dir(&temp_dir);
}

fn pick_ephemeral_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().expect("local addr").port()
}

fn send_raw_http(port: u16, raw_request: &[u8]) -> String {
    let mut stream =
        TcpStream::connect(("127.0.0.1", port)).expect("connect to ephemeral tona-server");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("set read timeout");
    stream.write_all(raw_request).expect("write raw HTTP");
    let mut resp = Vec::new();
    if let Err(err) = stream.read_to_end(&mut resp) {
        eprintln!("raw HTTP read finished with: {err}");
    }
    String::from_utf8_lossy(&resp).into_owned()
}

#[test]
fn test_m22_1_tona_server_path_traversal_403_bad_body_400_help_and_banner() {
    let bin = env!("CARGO_BIN_EXE_tona-server");

    // 1. `--help` and standalone `-h` must print usage and exit 0 without binding a server.
    for flag in ["--help", "-h"] {
        let out = Command::new(bin)
            .arg(flag)
            .output()
            .expect("spawn tona-server --help");
        assert!(
            out.status.success(),
            "`tona-server {flag}` must exit 0, got {:?}",
            out.status
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("Usage: tona-server") && stdout.contains("--static-dir"),
            "`tona-server {flag}` must print usage text, got: {stdout}"
        );
    }

    // 2. Spawn `tona-server` on an ephemeral port and test traversal 403, 404 tip, bad UTF-8 400, and banner.
    let temp_dir = repo_root()
        .join("target")
        .join(format!("tona_m22_1_server_test_{}", std::process::id()));
    match fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
    let static_dir = temp_dir.join("empty_static");
    let storage_dir = temp_dir.join("storage");
    fs::create_dir_all(&static_dir).expect("create static dir");
    fs::create_dir_all(&storage_dir).expect("create storage dir");

    let port = pick_ephemeral_port();
    let mut child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--static-dir",
            &static_dir.to_string_lossy(),
            "--storage-dir",
            &storage_dir.to_string_lossy(),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tona-server");

    let deadline = Instant::now() + Duration::from_secs(8);
    let mut ready = false;
    while Instant::now() < deadline {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(ready, "tona-server did not bind 127.0.0.1:{port} in time");

    // Path traversal (`..` and percent-encoded `%2e%2e`) must return HTTP 403 Forbidden.
    for path in ["/../../etc/hosts", "/%2e%2e/%2e%2e/etc/hosts"] {
        let req =
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
        let resp = send_raw_http(port, req.as_bytes());
        assert!(
            resp.starts_with("HTTP/1.1 403") || resp.starts_with("HTTP/1.0 403"),
            "Expected HTTP 403 Forbidden for `{path}`, got:\n{resp}"
        );
    }

    // Missing static asset must return HTTP 404 referencing `flutter build web` (`tona/build/web`).
    let req_404 = format!(
        "GET /missing_bundle_xyz.wasm HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let resp_404 = send_raw_http(port, req_404.as_bytes());
    assert!(
        resp_404.starts_with("HTTP/1.1 404"),
        "Expected HTTP 404 for missing asset, got:\n{resp_404}"
    );
    assert!(
        resp_404.contains("flutter build web") && resp_404.contains("tona/build/web"),
        "404 tip must reference `flutter build web` and `tona/build/web`, got:\n{resp_404}"
    );

    // Invalid UTF-8 request body to POST /api/vibe/compile must return HTTP 400 Bad Request.
    let mut bad_post = format!(
        "POST /api/vibe/compile HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 4\r\nConnection: close\r\n\r\n"
    )
    .into_bytes();
    bad_post.extend_from_slice(&[0xFF, 0xFE, 0xFD, 0xFC]);
    let resp_400 = send_raw_http(port, &bad_post);
    assert!(
        resp_400.starts_with("HTTP/1.1 400"),
        "Invalid UTF-8 body must return HTTP 400 Bad Request, got:\n{resp_400}"
    );

    match child.kill() {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::InvalidInput => {}
        Err(err) => panic!("failed to kill tona-server child: {err}"),
    }
    let output = child.wait_with_output().expect("wait tona-server");
    let banner = String::from_utf8_lossy(&output.stdout);
    for endpoint in [
        "POST /api/tona/command",
        "POST /api/samples/upload",
        "GET  /api/agent/status",
        "POST /api/agent/lint",
        "POST /api/agent/chat",
    ] {
        assert!(
            banner.contains(endpoint),
            "Startup banner missing `{endpoint}`:\n{banner}"
        );
    }

    match fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
}

struct ServerTestCleanup {
    child: std::process::Child,
    temp_dir: PathBuf,
}

impl Drop for ServerTestCleanup {
    fn drop(&mut self) {
        if let Err(err) = self.child.kill() {
            eprintln!("cleanup kill note: {err}");
        }
        if let Err(err) = self.child.wait() {
            eprintln!("cleanup wait note: {err}");
        }
        if let Err(err) = fs::remove_dir_all(&self.temp_dir) {
            eprintln!("cleanup remove_dir_all note: {err}");
        }
    }
}

fn open_raw_ws_handshake(port: u16, session_hash: &str, timeout: Duration) -> (TcpStream, String) {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream =
        TcpStream::connect_timeout(&addr, timeout).expect("connect WebSocket TCP stream");
    stream
        .set_read_timeout(Some(timeout))
        .expect("set WS read timeout");
    stream
        .set_write_timeout(Some(timeout))
        .expect("set WS write timeout");

    let req = format!(
        "GET /ws/session/{session_hash} HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .expect("write RFC 6455 Upgrade request");

    let deadline = Instant::now() + timeout;
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0_u8; 256];
    while Instant::now() < deadline {
        let n = stream
            .read(&mut chunk)
            .expect("read WebSocket handshake response header");
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let header_text = String::from_utf8_lossy(&buf).into_owned();
    (stream, header_text)
}

#[test]
fn test_m22_7_tona_server_websocket_upgrade_does_not_block_http_or_second_ws() {
    let bin = env!("CARGO_BIN_EXE_tona-server");
    let temp_dir = repo_root().join("target").join(format!(
        "tona_m22_7_ws_nonblocking_test_{}",
        std::process::id()
    ));
    if temp_dir.exists() {
        fs::remove_dir_all(&temp_dir).expect("clean stale target test dir");
    }
    let static_dir = temp_dir.join("empty_static");
    let storage_dir = temp_dir.join("storage");
    fs::create_dir_all(&static_dir).expect("create static dir");
    fs::create_dir_all(&storage_dir).expect("create storage dir");

    let port = pick_ephemeral_port();
    let child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--static-dir",
            &static_dir.to_string_lossy(),
            "--storage-dir",
            &storage_dir.to_string_lossy(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tona-server");
    let guard = ServerTestCleanup { child, temp_dir };

    let deadline = Instant::now() + Duration::from_secs(8);
    let mut ready = false;
    while Instant::now() < deadline {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(ready, "tona-server did not bind 127.0.0.1:{port} in time");

    let two_secs = Duration::from_secs(2);

    // 1. Open first WebSocket connection and keep it open and idle.
    let (ws1_stream, ws1_headers) = open_raw_ws_handshake(port, "ws_nonblocking_test", two_secs);
    assert!(
        ws1_headers.starts_with("HTTP/1.1 101"),
        "First WebSocket handshake must receive 101 Switching Protocols, got:\n{ws1_headers}"
    );

    // 2. While `ws1_stream` stays open, `GET /api/health` must return `200 OK` within 2s.
    let health_start = Instant::now();
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut http_stream =
        TcpStream::connect_timeout(&addr, two_secs).expect("connect GET /api/health");
    http_stream
        .set_read_timeout(Some(two_secs))
        .expect("set health read timeout");
    let health_req =
        format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    http_stream
        .write_all(health_req.as_bytes())
        .expect("write GET /api/health");
    let mut health_bytes = Vec::new();
    http_stream
        .read_to_end(&mut health_bytes)
        .expect("read GET /api/health response");
    let health_elapsed = health_start.elapsed();
    let health_resp = String::from_utf8_lossy(&health_bytes);
    assert!(
        health_elapsed < two_secs,
        "GET /api/health took {health_elapsed:?} (>= 2s) while first WebSocket remained open"
    );
    assert!(
        health_resp.starts_with("HTTP/1.1 200"),
        "GET /api/health must return 200 OK while first WebSocket is open, got:\n{health_resp}"
    );

    // 3. While `ws1_stream` stays open, a second simultaneous `/ws/session/ws_nonblocking_test`
    //    handshake must ALSO receive `101 Switching Protocols` within 2s.
    let ws2_start = Instant::now();
    let (ws2_stream, ws2_headers) = open_raw_ws_handshake(port, "ws_nonblocking_test", two_secs);
    let ws2_elapsed = ws2_start.elapsed();
    assert!(
        ws2_elapsed < two_secs,
        "Second simultaneous WebSocket handshake took {ws2_elapsed:?} (>= 2s)"
    );
    assert!(
        ws2_headers.starts_with("HTTP/1.1 101"),
        "Second simultaneous WebSocket handshake must receive 101 Switching Protocols while first WS is open, got:\n{ws2_headers}"
    );

    drop(ws2_stream);
    drop(ws1_stream);
    drop(guard);
}
