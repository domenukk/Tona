//! `M41.13` Gate-R Verification Suite:
//! - `[NEW-P2-2]` `is_potentially_trustworthy_coop_origin` gating for `Cross-Origin-Opener-Policy`
//!   and `Cross-Origin-Embedder-Policy` on plain-HTTP non-loopback `Host` requests while keeping
//!   `X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`, `Content-Security-Policy`,
//!   and `Cross-Origin-Resource-Policy` intact.
//! - `[NEW-P1-1]` `POST /api/sessions` (`CreateSessionRequest`) workspace seeding with optional
//!   initial `source: Option<String>` and `files: Option<BTreeMap<String, String>>` across
//!   `CollabSessionManager`, `SessionActor`, and disk persistence.

#![cfg(feature = "server")]

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    io::{Read as _, Write as _},
    net::{TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use tonalang::{
    collab::{
        CollabSessionManager, CollabSessionView, CreateSessionRequest, DEFAULT_INITIAL_SCRIPT,
        HttpMethod, SessionStorageBackend, dispatch_collab_rest_call_typed,
    },
    server_hardening::{
        HEADER_CONTENT_SECURITY_POLICY, HEADER_CROSS_ORIGIN_EMBEDDER_POLICY,
        HEADER_CROSS_ORIGIN_OPENER_POLICY, HEADER_CROSS_ORIGIN_RESOURCE_POLICY,
        HEADER_REFERRER_POLICY, HEADER_VALUE_COEP_REQUIRE_CORP, HEADER_VALUE_COOP_SAME_ORIGIN,
        HEADER_VALUE_CORP_SAME_ORIGIN, HEADER_VALUE_NOSNIFF, HEADER_VALUE_REFERRER_NO_REFERRER,
        HEADER_VALUE_XFO_SAMEORIGIN, HEADER_X_CONTENT_TYPE_OPTIONS, HEADER_X_FRAME_OPTIONS,
        is_potentially_trustworthy_coop_origin,
    },
};

const HTTP_IO_TIMEOUT: Duration = Duration::from_secs(5);
const SERVER_BOOT_TIMEOUT: Duration = Duration::from_secs(20);

struct EphemeralTonaServer {
    child: Child,
    port: u16,
    _dir: tempfile::TempDir,
}

impl Drop for EphemeralTonaServer {
    fn drop(&mut self) {
        if let Err(err) = self.child.kill() {
            tracing::debug!(error = %err, "Ephemeral tona-server already exited");
        }
        if let Err(err) = self.child.wait() {
            tracing::debug!(error = %err, "Failed waiting on ephemeral tona-server");
        }
    }
}

impl EphemeralTonaServer {
    fn spawn_bound_all_interfaces() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let static_dir = dir.path().join("web");
        fs::create_dir_all(&static_dir).expect("create static_dir");
        fs::write(
            static_dir.join("index.html"),
            b"<!doctype html><title>Tona</title>\n",
        )
        .expect("write index.html");
        let data_dir = dir.path().join("data");
        fs::create_dir_all(&data_dir).expect("create data_dir");

        for _attempt in 0..5 {
            let listener = match TcpListener::bind("0.0.0.0:0") {
                Ok(l) => l,
                Err(err) => {
                    tracing::debug!(error = %err, "Transient ephemeral port bind failure; retrying");
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
            };
            let port = listener.local_addr().expect("local_addr").port();
            drop(listener);

            let mut child = Command::new(env!("CARGO_BIN_EXE_tona-server"))
                .args([
                    "--host",
                    "0.0.0.0",
                    "--port",
                    &port.to_string(),
                    "--data-dir",
                    data_dir.to_str().expect("utf8 data_dir"),
                    "--static-dir",
                    static_dir.to_str().expect("utf8 static_dir"),
                    "--unsafe-no-auth",
                ])
                .env_remove("TONA_SERVER_AUTH_TOKEN")
                .env_remove("TONA_SERVER_CORS_ORIGINS")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn tona-server");

            let deadline = Instant::now() + SERVER_BOOT_TIMEOUT;
            let mut bound_ok = false;
            while Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(_exit)) => break,
                    Ok(None) => {}
                    Err(err) => panic!("failed polling tona-server child status: {err}"),
                }
                match TcpStream::connect(("127.0.0.1", port)) {
                    Ok(mut stream) => {
                        stream
                            .write_all(
                                format!(
                                    "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
                                )
                                .as_bytes(),
                            )
                            .expect("write health probe");
                        let mut buf = Vec::new();
                        let _bytes = stream.read_to_end(&mut buf).expect("read health probe");
                        if buf.starts_with(b"HTTP/1.1 200") {
                            bound_ok = true;
                            break;
                        }
                    }
                    Err(err) => {
                        tracing::trace!(error = %err, "Waiting for tona-server port bind");
                    }
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            if bound_ok {
                return Self {
                    child,
                    port,
                    _dir: dir,
                };
            }
            if let Err(err) = child.kill() {
                tracing::trace!(error = %err, "Cleanup failed port attempt");
            }
            if let Err(err) = child.wait() {
                tracing::trace!(error = %err, "Wait failed port attempt");
            }
        }
        panic!("tona-server did not become healthy across 5 ephemeral port attempts");
    }

    fn raw_http(
        &self,
        method: &str,
        path: &str,
        host_header: &str,
        extra_headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> (u16, String, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect server");
        stream
            .set_read_timeout(Some(HTTP_IO_TIMEOUT))
            .expect("set_read_timeout");
        stream
            .set_write_timeout(Some(HTTP_IO_TIMEOUT))
            .expect("set_write_timeout");
        let payload = body.unwrap_or("");
        let mut req =
            format!("{method} {path} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n");
        if body.is_some() {
            write!(req, "Content-Length: {}\r\n", payload.len()).expect("write len");
            req.push_str("Content-Type: application/json\r\n");
        }
        for (k, v) in extra_headers {
            write!(req, "{k}: {v}\r\n").expect("write header");
        }
        req.push_str("\r\n");
        req.push_str(payload);
        stream.write_all(req.as_bytes()).expect("send request");
        stream.flush().expect("flush request");

        let mut raw = Vec::new();
        let _read_len = stream.read_to_end(&mut raw).expect("read response");
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("HTTP CRLFCRLF");
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let resp_body = String::from_utf8_lossy(&raw[split + 4..]).into_owned();
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .expect("HTTP status")
            .parse::<u16>()
            .expect("status u16");
        (status, head, resp_body)
    }
}

fn find_header(head: &str, name: &str) -> Option<String> {
    let needle = name.to_ascii_lowercase();
    head.lines().skip(1).find_map(|line| {
        let (k, v) = line.split_once(':')?;
        (k.trim().to_ascii_lowercase() == needle).then(|| v.trim().to_string())
    })
}

#[test]
fn gate_r_m41_13_coop_coep_trustworthy_origin_helper_and_live_http_headers() {
    // 1. Unit matrix for `is_potentially_trustworthy_coop_origin` (`0` hardcoded hostnames).
    for loopback_host in [
        "localhost",
        "localhost:3000",
        "LOCALHOST:8080",
        "127.0.0.1",
        "127.0.0.1:3001",
        "[::1]",
        "[::1]:3001",
        "::1",
    ] {
        assert!(
            is_potentially_trustworthy_coop_origin(Some(loopback_host), None),
            "Loopback host '{loopback_host}' must be trustworthy on plain HTTP"
        );
    }

    for untrustworthy_host in [
        "node-alpha.example.com",
        "node-alpha.example.com:3001",
        "192.168.1.42:3000",
        "10.0.0.8",
        "[2001:db8::1]:3000",
        "2001:db8::1",
    ] {
        assert!(
            !is_potentially_trustworthy_coop_origin(Some(untrustworthy_host), None),
            "Non-loopback plain-HTTP host '{untrustworthy_host}' must NOT emit COOP/COEP"
        );
        assert!(
            !is_potentially_trustworthy_coop_origin(Some(untrustworthy_host), Some("http")),
            "Explicit X-Forwarded-Proto: http on '{untrustworthy_host}' must NOT emit COOP/COEP"
        );
        assert!(
            is_potentially_trustworthy_coop_origin(Some(untrustworthy_host), Some("https")),
            "HTTPS reverse-proxied '{untrustworthy_host}' MUST emit COOP/COEP"
        );
        assert!(
            is_potentially_trustworthy_coop_origin(Some(untrustworthy_host), Some("https, http")),
            "Multi-hop first-hop https on '{untrustworthy_host}' MUST emit COOP/COEP"
        );
    }
    assert!(!is_potentially_trustworthy_coop_origin(None, None));
    assert!(is_potentially_trustworthy_coop_origin(None, Some("HTTPS")));

    // 2. Live HTTP server verification across loopback, plain-HTTP FQDN, and HTTPS-forwarded FQDN.
    let srv = EphemeralTonaServer::spawn_bound_all_interfaces();
    let loopback_host = format!("localhost:{}", srv.port);
    let remote_host = format!("studio-node.example.com:{}", srv.port);

    let (st_loop, hdr_loop, _) = srv.raw_http("GET", "/index.html", &loopback_host, &[], None);
    assert_eq!(st_loop, 200);
    assert_eq!(
        find_header(&hdr_loop, HEADER_CROSS_ORIGIN_OPENER_POLICY).as_deref(),
        Some(HEADER_VALUE_COOP_SAME_ORIGIN)
    );
    assert_eq!(
        find_header(&hdr_loop, HEADER_CROSS_ORIGIN_EMBEDDER_POLICY).as_deref(),
        Some(HEADER_VALUE_COEP_REQUIRE_CORP)
    );

    let (st_plain, hdr_plain, _) = srv.raw_http("GET", "/index.html", &remote_host, &[], None);
    assert_eq!(st_plain, 200);
    assert_eq!(
        find_header(&hdr_plain, HEADER_CROSS_ORIGIN_OPENER_POLICY),
        None,
        "Plain-HTTP non-loopback response must omit COOP:\n{hdr_plain}"
    );
    assert_eq!(
        find_header(&hdr_plain, HEADER_CROSS_ORIGIN_EMBEDDER_POLICY),
        None,
        "Plain-HTTP non-loopback response must omit COEP:\n{hdr_plain}"
    );
    // All other security headers MUST remain intact on plain-HTTP non-loopback responses!
    assert_eq!(
        find_header(&hdr_plain, HEADER_X_CONTENT_TYPE_OPTIONS).as_deref(),
        Some(HEADER_VALUE_NOSNIFF)
    );
    assert_eq!(
        find_header(&hdr_plain, HEADER_X_FRAME_OPTIONS).as_deref(),
        Some(HEADER_VALUE_XFO_SAMEORIGIN)
    );
    assert_eq!(
        find_header(&hdr_plain, HEADER_REFERRER_POLICY).as_deref(),
        Some(HEADER_VALUE_REFERRER_NO_REFERRER)
    );
    assert_eq!(
        find_header(&hdr_plain, HEADER_CROSS_ORIGIN_RESOURCE_POLICY).as_deref(),
        Some(HEADER_VALUE_CORP_SAME_ORIGIN)
    );
    assert!(find_header(&hdr_plain, HEADER_CONTENT_SECURITY_POLICY).is_some());

    // 304 Not Modified on plain-HTTP non-loopback also omits COOP/COEP while keeping security headers.
    let etag = find_header(&hdr_plain, "ETag").expect("ETag on index.html");
    let (st_304, hdr_304, _) = srv.raw_http(
        "GET",
        "/index.html",
        &remote_host,
        &[("If-None-Match", etag.as_str())],
        None,
    );
    assert_eq!(st_304, 304);
    assert_eq!(
        find_header(&hdr_304, HEADER_CROSS_ORIGIN_OPENER_POLICY),
        None
    );
    assert_eq!(
        find_header(&hdr_304, HEADER_CROSS_ORIGIN_EMBEDDER_POLICY),
        None
    );
    assert_eq!(
        find_header(&hdr_304, HEADER_X_CONTENT_TYPE_OPTIONS).as_deref(),
        Some(HEADER_VALUE_NOSNIFF)
    );
    assert_eq!(
        find_header(&hdr_304, HEADER_X_FRAME_OPTIONS).as_deref(),
        Some(HEADER_VALUE_XFO_SAMEORIGIN)
    );

    // Non-loopback WITH `X-Forwarded-Proto: https` emits COOP/COEP.
    let (st_tls, hdr_tls, _) = srv.raw_http(
        "GET",
        "/index.html",
        &remote_host,
        &[("X-Forwarded-Proto", "https")],
        None,
    );
    assert_eq!(st_tls, 200);
    assert_eq!(
        find_header(&hdr_tls, HEADER_CROSS_ORIGIN_OPENER_POLICY).as_deref(),
        Some(HEADER_VALUE_COOP_SAME_ORIGIN)
    );
    assert_eq!(
        find_header(&hdr_tls, HEADER_CROSS_ORIGIN_EMBEDDER_POLICY).as_deref(),
        Some(HEADER_VALUE_COEP_REQUIRE_CORP)
    );
}

#[test]
fn gate_r_m41_13_post_api_sessions_seeds_initial_source_and_multifile_workspace() {
    let dir = tempfile::tempdir().expect("tempdir");
    let storage = SessionStorageBackend::new(dir.path(), None).expect("storage");
    let manager = CollabSessionManager::new(storage);

    // 1. Single-file `source` field on `POST /api/sessions` seeds session + resident `SessionActor`.
    let single_src =
        "bpm: 138\nlead = Saw(cutoff: 2400hz)\n#intro 2bars {\n    lead [C4 E4 G4 B4]\n}\n";
    let single_req = CreateSessionRequest {
        hash: Some(String::from("seed_single_01")),
        title: Some(String::from("Single Seed Room")),
        source: Some(String::from(single_src)),
        code: None,
        files: None,
    };
    let single_json = serde_json::to_string(&single_req).expect("serialize single_req");
    let (st1, body1) = dispatch_collab_rest_call_typed(
        &manager,
        HttpMethod::Post,
        "/api/sessions",
        "",
        &single_json,
    )
    .expect("POST /api/sessions single");
    assert_eq!(st1, 200, "unexpected error: {body1}");
    let view1: CollabSessionView = serde_json::from_str(&body1).expect("parse view1");
    assert_ne!(view1.source, DEFAULT_INITIAL_SCRIPT);
    assert_eq!(view1.source, single_src);
    assert!((view1.lens.bpm - 138.0).abs() < 1e-6);
    assert_eq!(
        view1.files.get("main.tona").map(String::as_str),
        Some(single_src)
    );
    let actor1 = manager.session_actor("seed_single_01").expect("actor1");
    assert_eq!(actor1.lock().expect("lock").source(), single_src);

    // 2. Multi-file `source` + `files` map seeds session, recomposes `source`, seeds `SessionActor`,
    //    and survives full storage reload!
    let main_tona = "bpm: 144\nuse \"tracks/drums.tona\"\nuse \"tracks/bass.tona\"\n";
    let drums_tona = "kick = Drum(#kick, punch: 0.7)\n#main 2bars {\n    kick [X _ X _]\n}\n";
    let bass_tona = "bass = Saw(cutoff: 520hz)\n#main 2bars {\n    bass [C2 _ G1 _]\n}\n";
    let mut files = BTreeMap::new();
    files.insert(String::from("main.tona"), String::from(main_tona));
    files.insert(String::from("tracks/drums.tona"), String::from(drums_tona));
    files.insert(String::from("tracks/bass.tona"), String::from(bass_tona));

    let multi_req = CreateSessionRequest {
        hash: Some(String::from("seed_multi_02")),
        title: Some(String::from("Multi Seed Room")),
        source: Some(String::from(main_tona)),
        code: None,
        files: Some(files),
    };
    let multi_json = serde_json::to_string(&multi_req).expect("serialize multi_req");
    let (st2, body2) = dispatch_collab_rest_call_typed(
        &manager,
        HttpMethod::Post,
        "/api/sessions",
        "",
        &multi_json,
    )
    .expect("POST /api/sessions multi");
    assert_eq!(st2, 200, "unexpected error: {body2}");
    let view2: CollabSessionView = serde_json::from_str(&body2).expect("parse view2");
    assert!((view2.lens.bpm - 144.0).abs() < 1e-6);
    assert_eq!(view2.files.len(), 3);
    assert_eq!(
        view2.files.get("tracks/drums.tona").map(String::as_str),
        Some(drums_tona)
    );
    assert_eq!(
        view2.files.get("tracks/bass.tona").map(String::as_str),
        Some(bass_tona)
    );
    assert!(
        view2.source.contains("kick = Drum(#kick")
            && view2.source.contains("bass = Saw(cutoff: 520hz)"),
        "Composed session source must include seeded multi-file tracks:\n{}",
        view2.source
    );

    let actor2 = manager.session_actor("seed_multi_02").expect("actor2");
    let (actor2_files, actor2_src) = {
        let guard = actor2.lock().expect("lock actor2");
        (guard.files().clone(), guard.source().to_string())
    };
    assert_eq!(actor2_files.len(), 3);
    assert_eq!(
        actor2_files.get("tracks/drums.tona").map(String::as_str),
        Some(drums_tona)
    );
    assert!(actor2_src.contains("kick = Drum(#kick"));

    // Reload from disk and verify multi-file map persisted durably.
    let reloaded = CollabSessionManager::with_storage(dir.path()).expect("reload manager");
    let reloaded_view = reloaded
        .get_session("seed_multi_02")
        .expect("get_session")
        .expect("seeded session present on disk");
    assert_eq!(reloaded_view.files.len(), 3);
    assert_eq!(
        reloaded_view
            .files
            .get("tracks/bass.tona")
            .map(String::as_str),
        Some(bass_tona)
    );

    // 3. Path traversal in `files` is rejected with 400 Bad Request.
    let mut bad_files = BTreeMap::new();
    bad_files.insert(String::from("../escape.tona"), String::from("bpm: 120\n"));
    let bad_req = CreateSessionRequest {
        hash: Some(String::from("bad_room")),
        title: None,
        source: None,
        code: None,
        files: Some(bad_files),
    };
    let (st_bad, _) = dispatch_collab_rest_call_typed(
        &manager,
        HttpMethod::Post,
        "/api/sessions",
        "",
        &serde_json::to_string(&bad_req).expect("ser bad_req"),
    )
    .expect("POST /api/sessions traversal");
    assert_eq!(st_bad, 400);

    // 4. Live HTTP `POST /api/sessions` over `tona-server` socket returns seeded multi-file view.
    let srv = EphemeralTonaServer::spawn_bound_all_interfaces();
    let host_hdr = format!("127.0.0.1:{}", srv.port);
    let (st_http, _hdr_http, body_http) =
        srv.raw_http("POST", "/api/sessions", &host_hdr, &[], Some(&multi_json));
    assert_eq!(st_http, 200, "HTTP POST /api/sessions failed: {body_http}");
    let view_http: CollabSessionView = serde_json::from_str(&body_http).expect("parse HTTP view");
    assert_eq!(view_http.files.len(), 3);
    assert!((view_http.lens.bpm - 144.0).abs() < 1e-6);
}
