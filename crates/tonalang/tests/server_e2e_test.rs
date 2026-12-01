//! End-to-end integration test for `tona-server` HTTP daemon, security hardening, and REST APIs.

#![cfg(feature = "server")]

use std::{
    fmt::Write as _,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

use flate2::{Compression, GzBuilder};
use tonalang::{
    collab::CollabServer,
    runtime::{MAX_STATIC_ASSET_CACHE_BYTES, StaticAssetCache},
    server_hardening::{
        BodyReadFailure, MAX_ACTIVE_SESSION_SLOTS, MAX_BINARY_UPLOAD_BODY_BYTES,
        MAX_TEXT_REQUEST_BODY_BYTES, SessionInstanceRegistry, read_bounded_utf8_string,
    },
};

struct ServerGuard {
    child: Child,
    port: u16,
    storage_dir: PathBuf,
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        if let Err(e) = self.child.kill() {
            eprintln!("Warning: failed to kill child process in drop: {e}");
        }
        if let Err(e) = self.child.wait() {
            eprintln!("Warning: failed to wait for child process in drop: {e}");
        }
        if self.storage_dir.exists()
            && let Err(e) = std::fs::remove_dir_all(&self.storage_dir)
        {
            eprintln!("Warning: failed to remove test storage_dir in drop: {e}");
        }
    }
}

fn get_available_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("Bind ephemeral port")
        .local_addr()
        .expect("local addr")
        .port()
}

fn start_server() -> ServerGuard {
    start_server_configured(&[], &[], None)
}

fn start_server_configured(
    extra_args: &[&str],
    extra_envs: &[(&str, &str)],
    static_dir: Option<&Path>,
) -> ServerGuard {
    for _ in 0..10 {
        let port = get_available_port();
        let storage_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("server_e2e_{}_{port}", std::process::id()));
        std::fs::create_dir_all(&storage_dir).expect("Create isolated server_e2e storage_dir");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tona-server"));
        cmd.env("TONA_STORAGE_DIR", &storage_dir)
            .env_remove("TONA_SERVER_AUTH_TOKEN")
            .args(["--port", &port.to_string(), "--host", "127.0.0.1"]);
        if let Some(sdir) = static_dir {
            cmd.arg("--static-dir").arg(sdir);
        }
        cmd.args(extra_args);
        for &(k, v) in extra_envs {
            cmd.env(k, v);
        }

        let child = cmd.spawn().expect("Spawn tona-server child process");
        let mut guard = ServerGuard {
            child,
            port,
            storage_dir,
        };

        let start = Instant::now();
        let mut ready = false;
        while start.elapsed() < Duration::from_secs(4) {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut stream) => {
                    let req =
                        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
                    if stream.write_all(req.as_bytes()).is_ok() {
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
                Err(err) => panic!("unexpected connect error while waiting for server: {err}"),
            }
            match guard.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {}
                Err(err) => panic!("try_wait on tona-server failed: {err}"),
            }
            thread::sleep(Duration::from_millis(50));
        }
        if ready {
            return guard;
        }
        match guard.child.kill() {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::InvalidInput => {}
            Err(err) => eprintln!("kill unready tona-server failed: {err}"),
        }
        if let Err(err) = guard.child.wait() {
            eprintln!("wait unready tona-server failed: {err}");
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("tona-server failed to start and respond after multiple attempts");
}

fn http_request_raw(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .unwrap_or_else(|e| panic!("Failed to connect to server on port {port}: {e}"));
    let body_bytes = body.unwrap_or(b"");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    for (k, v) in headers {
        write!(req, "{k}: {v}\r\n").expect("Write header");
    }
    req.push_str("\r\n");
    stream
        .write_all(req.as_bytes())
        .expect("Write HTTP headers");
    if !body_bytes.is_empty() {
        stream.write_all(body_bytes).expect("Write HTTP body");
    }

    let mut response_bytes = Vec::new();
    stream
        .read_to_end(&mut response_bytes)
        .expect("Read HTTP response");
    let sep = b"\r\n\r\n";
    let split_idx = response_bytes
        .windows(sep.len())
        .position(|w| w == sep)
        .expect("HTTP header/body separator");
    let header_part = String::from_utf8_lossy(&response_bytes[..split_idx]).to_string();
    let body_part = response_bytes[split_idx + sep.len()..].to_vec();
    let status_code: u16 = header_part
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .nth(1)
        .expect("HTTP response status code token")
        .parse()
        .expect("valid u16 HTTP status code");
    (status_code, header_part, body_part)
}

fn http_request(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&str>,
    headers: &[(&str, &str)],
) -> (u16, String, String) {
    let (status, hdrs, raw_body) =
        http_request_raw(port, method, path, body.map(str::as_bytes), headers);
    (
        status,
        hdrs,
        String::from_utf8_lossy(&raw_body).into_owned(),
    )
}

#[test]
fn test_server_health_endpoint() {
    let server = start_server();
    let (status, headers, body) = http_request(server.port, "GET", "/api/health", None, &[]);
    assert_eq!(status, 200, "Health check must return 200 OK");
    assert!(
        !headers.contains("Access-Control-Allow-Origin: *"),
        "Health response must never emit wildcard CORS"
    );
    assert!(body.contains("\"status\": \"ok\"") || body.contains("\"status\":\"ok\""));
    assert!(body.contains("Tona Modern Web Server"));
}

#[test]
fn test_server_presets_endpoint() {
    let server = start_server();
    let (status, _, body) = http_request(server.port, "GET", "/api/vibe/presets", None, &[]);
    assert_eq!(status, 200);
    assert!(body.contains("\"count\": 13") || body.contains("\"count\":13"));
    assert!(body.contains("berghain_monolith"));
    assert!(body.contains("neon_horizon"));
    assert!(body.contains("midnight_village_vanguard"));
}

#[test]
fn test_server_completions_endpoint() {
    let server = start_server();
    let (status, _, body) = http_request(
        server.port,
        "GET",
        "/api/vibe/completions?prefix=Poly",
        None,
        &[],
    );
    assert_eq!(status, 200);
    assert!(body.contains("PolySynth"));
    assert!(body.contains("\"prefix\": \"Poly\"") || body.contains("\"prefix\":\"Poly\""));
}

#[test]
fn test_server_compile_endpoint_valid_code() {
    let server = start_server();
    let script_json = serde_json::json!({
        "code": "bpm: 130\nlead = PolySynth(waveform: #saw)\nlead [C3:1bar E3:1bar G3:1bar _:1bar]\nlead -> out"
    });
    let (status, _, body) = http_request(
        server.port,
        "POST",
        "/api/vibe/compile",
        Some(&script_json.to_string()),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(status, 200);
    assert!(body.contains("\"is_valid\": true") || body.contains("\"is_valid\":true"));
    assert!(body.contains("\"bpm\": 130.0") || body.contains("\"bpm\":130.0"));
}

#[test]
fn test_server_compile_endpoint_syntax_error() {
    let server = start_server();
    let script_json =
        serde_json::json!({ "code": "bpm: 130\nsyn = PolySynth { $$$ invalid syntax" });
    let (status, _, body) = http_request(
        server.port,
        "POST",
        "/api/vibe/compile",
        Some(&script_json.to_string()),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(status, 200);
    assert!(body.contains("\"is_valid\": false") || body.contains("\"is_valid\":false"));
    assert!(body.contains("\"diagnostics\""));
}

#[test]
fn test_server_render_endpoint_e2e() {
    let server = start_server();
    let render_json = serde_json::json!({
        "code": "bpm: 128\ndrum = Drum(#kick)\ndrum [x _ _ _  x _ _ _] * 2\ndrum -> out",
        "duration": 2.0
    });
    let (status, _, body) = http_request(
        server.port,
        "POST",
        "/api/vibe/render",
        Some(&render_json.to_string()),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(status, 200);
    assert!(body.contains("\"status\": \"success\"") || body.contains("\"status\":\"success\""));
    assert!(body.contains("\"samples_count\": 88200") || body.contains("\"samples_count\":88200"));
}

#[test]
fn test_server_cors_options_preflight() {
    let server = start_server();
    let (status, headers, _) = http_request(
        server.port,
        "OPTIONS",
        "/api/vibe/render",
        None,
        &[("Origin", &format!("http://127.0.0.1:{}", server.port))],
    );
    assert_eq!(status, 204);
    assert!(
        headers.contains(&format!(
            "Access-Control-Allow-Origin: http://127.0.0.1:{}",
            server.port
        )),
        "Same-origin OPTIONS preflight must echo exact origin: {headers}"
    );
    assert!(!headers.contains("Access-Control-Allow-Origin: *"));
    assert!(headers.contains("X-Tona-Auth-Token"));
}

#[test]
fn test_http_413_payload_too_large_and_bounded_reader() {
    assert_eq!(MAX_TEXT_REQUEST_BODY_BYTES, 16 * 1024 * 1024);
    assert_eq!(MAX_BINARY_UPLOAD_BODY_BYTES, 128 * 1024 * 1024);
    assert_eq!(
        read_bounded_utf8_string(std::io::Cursor::new(vec![b'x'; 257]), 256),
        Err(BodyReadFailure::PayloadTooLarge { max_bytes: 256 })
    );

    let server = start_server_configured(&[], &[("TONA_SERVER_MAX_TEXT_BODY_BYTES", "256")], None);
    let ok_payload =
        serde_json::json!({ "code": "bpm: 120\nd = Drum(#kick)\nd [x]\nd -> out" }).to_string();
    let (ok_status, _, _) = http_request(
        server.port,
        "POST",
        "/api/vibe/compile",
        Some(&ok_payload),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(ok_status, 200);

    let oversized = serde_json::json!({ "code": "a".repeat(400) }).to_string();
    let (status, _, body) = http_request(
        server.port,
        "POST",
        "/api/vibe/compile",
        Some(&oversized),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(
        status, 413,
        "Oversized POST body must be rejected with 413: {body}"
    );
    assert!(body.contains("Payload Too Large") && body.contains("256 bytes"));
}

#[test]
fn test_health_x_forwarded_proto_https_reports_wss() {
    let server = start_server();
    let (st_plain, _, body_plain) = http_request(server.port, "GET", "/api/health", None, &[]);
    assert_eq!(st_plain, 200);
    let plain_json: serde_json::Value = serde_json::from_str(&body_plain).expect("health json");
    assert_eq!(
        plain_json["ws_base_url"],
        format!("ws://127.0.0.1:{}", server.port)
    );

    let (st_tls, _, body_tls) = http_request(
        server.port,
        "GET",
        "/api/health",
        None,
        &[("X-Forwarded-Proto", "HTTPS, http")],
    );
    assert_eq!(st_tls, 200);
    let tls_json: serde_json::Value = serde_json::from_str(&body_tls).expect("tls health json");
    assert_eq!(
        tls_json["ws_base_url"],
        format!("wss://127.0.0.1:{}", server.port)
    );
}

#[test]
fn test_static_coop_coep_headers_precompressed_gz_sidecar_and_cache_cap() {
    assert_eq!(MAX_STATIC_ASSET_CACHE_BYTES, 192 * 1024 * 1024);
    let tmp = tempfile::tempdir().expect("create static tempdir");
    let js_src = "export const studioReady = true;\n".repeat(32);
    let js_path = tmp.path().join("studio_boot.js");
    std::fs::write(&js_path, &js_src).expect("write studio_boot.js");

    let mut gz_writer = GzBuilder::new()
        .comment(b"sidecar-marker-v1")
        .write(Vec::new(), Compression::best());
    gz_writer
        .write_all(js_src.as_bytes())
        .expect("compress sidecar");
    let sidecar_bytes = gz_writer.finish().expect("finish sidecar gzip");
    std::fs::write(tmp.path().join("studio_boot.js.gz"), &sidecar_bytes)
        .expect("write studio_boot.js.gz");

    let server = start_server_configured(&[], &[], Some(tmp.path()));
    let (status, headers, raw_body) = http_request_raw(
        server.port,
        "GET",
        "/studio_boot.js",
        None,
        &[("Accept-Encoding", "gzip")],
    );
    assert_eq!(status, 200);
    let lower_hdrs = headers.to_ascii_lowercase();
    assert!(lower_hdrs.contains("cross-origin-opener-policy: same-origin"));
    assert!(lower_hdrs.contains("cross-origin-embedder-policy: require-corp"));
    assert!(lower_hdrs.contains("content-encoding: gzip"));
    assert_eq!(
        raw_body, sidecar_bytes,
        "Server must serve pre-compressed .gz sidecar bytes directly without re-compressing"
    );

    let mut cache = StaticAssetCache::with_max_bytes(900);
    for idx in 0..4 {
        let p = tmp.path().join(format!("asset_{idx}.bin"));
        std::fs::write(&p, vec![b'A' + idx; 320]).expect("write cache fixture");
        assert!(cache.load_or_cache(&p).is_some());
    }
    assert!(cache.total_cached_bytes() <= 900);
    assert_eq!(cache.entry_count(), 2);
}

#[test]
fn test_optional_auth_token_constant_time_rejection_and_bearer_acceptance() {
    let token = "tona-prod-secret-token-2026";
    let server = start_server_configured(&["--auth-token", token], &[], None);

    let (health_status, _, _) = http_request(server.port, "GET", "/api/health", None, &[]);
    assert_eq!(
        health_status, 200,
        "/api/health must remain unauthenticated"
    );

    for (method, route) in [
        ("POST", "/api/vibe/compile"),
        ("GET", "/api/vibe/presets"),
        ("POST", "/api/samples/upload"),
        ("GET", "/api/agent/status"),
    ] {
        let (st_unauth, hdrs, _) = http_request(server.port, method, route, Some("{}"), &[]);
        assert_eq!(
            st_unauth, 401,
            "{method} {route} without token must return 401"
        );
        assert!(
            hdrs.to_ascii_lowercase()
                .contains("www-authenticate: bearer")
        );
    }

    let (st_wrong, _, _) = http_request(
        server.port,
        "GET",
        "/api/vibe/presets",
        None,
        &[("Authorization", "Bearer wrong-token")],
    );
    assert_eq!(st_wrong, 401);

    let bearer = format!("Bearer {token}");
    let (st_ok_bearer, _, body_presets) = http_request(
        server.port,
        "GET",
        "/api/vibe/presets",
        None,
        &[("Authorization", &bearer)],
    );
    assert_eq!(st_ok_bearer, 200);
    assert!(body_presets.contains("berghain_monolith"));

    let (st_ok_alt, _, _) = http_request(
        server.port,
        "GET",
        "/api/agent/status",
        None,
        &[("X-Tona-Auth-Token", token)],
    );
    assert_eq!(st_ok_alt, 200);
}

#[test]
fn test_session_instance_registry_bounded_lru_eviction() {
    assert_eq!(MAX_ACTIVE_SESSION_SLOTS, 64);
    let tmp = tempfile::tempdir().expect("create registry tempdir");
    let collab = CollabServer::with_storage(tmp.path().join("collab")).expect("collab manager");
    let registry = SessionInstanceRegistry::with_max_slots(tmp.path().join("studio"), collab, 2);
    assert_eq!(registry.max_slots(), 2);

    let slot_a = registry
        .get_or_create_slot(Some("aaaa1111"))
        .expect("slot a");
    let slot_b = registry
        .get_or_create_slot(Some("bbbb2222"))
        .expect("slot b");
    assert_eq!(slot_b.session_id, "bbbb2222");
    assert_eq!(registry.active_slot_count(), 2);

    // Refresh `aaaa1111` so `bbbb2222` becomes oldest-last-used.
    let slot_a_again = registry
        .get_or_create_slot(Some("aaaa1111"))
        .expect("slot a hit");
    assert!(std::sync::Arc::ptr_eq(&slot_a, &slot_a_again));

    let slot_c = registry
        .get_or_create_slot(Some("cccc3333"))
        .expect("slot c");
    assert_eq!(slot_c.session_id, "cccc3333");
    assert_eq!(registry.active_slot_count(), 2);
    assert!(registry.contains_session("aaaa1111"));
    assert!(!registry.contains_session("bbbb2222"));
    assert!(registry.contains_session("cccc3333"));
}

fn ws_upgrade_status_and_headers(
    port: u16,
    path_and_query: &str,
    extra_headers: &[(&str, &str)],
) -> (u16, String) {
    const RFC6455_SAMPLE_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .unwrap_or_else(|e| panic!("Failed to connect to WS server on port {port}: {e}"));
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .expect("Set TCP read timeout for WS upgrade");

    let mut req = format!(
        "GET {path_and_query} HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {RFC6455_SAMPLE_KEY}\r\n\
         Sec-WebSocket-Version: 13\r\n"
    );
    for (k, v) in extra_headers {
        write!(req, "{k}: {v}\r\n").expect("Write extra WS header");
    }
    req.push_str("\r\n");
    stream
        .write_all(req.as_bytes())
        .expect("Send raw WebSocket upgrade request");

    let sep = b"\r\n\r\n";
    let mut response_bytes = Vec::new();
    let mut chunk = [0u8; 512];
    let split_idx = loop {
        if let Some(pos) = response_bytes.windows(sep.len()).position(|w| w == sep) {
            break pos;
        }
        let n = stream
            .read(&mut chunk)
            .expect("Read WebSocket upgrade HTTP response header bytes");
        assert!(
            n > 0,
            "Unexpected EOF before HTTP header terminator in WS upgrade response"
        );
        response_bytes.extend_from_slice(&chunk[..n]);
    };

    let header_part = String::from_utf8_lossy(&response_bytes[..split_idx]).into_owned();
    let status_code: u16 = header_part
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .nth(1)
        .expect("WS HTTP response status code token")
        .parse()
        .expect("valid u16 WS HTTP status code");
    (status_code, header_part)
}

#[test]
fn test_ws_upgrade_and_sessions_auth_and_collab_413_bounded_bodies() {
    const AUTH_SECRET: &str = "tona-ws-collab-hardened-2026";
    let bearer = format!("Bearer {AUTH_SECRET}");

    // Part A: `/api/sessions*` and `/ws/session/*` enforce `--auth-token`.
    let auth_server = start_server_configured(&["--auth-token", AUTH_SECRET], &[], None);

    for (route, expected_authed_status) in [
        ("/api/sessions", 200_u16),
        ("/api/sessions/deadbeef", 404_u16),
    ] {
        let (st_unauth, hdrs_unauth, _) = http_request(auth_server.port, "GET", route, None, &[]);
        assert_eq!(
            st_unauth, 401,
            "GET {route} without token must return 401 Unauthorized"
        );
        assert!(
            hdrs_unauth
                .to_ascii_lowercase()
                .contains("www-authenticate: bearer"),
            "Expected WWW-Authenticate: Bearer challenge on {route}, got: {hdrs_unauth}"
        );

        let (st_ok, _, _) = http_request(
            auth_server.port,
            "GET",
            route,
            None,
            &[("Authorization", &bearer)],
        );
        assert_eq!(
            st_ok, expected_authed_status,
            "GET {route} with valid Bearer token must return {expected_authed_status}"
        );
    }
    let (st_create, _, _) = http_request(
        auth_server.port,
        "POST",
        "/api/sessions",
        Some(r#"{"hash":"deadbeef","title":"Auth Test"}"#),
        &[
            ("Authorization", &bearer),
            ("Content-Type", "application/json"),
        ],
    );
    assert_eq!(st_create, 200);
    let (st_existing, _, _) = http_request(
        auth_server.port,
        "GET",
        "/api/sessions/deadbeef",
        None,
        &[("Authorization", &bearer)],
    );
    assert_eq!(st_existing, 200);

    let (ws_no_tok, ws_no_tok_hdrs) =
        ws_upgrade_status_and_headers(auth_server.port, "/ws/session/deadbeef", &[]);
    assert_eq!(
        ws_no_tok, 401,
        "WS upgrade without token must return 401 (not 101): {ws_no_tok_hdrs}"
    );
    assert!(
        ws_no_tok_hdrs
            .to_ascii_lowercase()
            .contains("www-authenticate: bearer")
    );

    let (ws_wrong_q, ws_wrong_hdrs) = ws_upgrade_status_and_headers(
        auth_server.port,
        "/ws/session/deadbeef?auth_token=wrong",
        &[],
    );
    assert_eq!(
        ws_wrong_q, 401,
        "WS upgrade with wrong ?auth_token must return 401: {ws_wrong_hdrs}"
    );

    let query_url = format!("/ws/session/deadbeef?auth_token={AUTH_SECRET}");
    let (ws_ok_q, ws_ok_q_hdrs) = ws_upgrade_status_and_headers(auth_server.port, &query_url, &[]);
    assert_eq!(
        ws_ok_q, 101,
        "WS upgrade with valid ?auth_token=<token> must return 101 Switching Protocols: {ws_ok_q_hdrs}"
    );

    let (ws_ok_bearer, ws_ok_bearer_hdrs) = ws_upgrade_status_and_headers(
        auth_server.port,
        "/ws/session/deadbeef",
        &[("Authorization", &bearer)],
    );
    assert_eq!(
        ws_ok_bearer, 101,
        "WS upgrade with valid Authorization: Bearer <token> must return 101 Switching Protocols: {ws_ok_bearer_hdrs}"
    );
    drop(auth_server);

    // Part B: Collaborative REST endpoints enforce `TONA_SERVER_MAX_TEXT_BODY_BYTES=256` with HTTP 413.
    let bounded_server =
        start_server_configured(&[], &[("TONA_SERVER_MAX_TEXT_BODY_BYTES", "256")], None);
    let oversized_sessions = serde_json::json!({
        "title": "oversized-collab-session",
        "code": "a".repeat(420)
    })
    .to_string();
    let same_origin = format!("http://127.0.0.1:{}", bounded_server.port);
    let (st_sess_413, hdrs_sess_413, body_sess_413) = http_request(
        bounded_server.port,
        "POST",
        "/api/sessions",
        Some(&oversized_sessions),
        &[
            ("Content-Type", "application/json"),
            ("Origin", &same_origin),
        ],
    );
    assert_eq!(
        st_sess_413, 413,
        "Oversized POST /api/sessions must return 413: {body_sess_413}"
    );
    let lower_sess_hdrs = hdrs_sess_413.to_ascii_lowercase();
    assert!(
        lower_sess_hdrs.contains("content-type: application/json")
            && lower_sess_hdrs.contains(&format!("access-control-allow-origin: {same_origin}"))
            && !lower_sess_hdrs.contains("access-control-allow-origin: *"),
        "Expected JSON + same-origin CORS headers (no wildcard) on 413 response, got: {hdrs_sess_413}"
    );
    assert!(
        body_sess_413.contains("Payload Too Large") && body_sess_413.contains("256 bytes"),
        "Expected 413 Payload Too Large + 256 bytes message, got: {body_sess_413}"
    );

    let oversized_lens = serde_json::json!({
        "code": "b".repeat(420)
    })
    .to_string();
    let (st_lens_413, _, body_lens_413) = http_request(
        bounded_server.port,
        "POST",
        "/api/tona/lens",
        Some(&oversized_lens),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(
        st_lens_413, 413,
        "Oversized POST /api/tona/lens must return 413: {body_lens_413}"
    );
    assert!(
        body_lens_413.contains("Payload Too Large") && body_lens_413.contains("256 bytes"),
        "Expected 413 Payload Too Large + 256 bytes message on /api/tona/lens, got: {body_lens_413}"
    );
}
