//! `ML.82` regression suite for `tona-server` cyber-hardening, session isolation, SSRF defense,
//! bounded registries, HTTP/WebSocket protocol limits, and RFC 9110 content negotiation.

#![cfg(feature = "server")]

use std::{
    fmt::Write as _,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use flate2::{Compression, GzBuilder};
use tonalang::{
    agent_tools::{
        cancel_coproducer_session, clear_coproducer_session_history,
        contains_coproducer_live_session, resolve_configured_llm_endpoint,
        sanitize_http_client_agent_endpoint, touch_coproducer_session_bounded,
    },
    asset_resolver::resolve_relative_sample_path,
    collab::{CollabServer, SessionStorageBackend},
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_studio_state::StudioDomainEvent,
    runtime::{StaticAssetCache, has_known_asset_extension, resolve_sample_file_path},
    server_hardening::{SessionInstanceRegistry, route_requires_api_auth},
};

struct ServerGuard {
    child: Child,
    port: u16,
    storage_dir: PathBuf,
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        if let Err(err) = self.child.kill() {
            eprintln!("Warning: failed to kill tona-server in Drop: {err}");
        }
        if let Err(err) = self.child.wait() {
            eprintln!("Warning: failed to wait on tona-server in Drop: {err}");
        }
        if self.storage_dir.exists()
            && let Err(err) = std::fs::remove_dir_all(&self.storage_dir)
        {
            eprintln!("Warning: failed to clean test storage_dir in Drop: {err}");
        }
    }
}

fn ephemeral_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .expect("read ephemeral local_addr")
        .port()
}

fn start_server_configured(
    extra_args: &[&str],
    extra_envs: &[(&str, &str)],
    static_dir: Option<&Path>,
) -> ServerGuard {
    for _ in 0..10 {
        let port = ephemeral_port();
        let storage_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("ml82_e2e_{}_{port}", std::process::id()));
        std::fs::create_dir_all(&storage_dir).expect("create isolated ml82 storage_dir");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tona-server"));
        cmd.env("TONA_STORAGE_DIR", &storage_dir)
            .env_remove("TONA_SERVER_AUTH_TOKEN")
            .env_remove("TONA_SERVER_ALLOW_CUSTOM_AGENT_ENDPOINT")
            .args(["--port", &port.to_string(), "--host", "127.0.0.1"]);
        if let Some(sdir) = static_dir {
            cmd.arg("--static-dir").arg(sdir);
        }
        cmd.args(extra_args);
        for &(k, v) in extra_envs {
            cmd.env(k, v);
        }
        let child = cmd.spawn().expect("spawn tona-server child");
        let mut guard = ServerGuard {
            child,
            port,
            storage_dir,
        };
        let started = Instant::now();
        let mut ready = false;
        while started.elapsed() < Duration::from_secs(4) {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut stream) => {
                    let probe =
                        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
                    if stream.write_all(probe.as_bytes()).is_ok() {
                        let mut buf = [0u8; 128];
                        if stream.read(&mut buf).is_ok() {
                            ready = true;
                            break;
                        }
                    }
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::ConnectionRefused
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::AddrNotAvailable
                            | std::io::ErrorKind::ConnectionReset
                    ) => {}
                Err(err) => panic!("unexpected connect error waiting for tona-server: {err}"),
            }
            match guard.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {}
                Err(err) => panic!("try_wait failed: {err}"),
            }
            thread::sleep(Duration::from_millis(40));
        }
        if ready {
            return guard;
        }
    }
    panic!("tona-server failed to start after retries");
}

fn http_request_raw(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to tona-server");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("set test client read timeout");
    let body_bytes = body.unwrap_or(b"");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    for (k, v) in headers {
        write!(req, "{k}: {v}\r\n").expect("append HTTP header");
    }
    req.push_str("\r\n");
    stream
        .write_all(req.as_bytes())
        .expect("write HTTP request headers");
    if !body_bytes.is_empty() {
        stream.write_all(body_bytes).expect("write HTTP body");
    }
    let mut response_bytes = Vec::new();
    stream
        .read_to_end(&mut response_bytes)
        .expect("read HTTP response");
    let sep = b"\r\n\r\n";
    let split_idx = response_bytes
        .windows(sep.len())
        .position(|w| w == sep)
        .expect("locate HTTP header separator");
    let header_part = String::from_utf8_lossy(&response_bytes[..split_idx]).into_owned();
    let body_part = response_bytes[split_idx + sep.len()..].to_vec();
    let status_code: u16 = header_part
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .nth(1)
        .expect("HTTP status code token")
        .parse()
        .expect("parse HTTP status code");
    (status_code, header_part, body_part)
}

fn ws_upgrade_status(port: u16, path_and_query: &str, extra_headers: &[(&str, &str)]) -> u16 {
    const RFC6455_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect WS");
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .expect("set WS timeout");
    let mut req = format!(
        "GET {path_and_query} HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {RFC6455_KEY}\r\n\
         Sec-WebSocket-Version: 13\r\n"
    );
    for (k, v) in extra_headers {
        write!(req, "{k}: {v}\r\n").expect("append WS header");
    }
    req.push_str("\r\n");
    stream
        .write_all(req.as_bytes())
        .expect("write WS handshake");
    let mut buf = Vec::new();
    let mut chunk = [0u8; 512];
    let sep = b"\r\n\r\n";
    let end = loop {
        if let Some(pos) = buf.windows(sep.len()).position(|w| w == sep) {
            break pos;
        }
        let n = stream.read(&mut chunk).expect("read WS handshake response");
        assert!(n > 0, "unexpected EOF reading WS handshake");
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..end]);
    head.lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .nth(1)
        .expect("WS status token")
        .parse()
        .expect("parse WS status")
}

#[test]
fn p0_sec_01_blocks_cwd_and_session_file_leakage_and_isolates_session_sample_dirs() {
    // 1. Direct sampler path resolution must reject non-audio CWD files and traversal.
    assert!(
        resolve_sample_file_path("Cargo.toml").is_none(),
        "resolve_sample_file_path must never resolve Cargo.toml from CWD"
    );
    assert!(
        resolve_sample_file_path("../Cargo.toml").is_none(),
        "resolve_sample_file_path must reject parent traversal"
    );

    // 2. Explicit --static-dir must ONLY serve verified files inside that static_dir, never CWD or fallback web dirs.
    let static_tmp = tempfile::tempdir().expect("static tempdir");
    std::fs::write(static_tmp.path().join("app.js"), "console.info('ok');\n")
        .expect("write app.js");
    let srv = start_server_configured(&[], &[], Some(static_tmp.path()));

    let (st_ok, _, body_ok) = http_request_raw(srv.port, "GET", "/app.js", None, &[]);
    assert_eq!(st_ok, 200);
    assert_eq!(body_ok, b"console.info('ok');\n");

    for forbidden_probe in [
        "/Cargo.toml",
        "/.git/config",
        "/studio_state.json",
        "/main.tona",
    ] {
        let (st, _, body) = http_request_raw(srv.port, "GET", forbidden_probe, None, &[]);
        assert!(
            matches!(st, 403 | 404),
            "Probe {forbidden_probe} must be rejected with 403/404, got {st}: {}",
            String::from_utf8_lossy(&body)
        );
    }

    // 3. Session A recording a private take must NOT push its storage_dir into a process-global list
    //    readable by resolve_sample_file_path() outside Session A.
    let sess_a_dir = tempfile::tempdir().expect("sess_a tempdir");
    let studio_a = TonaNativeStudioInstance::new(48_000.0, sess_a_dir.path().to_path_buf())
        .expect("init studio A");
    let script_a = "bpm: 120\nvox = Audio(in: 1, warp: #beats)\n#v 1bar { vox [C3] }\nsong { vox 1 #v }\nvox -> out\n";
    let load_a = studio_a.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(script_a),
        quantized: false,
    });
    assert!(!matches!(load_a, StudioBridgeResponse::Error { .. }));
    let arm_a = studio_a.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::SetTrackArm {
            track_id: String::from("vox"),
            armed: true,
        },
    });
    assert!(!matches!(arm_a, StudioBridgeResponse::Error { .. }));
    let start_a = studio_a.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::StartTakeRecording { timestamp_ms: 100 },
    });
    assert!(!matches!(start_a, StudioBridgeResponse::Error { .. }));
    let stop_a = studio_a.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::StopTakeRecording { timestamp_ms: 900 },
    });
    assert!(!matches!(stop_a, StudioBridgeResponse::Error { .. }));
    assert!(sess_a_dir.path().join("audio/rec/vox_take1.wav").is_file());

    assert!(
        resolve_sample_file_path("audio/rec/vox_take1.wav").is_none(),
        "Global resolve_sample_file_path must NOT leak Session A's private audio/rec/vox_take1.wav"
    );
}

#[test]
fn p0_sec_02_default_deny_api_and_ws_auth_routes() {
    assert!(!route_requires_api_auth(false, "/api/health"));
    assert!(route_requires_api_auth(false, "/api"));
    assert!(route_requires_api_auth(false, "/api/samples"));
    assert!(route_requires_api_auth(false, "/api/future_endpoint"));
    assert!(route_requires_api_auth(false, "/ws"));
    assert!(route_requires_api_auth(false, "/ws/other"));

    let srv = start_server_configured(&["--auth-token", "ml82-secret-token"], &[], None);
    let (st_samples_unauth, _, _) = http_request_raw(srv.port, "GET", "/api/samples", None, &[]);
    assert_eq!(
        st_samples_unauth, 401,
        "GET /api/samples must require auth when --auth-token is active"
    );
    let (st_samples_ok, _, _) = http_request_raw(
        srv.port,
        "GET",
        "/api/samples",
        None,
        &[("Authorization", "Bearer ml82-secret-token")],
    );
    assert_eq!(st_samples_ok, 200);
}

fn assert_server_exits_nonzero_quickly(extra_args: &[&str], extra_envs: &[(&str, &str)]) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tona-server"));
    let port = ephemeral_port();
    cmd.args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .args(extra_args)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for &(k, v) in extra_envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn tona-server for startup check");
    let deadline = Instant::now() + Duration::from_millis(1_500);
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) => {
                assert!(
                    !status.success(),
                    "tona-server must exit non-zero for invalid auth token config ({extra_args:?}, {extra_envs:?})"
                );
                return;
            }
            Ok(None) => thread::sleep(Duration::from_millis(25)),
            Err(err) => panic!("try_wait failed: {err}"),
        }
    }
    if let Err(err) = child.kill() {
        eprintln!("Warning: kill hung tona-server failed: {err}");
    }
    if let Err(err) = child.wait() {
        eprintln!("Warning: wait hung tona-server failed: {err}");
    }
    panic!(
        "tona-server failed to reject invalid auth token at startup and stayed running ({extra_args:?}, {extra_envs:?})"
    );
}

#[test]
fn p1_sec_03_percent_decoded_ws_query_token_and_whitespace_auth_token_rejection() {
    // 1. Whitespace-only --auth-token and TONA_SERVER_AUTH_TOKEN must fail loudly at startup.
    assert_server_exits_nonzero_quickly(&["--auth-token", "   "], &[]);
    assert_server_exits_nonzero_quickly(&[], &[("TONA_SERVER_AUTH_TOKEN", "   \t  ")]);

    // 2. Percent-encoded browser encodeURIComponent(token) on WS query string must match in constant time.
    let raw_token = "vibe+tok/2026=ok&1%2:live";
    let encoded_token = "vibe%2Btok%2F2026%3Dok%261%252%3Alive";
    let srv = start_server_configured(&["--auth-token", raw_token], &[], None);
    let ws_st = ws_upgrade_status(
        srv.port,
        &format!("/ws/session/deadbeef?auth_token={encoded_token}"),
        &[],
    );
    assert_eq!(
        ws_st, 101,
        "Percent-encoded ?auth_token must authenticate WS upgrade cleanly"
    );

    let malformed_st = ws_upgrade_status(srv.port, "/ws/session/deadbeef?auth_token=%ZZbad", &[]);
    assert_eq!(malformed_st, 401);
}

#[test]
fn p1_sec_04_evicts_idle_slots_before_in_flight_slots() {
    let tmp = tempfile::tempdir().expect("slot tempdir");
    let collab = CollabServer::with_storage(tmp.path().join("collab")).expect("collab");
    let registry = SessionInstanceRegistry::with_max_slots(tmp.path().join("studio"), collab, 2);

    // `slot_a` remains held in-flight (`Arc::strong_count == 2`), while `slot_b` is dropped (`strong_count == 1`).
    let slot_a = registry
        .get_or_create_slot(Some("aaaa1111"))
        .expect("slot a");
    assert_eq!(slot_a.session_id, "aaaa1111");
    {
        let slot_b = registry
            .get_or_create_slot(Some("bbbb2222"))
            .expect("slot b");
        assert_eq!(slot_b.session_id, "bbbb2222");
    }
    assert!(Arc::strong_count(&slot_a) > 1);

    let slot_c = registry
        .get_or_create_slot(Some("cccc3333"))
        .expect("slot c");
    assert_eq!(slot_c.session_id, "cccc3333");
    assert!(
        registry.contains_session("aaaa1111"),
        "In-flight slot aaaa1111 (strong_count > 1) must be retained over idle slot bbbb2222"
    );
    assert!(
        !registry.contains_session("bbbb2222"),
        "Idle slot bbbb2222 (strong_count == 1) must be evicted first"
    );

    // Bounded CollabSessionManager evicts 0-subscriber idle sessions before active subscribed sessions.
    let collab_storage =
        SessionStorageBackend::new(tmp.path().join("collab_bounded"), None).expect("storage");
    let bounded_collab = CollabServer::with_max_resident_sessions(collab_storage, 2);
    let _v1 = bounded_collab
        .create_or_get_session(Some("1111aaaa"), Some("Subbed"), None)
        .expect("s1");
    let (sub_id, _view, _rx) = bounded_collab
        .subscribe_session_with_id("1111aaaa")
        .expect("subscribe s1");
    let _v2 = bounded_collab
        .create_or_get_session(Some("2222bbbb"), Some("Idle"), None)
        .expect("s2");
    let _v3 = bounded_collab
        .create_or_get_session(Some("3333cccc"), Some("Newest"), None)
        .expect("s3");
    assert!(
        bounded_collab.resident_session_count() <= 2 && bounded_collab.resident_actor_count() <= 2,
        "CollabSessionManager must cap resident sessions and actors"
    );
    bounded_collab.unsubscribe_session("1111aaaa", sub_id);

    // Tenant-scoped Co-Producer cancellation and bounded live-session registry.
    touch_coproducer_session_bounded("tenanta01", 2);
    touch_coproducer_session_bounded("tenantb02", 2);
    assert!(
        !cancel_coproducer_session(None, None),
        "Omitting session_id must default to DEFAULT_SERVER_SESSION_ID and never cancel tenanta01/tenantb02"
    );
    assert!(
        !cancel_coproducer_session(Some("tenantb02"), Some("req-belonging-to-nobody")),
        "Mismatched request_id on tenantb02 must return false"
    );
    touch_coproducer_session_bounded("tenanta01", 2);
    touch_coproducer_session_bounded("tenantc03", 2);
    assert!(contains_coproducer_live_session("tenanta01"));
    assert!(!contains_coproducer_live_session("tenantb02"));
    clear_coproducer_session_history("tenanta01");
    clear_coproducer_session_history("tenantc03");
}

#[test]
fn p1_sec_05_blocks_ssrf_metadata_link_local_multicast_and_oversized_headers() {
    for ssrf_url in [
        "http://169.254.169.254/latest/meta-data/",
        "http://169.254.170.2/v2/credentials",
        "http://[fd00:ec2::254]/latest/meta-data/",
        "http://[fe80::1]:8080/v1",
        "http://[::ffff:169.254.169.254]/latest",
        "http://0.0.0.0:8080/v1",
        "http://224.0.0.1:8080/v1",
        "http://metadata.google.internal/computeMetadata/v1/",
        "file:///etc/passwd",
        "gopher://127.0.0.1:6379/_INFO",
    ] {
        let res = resolve_configured_llm_endpoint(Some(ssrf_url));
        assert!(
            res.is_err(),
            "SSRF destination '{ssrf_url}' must be rejected, got {res:?}"
        );
    }

    assert!(resolve_configured_llm_endpoint(Some("http://127.0.0.1:11434")).is_ok());
    assert!(
        sanitize_http_client_agent_endpoint(Some("https://93.184.216.34/v1"), false).is_err(),
        "Non-configured client endpoint_url must be rejected unless TONA_SERVER_ALLOW_CUSTOM_AGENT_ENDPOINT=1"
    );
    assert!(
        sanitize_http_client_agent_endpoint(Some("http://127.0.0.1:6379/v1"), false).is_err(),
        "Arbitrary loopback client endpoint_url must be rejected when not matching configured proxy"
    );
    assert_eq!(
        sanitize_http_client_agent_endpoint(Some("https://93.184.216.34/v1"), true)
            .expect("public IP override when custom endpoint enabled")
            .as_deref(),
        Some("https://93.184.216.34/v1")
    );

    // Oversized HTTP header line (> 8192 bytes) and SSRF /api/agent/chat override must be rejected.
    let srv = start_server_configured(&[], &[("TONA_SERVER_MAX_TEXT_BODY_BYTES", "256")], None);
    let (st_ssrf_chat, _, _) = http_request_raw(
        srv.port,
        "POST",
        "/api/agent/chat",
        Some(br#"{"prompt":"hi","endpoint_url":"http://169.254.169.254/latest/meta-data/"}"#),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(
        st_ssrf_chat, 400,
        "HTTP /api/agent/chat must reject SSRF metadata endpoint_url with 400"
    );

    // Oversized WebSocket text frame (> TONA_SERVER_MAX_TEXT_BODY_BYTES=256) must be rejected by tungstenite config.
    let ws_url = format!("ws://127.0.0.1:{}/ws/session/deadbeef", srv.port);
    let (mut ws_client, _) = tungstenite::connect(&ws_url).expect("connect WS client");
    let _init_frame = ws_client.read().expect("read initial SessionState frame");
    let huge_ws_text = "Z".repeat(600);
    let _send_res = ws_client.send(tungstenite::Message::Text(huge_ws_text.into()));
    let next_frame = ws_client.read();
    let closed_or_rejected = match next_frame {
        Ok(tungstenite::Message::Close(_)) => true,
        Err(ws_err) => !ws_err.to_string().is_empty(),
        Ok(_other) => false,
    };
    assert!(
        closed_or_rejected,
        "Oversized WS text frame must trigger protocol close/error"
    );
    let huge_val = "X".repeat(12_000);
    let mut stream = TcpStream::connect(("127.0.0.1", srv.port)).expect("connect huge header");
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .expect("timeout");
    let raw = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Oversized: {huge_val}\r\nConnection: close\r\n\r\n"
    );
    if let Err(err) = stream.write_all(raw.as_bytes()) {
        assert!(
            matches!(
                err.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            ),
            "unexpected write error on oversized header: {err}"
        );
    }
    let mut resp = String::new();
    if let Err(err) = stream.read_to_string(&mut resp) {
        assert!(
            matches!(err.kind(), std::io::ErrorKind::ConnectionReset),
            "unexpected read error on oversized header: {err}"
        );
    } else {
        assert!(
            resp.starts_with("HTTP/1.1 400") || resp.starts_with("HTTP/1.1 431"),
            "Expected 400 or 431 on >8KiB header line, got: {resp}"
        );
    }
}

#[test]
fn p2_http_01_rfc9110_accept_encoding_q_weights_304_vary_and_known_extensions() {
    for asset in [
        "worker.mjs",
        "Inter.woff2",
        "Roboto.ttf",
        "Mono.otf",
        "site.webmanifest",
        "main.dart.js.map",
        "BUNDLE.WASM",
    ] {
        assert!(
            has_known_asset_extension(asset),
            "Expected '{asset}' to be recognized as a known static asset extension"
        );
    }

    let tmp = tempfile::tempdir().expect("static dir");
    let raw_js = "export const k = 42;\n".repeat(40);
    std::fs::write(tmp.path().join("mod.mjs"), &raw_js).expect("write mod.mjs");
    let mut gz = GzBuilder::new().write(Vec::new(), Compression::best());
    gz.write_all(raw_js.as_bytes()).expect("write gz");
    let gz_bytes = gz.finish().expect("finish gz");
    std::fs::write(tmp.path().join("mod.mjs.gz"), &gz_bytes).expect("write mod.mjs.gz");

    let srv = start_server_configured(&[], &[], Some(tmp.path()));

    // `gzip;q=0` and `*;q=0` must NOT receive gzipped payload.
    for reject_enc in ["gzip;q=0", "gzip;q=0.000, identity;q=1", "*;q=0"] {
        let (st, hdrs, body) = http_request_raw(
            srv.port,
            "GET",
            "/mod.mjs",
            None,
            &[("Accept-Encoding", reject_enc)],
        );
        assert_eq!(st, 200);
        assert!(
            !hdrs.to_ascii_lowercase().contains("content-encoding: gzip"),
            "Accept-Encoding '{reject_enc}' must NOT return Content-Encoding: gzip, got:\n{hdrs}"
        );
        assert_eq!(body, raw_js.as_bytes());
    }

    // `x-gzip;q=0.5` MUST receive gzipped payload and an ETag.
    let (st_gz, hdrs_gz, body_gz) = http_request_raw(
        srv.port,
        "GET",
        "/mod.mjs",
        None,
        &[("Accept-Encoding", "x-gzip;q=0.5")],
    );
    assert_eq!(st_gz, 200);
    assert!(
        hdrs_gz
            .to_ascii_lowercase()
            .contains("content-encoding: gzip")
    );
    assert_eq!(body_gz, gz_bytes);

    let etag = hdrs_gz
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.trim().eq_ignore_ascii_case("etag").then(|| v.trim())
        })
        .expect("ETag header on 200 response");

    // 304 Not Modified must include `Vary: Accept-Encoding`.
    let (st_304, hdrs_304, _) = http_request_raw(
        srv.port,
        "GET",
        "/mod.mjs",
        None,
        &[("If-None-Match", etag)],
    );
    assert_eq!(st_304, 304);
    assert!(
        hdrs_304
            .to_ascii_lowercase()
            .contains("vary: accept-encoding"),
        "304 Not Modified must carry Vary: Accept-Encoding, got:\n{hdrs_304}"
    );

    // `StaticAssetCache` stores `Arc<[u8]>` so repeated cache hits share the exact allocation.
    let mut local_cache = StaticAssetCache::with_max_bytes(64 * 1024);
    let asset_path = tmp.path().join("mod.mjs");
    let hit_a = local_cache
        .load_or_cache(&asset_path)
        .expect("cache miss load");
    let hit_b = local_cache
        .load_or_cache(&asset_path)
        .expect("cache hit load");
    assert!(
        Arc::ptr_eq(&hit_a.raw_bytes, &hit_b.raw_bytes),
        "StaticAssetCache hits must share Arc<[u8]> without cloning payload bytes"
    );
}

#[test]
fn p1_02_resolves_bundled_samples_outside_repo_root_while_blocking_traversal() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let uncanon_bundled = manifest_dir.join("../../assets/samples/drum_break_120bpm.wav");
    let canon_expected = std::fs::canonicalize(&uncanon_bundled)
        .expect("canonicalize bundled drum_break_120bpm.wav");

    // (a) Uncanonicalized `manifest_root`-style absolute path (`/.../crates/tonalang/../../assets/samples/...`)
    //     and `resolve_relative_sample_path` from non-repo-root directories must resolve to canonical bundled WAV.
    assert_eq!(
        resolve_sample_file_path(
            uncanon_bundled
                .to_str()
                .expect("utf-8 manifest_root sample path"),
        )
        .as_deref(),
        Some(canon_expected.as_path()),
        "resolve_sample_file_path must accept manifest_root-derived absolute path inside canonical allowed sample root"
    );

    let empty_project_dir = tempfile::tempdir().expect("isolated non-repo-root project_dir");
    let resolved_from_tmp =
        resolve_relative_sample_path("drum_break_120bpm.wav", Some(empty_project_dir.path()))
            .expect("resolve bundled sample from isolated project_dir");
    assert!(
        !resolved_from_tmp.contains(".."),
        "resolve_relative_sample_path must return a canonicalized path without '..', got: {resolved_from_tmp}"
    );
    assert_eq!(Path::new(&resolved_from_tmp), canon_expected.as_path());
    assert_eq!(
        resolve_sample_file_path(&resolved_from_tmp).as_deref(),
        Some(canon_expected.as_path()),
    );

    let resolved_from_cwd = resolve_relative_sample_path("drum_break_120bpm.wav", None)
        .expect("resolve bundled sample with project_dir=None outside repo root");
    assert!(
        !resolved_from_cwd.contains(".."),
        "resolve_relative_sample_path(_, None) must return a canonicalized path without '..', got: {resolved_from_cwd}"
    );
    assert_eq!(Path::new(&resolved_from_cwd), canon_expected.as_path());
    assert_eq!(
        resolve_sample_file_path(&resolved_from_cwd).as_deref(),
        Some(canon_expected.as_path()),
    );

    // (b) Security invariants preserved: non-audio files, relative `..` traversal, `/etc/passwd`,
    //     and `.wav` files outside allowed roots (even via absolute `..`) must STILL return `None`.
    let uncanon_cargo_toml = manifest_dir.join("../../Cargo.toml");
    assert_eq!(
        resolve_sample_file_path(
            uncanon_cargo_toml
                .to_str()
                .expect("utf-8 Cargo.toml traversal path"),
        ),
        None,
        "manifest_root/../.. Cargo.toml must remain blocked"
    );
    assert_eq!(
        resolve_sample_file_path("../../assets/samples/drum_break_120bpm.wav"),
        None,
        "relative '..' traversal must remain blocked"
    );
    assert_eq!(
        resolve_sample_file_path("/etc/passwd"),
        None,
        "/etc/passwd must remain blocked"
    );

    let outside_dir = tempfile::tempdir().expect("outside tempdir");
    std::fs::create_dir_all(outside_dir.path().join("nested")).expect("create nested dir");
    let outside_wav = outside_dir.path().join("secret.wav");
    std::fs::write(&outside_wav, b"RIFF\x24\x00\x00\x00WAVEfmt ").expect("write dummy wav");
    let outside_uncanon = outside_dir.path().join("nested/../secret.wav");
    tonalang::runtime::sampler_loader::with_session_sample_search_dirs(
        &[empty_project_dir.path().to_path_buf()],
        || {
            assert_eq!(
                resolve_sample_file_path(
                    outside_uncanon
                        .to_str()
                        .expect("utf-8 outside uncanonicalized wav path"),
                ),
                None,
                "sandboxed session must block absolute '..' path to a .wav outside allowed sample roots"
            );
            assert_eq!(
                resolve_sample_file_path(
                    outside_wav
                        .to_str()
                        .expect("utf-8 outside canonical wav path"),
                ),
                None,
                "sandboxed session must block direct absolute path to another tenant's .wav"
            );
        },
    );
    let canon_outside_wav = std::fs::canonicalize(&outside_wav).expect("canon outside wav");
    assert_eq!(
        resolve_sample_file_path(outside_wav.to_str().expect("utf-8 local project wav path"),)
            .as_deref(),
        Some(canon_outside_wav.as_path()),
        "local non-session CLI/project execution must resolve canonical user project audio files"
    );
}

fn send_raw_wire_bytes(port: u16, raw_request: &[u8]) -> (u16, String, Vec<u8>) {
    const IO_TIMEOUT_SECS: u64 = 5;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect raw TCP");
    stream
        .set_read_timeout(Some(Duration::from_secs(IO_TIMEOUT_SECS)))
        .expect("set raw read timeout");
    stream.write_all(raw_request).expect("write raw wire bytes");
    let mut resp = Vec::new();
    let sep = b"\r\n\r\n";
    let mut chunk = [0_u8; 4096];
    let mut expected_total: Option<usize> = None;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                resp.extend_from_slice(&chunk[..n]);
                if expected_total.is_none()
                    && let Some(split) = resp.windows(sep.len()).position(|w| w == sep)
                {
                    let hdr_str = String::from_utf8_lossy(&resp[..split]);
                    if let Some(cl) = hdr_str.lines().find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        if !k.trim().eq_ignore_ascii_case("content-length") {
                            return None;
                        }
                        match v.trim().parse::<usize>() {
                            Ok(n) => Some(n),
                            Err(err) => panic!("invalid Content-Length header {v:?}: {err}"),
                        }
                    }) {
                        expected_total = Some(split + sep.len() + cl);
                    }
                }
                if let Some(total) = expected_total
                    && resp.len() >= total
                {
                    break;
                }
            }
            Err(e) => panic!("read raw response: {e:?}"),
        }
    }
    let split = resp.windows(sep.len()).position(|w| w == sep).expect("sep");
    let hdr = String::from_utf8_lossy(&resp[..split]).into_owned();
    let body = resp[split + sep.len()..].to_vec();
    let status: u16 = hdr
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .expect("status token")
        .parse()
        .expect("status u16");
    (status, hdr, body)
}

#[cfg(unix)]
#[test]
fn b3_blocks_gzip_sidecar_symlink_escape_outside_static_root() {
    use std::os::unix::fs::symlink;

    const SECRET_SENTINEL: &[u8] = b"TOP_SECRET_OUTSIDE_STATIC_ROOT_B3";
    const SAFE_JS: &[u8] = b"export const safeAsset = true;\n";
    const COMPRESSIBLE_REPEAT: usize = 48;
    const SMALL_CACHE_CAP_BYTES: usize = 65_536;

    let outside = tempfile::tempdir().expect("outside secret dir");
    let secret_file = outside.path().join("outside_secret.bin");
    std::fs::write(&secret_file, SECRET_SENTINEL).expect("write outside secret");

    let static_dir = tempfile::tempdir().expect("static dir");
    let app_js = static_dir.path().join("app.js");
    std::fs::write(&app_js, SAFE_JS).expect("write app.js");
    symlink(&secret_file, static_dir.path().join("app.js.gz")).expect("symlink app.js.gz");

    let large_plain = "export const paddedSafe = 1;\n".repeat(COMPRESSIBLE_REPEAT);
    std::fs::write(static_dir.path().join("large.js"), large_plain.as_bytes()).expect("large.js");
    symlink(&secret_file, static_dir.path().join("large.js.gz")).expect("symlink large.js.gz");

    let srv = start_server_configured(&[], &[], Some(static_dir.path()));
    let (status, hdrs, body) = http_request_raw(
        srv.port,
        "GET",
        "/app.js",
        None,
        &[("Accept-Encoding", "gzip")],
    );
    assert_eq!(status, 200);
    let hdr_lc = hdrs.to_ascii_lowercase();
    assert!(!hdr_lc.contains("content-encoding: gzip"), "hdrs: {hdrs}");
    assert!(
        hdr_lc.contains("x-content-type-options: nosniff"),
        "hdrs: {hdrs}"
    );
    assert_eq!(body, SAFE_JS);
    assert!(
        !body
            .windows(SECRET_SENTINEL.len())
            .any(|w| w == SECRET_SENTINEL)
    );

    let (st_lg, _, body_lg) = http_request_raw(
        srv.port,
        "GET",
        "/large.js",
        None,
        &[("Accept-Encoding", "gzip")],
    );
    assert_eq!(st_lg, 200);
    let mut decoded = Vec::new();
    flate2::read::GzDecoder::new(body_lg.as_slice())
        .read_to_end(&mut decoded)
        .expect("gunzip safe large.js");
    assert_eq!(decoded, large_plain.as_bytes());

    let mut cache = StaticAssetCache::with_max_bytes(SMALL_CACHE_CAP_BYTES);
    let cached = cache
        .load_or_cache_under_base(Some(static_dir.path()), &app_js)
        .expect("cache safe app.js");
    assert!(cached.gzip_bytes.is_none());
}

mod origin_rbac_and_dos;
