//! Track `ML.89` adversarial regression suite:
//! - `tona-server` loopback default bind, non-loopback auth enforcement, strict CORS/Origin/WS-Origin,
//!   `/api/health` Host sanitization, zero `CARGO_MANIFEST_DIR` path embedding, and server plugin sandbox
//! - `resolve_plugin_path` extension/bundle enforcement (rejecting extensionless CAS blobs & raw files)
//! - `scripts/serve_wasm.py` loopback default, dot-dir/listing block, RFC 9110 `;q=0`, and safe FD close
//! - `POST /api/vibe/command` hardware command rejection, cross-session isolation, and SSRF protection
//! - `sanitize_http_client_agent_endpoint` RFC1918/CGNAT/ULA/NAT64/IPv4-mapped/DNS-rebinding block
//! - `extract_fallback_submission` preserving `> master` verbatim
//! - OOM bomb caps (`/api/vibe/render`, `offline_render`, `.tona` v3 Zstd, `.als` gzip, SMF VLQ/SMPTE/steps/BPM, collab cloud store)
//! - `.als` & `.mid` export fidelity (XML escaping, monotonic `NoteId`, `play_chord`/`harmony`, GM Ch 10 drums, `FF 51`/`FF 58`, comment safety)

#![cfg(feature = "server")]

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    io::{Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use audio_engine::modules::plugin_host_common::resolve_plugin_path;
use flate2::{Compression, write::GzEncoder};
use tempfile::TempDir;
use tonalang::{
    agent_tools::sanitize_http_client_agent_endpoint,
    collab::{CollabServer, CollabServerHandle},
    workspace::{
        ABLETON_ALS_GZIP_MAGIC, TONA_BUNDLE_MAGIC_V3, TONA_BUNDLE_V3_HEADER_SIZE,
        TonaBundleCompression, TonaBundleIndex, TonaBundleReader, TonaBundleTocEntry,
        TonaWorkspace, compute_sha256_bytes_hex, decompress_ableton_als_bytes,
        export_workspace_to_ableton_als_xml, export_workspace_to_midi_smf,
        import_midi_smf_to_workspace,
    },
};

const TEST_AUTH_TOKEN: &str = "ml89-test-auth-secret-token";
const HTTP_IO_TIMEOUT: Duration = Duration::from_secs(15);
const SERVER_BOOT_TIMEOUT: Duration = Duration::from_secs(15);

struct TestServerGuard {
    child: Child,
    port: u16,
    storage_dir: TempDir,
}

impl Drop for TestServerGuard {
    fn drop(&mut self) {
        if let Err(err) = self.child.kill() {
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }
        let wait_res = self.child.wait();
        assert!(
            wait_res.is_ok(),
            "failed waiting on test server: {wait_res:?}"
        );
    }
}

fn extract_host_arg<'a>(extra_args: &'a [&'a str]) -> Option<&'a str> {
    let mut iter = extra_args.iter().copied();
    while let Some(arg) = iter.next() {
        if arg == "--host" {
            return iter.next();
        }
        if let Some(val) = arg.strip_prefix("--host=") {
            return Some(val);
        }
    }
    None
}

fn find_free_port_for_args(extra_args: &[&str]) -> u16 {
    let bind_addr = match extract_host_arg(extra_args) {
        Some("::" | "[::]") => "[::]:0",
        Some("0.0.0.0") => "0.0.0.0:0",
        _ => "127.0.0.1:0",
    };
    let listener = TcpListener::bind(bind_addr).expect("bind ephemeral test port");
    listener.local_addr().expect("local addr").port()
}

fn find_free_loopback_port() -> u16 {
    find_free_port_for_args(&[])
}

fn spawn_tona_server(extra_args: &[&str], extra_envs: &[(&str, &str)]) -> TestServerGuard {
    let bin = env!("CARGO_BIN_EXE_tona-server");
    let mut last_err = String::new();
    for _attempt in 0..3 {
        let storage_dir = tempfile::tempdir().expect("create storage tempdir");
        let static_dir = storage_dir.path().join("web_static");
        std::fs::create_dir_all(&static_dir).expect("create static dir");
        std::fs::write(
            static_dir.join("index.html"),
            b"<!doctype html><title>Tona</title>",
        )
        .expect("write index.html");

        let port = find_free_port_for_args(extra_args);
        let mut cmd = Command::new(bin);
        cmd.arg("--port")
            .arg(port.to_string())
            .arg("--storage-dir")
            .arg(storage_dir.path())
            .arg("--static-dir")
            .arg(&static_dir)
            .env_remove("TONA_SERVER_AUTH_TOKEN")
            .env_remove("TONA_SERVER_ALLOW_CUSTOM_AGENT_ENDPOINT")
            .env_remove("TONA_SERVER_CORS_ORIGINS")
            .env_remove("TONA_LLM_ENDPOINT")
            .env_remove("OPENAI_BASE_URL")
            .env("TONA_SESSION_STORAGE_DIR", storage_dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        for arg in extra_args {
            cmd.arg(arg);
        }
        for (k, v) in extra_envs {
            cmd.env(k, v);
        }
        let child = cmd.spawn().expect("spawn tona-server");
        let mut guard = TestServerGuard {
            child,
            port,
            storage_dir,
        };

        let started = Instant::now();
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
            if matches!(guard.child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    panic!("tona-server failed to start after 3 attempts (last_err={last_err})");
}

fn raw_http(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect http");
    stream
        .set_read_timeout(Some(HTTP_IO_TIMEOUT))
        .expect("read timeout");
    stream
        .set_write_timeout(Some(HTTP_IO_TIMEOUT))
        .expect("write timeout");

    let payload = body.unwrap_or(&[]);
    let has_host = headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Host"));
    let default_host = format!("127.0.0.1:{port}");
    let mut req = format!("{method} {path} HTTP/1.1\r\n");
    if !has_host {
        write!(req, "Host: {default_host}\r\n").expect("fmt host");
    }
    for (k, v) in headers {
        write!(req, "{k}: {v}\r\n").expect("fmt header");
    }
    if body.is_some() {
        write!(req, "Content-Length: {}\r\n", payload.len()).expect("fmt len");
    }
    req.push_str("Connection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).expect("write headers");
    if !payload.is_empty() {
        stream.write_all(payload).expect("write body");
    }

    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).expect("read http response");
    let split = resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(resp.len(), |idx| idx + 4);
    let hdr_str = String::from_utf8_lossy(&resp[..split]).into_owned();
    let body_str = String::from_utf8_lossy(&resp[split..]).into_owned();
    let status = hdr_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .map_or(0_u16, |code| match code.parse::<u16>() {
            Ok(parsed) => parsed,
            Err(err) => panic!("invalid HTTP status code '{code}' in '{hdr_str}': {err}"),
        });
    (status, hdr_str, body_str)
}

#[test]
fn ml89_non_loopback_bind_requires_auth_or_explicit_unsafe_flag() {
    let bin = env!("CARGO_BIN_EXE_tona-server");
    let static_auth_src = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/bin/tona_server_handlers/static_and_auth/mod.rs"),
    )
    .expect("read static_and_auth/mod.rs");
    assert!(
        !static_auth_src.contains("env!(\"CARGO_MANIFEST_DIR\")"),
        "static_and_auth/mod.rs must not embed compile-time env!(\"CARGO_MANIFEST_DIR\") developer paths"
    );
    let help = Command::new(bin)
        .arg("--help")
        .output()
        .expect("run --help");
    assert!(help.status.success());
    let help_stdout = String::from_utf8_lossy(&help.stdout);
    assert!(
        help_stdout.contains("default: 127.0.0.1"),
        "--help must advertise loopback default 127.0.0.1, got:\n{help_stdout}"
    );

    let storage_dir = tempfile::tempdir().expect("tempdir");
    for exposed_host in ["0.0.0.0", "::"] {
        let port = find_free_port_for_args(&["--host", exposed_host]);
        let out = Command::new(bin)
            .args([
                "--host",
                exposed_host,
                "--port",
                &port.to_string(),
                "--storage-dir",
            ])
            .arg(storage_dir.path())
            .env_remove("TONA_SERVER_AUTH_TOKEN")
            .output()
            .expect("run non-loopback without auth");
        assert!(
            !out.status.success(),
            "Binding to non-loopback '{exposed_host}' without auth must exit non-zero"
        );
    }

    {
        let authed =
            spawn_tona_server(&["--host", "0.0.0.0", "--auth-token", TEST_AUTH_TOKEN], &[]);
        let (st, _, _) = raw_http(authed.port, "GET", "/api/health", None, &[]);
        assert_eq!(st, 200);
    }

    let explicit_unsafe = spawn_tona_server(&["--host", "0.0.0.0", "--unsafe-no-auth"], &[]);
    let (st2, _, _) = raw_http(explicit_unsafe.port, "GET", "/api/health", None, &[]);
    assert_eq!(st2, 200);

    // Same-origin local OS FQDN on 0.0.0.0:<port> succeeds for /api/health, POST, and WS,
    // while arbitrary external DNS-rebinding domains remain strictly 403 Forbidden.
    let os_fqdn = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|err| {
            eprintln!("read /proc/sys/kernel/hostname fallback: {err}");
            std::fs::read_to_string("/etc/hostname")
        })
        .map_or_else(
            |err| {
                eprintln!("read /etc/hostname fallback: {err}");
                String::from("localhost")
            },
            |s| s.trim().trim_end_matches('.').to_ascii_lowercase(),
        );
    if !os_fqdn.is_empty() {
        let fqdn_host = format!("{os_fqdn}:{}", explicit_unsafe.port);
        let fqdn_origin = format!("http://{fqdn_host}");
        let (st_fh, _, body_fh) = raw_http(
            explicit_unsafe.port,
            "GET",
            "/api/health",
            None,
            &[("Host", &fqdn_host)],
        );
        assert_eq!(st_fh, 200);
        let parsed_fh: serde_json::Value = serde_json::from_str(&body_fh).expect("fqdn health");
        assert_eq!(
            parsed_fh["ws_base_url"].as_str(),
            Some(format!("ws://{fqdn_host}").as_str())
        );
        let (st_fpost, _, _) = raw_http(
            explicit_unsafe.port,
            "POST",
            "/api/vibe/compile",
            Some(br#"{"code":"bpm: 120\n"}"#),
            &[
                ("Host", &fqdn_host),
                ("Origin", &fqdn_origin),
                ("Content-Type", "application/json"),
            ],
        );
        assert_eq!(st_fpost, 200, "Same-origin OS FQDN POST must return 200");
        let mut ws_stream =
            TcpStream::connect(("127.0.0.1", explicit_unsafe.port)).expect("connect fqdn ws");
        ws_stream
            .set_read_timeout(Some(HTTP_IO_TIMEOUT))
            .expect("ws read timeout");
        let ws_req = format!(
            "GET /ws/session/ml89fqdn HTTP/1.1\r\nHost: {fqdn_host}\r\nOrigin: {fqdn_origin}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        ws_stream
            .write_all(ws_req.as_bytes())
            .expect("write fqdn ws upgrade");
        let mut ws_buf = [0_u8; 512];
        let n = ws_stream.read(&mut ws_buf).expect("read fqdn ws 101");
        let ws_hdr = String::from_utf8_lossy(&ws_buf[..n]);
        assert!(
            ws_hdr.starts_with("HTTP/1.1 101 "),
            "Same-origin OS FQDN WS upgrade must return 101, got:\n{ws_hdr}"
        );
    }
    let rebind_host = format!("evil-rebind.example:{}", explicit_unsafe.port);
    let rebind_origin = format!("http://{rebind_host}");
    let rebind_hdrs = [
        ("Host", rebind_host.as_str()),
        ("Origin", rebind_origin.as_str()),
        ("Upgrade", "websocket"),
        ("Connection", "Upgrade"),
        ("Sec-WebSocket-Version", "13"),
        ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ=="),
    ];
    let (st_rb_ws, _, _) = raw_http(
        explicit_unsafe.port,
        "GET",
        "/ws/session/ml89rebind",
        None,
        &rebind_hdrs,
    );
    assert_eq!(
        st_rb_ws, 403,
        "DNS-rebinding Origin/Host on 0.0.0.0 must still return 403"
    );
}

#[test]
fn ml89_cors_origin_ws_origin_and_health_host_sanitization() {
    let allowed_origin = "https://studio.allowed.example";
    let srv = spawn_tona_server(&["--cors-origin", allowed_origin], &[]);

    // 1. Non-browser request (no Origin header) succeeds and NEVER gets wildcard ACAO.
    let (st_health, hdr_health, _) = raw_http(srv.port, "GET", "/api/health", None, &[]);
    assert_eq!(st_health, 200);
    assert!(
        !hdr_health
            .to_ascii_lowercase()
            .contains("access-control-allow-origin: *"),
        "Must never emit wildcard CORS header:\n{hdr_health}"
    );

    // 2. Same-origin and explicit --cors-origin succeed with exact ACAO echo.
    let same_origin = format!("http://127.0.0.1:{}", srv.port);
    for ok_origin in [same_origin.as_str(), allowed_origin] {
        let (st_opt, hdr_opt, _) = raw_http(
            srv.port,
            "OPTIONS",
            "/api/vibe/command",
            None,
            &[("Origin", ok_origin)],
        );
        assert_eq!(
            st_opt, 204,
            "Allowed preflight for {ok_origin} must return 204"
        );
        assert!(
            hdr_opt
                .lines()
                .any(|l| l
                    .eq_ignore_ascii_case(&format!("Access-Control-Allow-Origin: {ok_origin}"))),
            "Expected exact ACAO for {ok_origin}, got:\n{hdr_opt}"
        );
        let (st_post, hdr_post, _) = raw_http(
            srv.port,
            "POST",
            "/api/vibe/compile",
            Some(br#"{"code":"bpm: 120\n"}"#),
            &[("Origin", ok_origin), ("Content-Type", "application/json")],
        );
        assert_eq!(st_post, 200);
        assert!(
            hdr_post
                .lines()
                .any(|l| l
                    .eq_ignore_ascii_case(&format!("Access-Control-Allow-Origin: {ok_origin}"))),
            "Expected exact ACAO on POST for {ok_origin}, got:\n{hdr_post}"
        );
    }

    // 3. Drive-by cross-origin browser requests (and Origin: null) MUST be rejected on OPTIONS, POST, and WS.
    for evil_origin in [
        "https://evil.attacker.example",
        "http://127.0.0.1:9999",
        "null",
    ] {
        let (st_opt, hdr_opt, _) = raw_http(
            srv.port,
            "OPTIONS",
            "/api/vibe/command",
            None,
            &[("Origin", evil_origin)],
        );
        assert_eq!(
            st_opt, 403,
            "Disallowed preflight {evil_origin} must be 403"
        );
        assert!(
            !hdr_opt
                .to_ascii_lowercase()
                .contains("access-control-allow-origin")
        );

        let (st_mut, _, _) = raw_http(
            srv.port,
            "POST",
            "/api/vibe/command",
            Some(br#"{"cmd":"load_script","code":"bpm: 140\n","quantized":true}"#),
            &[
                ("Origin", evil_origin),
                ("Content-Type", "application/json"),
            ],
        );
        assert_eq!(
            st_mut, 403,
            "Cross-origin POST from {evil_origin} must be 403"
        );

        let (st_sess, _, _) = raw_http(
            srv.port,
            "POST",
            "/api/sessions",
            Some(br#"{"title":"csrf"}"#),
            &[
                ("Origin", evil_origin),
                ("Content-Type", "application/json"),
            ],
        );
        assert_eq!(
            st_sess, 403,
            "Cross-origin /api/sessions POST from {evil_origin} must be 403"
        );

        let (st_ws, _, _) = raw_http(
            srv.port,
            "GET",
            "/ws/session/ml89ws01",
            None,
            &[
                ("Upgrade", "websocket"),
                ("Connection", "Upgrade"),
                ("Sec-WebSocket-Version", "13"),
                ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ=="),
                ("Origin", evil_origin),
            ],
        );
        assert_eq!(
            st_ws, 403,
            "Cross-origin WS upgrade from {evil_origin} must be 403"
        );
    }

    // 4. Non-browser WS upgrade (no Origin) still succeeds with 101.
    let ws_url = format!("ws://127.0.0.1:{}/ws/session/ml89wsok", srv.port);
    let (mut ws, resp) = tungstenite::connect(&ws_url).expect("non-browser WS connect");
    assert_eq!(resp.status().as_u16(), 101);
    let close_res = ws.close(None);
    assert!(close_res.is_ok(), "ws close: {close_res:?}");

    // 5. /api/health Host header poisoning never reflects attacker hosts/ports/paths/schemes.
    for poisoned_host in [
        "evil.attacker.example",
        "evil.attacker.example:3000",
        "127.0.0.1:9999",
        "127.0.0.1/evil",
        "http://evil.example",
        "user@127.0.0.1:3000",
    ] {
        let (st_h, _, body_h) = raw_http(
            srv.port,
            "GET",
            "/api/health",
            None,
            &[("Host", poisoned_host)],
        );
        assert_eq!(st_h, 200);
        let parsed: serde_json::Value = serde_json::from_str(&body_h).expect("health JSON");
        assert_eq!(
            parsed["ws_base_url"].as_str(),
            Some(format!("ws://127.0.0.1:{}", srv.port).as_str()),
            "Poisoned Host '{poisoned_host}' leaked into ws_base_url: {body_h}"
        );
    }
}

#[test]
fn ml89_server_plugin_sandbox_and_resolve_plugin_path_reject_blobs_and_oracle() {
    let srv = spawn_tona_server(&[], &[]);

    // Upload a fake shared-object payload into CAS blobs (extensionless file on disk).
    let fake_elf = b"\x7fELF\x02\x01\x01\x00fake-plugin-payload-must-never-dlopen";
    let sha = compute_sha256_bytes_hex(fake_elf);
    let (st_put, _, _) = raw_http(
        srv.port,
        "PUT",
        &format!("/api/vibe/blobs/{sha}?session_id=ml89sandbox01"),
        Some(fake_elf),
        &[("Content-Type", "application/octet-stream")],
    );
    assert_eq!(st_put, 200);
    let blob_path = srv.storage_dir.path().join("blobs").join(&sha);
    assert!(blob_path.is_file());

    // resolve_plugin_path MUST reject extensionless blob files, .wav files, and plain files.
    assert_eq!(
        resolve_plugin_path(blob_path.to_str().expect("utf8")),
        None,
        "resolve_plugin_path must reject extensionless CAS blob files"
    );
    let fake_wav = srv.storage_dir.path().join("sneaky.wav");
    std::fs::write(&fake_wav, fake_elf).expect("write fake wav");
    assert_eq!(resolve_plugin_path(fake_wav.to_str().expect("utf8")), None);
    let arbitrary_so = srv.storage_dir.path().join("libevil.so");
    std::fs::write(&arbitrary_so, fake_elf).expect("write arbitrary so");
    assert_eq!(
        resolve_plugin_path(arbitrary_so.to_str().expect("utf8")),
        None,
        "resolve_plugin_path must reject arbitrary unbundled .so without plugin suffix"
    );
    // Valid .vst3 bundle directory with Contents/x86_64-linux/<stem>.so still resolves locally.
    let valid_bundle = srv.storage_dir.path().join("TestSynth.vst3");
    let valid_so_dir = valid_bundle.join("Contents").join("x86_64-linux");
    std::fs::create_dir_all(&valid_so_dir).expect("create vst3 bundle dir");
    let valid_so = valid_so_dir.join("TestSynth.so");
    std::fs::write(&valid_so, b"stub").expect("write bundle so");
    assert_eq!(
        resolve_plugin_path(valid_bundle.to_str().expect("utf8")),
        Some(valid_so)
    );

    // Server W011 file-existence oracle check: existing valid bundle vs non-existent bundle
    // must produce identical diagnostic behavior on POST /api/vibe/compile (zero FS probing!).
    let missing_bundle = srv.storage_dir.path().join("DoesNotExist9999.vst3");
    let code_existing = format!("p = Vst3(\"{}\")\n", valid_bundle.display());
    let code_missing = format!("p = Vst3(\"{}\")\n", missing_bundle.display());
    let body_exist = serde_json::json!({ "code": code_existing }).to_string();
    let body_miss = serde_json::json!({ "code": code_missing }).to_string();
    let (st_ce, _, resp_ce) = raw_http(
        srv.port,
        "POST",
        "/api/vibe/compile",
        Some(body_exist.as_bytes()),
        &[("Content-Type", "application/json")],
    );
    let (st_cm, _, resp_cm) = raw_http(
        srv.port,
        "POST",
        "/api/vibe/compile",
        Some(body_miss.as_bytes()),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(st_ce, 200);
    assert_eq!(st_cm, 200);
    let je: serde_json::Value = serde_json::from_str(&resp_ce).expect("json exist");
    let jm: serde_json::Value = serde_json::from_str(&resp_cm).expect("json miss");
    assert_eq!(
        je["diagnostics"], jm["diagnostics"],
        "Server compile must NOT act as a file-existence oracle between existing and missing plugin paths"
    );

    // Server render with Vst3/Clap/AudioUnit/WasmDsp pointing at blob must execute safely in sandbox without crashing or dlopen.
    let render_code = format!(
        r#"bpm: 120
p = Vst3("{0}")
c = Clap("{0}")
p -> out
c -> out
p [C4]
c [E4]
"#,
        blob_path.display()
    );
    let render_req = serde_json::json!({ "code": render_code, "duration": 0.1 }).to_string();
    let (st_r, _, render_body) = raw_http(
        srv.port,
        "POST",
        "/api/vibe/render",
        Some(render_req.as_bytes()),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(
        st_r, 400,
        "Sandboxed server must reject native plugins by default without dlopen: {render_body}"
    );
    assert!(
        render_body.contains("server sandbox"),
        "Expected uniform server sandbox diagnostic, got: {render_body}"
    );

    // Direct thread-local sandbox check across Vst3, Clap, AudioUnit, and WasmDsp module resolution.
    tonalang::server_hardening::with_server_plugin_sandbox(|| {
        assert!(tonalang::server_hardening::is_server_plugin_sandbox_active());
        assert_eq!(
            resolve_plugin_path(valid_bundle.to_str().expect("utf8")),
            None
        );
        for mod_name in ["SandboxedVst3", "Vst3", "Clap", "AudioUnit", "WasmDsp"] {
            let node = tonalang::audio_engine_bridge::create_plugin_audio_module(
                mod_name,
                Some(valid_bundle.to_str().expect("utf8")),
            );
            let def_name = node.definition().name;
            assert!(
                !matches!(
                    def_name.as_str(),
                    "SandboxedVst3" | "Clap" | "AudioUnit" | "WasmDsp"
                ),
                "Sandbox must substitute safe fallback for {mod_name}, got {def_name}"
            );
        }
    });
    assert!(!tonalang::server_hardening::is_server_plugin_sandbox_active());
}

mod part2;
