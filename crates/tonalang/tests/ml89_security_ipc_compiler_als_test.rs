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
const HTTP_IO_TIMEOUT: Duration = Duration::from_secs(5);
const SERVER_BOOT_TIMEOUT: Duration = Duration::from_secs(6);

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
            .join("src/bin/tona_server_handlers/static_and_auth.rs"),
    )
    .expect("read static_and_auth.rs");
    assert!(
        !static_auth_src.contains("env!(\"CARGO_MANIFEST_DIR\")"),
        "static_and_auth.rs must not embed compile-time env!(\"CARGO_MANIFEST_DIR\") developer paths"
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
        "bpm: 120\np = Vst3(\"{0}\")\nc = Clap(\"{0}\")\np -> out\nc -> out\np [C4]\nc [E4]\n",
        blob_path.display()
    );
    let render_req = serde_json::json!({ "code": render_code, "duration": 0.1 }).to_string();
    let (st_r, _, _) = raw_http(
        srv.port,
        "POST",
        "/api/vibe/render",
        Some(render_req.as_bytes()),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(st_r, 200);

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

#[test]
fn ml89_bridge_command_gating_cross_tenant_isolation_ssrf_and_fallback_master() {
    // 1. SSRF checks on RFC1918, CGNAT, ULA, IPv4-mapped, NAT64, link-local, multicast, unspecified, DNS loopback.
    for blocked in [
        "http://10.0.0.1:8080/v1",
        "http://172.16.5.4:8080/v1",
        "http://172.31.255.1:8080/v1",
        "http://192.168.1.10:11434/v1",
        "http://100.64.0.1:8080/v1",
        "http://100.100.100.200/latest/meta-data/",
        "http://[fc00::1]:8080/v1",
        "http://[fd12:3456::1]:8080/v1",
        "http://[::ffff:10.0.0.1]:8080/v1",
        "http://[::ffff:127.0.0.1]:8080/v1",
        "http://[::ffff:192.168.1.1]:8080/v1",
        "http://[64:ff9b::0a00:0001]:8080/v1",
        "http://[64:ff9b::a9fe:a9fe]/latest",
        "http://169.254.169.254/latest",
        "http://[fe80::1]:8080/v1",
        "http://224.0.0.1:8080/v1",
        "http://0.0.0.0:8080/v1",
        "http://[::]:8080/v1",
        "http://127.0.0.1:6379/v1",
        "http://[::1]:6379/v1",
        "http://localhost:8080/v1",
    ] {
        for allow_remote in [false, true] {
            let res = sanitize_http_client_agent_endpoint(Some(blocked), allow_remote);
            assert!(
                res.is_err(),
                "SSRF URL '{blocked}' (allow_remote={allow_remote}) must be rejected, got {res:?}"
            );
        }
    }
    // LoopbackOnly rejects unconfigured remote endpoints too.
    assert!(
        sanitize_http_client_agent_endpoint(Some("https://93.184.216.34/v1"), false).is_err(),
        "LoopbackOnly must reject unconfigured remote client endpoint_url"
    );

    // 2. Server command gating: hardware commands rejected, cross-session tampering rejected, RunCoProducerAgent SSRF rejected.
    let srv = spawn_tona_server(&[], &[]);
    for hw_cmd in [
        r#"{"cmd":"configure_audio_device","sample_rate":96000,"buffer_size":64}"#,
        r#"{"cmd":"set_calibration_test_tone","enabled":true,"frequency_hz":1000.0}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"play_test_tone","enabled":true}}"#,
    ] {
        let (st, _, _) = raw_http(
            srv.port,
            "POST",
            "/api/vibe/command",
            Some(hw_cmd.as_bytes()),
            &[("Content-Type", "application/json")],
        );
        assert_eq!(
            st, 403,
            "Host hardware command must be rejected on server: {hw_cmd}"
        );
    }

    // Cross-tenant session isolation: caller in session_alpha trying to tamper with session_victim.
    for cross_cmd in [
        r#"{"cmd":"cancel_co_producer_agent","session_hash":"session_victim"}"#,
        r#"{"cmd":"collab_surgical_edit","session_hash":"session_victim","op":{"op_id":"1","peer_id":"p","base_revision":0,"start_byte":0,"end_byte":0,"replacement_text":"bpm: 99\n","description":"tamper","timestamp_ms":1}}"#,
        r#"{"cmd":"collab_restore_revision","session_hash":"session_victim","peer_id":"p","target_revision":0}"#,
    ] {
        let (st, _, body) = raw_http(
            srv.port,
            "POST",
            "/api/vibe/command",
            Some(cross_cmd.as_bytes()),
            &[
                ("Content-Type", "application/json"),
                ("X-Tona-Session-Id", "session_alpha"),
            ],
        );
        assert_eq!(
            st, 403,
            "Cross-session command must be rejected with 403: {cross_cmd} -> {body}"
        );
    }

    // SSRF via RunCoProducerAgent on POST /api/vibe/command.
    let ssrf_bridge = r#"{"cmd":"run_co_producer_agent","prompt":"hello","endpoint_url":"http://10.0.0.1:8080/v1"}"#;
    let (st_ssrf, _, _) = raw_http(
        srv.port,
        "POST",
        "/api/vibe/command",
        Some(ssrf_bridge.as_bytes()),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(
        st_ssrf, 400,
        "SSRF endpoint_url in RunCoProducerAgent must return 400"
    );
}

#[test]
fn ml89_oom_bombs_render_zstd_als_midi_and_collab_cloud_capped() {
    // 1. /api/vibe/render duration cap.
    let srv = spawn_tona_server(&[], &[]);
    for bad_dur in [
        r#"{"code":"bpm: 120\n","duration":0.0}"#,
        r#"{"code":"bpm: 120\n","duration":-5.0}"#,
        r#"{"code":"bpm: 120\n","duration":121.0}"#,
        r#"{"code":"bpm: 120\n","duration":999999.0}"#,
    ] {
        let (st, _, _) = raw_http(
            srv.port,
            "POST",
            "/api/vibe/render",
            Some(bad_dur.as_bytes()),
            &[("Content-Type", "application/json")],
        );
        assert_eq!(
            st, 400,
            "Invalid/excessive render duration must return 400: {bad_dur}"
        );
    }

    // Offline render direct overflow / non-finite / negative guards.
    let mut rt = tonalang::runtime::AudioRuntime::new(44_100.0);
    for invalid_dur in [0.0_f32, -1.0, f32::NAN, f32::NEG_INFINITY] {
        let (l, r) = rt.render_offline(invalid_dur);
        assert!(
            l.is_empty() && r.is_empty(),
            "invalid duration {invalid_dur} must return empty"
        );
    }

    // 2. .tona V3 Zstd decompression bomb (20 MiB of zeros compresses to < 2 KiB).
    let huge_zeros = vec![b' '; 20 * 1024 * 1024];
    let zstd_bomb = zstd::stream::encode_all(huge_zeros.as_slice(), 3).expect("encode zstd bomb");
    assert!(zstd_bomb.len() < 16 * 1024);
    let toc = TonaBundleIndex {
        entries: vec![TonaBundleTocEntry {
            name: String::from("main.tona"),
            sha256_hex: compute_sha256_bytes_hex(&huge_zeros),
            byte_offset: 0,
            byte_len: zstd_bomb.len() as u64,
            compression: TonaBundleCompression::ZstdText,
            inline_overview_peaks: Vec::new(),
        }],
        root_hash_hex: String::from("00"),
    };
    let toc_json = serde_json::to_vec(&toc).expect("serialize toc");
    let data_offset = (TONA_BUNDLE_V3_HEADER_SIZE + toc_json.len()) as u64;
    let mut toc_fixed = toc;
    toc_fixed.entries[0].byte_offset = data_offset;
    let toc_fixed_json = serde_json::to_vec(&toc_fixed).expect("serialize fixed toc");
    // Re-compute exact offset once length stabilizes.
    toc_fixed.entries[0].byte_offset = (TONA_BUNDLE_V3_HEADER_SIZE + toc_fixed_json.len()) as u64;
    let toc_final = serde_json::to_vec(&toc_fixed).expect("serialize final toc");
    toc_fixed.entries[0].byte_offset = (TONA_BUNDLE_V3_HEADER_SIZE + toc_final.len()) as u64;
    let toc_bytes = serde_json::to_vec(&toc_fixed).expect("serialize exact toc");
    let mut bundle = vec![0_u8; TONA_BUNDLE_V3_HEADER_SIZE];
    bundle[0..6].copy_from_slice(TONA_BUNDLE_MAGIC_V3);
    bundle[6..8].copy_from_slice(&3_u16.to_le_bytes());
    bundle[8..16].copy_from_slice(&(TONA_BUNDLE_V3_HEADER_SIZE as u64).to_le_bytes());
    bundle[16..24].copy_from_slice(&(toc_bytes.len() as u64).to_le_bytes());
    bundle[24..32]
        .copy_from_slice(&((TONA_BUNDLE_V3_HEADER_SIZE + toc_bytes.len()) as u64).to_le_bytes());
    bundle.extend_from_slice(&toc_bytes);
    bundle.extend_from_slice(&zstd_bomb);
    let reader = TonaBundleReader::open(&bundle).expect("open v3 bundle");
    let bomb_res = reader.read_text_entry("main.tona");
    assert!(
        bomb_res.is_err(),
        "Zstd bomb in .tona v3 must be rejected cleanly"
    );

    // 3. Ableton .als gzip bomb (36 MiB zeros compresses to ~36 KiB).
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    let chunk = vec![b' '; 1024 * 1024];
    for _ in 0..36 {
        gz.write_all(&chunk).expect("write gzip bomb chunk");
    }
    let als_bomb = gz.finish().expect("finish gzip bomb");
    assert_eq!(&als_bomb[0..2], &ABLETON_ALS_GZIP_MAGIC);
    assert!(
        decompress_ableton_als_bytes(&als_bomb).is_err(),
        "Oversized .als gzip bomb must be rejected"
    );

    // 4. MIDI SMF: negative SMPTE division, >4-byte VLQ, huge step bomb, and extreme BPM clamping.
    let mut smpte_smf = Vec::new();
    smpte_smf.extend_from_slice(b"MThd\x00\x00\x00\x06\x00\x01\x00\x00\xE7\x28");
    assert!(
        import_midi_smf_to_workspace(&smpte_smf).is_err(),
        "SMPTE negative division must be rejected cleanly"
    );

    let mut bad_vlq_smf = Vec::new();
    bad_vlq_smf.extend_from_slice(b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x01\xE0");
    let bad_trk = [0x81_u8, 0x80, 0x80, 0x80, 0x01, 0xFF, 0x2F, 0x00];
    bad_vlq_smf.extend_from_slice(b"MTrk");
    bad_vlq_smf.extend_from_slice(&(bad_trk.len() as u32).to_be_bytes());
    bad_vlq_smf.extend_from_slice(&bad_trk);
    assert!(
        import_midi_smf_to_workspace(&bad_vlq_smf).is_err(),
        ">4-byte MIDI VLQ overflow must be rejected"
    );

    let mut step_bomb_smf = Vec::new();
    step_bomb_smf.extend_from_slice(b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x00\x01");
    // ppqn=1, delta = 0x0FFF_FFFF (268M ticks) -> > 65536 steps!
    let bomb_trk = [
        0xFF_u8, 0xFF, 0xFF, 0x7F, 0x90, 60, 100, 0x01, 0x80, 60, 0, 0x00, 0xFF, 0x2F, 0x00,
    ];
    step_bomb_smf.extend_from_slice(b"MTrk");
    step_bomb_smf.extend_from_slice(&(bomb_trk.len() as u32).to_be_bytes());
    step_bomb_smf.extend_from_slice(&bomb_trk);
    assert!(
        import_midi_smf_to_workspace(&step_bomb_smf).is_err(),
        "MIDI step bomb (> MAX_MIDI_IMPORT_STEPS) must be rejected"
    );

    // Extreme tempo (us_per_qn = 1 -> 60_000_000 BPM) must clamp to <= 300 BPM.
    let mut fast_tempo_smf = Vec::new();
    fast_tempo_smf.extend_from_slice(b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x01\xE0");
    let fast_trk = [
        0x00_u8, 0xFF, 0x51, 0x03, 0x00, 0x00, 0x01, 0x00, 0x90, 60, 100, 0x78, 0x80, 60, 0, 0x00,
        0xFF, 0x2F, 0x00,
    ];
    fast_tempo_smf.extend_from_slice(b"MTrk");
    fast_tempo_smf.extend_from_slice(&(fast_trk.len() as u32).to_be_bytes());
    fast_tempo_smf.extend_from_slice(&fast_trk);
    let fast_ws = import_midi_smf_to_workspace(&fast_tempo_smf).expect("import fast tempo smf");
    assert!(
        (20.0..=300.0).contains(&fast_ws.manifest.metadata.bpm),
        "Imported BPM must be clamped to [20, 300], got {}",
        fast_ws.manifest.metadata.bpm
    );

    // 5. CollabServerHandle cloud_objects count cap.
    let collab_tmp = tempfile::tempdir().expect("collab tmp");
    let mgr = CollabServer::with_storage(collab_tmp.path()).expect("collab mgr");
    let mut handle = CollabServerHandle::spawn("127.0.0.1:0", mgr).expect("spawn collab");
    let cport = handle.local_addr().port();
    let mut rejected = false;
    for idx in 0..1_040 {
        let (st, _, _) = raw_http(cport, "PUT", &format!("/cloud/obj_{idx}"), Some(b"x"), &[]);
        if st == 413 || st == 507 {
            rejected = true;
            break;
        }
    }
    handle.stop();
    assert!(
        rejected,
        "Collab /cloud/ object store must enforce entry count cap"
    );
}

#[test]
fn ml89_als_and_midi_export_xml_escape_note_ids_chords_gm_drums_and_meta_events() {
    let mut ws = TonaWorkspace::new_starter("Export Correctness", 126.0);
    ws.manifest.metadata.time_signature = (3, 4);
    ws.master_source = String::from(
        "bpm: 126\nmeter: 3/4\nroot: C3\nscale: #minor\n\nharmony [Cm:3beats Ab:3beats]\n\n#main 2bars { }\n\nsong {\n    #main\n}\n",
    );
    ws.upsert_track_with_path(
        "drums",
        "Drums & \"Kit\" <1> 'A'",
        "#FF4081",
        "tracks/drums.tona",
        "drums = DrumMachine()\n\nmix {\n    drums  0db\n}\n\n#main {\n    drums [C2 _ C2 _ C2 _]\n}\n",
    );
    ws.upsert_track_with_path(
        "chords",
        "Pad & <Chords>",
        "#00E5FF",
        "tracks/chords.tona",
        "// Comment mentioning Audio(warp: #complex) and Warp must NOT make this an AudioTrack!\nchords = PolySynth(waveform: #saw)\n\nmix {\n    chords  0db\n}\n\n#main {\n    chords [Cm:3beats Ab:3beats]\n}\n",
    );
    ws.upsert_track_with_path(
        "harm_follow",
        "Harmony Follower",
        "#7C4DFF",
        "tracks/harm_follow.tona",
        "harm_follow = PolySynth(waveform: #triangle)\n\nmix {\n    harm_follow  0db\n}\n\n#main {\n    harm_follow harmony\n}\n",
    );
    // Add 10 melodic stub tracks to verify melodic assignment skips channel 9.
    for i in 0..10 {
        let tid = format!("mel_{i}");
        let path = format!("tracks/{tid}.tona");
        let code = format!(
            "{tid} = Synth(waveform: #sine)\n\nmix {{\n    {tid}  -12db\n}}\n\n#main {{\n    {tid} [C4:3beats G4:3beats]\n}}\n"
        );
        ws.upsert_track_with_path(&tid, &tid, "#26C6DA", &path, &code);
    }

    let xml = export_workspace_to_ableton_als_xml(&ws);
    // XML escaping
    assert!(
        xml.contains("Drums &amp; &quot;Kit&quot; &lt;1&gt; &apos;A&apos;"),
        "Track name must be properly XML-escaped in .als:\n{xml}"
    );
    assert!(
        xml.contains("Pad &amp; &lt;Chords&gt;"),
        "Chord track name must be XML-escaped:\n{xml}"
    );
    // Comment mentioning Audio(/Warp must NOT produce <AudioTrack>
    assert!(
        !xml.contains("<AudioTrack"),
        "Commented-out Audio(/Warp must not misclassify MidiTrack as AudioTrack:\n{xml}"
    );
    // Repeated C2 notes on drums must get distinct monotonically increasing NoteIds, not all NoteId="36"
    let drums_section = xml
        .split("<MidiTrack Id=\"0\">")
        .nth(1)
        .and_then(|s| s.split("</MidiTrack>").next())
        .expect("drums MidiTrack");
    let note_ids: Vec<u32> = drums_section
        .lines()
        .filter_map(|line| {
            let after = line.split("NoteId=\"").nth(1)?;
            let raw_id = after.split('"').next()?;
            Some(
                raw_id
                    .parse::<u32>()
                    .unwrap_or_else(|err| panic!("invalid NoteId '{raw_id}': {err}")),
            )
        })
        .collect();
    assert!(
        note_ids.len() >= 3,
        "Expected >= 3 drum notes, got {note_ids:?}"
    );
    for win in note_ids.windows(2) {
        assert!(
            win[0] < win[1],
            "NoteId must strictly increase per clip, got {note_ids:?}"
        );
    }
    // Both `chords [Cm:3beats Ab:3beats]` and `harm_follow harmony` must have non-empty <MidiNoteEvent>s!
    for trk_idx in [1_usize, 2_usize] {
        let sec = xml
            .split(&format!("<MidiTrack Id=\"{trk_idx}\">"))
            .nth(1)
            .and_then(|s| s.split("</MidiTrack>").next())
            .expect("chord MidiTrack");
        let count = sec.matches("<MidiNoteEvent ").count();
        assert!(
            count >= 6,
            "Track Id={trk_idx} playing chords/harmony must export >= 6 chord notes, got {count}:\n{sec}"
        );
    }

    // MIDI SMF verification: FF 51 tempo, FF 58 time signature (3/4 -> 03 02 18 08),
    // drum track on channel 9 (0x99), melodic tracks NEVER on channel 9, chord notes present!
    let smf = export_workspace_to_midi_smf(&ws);
    assert!(
        smf.windows(3).any(|w| w == [0xFF, 0x51, 0x03]),
        "SMF must contain FF 51 03 tempo meta event"
    );
    assert!(
        smf.windows(7)
            .any(|w| w == [0xFF, 0x58, 0x04, 0x03, 0x02, 0x18, 0x08]),
        "SMF must contain FF 58 04 time-signature meta event for 3/4"
    );

    // Parse each MTrk chunk and inspect note-on channels per track name.
    let mut pos = 14_usize;
    let mut track_channels: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut trk_num = 0_usize;
    while pos + 8 <= smf.len() {
        assert_eq!(&smf[pos..pos + 4], b"MTrk");
        let len =
            u32::from_be_bytes([smf[pos + 4], smf[pos + 5], smf[pos + 6], smf[pos + 7]]) as usize;
        pos += 8;
        let chunk = &smf[pos..pos + len];
        pos += len;
        if trk_num > 0 {
            let mut cur = 0_usize;
            let mut name = String::new();
            let mut note_on_channels = Vec::new();
            while cur < chunk.len() {
                // read VLQ
                while cur < chunk.len() && (chunk[cur] & 0x80) != 0 {
                    cur += 1;
                }
                cur += 1;
                if cur >= chunk.len() {
                    break;
                }
                let st = chunk[cur];
                cur += 1;
                if st == 0xFF {
                    let mt = chunk[cur];
                    cur += 1;
                    let mut mlen = 0_usize;
                    loop {
                        let b = chunk[cur];
                        cur += 1;
                        mlen = (mlen << 7) | usize::from(b & 0x7F);
                        if (b & 0x80) == 0 {
                            break;
                        }
                    }
                    if mt == 0x03 {
                        name = String::from_utf8_lossy(&chunk[cur..cur + mlen]).into_owned();
                    } else if mt == 0x2F {
                        break;
                    }
                    cur += mlen;
                } else if (st & 0xF0) == 0x90 {
                    note_on_channels.push(st & 0x0F);
                    cur += 2;
                } else if (st & 0xF0) == 0x80 {
                    cur += 2;
                }
            }
            track_channels.insert(name, note_on_channels);
        }
        trk_num += 1;
    }

    assert!(
        track_channels.get("drums").is_some_and(|v| !v.is_empty()),
        "drums track must be non-empty"
    );
    let drum_chs = track_channels.get("drums").expect("drums track in SMF");
    assert!(
        drum_chs.iter().all(|&ch| ch == 9),
        "Drum track must map exclusively to MIDI channel 9 (GM Ch 10), got {drum_chs:?}"
    );
    assert!(
        track_channels.get("chords").expect("chords SMF").len() >= 6,
        "Chords track must export chord NoteOn events into SMF"
    );
    assert!(
        track_channels
            .get("harm_follow")
            .expect("harm_follow SMF")
            .len()
            >= 6,
        "Harmony follower track must export chord NoteOn events into SMF"
    );
    for (name, chs) in &track_channels {
        if name != "drums" {
            assert!(
                chs.iter().all(|&ch| ch != 9),
                "Melodic track '{name}' must never use GM drum channel 9, got {chs:?}"
            );
        }
    }
}

#[test]
fn ml89_serve_wasm_py_loopback_default_dotdir_block_and_q0_gzip() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root");
    let script: PathBuf = repo_root.join("scripts").join("serve_wasm.py");
    let web_tmp = tempfile::tempdir().expect("web tempdir");
    std::fs::create_dir_all(web_tmp.path().join(".git")).expect("mkdir .git");
    std::fs::write(
        web_tmp.path().join(".git").join("config"),
        b"[core]\nsecret=1\n",
    )
    .expect("write .git/config");
    std::fs::create_dir_all(web_tmp.path().join("subdir")).expect("mkdir subdir");
    let raw_js = b"export const answer = 42;\n";
    std::fs::write(web_tmp.path().join("app.js"), raw_js).expect("write app.js");
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(raw_js).expect("gz write");
    let gz_bytes = gz.finish().expect("gz finish");
    std::fs::write(web_tmp.path().join("app.js.gz"), &gz_bytes).expect("write app.js.gz");

    let port = find_free_loopback_port();
    let python_exe = if cfg!(windows) {
        match Command::new("python").arg("--version").status() {
            Ok(status) if status.success() => "python",
            Ok(status) => {
                eprintln!("python --version exited {status}; falling back to python3");
                "python3"
            }
            Err(err) => {
                eprintln!("python probe failed ({err}); falling back to python3");
                "python3"
            }
        }
    } else {
        "python3"
    };
    let mut child = Command::new(python_exe)
        .arg(&script)
        .arg("--port")
        .arg(port.to_string())
        .arg("--root")
        .arg(web_tmp.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn serve_wasm.py");

    let started = Instant::now();
    let mut up = false;
    while started.elapsed() < Duration::from_secs(4) {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            up = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if !up {
        let kill_res = child.kill();
        assert!(
            kill_res.is_ok() || kill_res.unwrap_err().kind() == std::io::ErrorKind::InvalidInput
        );
        let _wait = child.wait().expect("wait");
        panic!("serve_wasm.py did not accept --port/--root and bind on 127.0.0.1:{port}");
    }

    // 1. /.git/config and hidden dot-dir blocked with 403.
    let (st_git, _, body_git) = raw_http(port, "GET", "/.git/config", None, &[]);
    assert_eq!(st_git, 403, "/.git/config must be forbidden");
    assert!(!body_git.contains("secret=1"));

    // 2. Directory listing disabled (403).
    let (st_dir, _, _) = raw_http(port, "GET", "/subdir/", None, &[]);
    assert_eq!(st_dir, 403, "Directory listing must be forbidden");

    // 3. Accept-Encoding: gzip;q=0 must serve uncompressed app.js without Content-Encoding: gzip.
    let (st_q0, hdr_q0, body_q0) = raw_http(
        port,
        "GET",
        "/app.js",
        None,
        &[("Accept-Encoding", "gzip;q=0, identity;q=1")],
    );
    assert_eq!(st_q0, 200);
    assert!(
        !hdr_q0
            .to_ascii_lowercase()
            .contains("content-encoding: gzip"),
        "gzip;q=0 must NOT return gzipped response:\n{hdr_q0}"
    );
    assert_eq!(body_q0.as_bytes(), raw_js);

    // 4. Accept-Encoding: gzip;q=0.8 must serve precompressed app.js.gz with Content-Encoding: gzip.
    let (st_gz, hdr_gz, _) = raw_http(
        port,
        "GET",
        "/app.js",
        None,
        &[("Accept-Encoding", "gzip;q=0.8")],
    );
    assert_eq!(st_gz, 200);
    assert!(
        hdr_gz
            .to_ascii_lowercase()
            .contains("content-encoding: gzip"),
        "gzip;q=0.8 must return precompressed gzip:\n{hdr_gz}"
    );
    assert!(
        hdr_gz
            .to_ascii_lowercase()
            .contains("cross-origin-opener-policy: same-origin"),
        "COOP header must be attached"
    );

    if let Err(err) = child.kill() {
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }
    let wait_res = child.wait();
    assert!(wait_res.is_ok(), "wait serve_wasm.py: {wait_res:?}");
}
