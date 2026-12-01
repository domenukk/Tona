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

const HTTP_IO_TIMEOUT: Duration = Duration::from_secs(5);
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
    let short_src =
        "bpm: 120\nkick = Drum(#kick)\n#a 2bars {\n    kick [x _ _ _]\n}\nsong {\n    #a\n}\n";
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
        let long_song_src = "bpm: 60\nkick = Drum(#kick)\n#long 400bars {\n    kick [x _ _ _]\n}\nsong {\n    #long\n}\n";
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
        let bypass_probe_src = "bpm: 60\nkick = Drum(#kick)\n#long 50bars {\n    kick [x _ _ _]\n}\nsong {\n    #long\n}\n";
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
        let slow_valid_src = "bpm: 80\nkick = Drum(#kick)\n#groove 4bars {\n    kick [x _ _ _]\n}\nsong {\n    #groove\n}\n";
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
    let long_50bars_60bpm =
        "bpm: 60\nkick = Drum(#kick)\n#long 50bars {\n    kick [x]\n}\nsong {\n    #long\n}\n";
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
        "code": "bpm: 60\nkick = Drum(#kick)\n#long 400bars {\n    kick [x _ _ _]\n}\nsong {\n    #long\n}\n",
        "quantized": true
    }).to_string();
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
        "code": "bpm: 120\nkick = Drum(#kick)\n#short 1bar {\n    kick [x _ _ _]\n}\nsong {\n    #short\n}\n",
        "quantized": true
    }).to_string();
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

#[test]
fn m41_6_ws_spawn_blocking_non_starvation_and_ghost_peer_eviction() {
    let dir = tempfile::tempdir().expect("tempdir");
    let storage = SessionStorageBackend::new(dir.path(), None).expect("storage");
    let manager = CollabSessionManager::new(storage).with_ws_worker_concurrency(8);
    let server =
        CollabServerHandle::spawn("127.0.0.1:0", manager.clone()).expect("spawn WS server");
    let http_addr = format!("127.0.0.1:{}", server.local_addr().port());

    // Part A: 8 concurrent WS clients (exceeding the 4 Tokio reactor threads) submit edits + pings
    // simultaneously while an HTTP GET probe verifies non-starvation on the reactor.
    let mut workers = Vec::with_capacity(8);
    for idx in 0..8_usize {
        let sess_url = server.ws_session_url(&format!("conc_ws_{idx}"));
        workers.push(thread::spawn(move || {
            let mut ws = connect_ws_client(&sess_url);
            let _init = read_ws_until(&mut ws, |ev| {
                matches!(ev, CollabServerEvent::SessionState { .. })
            });
            let peer_id = format!("peer_{idx}");
            let code = format!(
                "bpm: {}\nlead = Saw(cutoff: 1.4khz)\n#a 1bar {{\n    lead [C4 E4 G4 B4]\n}}\nsong {{\n    #a\n}}\n",
                120 + idx
            );
            send_ws_msg(
                &mut ws,
                &CollabClientMessage::SurgicalEdit {
                    op: SurgicalSpanEditOp {
                        peer_id,
                        base_revision: 0,
                        start_byte: 0,
                        end_byte: DEFAULT_INITIAL_SCRIPT.len(),
                        replacement_text: code,
                        description: format!("concurrent ws edit {idx}"),
                    },
                },
            );
            let _applied = read_ws_until(&mut ws, |ev| {
                matches!(ev, CollabServerEvent::EditApplied { .. })
            });
            send_ws_msg(
                &mut ws,
                &CollabClientMessage::ClockPing {
                    t0_client_ms: 1_000 + idx as i64,
                },
            );
            let _pong = read_ws_until(&mut ws, |ev| {
                matches!(ev, CollabServerEvent::ClockPong { .. })
            });
        }));
    }

    let probe_started = Instant::now();
    let (http_status, _) = get_http(&http_addr, "/api/sessions");
    assert_eq!(http_status, 200);
    assert!(
        probe_started.elapsed() < Duration::from_secs(3),
        "HTTP reactor must stay responsive during 8 concurrent WS blocking edits"
    );
    for handle in workers {
        handle
            .join()
            .expect("concurrent WS client thread must succeed");
    }
    assert_eq!(
        manager.ws_worker_semaphore().available_permits(),
        8,
        "all 8 WS blocking worker permits must be released after frame completion"
    );

    // Part B: Multi-tab reference counting + disconnect ghost-peer eviction + PeerPresenceUpdated.
    let room_hash = "m416_ghost_room";
    let room_url = server.ws_session_url(room_hash);
    let mut ws_alice_tab1 = connect_ws_client(&room_url);
    let mut ws_alice_tab2 = connect_ws_client(&room_url);
    let mut ws_bob = connect_ws_client(&room_url);

    for ws in [&mut ws_alice_tab1, &mut ws_alice_tab2, &mut ws_bob] {
        let _init = read_ws_until(ws, |ev| {
            matches!(ev, CollabServerEvent::SessionState { .. })
        });
    }

    for ws in [&mut ws_alice_tab1, &mut ws_alice_tab2] {
        send_ws_msg(
            ws,
            &CollabClientMessage::Join {
                peer_id: String::from("alice"),
                display_name: String::from("Alice"),
                color_hex: String::from("#FF4D8D"),
                title: None,
            },
        );
        let _joined = read_ws_until(ws, |ev| {
            matches!(ev, CollabServerEvent::SessionState { .. })
        });
    }
    send_ws_msg(
        &mut ws_alice_tab1,
        &CollabClientMessage::PresenceFrame {
            frame: PeerPresenceFrame::new("alice", "Alice", "#FF4D8D", "A").with_cursor(3, 5),
        },
    );

    send_ws_msg(
        &mut ws_bob,
        &CollabClientMessage::Join {
            peer_id: String::from("bob"),
            display_name: String::from("Bob"),
            color_hex: String::from("#38BDF8"),
            title: None,
        },
    );
    let _bob_joined = read_ws_until(&mut ws_bob, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    send_ws_msg(
        &mut ws_bob,
        &CollabClientMessage::PresenceFrame {
            frame: PeerPresenceFrame::new("bob", "Bob", "#38BDF8", "B").with_cursor(4, 2),
        },
    );

    let view_both = manager
        .get_session(room_hash)
        .expect("get_session")
        .expect("room exists");
    assert_eq!(view_both.peers.len(), 2);

    // Closing Alice's Tab 1 must NOT evict Alice while Tab 2 is still connected!
    {
        let mut closing_tab1 = ws_alice_tab1;
        closing_tab1.close(None).expect("close alice tab 1");
    }
    thread::sleep(Duration::from_millis(80));

    let view_after_tab1 = manager
        .get_session(room_hash)
        .expect("get_session")
        .expect("room exists");
    assert!(
        view_after_tab1.peers.iter().any(|p| p.peer_id == "alice"),
        "Alice must remain present while her second WS tab is still connected"
    );

    // Closing Alice's Tab 2 (last connection for "alice") MUST evict Alice and broadcast
    // PeerPresenceUpdated containing only ["bob"] to Bob!
    {
        let mut closing_tab2 = ws_alice_tab2;
        closing_tab2.close(None).expect("close alice tab 2");
    }

    let updated_ev = read_ws_until(&mut ws_bob, |ev| {
        matches!(
            ev,
            CollabServerEvent::PeerPresenceUpdated { peers }
                if peers.len() == 1 && peers[0].peer_id == "bob"
        )
    });
    assert!(matches!(
        updated_ev,
        CollabServerEvent::PeerPresenceUpdated { .. }
    ));

    let (alice_in_peers, alice_in_presence) = manager
        .with_session(room_hash, |s| {
            (
                s.peers.iter().any(|p| p.peer_id == "alice"),
                s.presence_channel.peer_frame("alice").is_some(),
            )
        })
        .expect("inspect session after alice disconnect");
    assert!(
        !alice_in_peers,
        "disconnected peer must be evicted from session.peers"
    );
    assert!(
        !alice_in_presence,
        "disconnected peer must be evicted from session.presence_channel"
    );

    // Closing Bob leaves zero ghost peers in the room.
    {
        let mut closing_bob = ws_bob;
        closing_bob.close(None).expect("close bob");
    }
    for _ in 0..40 {
        let count = manager
            .with_session(room_hash, |s| {
                s.peers.len() + s.presence_channel.latest_frames().len()
            })
            .expect("inspect empty room");
        if count == 0 {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }
    let (final_peers, final_frames) = manager
        .with_session(room_hash, |s| {
            (s.peers.len(), s.presence_channel.latest_frames().len())
        })
        .expect("final peer check");
    assert_eq!(
        final_peers, 0,
        "zero ghost peers must remain after all WS tabs disconnect"
    );
    assert_eq!(
        final_frames, 0,
        "zero ephemeral presence frames must remain"
    );
}

#[test]
fn m41_6_bounded_revision_dag_lru_pruning_and_session_actor_multifile_recomposition() {
    // Part A: Bounded `revision_dag.nodes` (<= MAX_REVISION_HISTORY = 128) + clean parent pruning.
    let dag_dir = tempfile::tempdir().expect("dag tempdir");
    let dag_storage = SessionStorageBackend::new(dag_dir.path(), None).expect("dag storage");
    let dag_mgr = CollabSessionManager::new(dag_storage.clone());
    let init_src =
        "bpm: 120\nkick = Drum(#kick)\n#a 1bar {\n    kick [x _ _ _]\n}\nsong {\n    #a\n}\n";
    let _created = dag_mgr
        .create_or_get_session(Some("dag_cap_sess"), Some("DAG Cap"), Some(init_src))
        .expect("create dag_cap_sess");

    let mut cur_len = init_src.len();
    let total_surgical = (MAX_REVISION_HISTORY + 32) as u64;
    for i in 1..=total_surgical {
        let next_src = format!(
            "bpm: {}\nkick = Drum(#kick)\n#a 1bar {{\n    kick [x _ _ _]\n}}\nsong {{\n    #a\n}}\n",
            100 + (i % 60)
        );
        let next_len = next_src.len();
        let _ev = dag_mgr
            .apply_surgical_edit(
                "dag_cap_sess",
                SurgicalSpanEditOp {
                    peer_id: String::from("producer"),
                    base_revision: if i == 1 { 0 } else { i - 1 },
                    start_byte: 0,
                    end_byte: cur_len,
                    replacement_text: next_src,
                    description: format!("rev {i}"),
                },
            )
            .expect("apply surgical edit");
        cur_len = next_len;
    }

    let (hist_len, dag_len, has_head, dangling_parents) = dag_mgr
        .with_session("dag_cap_sess", |s| {
            let bad_parents = s
                .revision_dag
                .nodes
                .values()
                .filter(|n| {
                    n.parent_rev_id
                        .is_some_and(|pid| !s.revision_dag.nodes.contains_key(&pid))
                })
                .count();
            (
                s.history.len(),
                s.revision_dag.nodes.len(),
                s.revision_dag
                    .nodes
                    .contains_key(&s.revision_dag.head_rev_id),
                bad_parents,
            )
        })
        .expect("inspect dag_cap_sess");
    assert_eq!(hist_len, MAX_REVISION_HISTORY);
    assert!(
        dag_len <= MAX_REVISION_HISTORY,
        "revision_dag.nodes ({dag_len}) must be bounded to MAX_REVISION_HISTORY ({MAX_REVISION_HISTORY})"
    );
    assert!(has_head, "head_rev_id must remain present in bounded DAG");
    assert_eq!(
        dangling_parents, 0,
        "pruned DAG nodes must have zero dangling parent_rev_id refs"
    );

    // Also verify `apply_multi_file_edit` bounds `revision_dag.nodes` and persisted snapshot size.
    for i in 0..140_u64 {
        let cur_head = dag_mgr
            .with_session("dag_cap_sess", |s| {
                (s.revision_dag.head_rev_id, s.files["main.tona"].len())
            })
            .expect("head");
        let repl = format!("bpm: {}\n", 110 + (i % 40));
        let _res = dag_mgr
            .apply_multi_file_edit(
                "dag_cap_sess",
                MultiFileSurgicalEdit {
                    peer_id: String::from("producer"),
                    base_revision: cur_head.0,
                    relative_file_path: String::from("main.tona"),
                    start_byte: 0,
                    end_byte: cur_head.1,
                    replacement_text: repl,
                    timestamp_us: 1_000 + i,
                },
            )
            .expect("apply_multi_file_edit");
    }
    let persisted = dag_storage
        .load_session("dag_cap_sess")
        .expect("load_session")
        .expect("persisted record");
    let persisted_dag = persisted.revision_dag.expect("persisted revision_dag");
    assert!(
        persisted_dag.nodes.len() <= MAX_REVISION_HISTORY,
        "persisted revision_dag.nodes ({}) must stay <= {MAX_REVISION_HISTORY}",
        persisted_dag.nodes.len()
    );

    // Part B: `CollabLruState.last_used_seq` evicts pruned session keys.
    let lru_dir = tempfile::tempdir().expect("lru tempdir");
    let lru_storage = SessionStorageBackend::new(lru_dir.path(), None).expect("lru storage");
    let lru_mgr = CollabSessionManager::with_max_resident_sessions(lru_storage, 4);
    for idx in 0..24_usize {
        let sid = format!("transient_sess_{idx:02}");
        let _view = lru_mgr
            .create_or_get_session(Some(&sid), None, Some("bpm: 124\n"))
            .expect("create transient session");
        let _actor = lru_mgr.session_actor(&sid).expect("lookup transient actor");
    }
    assert!(lru_mgr.resident_session_count() <= 4);
    assert!(lru_mgr.resident_actor_count() <= 4);
    assert!(
        lru_mgr.tracked_lru_key_count() <= 4,
        "CollabLruState.last_used_seq ({}) must prune evicted keys to cap 4",
        lru_mgr.tracked_lru_key_count()
    );

    // Part C: `SessionActor::submit_op` multi-file `tracks/<lane>.tona` recomposition + bounded oplog
    // + diskless `to_snapshot_record`.
    let mf_dir = tempfile::tempdir().expect("mf tempdir");
    let mf_storage = SessionStorageBackend::new(mf_dir.path(), None).expect("mf storage");
    let mf_mgr = CollabSessionManager::new(mf_storage);
    let mut mf_files = BTreeMap::new();
    mf_files.insert(
        String::from("main.tona"),
        String::from(
            "bpm: 126\nroot: C3\nscale: #minor\n\nuse \"tracks/kick.tona\"\nuse \"tracks/bass.tona\"\n\n#main 2bars { }\n\nsong {\n    #main\n}\n",
        ),
    );
    mf_files.insert(
        String::from("tracks/kick.tona"),
        String::from("kick = Drum(#kick, punch: 0.7)\n\n#main {\n    kick [x _ _ _  x _ _ _]\n}\n"),
    );
    mf_files.insert(
        String::from("tracks/bass.tona"),
        String::from(
            "bass = PolySynth(waveform: #saw, cutoff: 320hz, gain: 0.5)\n\n#main {\n    bass [C2 _ Eb2 G2]\n}\n",
        ),
    );
    let _tree = mf_mgr
        .seed_multi_file_workspace("mf_actor_sess", mf_files.clone())
        .expect("seed multi-file workspace");

    let _chat = mf_mgr
        .post_chat_message(
            "mf_actor_sess",
            ChatMessage {
                id: String::from("chat_1"),
                session_hash: String::from("mf_actor_sess"),
                author_peer_id: String::from("alice"),
                author_name: String::from("Alice"),
                author_color: String::from("#38BDF8"),
                text: String::from("Opening bass filter"),
                timestamp_ms: 500,
                referenced_line: None,
                referenced_track_id: Some(String::from("bass")),
            },
        )
        .expect("post chat");
    let _pin = mf_mgr
        .upsert_comment_pin(
            "mf_actor_sess",
            CommentThread::new_timeline_pin(TimelinePinRequest {
                id: "pin_1",
                session_hash: "mf_actor_sess",
                author_peer_id: "alice",
                author_name: "Alice",
                author_color: "#38BDF8",
                start_beat: 0.0,
                end_beat: 4.0,
                track_id: Some(String::from("bass")),
                initial_message_markdown: "Check bass cutoff",
                timestamp_ms: 600,
            }),
        )
        .expect("upsert pin");

    let set_param_op = |op_id: &str, base_rev: u64, track: &str, param: &str, val: &str| {
        OpLogRecord::new(
            String::from(op_id),
            "@alice",
            base_rev,
            CollabIntentOp::SetDeviceParam {
                track_id: String::from(track),
                device_name: None,
                param_name: String::from(param),
                value_expr: String::from(val),
            },
        )
    };
    let mut replica = CollabClientReplica::with_files("replica_b", 1, mf_files);
    let actor_arc = mf_mgr.session_actor("mf_actor_sess").expect("actor");
    let (seeded_src, seeded_sha) = mf_mgr
        .with_session("mf_actor_sess", |s| {
            (s.source.clone(), s.sha256_hex.clone())
        })
        .expect("inspect seeded multi-file session");
    assert_eq!(seeded_src, replica.source);
    assert_eq!(seeded_sha, replica.full_source_hash);
    assert_eq!(seeded_src, actor_arc.lock().expect("lock").source());

    let env = mf_mgr
        .submit_session_op(
            "mf_actor_sess",
            set_param_op("op_bass_cutoff_640", 1, "bass", "cutoff", "640hz"),
        )
        .expect("submit bass op");
    assert!(matches!(env, SessionOpEnvelope::OpCommitted(_)));
    replica
        .apply_envelope(&env)
        .expect("replica must converge on recomposed multi-file hash");
    {
        let actor_guard = actor_arc.lock().expect("lock actor");
        assert!(
            actor_guard.source().contains("bpm: 126")
                && actor_guard.source().contains("kick = Drum(#kick")
                && actor_guard.source().contains("cutoff: 640hz"),
            "actor.source() must recompose main.tona + tracks/kick.tona + updated tracks/bass.tona:\n{}",
            actor_guard.source()
        );
        assert_eq!(
            actor_guard.full_source_hash(),
            compute_sha256_hex(actor_guard.source()),
        );
        assert_eq!(replica.full_source_hash, actor_guard.full_source_hash());
    }

    let (sess_src, sess_has_bass_640) = mf_mgr
        .with_session("mf_actor_sess", |s| {
            let has_param = s.lens.in_code_values.iter().any(|p| {
                p.owner_id == "bass"
                    && p.param_name == "cutoff"
                    && p.numeric_value.is_some_and(|v| (v - 640.0).abs() < 1e-3)
            });
            (s.source.clone(), has_param)
        })
        .expect("inspect session after bass op");
    assert!(sess_src.contains("cutoff: 640hz") && sess_src.contains("kick = Drum(#kick"));
    assert!(sess_has_bass_640);

    // Verify `CollabClientReplica::apply_server_event` on `EditApplied` for `tracks/bass.tona`
    // recomposes `replica.source`, AND `RestoreRevision` syncs resident `SessionActor` directly!
    let bass_880_src = String::from(
        "bass = PolySynth(waveform: #saw, cutoff: 880hz, gain: 0.5)\n\n#main {\n    bass [C2 _ Eb2 G2]\n}\n",
    );
    replica
        .apply_server_event(&CollabServerEvent::EditApplied {
            relative_path: String::from("tracks/bass.tona"),
            revision: 3,
            sha256_hex: compute_sha256_hex(&bass_880_src),
            author_peer_id: String::from("alice"),
            description: String::from("edit_applied_bass_880"),
            rebased_start_byte: 0,
            rebased_end_byte: 0,
            replacement_text: bass_880_src.clone(),
            source: bass_880_src.clone(),
            lens: Box::new(extract_document_lens(&bass_880_src)),
            jj_change_id: String::new(),
            jj_commit_id: String::new(),
            jj_unified_diff: String::new(),
        })
        .expect("apply_server_event EditApplied on tracks/bass.tona");
    assert!(
        replica.source.contains("bpm: 126")
            && replica.source.contains("kick = Drum(#kick")
            && replica.source.contains("cutoff: 880hz"),
    );
    assert_eq!(
        replica.full_source_hash,
        compute_sha256_hex(&replica.source)
    );

    let _env_880 = mf_mgr
        .submit_session_op(
            "mf_actor_sess",
            set_param_op("op_bass_cutoff_880", 2, "bass", "cutoff", "880hz"),
        )
        .expect("submit 880hz op");
    let restore_ev = mf_mgr
        .handle_client_message(
            "mf_actor_sess",
            CollabClientMessage::RestoreRevision {
                peer_id: String::from("alice"),
                target_revision: 2,
            },
        )
        .expect("RestoreRevision to multi-file rev 2");
    replica
        .apply_server_event(&restore_ev)
        .expect("replica apply RestoreRevision SessionState");
    let CollabServerEvent::SessionState { session: rest_view } = restore_ev else {
        panic!("expected SessionState after RestoreRevision, got {restore_ev:?}");
    };
    assert_eq!(rest_view.revision, 4);
    assert!(
        rest_view.source.contains("bpm: 126")
            && rest_view.source.contains("kick = Drum(#kick")
            && rest_view.source.contains("cutoff: 640hz"),
    );
    assert_eq!(rest_view.sha256_hex, compute_sha256_hex(&rest_view.source));
    assert!(
        mf_mgr
            .with_session("mf_actor_sess", |s| s.revision_dag.nodes.contains_key(&4))
            .expect("inspect DAG rev 4")
    );
    let (actor_rev_after_restore, actor_src_after_restore) = {
        let actor_after_restore = actor_arc.lock().expect("lock actor after restore");
        (
            actor_after_restore.server_rev(),
            actor_after_restore.source().to_string(),
        )
    };
    assert_eq!(actor_rev_after_restore, rest_view.revision);
    assert!(actor_src_after_restore.contains("cutoff: 640hz"));

    // Subsequent op on another file (`tracks/kick.tona`) without any manual sync workaround must
    // advance cleanly to `rest_view.revision + 1`, preserve `cutoff: 640hz`, and converge `replica`!
    let kick_env = mf_mgr
        .submit_session_op(
            "mf_actor_sess",
            set_param_op(
                "op_kick_punch_82",
                rest_view.revision,
                "kick",
                "punch",
                "0.82",
            ),
        )
        .expect("submit post-restore kick op");
    assert!(
        matches!(&kick_env, SessionOpEnvelope::OpCommitted(c) if c.rev == rest_view.revision + 1)
    );
    replica
        .apply_envelope(&kick_env)
        .expect("replica must converge on post-restore op without dropping event");
    assert_eq!(replica.rev, rest_view.revision + 1);
    assert!(replica.source.contains("cutoff: 640hz") && replica.source.contains("punch: 0.82"));

    // Bound `actor.oplog` to MAX_OPLOG_ENTRIES across >MAX_OPLOG_ENTRIES ops and verify diskless `to_snapshot_record`.
    let total_ops = (MAX_OPLOG_ENTRIES + 24) as u64;
    for step in 0..total_ops {
        let hz = format!("{}hz", 400 + (step % 50) * 10);
        let rev_now = actor_arc.lock().expect("lock").server_rev();
        let step_env = mf_mgr
            .submit_session_op(
                "mf_actor_sess",
                set_param_op(&format!("op_sweep_{step}"), rev_now, "bass", "cutoff", &hz),
            )
            .expect("submit sweep op");
        assert!(matches!(step_env, SessionOpEnvelope::OpCommitted(_)));
    }

    // Remove the on-disk `.json` + `.wal` files BEFORE calling `to_snapshot_record()` to prove
    // `to_snapshot_record()` serializes strictly from authoritative in-memory state!
    let sessions_subdir = mf_dir.path().join("sessions");
    if sessions_subdir.exists() {
        fs::remove_dir_all(&sessions_subdir).expect("remove sessions subdir");
    }
    let (oplog_len, snap) = {
        let actor_final = actor_arc.lock().expect("lock final actor");
        (actor_final.oplog().len(), actor_final.to_snapshot_record())
    };
    assert_eq!(oplog_len, MAX_OPLOG_ENTRIES);
    assert_eq!(snap.comment_threads.len(), 1);
    assert_eq!(snap.chat_messages.len(), 1);
    let snap_dag = snap.revision_dag.expect("in-memory snapshot revision_dag");
    assert!(snap_dag.nodes.len() <= MAX_REVISION_HISTORY && snap_dag.nodes.len() >= 2);
}

#[test]
fn m41_6_starter_script_parity_macros_zero_listen_warnings_and_studio_grade() {
    let dart_path = repo_root().join("tona/lib/src/core/constants/app_constants.dart");
    let dart_src = fs::read_to_string(&dart_path).expect("read app_constants.dart");
    let dart_starter = extract_dart_default_starter_script(&dart_src);
    assert_eq!(
        dart_starter, DEFAULT_INITIAL_SCRIPT,
        "AppConstants.defaultStarterScript must match DEFAULT_INITIAL_SCRIPT byte-for-byte"
    );
    assert_eq!(
        format_script(DEFAULT_INITIAL_SCRIPT),
        DEFAULT_INITIAL_SCRIPT,
        "DEFAULT_INITIAL_SCRIPT must be tona-fmt idempotent"
    );
    assert!(DEFAULT_INITIAL_SCRIPT.contains("clap [x(3, 8)]"));
    assert!(DEFAULT_INITIAL_SCRIPT.contains(".compress(sidechain: kick"));

    let macros = extract_user_macros_ast(DEFAULT_INITIAL_SCRIPT);
    let macro_names: Vec<&str> = macros.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(
        macro_names,
        vec!["filter", "space", "drive", "pump"],
        "DEFAULT_INITIAL_SCRIPT must declare the 4 live performance macros"
    );

    let compiled = compile(DEFAULT_INITIAL_SCRIPT);
    assert!(
        compiled.diagnostics.is_empty(),
        "DEFAULT_INITIAL_SCRIPT must compile with 0 diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled starter graph");
    assert!((graph.loop_length_beats - 32.0).abs() < 1e-6);

    let gen_tracks: Vec<String> = classify_generator_tracks(&graph)
        .into_iter()
        .map(|t| t.track_id)
        .collect();
    assert_eq!(
        gen_tracks,
        vec![
            String::from("clap"),
            String::from("hat"),
            String::from("kick"),
            String::from("lead"),
            String::from("snare"),
            String::from("sub"),
        ]
    );

    let sr = 48_000.0_f32;
    let analyzer = AudioAnalyzer::new(sr);
    let lint_findings = analyzer.lint_graph(&graph);
    assert!(
        lint_findings.is_empty(),
        "DEFAULT_INITIAL_SCRIPT must emit 0 W008-W015 mix lint findings: {lint_findings:?}"
    );
    let limiter_load_db = AudioAnalyzer::measure_limiter_load_db(&graph, 32.0, sr);
    assert!(
        limiter_load_db < 3.0,
        "DEFAULT_INITIAL_SCRIPT limiter load ({limiter_load_db:.2} dB) must stay < 3.0 dB"
    );

    let mut runtime = AudioRuntime::new(sr);
    runtime.load_graph(graph.clone(), false);
    let (left, right) = runtime.render_offline(15.0);
    let report = analyzer.analyze(&left, &right, graph.bpm);
    assert_eq!(
        report.verdict(),
        "PASSED (Studio Grade)",
        "DEFAULT_INITIAL_SCRIPT full 15.0s render must achieve PASSED (Studio Grade): {:?}",
        report.diagnostics
    );
    assert!(report.stereo_width >= 0.25);

    let listen_dir = tempfile::tempdir().expect("listen tempdir");
    let listen_outcome = run_listening_session(&ListenRequest {
        graph: &graph,
        title: "DEFAULT_INITIAL_SCRIPT",
        sample_rate: sr,
        window: None,
        out_dir: listen_dir.path(),
    })
    .expect("run_listening_session on DEFAULT_INITIAL_SCRIPT");
    assert!(
        listen_outcome.report.findings.is_empty(),
        "DEFAULT_INITIAL_SCRIPT must produce 0 listening findings (warnings/notices), got: {:?}",
        listen_outcome.report.findings
    );
}
