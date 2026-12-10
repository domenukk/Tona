//! `M41.6` integration and adversarial regression suite:
//! 1. Leaf + `tona-server` HTTP offline render/video duration & sample-rate `DoS` guards (`P0-2`).
//! 2. Non-blocking `tona-server` WebSocket dispatch via bounded `spawn_blocking` (`P1-6`).
//! 3. WS disconnect ghost-peer eviction, bounded `revision_dag.nodes`, LRU pruning, and multi-file
//!    `SessionActor` / `CollabClientReplica` / `RestoreRevision` recomposition (`P1-7`).
//! 4. Macro-rich starter groove (`DEFAULT_INITIAL_SCRIPT` == `AppConstants.defaultStarterScript`) (`P1-4`).

#![cfg(feature = "server")]

use std::{
    collections::BTreeMap,
    fs,
    io::{Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use tempfile::TempDir;
use tonalang::{
    AudioAnalyzer, DEFAULT_INITIAL_SCRIPT,
    analysis::listening::session::{ListenRequest, run_listening_session},
    collab::{
        ChatMessage, CollabClientMessage, CollabClientReplica, CollabIntentOp, CollabServerEvent,
        CollabServerHandle, CollabSessionManager, CommentThread, MAX_OPLOG_ENTRIES,
        MAX_REVISION_HISTORY, MultiFileSurgicalEdit, OpLogRecord, PeerPresenceFrame,
        SessionOpEnvelope, SessionStorageBackend, SurgicalSpanEditOp, TimelinePinRequest,
        compute_sha256_hex,
    },
    compile,
    ffi_offline_render::{
        MAX_SERVER_OFFLINE_RENDER_DURATION_SECS, MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ,
        OfflineRenderDefaults, OfflineRenderRequest, render_offline_audio_window,
        try_render_offline_audio_window,
    },
    format_script,
    lens::{extract_document_lens, modulators::extract_user_macros_ast},
    runtime::AudioRuntime,
    server_hardening::{is_server_plugin_sandbox_active, with_server_plugin_sandbox},
    stem_export::classify_generator_tracks,
};
use tungstenite::{Message, connect};

type WsClient = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

const HTTP_IO_TIMEOUT: Duration = Duration::from_secs(15);
const SERVER_BOOT_TIMEOUT: Duration = Duration::from_secs(8);

struct TestServerGuard {
    child: Child,
    port: u16,
    _storage_dir: TempDir,
}

impl Drop for TestServerGuard {
    fn drop(&mut self) {
        if let Err(err) = self.child.kill() {
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }
        let _exit_status = self
            .child
            .wait()
            .expect("failed waiting for tona-server child exit");
    }
}

fn find_free_loopback_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral loopback port");
    listener.local_addr().expect("local_addr").port()
}

fn spawn_tona_server() -> TestServerGuard {
    let bin = env!("CARGO_BIN_EXE_tona-server");
    let storage_dir = tempfile::tempdir().expect("create storage tempdir");
    let static_dir = storage_dir.path().join("web_static");
    fs::create_dir_all(&static_dir).expect("create static_dir");
    fs::write(
        static_dir.join("index.html"),
        b"<!doctype html><title>Vibe</title>",
    )
    .expect("write index.html");

    let port = find_free_loopback_port();
    let child = Command::new(bin)
        .arg("--port")
        .arg(port.to_string())
        .arg("--storage-dir")
        .arg(storage_dir.path())
        .arg("--static-dir")
        .arg(&static_dir)
        .env_remove("TONA_SERVER_AUTH_TOKEN")
        .env_remove("TONA_SERVER_ALLOW_CUSTOM_AGENT_ENDPOINT")
        .env_remove("TONA_SERVER_CORS_ORIGINS")
        .env("TONA_SESSION_STORAGE_DIR", storage_dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn tona-server");

    let guard = TestServerGuard {
        child,
        port,
        _storage_dir: storage_dir,
    };
    let started = Instant::now();
    let mut last_err = String::new();
    while started.elapsed() < SERVER_BOOT_TIMEOUT {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(mut stream) => {
                stream
                    .set_read_timeout(Some(Duration::from_millis(500)))
                    .expect("set probe timeout");
                let probe = format!(
                    "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
                );
                if matches!(stream.write_all(probe.as_bytes()), Ok(())) {
                    let mut buf = [0_u8; 64];
                    if matches!(stream.read(&mut buf), Ok(n) if n > 0) {
                        return guard;
                    }
                }
            }
            Err(err) => {
                last_err = err.to_string();
            }
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("tona-server failed to start on 127.0.0.1:{port}: {last_err}");
}

fn post_json_http(port: u16, path: &str, body_json: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect loopback HTTP socket");
    stream
        .set_read_timeout(Some(HTTP_IO_TIMEOUT))
        .expect("set read timeout");
    stream
        .set_write_timeout(Some(HTTP_IO_TIMEOUT))
        .expect("set write timeout");
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_json}",
        body_json.len()
    );
    stream.write_all(req.as_bytes()).expect("write HTTP POST");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read HTTP response");
    let (head, resp_body) = raw
        .split_once("\r\n\r\n")
        .expect("HTTP response header/body split");
    let status_line = head.lines().next().expect("HTTP status line");
    let code_str = status_line
        .split_whitespace()
        .nth(1)
        .expect("HTTP status code token");
    let status = code_str.parse::<u16>().expect("parse HTTP status u16");
    (status, String::from(resp_body))
}

fn get_http(addr: &str, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).expect("connect HTTP GET socket");
    stream
        .set_read_timeout(Some(HTTP_IO_TIMEOUT))
        .expect("set read timeout");
    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).expect("write HTTP GET");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read HTTP GET");
    let (head, body) = raw
        .split_once("\r\n\r\n")
        .expect("HTTP GET header/body split");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .expect("status token")
        .parse::<u16>()
        .expect("status u16");
    (status, String::from(body))
}

fn connect_ws_client(url: &str) -> WsClient {
    let (mut ws, _) = connect(url).expect("connect WebSocket client");
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(250)))
            .expect("set WS read timeout");
    }
    ws
}

fn send_ws_msg(ws: &mut WsClient, msg: &CollabClientMessage) {
    let payload = serde_json::to_string(msg).expect("serialize CollabClientMessage");
    ws.send(Message::Text(payload.into()))
        .expect("send WS text frame");
}

fn read_ws_until<F>(ws: &mut WsClient, predicate: F) -> CollabServerEvent
where
    F: Fn(&CollabServerEvent) -> bool,
{
    for _ in 0..120 {
        match ws.read() {
            Ok(Message::Text(txt)) => {
                let ev: CollabServerEvent =
                    serde_json::from_str(txt.as_ref()).expect("parse CollabServerEvent");
                if predicate(&ev) {
                    return ev;
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => panic!("unexpected WebSocket read error: {err}"),
        }
    }
    panic!("timed out waiting for matching CollabServerEvent");
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("tonalang sits two directories below workspace root")
        .to_path_buf()
}

fn extract_dart_default_starter_script(dart_src: &str) -> &str {
    const MARKER: &str = "static const String defaultStarterScript = '''\n";
    let start_idx = dart_src
        .find(MARKER)
        .expect("app_constants.dart must define defaultStarterScript")
        + MARKER.len();
    let tail = &dart_src[start_idx..];
    let end_idx = tail
        .find("''';")
        .expect("defaultStarterScript must close with ''';");
    &tail[..end_idx]
}

fn expect_render_err(
    res: Result<tonalang::ffi_offline_render::OfflineAudioRenderPayload, String>,
    msg: &str,
) -> String {
    match res {
        Err(err) => err,
        Ok(payload) => panic!(
            "{msg} (unexpectedly succeeded with {} wav bytes, dur={}s)",
            payload.wav_bytes.len(),
            payload.duration_seconds
        ),
    }
}

#[test]
fn m41_6_leaf_and_http_offline_render_duration_and_sr_dos_guards() {
    let short_src = r#"bpm: 120
kick = Drum(#kick)
#a 2bars {
    kick [x _ _ _]
}
song {
    #a
}
"#;
    let lens = extract_document_lens(short_src);
    let empty_samples: BTreeMap<String, tonalang::runtime::SampleBuffer> = BTreeMap::new();
    let defaults = OfflineRenderDefaults {
        sample_rate: 48_000.0,
        bpm: 120.0,
    };

    let try_short =
        |req| try_render_offline_audio_window(short_src, &lens, &empty_samples, defaults, req);

    // 1. Leaf guards inside `with_server_plugin_sandbox`:
    with_server_plugin_sandbox(|| {
        assert!(is_server_plugin_sandbox_active());
        assert!((MAX_SERVER_OFFLINE_RENDER_DURATION_SECS - 120.0).abs() < f64::EPSILON);
        assert_eq!(MAX_SERVER_OFFLINE_SAMPLE_RATE_HZ, 96_000);

        // Explicit 50,000s duration rejected with zero PCM buffer allocation.
        let explicit_err = expect_render_err(
            try_short(OfflineRenderRequest {
                duration_seconds: Some(50_000.0),
                ..OfflineRenderRequest::default()
            }),
            "50000s explicit duration must fail in server sandbox",
        );
        assert!(explicit_err.contains("exceeds maximum allowed server limit"));

        let fallback_payload = render_offline_audio_window(
            short_src,
            &lens,
            &empty_samples,
            defaults,
            OfflineRenderRequest {
                duration_seconds: Some(50_000.0),
                ..OfflineRenderRequest::default()
            },
        );
        assert!(fallback_payload.left.is_empty() && fallback_payload.right.is_empty());
        assert!((fallback_payload.duration_seconds - 0.0).abs() < f64::EPSILON);

        // Derived (end_beat - start_beat) = 1_000_000 beats (~500,000s @ 120 BPM) rejected.
        let beat_window_err = expect_render_err(
            try_short(OfflineRenderRequest {
                duration_seconds: None,
                start_beat: Some(0.0),
                end_beat: Some(1_000_000.0),
                ..OfflineRenderRequest::default()
            }),
            "derived 1,000,000-beat render window must fail in server sandbox",
        );
        assert!(beat_window_err.contains("exceeds maximum allowed server limit"));

        // Derived loop_length_beats (400 bars @ 60 BPM = 1,600s > 120s) rejected.
        let long_song_src = r#"bpm: 60
kick = Drum(#kick)
#long 400bars {
    kick [x _ _ _]
}
song {
    #long
}
"#;
        let long_lens = extract_document_lens(long_song_src);
        let loop_err = expect_render_err(
            try_render_offline_audio_window(
                long_song_src,
                &long_lens,
                &empty_samples,
                OfflineRenderDefaults {
                    sample_rate: 48_000.0,
                    bpm: 60.0,
                },
                OfflineRenderRequest::default(),
            ),
            "derived 1600s loop_length_beats must fail in server sandbox",
        );
        assert!(loop_err.contains("exceeds maximum allowed server limit"));

        // Excessive server sample rate (192 kHz / 1 MHz) rejected.
        for bad_sr in [192_000_u32, 1_000_000_u32] {
            let sr_err = expect_render_err(
                try_short(OfflineRenderRequest {
                    duration_seconds: Some(0.2),
                    sample_rate: Some(bad_sr),
                    ..OfflineRenderRequest::default()
                }),
                "excessive server sample_rate must fail",
            );
            assert!(sr_err.contains("exceeds maximum allowed server limit"));
        }

        // 200.0s slow-tempo composition (`bpm: 60`, `#long 50bars` = 200 beats = 200s > 120s)
        // MUST be rejected even when `defaults.bpm` is faster (`128.0` or `300.0`).
        let bypass_probe_src = r#"bpm: 60
kick = Drum(#kick)
#long 50bars {
    kick [x _ _ _]
}
song {
    #long
}
"#;
        let bypass_lens = extract_document_lens(bypass_probe_src);
        for fast_default_bpm in [128.0_f64, 300.0_f64] {
            let bypass_err = expect_render_err(
                try_render_offline_audio_window(
                    bypass_probe_src,
                    &bypass_lens,
                    &empty_samples,
                    OfflineRenderDefaults {
                        sample_rate: 48_000.0,
                        bpm: fast_default_bpm,
                    },
                    OfflineRenderRequest::default(),
                ),
                "200s @ 60 BPM script must fail even with faster defaults.bpm",
            );
            assert!(bypass_err.contains("exceeds maximum allowed server limit"));
        }

        // Valid slow-tempo `bpm: 80` 4-bar (`16` beats = `12.0s`) script with `defaults.bpm = 128.0`
        // MUST render the full `12.0s` (`576,000` frames @ `48 kHz`), NOT truncated at `7.5s`!
        let slow_valid_src = r#"bpm: 80
kick = Drum(#kick)
#groove 4bars {
    kick [x _ _ _]
}
song {
    #groove
}
"#;
        let slow_valid_lens = extract_document_lens(slow_valid_src);
        let slow_payload = try_render_offline_audio_window(
            slow_valid_src,
            &slow_valid_lens,
            &empty_samples,
            OfflineRenderDefaults {
                sample_rate: 48_000.0,
                bpm: 128.0,
            },
            OfflineRenderRequest {
                sample_rate: Some(48_000),
                ..OfflineRenderRequest::default()
            },
        )
        .expect("valid 12.0s slow-tempo render must succeed in server sandbox");
        assert!((slow_payload.duration_seconds - 12.0).abs() < 1e-3);
        assert_eq!(slow_payload.left.len(), 576_000);
        assert_eq!(slow_payload.right.len(), 576_000);

        // Valid 0.25s @ 48 kHz render succeeds cleanly inside sandbox.
        let ok_payload = try_short(OfflineRenderRequest {
            duration_seconds: Some(0.25),
            sample_rate: Some(48_000),
            ..OfflineRenderRequest::default()
        })
        .expect("valid 0.25s server render must succeed");
        assert_eq!(ok_payload.left.len(), 12_000);
    });

    // Outside server sandbox, desktop 192 kHz render remains permitted.
    assert!(!is_server_plugin_sandbox_active());
    let desktop_192k = try_short(OfflineRenderRequest {
        duration_seconds: Some(0.05),
        sample_rate: Some(192_000),
        ..OfflineRenderRequest::default()
    })
    .expect("desktop 192 kHz short render must remain allowed outside server sandbox");
    assert_eq!(desktop_192k.sample_rate, 192_000);

    // 2. End-to-end HTTP `POST /api/vibe/command` DoS cap across all export variants on `tona-server`:
    let srv = spawn_tona_server();
    let long_50bars_60bpm = r#"bpm: 60
kick = Drum(#kick)
#long 50bars {
    kick [x]
}
song {
    #long
}
"#;
    let blocked_payloads = [
        serde_json::json!({"cmd": "export_flac_audio", "duration_seconds": 50_000.0}),
        serde_json::json!({"cmd": "export_stems_zip", "duration_seconds": 50_000.0}),
        serde_json::json!({"cmd": "render_mastered_offline_audio", "duration_seconds": 50_000.0}),
        serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "export_flac_audio", "duration_seconds": 50_000.0}}),
        serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "export_stems_zip", "duration_seconds": 50_000.0}}),
        serde_json::json!({"cmd": "render_offline_audio", "start_beat": 0.0, "end_beat": 1_000_000.0}),
        serde_json::json!({"cmd": "export_flac_audio", "code": long_50bars_60bpm}),
        serde_json::json!({"cmd": "export_stems_zip", "code": long_50bars_60bpm}),
        serde_json::json!({"cmd": "export_flac_audio", "duration_seconds": 0.25, "sample_rate": 192_000}),
    ];
    for payload in blocked_payloads {
        let raw = payload.to_string();
        let (status, resp_body) = post_json_http(srv.port, "/api/vibe/command", &raw);
        assert_eq!(
            status, 400,
            "DoS export must return 400: {raw} -> {resp_body}"
        );
        assert!(
            resp_body.contains("exceeds maximum allowed server limit"),
            "{resp_body}"
        );
    }

    // Even after `SetBpm { bpm: 300.0 }`, `bpm: 60` + `#long 50bars` (`200s`) MUST return HTTP 400!
    let set_300 = serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "set_bpm", "bpm": 300.0}}).to_string();
    assert_eq!(
        post_json_http(srv.port, "/api/vibe/command", &set_300).0,
        200
    );
    for export_cmd in ["export_flac_audio", "export_stems_zip"] {
        let req = serde_json::json!({"cmd": export_cmd, "code": long_50bars_60bpm}).to_string();
        let (st, body) = post_json_http(srv.port, "/api/vibe/command", &req);
        assert_eq!(
            st, 400,
            "{export_cmd} after SetBpm(300) must return 400: {body}"
        );
        assert!(body.contains("exceeds maximum allowed server limit"));
    }

    // Loading `#long 400bars` (`1,600s` @ `60 BPM`) and posting `export_video` (`duration_seconds: None`
    // or `section_name: "long"`) MUST return HTTP 400!
    let load_400 = serde_json::json!({
        "cmd": "load_script",
        "code": r#"bpm: 60
kick = Drum(#kick)
#long 400bars {
    kick [x _ _ _]
}
song {
    #long
}
"#,
        "quantized": true
    })
    .to_string();
    assert_eq!(
        post_json_http(srv.port, "/api/vibe/command", &load_400).0,
        200
    );
    for video_payload in [
        serde_json::json!({"cmd": "export_video", "format": "gif"}),
        serde_json::json!({"cmd": "export_video", "section_name": "long"}),
    ] {
        let raw_vid = video_payload.to_string();
        let (vid_st, vid_body) = post_json_http(srv.port, "/api/vibe/command", &raw_vid);
        assert_eq!(
            vid_st, 400,
            "export_video 1600s must return 400: {raw_vid} -> {vid_body}"
        );
        assert!(vid_body.contains("exceeds maximum allowed server limit"));
    }

    // Replacing `#long 400bars` with `1bar` @ `120 BPM` (`2.0s`) must NOT stay stuck on stale `current_graph`!
    let load_short = serde_json::json!({
        "cmd": "load_script",
        "code": r#"bpm: 120
kick = Drum(#kick)
#short 1bar {
    kick [x _ _ _]
}
song {
    #short
}
"#,
        "quantized": true
    })
    .to_string();
    assert_eq!(
        post_json_http(srv.port, "/api/vibe/command", &load_short).0,
        200
    );
    let render_short =
        serde_json::json!({"cmd": "render_offline_audio", "sample_rate": 48_000}).to_string();
    let (rend_st, rend_body) = post_json_http(srv.port, "/api/vibe/command", &render_short);
    assert_eq!(
        rend_st, 200,
        "short render after long script must succeed: {rend_body}"
    );
    let rend_json: serde_json::Value = serde_json::from_str(&rend_body).expect("parse render json");
    assert_eq!(rend_json["status"], "offline_audio_rendered");
    assert!((rend_json["duration_seconds"].as_f64().expect("dur") - 2.0).abs() < 1e-3);

    // Positive control: bounded FLAC export succeeds on `tona-server`.
    let valid_flac = serde_json::json!({"cmd": "export_flac_audio", "duration_seconds": 0.25, "sample_rate": 48_000}).to_string();
    let (ok_status, ok_body) = post_json_http(srv.port, "/api/vibe/command", &valid_flac);
    assert_eq!(
        ok_status, 200,
        "bounded FLAC export must succeed: {ok_body}"
    );
    let parsed_ok: serde_json::Value = serde_json::from_str(&ok_body).expect("parse FLAC json");
    assert_eq!(parsed_ok["status"], "flac_audio_exported");
}

mod part2;
