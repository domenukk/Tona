//! Integration tests for `M37.1b`:
//! 1. Multi-file `tracks/*.tona` authoritative workspace sync into `ActiveCollabSession` + WS broadcast
//!    even when `main.tona` is unchanged,
//! 2. `/api/vibe/blobs/<sha256>` SHA-256 content-addressed upload/download integrity (`200` match,
//!    `400` mismatch, `404` missing, byte-exact `GET`),
//! 3. Zero `%TEMP%` storage fallback in `CollabSessionManager::from_env` / `resolve_user_tona_data_dir`,
//! 4. Co-Producer explicit `endpoint_url` + `model` + `context_clip_id` + multi-turn conversation
//!    history + mid-stream cancellation against a local mock HTTP server on `127.0.0.1:0` with zero TCP port probing.

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    process::{Child, Command},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tempfile::tempdir;
use tonalang::{
    agent_bootstrap::{CoProducerModelTurn, CoProducerTurnRequest, StreamingCoProducerSession},
    agent_tools::{
        LLM_ENDPOINT_ENV_KEYS, StudioWorkspaceState, cancel_coproducer_session,
        clear_coproducer_session_history, get_coproducer_session_history,
    },
    collab::{
        CollabServerEvent, CollabSessionManager, SessionStorageBackend, compute_sha256_bytes_hex,
        resolve_user_tona_data_dir,
    },
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    prompts::AgentTaskMode,
};

static ENV_MUTEX: Mutex<()> = Mutex::new(());

struct EnvRestoreGuard(Vec<(String, Option<std::ffi::OsString>)>);

impl EnvRestoreGuard {
    fn capture(keys: &[&str]) -> Self {
        let saved = keys
            .iter()
            .map(|&k| (k.to_string(), std::env::var_os(k)))
            .collect();
        Self(saved)
    }
}

impl Drop for EnvRestoreGuard {
    fn drop(&mut self) {
        for (key, prev) in self.0.drain(..) {
            // SAFETY: Serialized by ENV_MUTEX across environment-mutating tests in this binary.
            unsafe {
                match prev {
                    Some(val) => std::env::set_var(&key, val),
                    None => std::env::remove_var(&key),
                }
            }
        }
    }
}

#[test]
fn test_m37_1b_multifile_tracks_vs_collab_sync_and_broadcast_when_main_unchanged() {
    let dir = tempdir().expect("create tempdir");
    let storage = SessionStorageBackend::new(dir.path(), None).expect("init collab storage");
    let manager = CollabSessionManager::new(storage);

    let main_vs = r#"bpm: 128
root: C2
scale: #minor

use "tracks/kick.tona"
use "tracks/bass.tona"

#drop 4bars { }

song {
    #drop
}
"#;
    let kick_vs = r#"kick = Drum(#kick, punch: 0.8, decay: 180ms)

#drop {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
}
"#;
    let bass_vs_v1 = r#"bass = Saw(cutoff: 320hz, decay: 220ms)

#drop {
    bass [C2 C2 Eb2 G2]
}
"#;
    let bass_vs_v2 = r#"bass = Saw(cutoff: 920hz, decay: 260ms)

#drop {
    bass [C2 Eb2 G2 Bb2]
}
"#;

    let mut files = BTreeMap::new();
    files.insert(String::from("main.tona"), String::from(main_vs));
    files.insert(String::from("tracks/kick.tona"), String::from(kick_vs));
    files.insert(String::from("tracks/bass.tona"), String::from(bass_vs_v1));

    manager
        .create_or_get_session(Some("m37multifile01"), Some("M37 MultiFile"), Some(main_vs))
        .expect("create session");
    manager
        .try_sync_authoritative_workspace_files(
            "m37multifile01",
            main_vs,
            &files,
            "Seed initial 3-file workspace",
        )
        .expect("seed workspace files");

    let (initial_view, rx) = manager
        .subscribe_session("m37multifile01")
        .expect("subscribe session");
    assert_eq!(initial_view.files.len(), 3);
    assert_eq!(
        initial_view
            .files
            .get("tracks/bass.tona")
            .map(String::as_str),
        Some(bass_vs_v1)
    );
    let rev_before = initial_view.revision;

    // Mutate ONLY `tracks/bass.tona` while `main.tona` and `tracks/kick.tona` remain byte-identical!
    files.insert(String::from("tracks/bass.tona"), String::from(bass_vs_v2));
    manager
        .try_sync_authoritative_workspace_files(
            "m37multifile01",
            main_vs,
            &files,
            "Edit tracks/bass.tona cutoff to 920hz",
        )
        .expect("sync tracks/bass.tona edit");

    let ws_ev = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("WebSocket subscriber must receive EditApplied when tracks/bass.tona mutates");
    match ws_ev {
        CollabServerEvent::EditApplied {
            relative_path,
            revision,
            replacement_text,
            ..
        } => {
            assert_eq!(relative_path, "tracks/bass.tona");
            assert!(revision > rev_before);
            assert!(replacement_text.contains("920hz"));
        }
        other => panic!("Expected EditApplied for tracks/bass.tona, got: {other:?}"),
    }

    let updated_files = manager
        .with_session("m37multifile01", |s| s.files.clone())
        .expect("read active session files");
    assert_eq!(
        updated_files.get("tracks/bass.tona").map(String::as_str),
        Some(bass_vs_v2)
    );
    assert_eq!(
        updated_files.get("main.tona").map(String::as_str),
        Some(main_vs)
    );

    // Rehydrate a fresh CollabSessionManager from disk and verify tracks/bass.tona persisted durably
    let rehydrated_storage =
        SessionStorageBackend::new(dir.path(), None).expect("reopen collab storage");
    let rehydrated_manager = CollabSessionManager::new(rehydrated_storage);
    let rehydrated_bass = rehydrated_manager
        .with_session("m37multifile01", |s| {
            s.files.get("tracks/bass.tona").cloned()
        })
        .expect("load rehydrated session")
        .expect("tracks/bass.tona present after restart");
    assert_eq!(rehydrated_bass, bass_vs_v2);
}

struct SpawnedTonaServer {
    child: Child,
    port: u16,
}

impl Drop for SpawnedTonaServer {
    fn drop(&mut self) {
        if let Err(err) = self.child.kill() {
            eprintln!("cleanup kill notice: {err}");
        }
        if let Err(err) = self.child.wait() {
            eprintln!("cleanup wait notice: {err}");
        }
    }
}

fn send_raw_http_bytes(
    port: u16,
    method: &str,
    path: &str,
    content_type: &str,
    body: &[u8],
) -> (u16, Vec<u8>) {
    let mut stream =
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect to tona-server");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("set read timeout");
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).expect("write headers");
    if !body.is_empty() {
        stream.write_all(body).expect("write body");
    }
    stream.flush().expect("flush request");

    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).expect("read response");
    let split_idx = resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP header delimiter");
    let status_line = String::from_utf8_lossy(&resp[..split_idx]);
    let status_code = status_line
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .expect("HTTP status token")
        .parse::<u16>()
        .expect("HTTP status code");
    (status_code, resp[split_idx + 4..].to_vec())
}

fn spawn_tona_server_ephemeral(storage_dir: &std::path::Path) -> SpawnedTonaServer {
    spawn_tona_server_with_llm_endpoint(storage_dir, None)
}

fn spawn_tona_server_with_llm_endpoint(
    storage_dir: &std::path::Path,
    configured_llm_endpoint: Option<&str>,
) -> SpawnedTonaServer {
    let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind ephemeral port");
    let port = probe.local_addr().expect("ephemeral addr").port();
    drop(probe);

    let bin = env!("CARGO_BIN_EXE_tona-server");
    let mut cmd = Command::new(bin);
    cmd.arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("--storage-dir")
        .arg(storage_dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(endpoint) = configured_llm_endpoint {
        cmd.env("TONA_LLM_ENDPOINT", endpoint);
    }
    let child = cmd.spawn().expect("spawn tona-server");
    let guard = SpawnedTonaServer { child, port };

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match TcpStream::connect((Ipv4Addr::LOCALHOST, port)) {
            Ok(mut s) => {
                if let Err(err) = s.write_all(
                    b"GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
                ) {
                    tracing::debug!("health probe write retry: {err}");
                } else {
                    let mut buf = Vec::new();
                    match s.read_to_end(&mut buf) {
                        Ok(_) if buf.starts_with(b"HTTP/1.1 200") => return guard,
                        Ok(_) => {}
                        Err(err) => tracing::debug!("health probe read retry: {err}"),
                    }
                }
            }
            Err(err) => tracing::debug!("health probe connect retry: {err}"),
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("tona-server failed to come online on port {port}");
}

#[test]
fn test_m37_1b_tona_server_cas_blobs_sha256_integrity_and_multifile_http_sync() {
    let dir = tempdir().expect("create tempdir");
    let srv = spawn_tona_server_ephemeral(dir.path());

    let blob_payload: Vec<u8> = (0..1024_u32)
        .flat_map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes())
        .collect();
    let valid_sha = compute_sha256_bytes_hex(&blob_payload);
    let wrong_sha = compute_sha256_bytes_hex(b"completely different payload");

    // 1. Missing session_id GET -> 403; session-scoped missing blob GET -> 404
    let (st_no_session, _) = send_raw_http_bytes(
        srv.port,
        "GET",
        &format!("/api/vibe/blobs/{valid_sha}"),
        "application/octet-stream",
        &[],
    );
    assert_eq!(st_no_session, 403);

    let (st_missing, _) = send_raw_http_bytes(
        srv.port,
        "GET",
        &format!("/api/vibe/blobs/{valid_sha}?session_id=m37blobsession"),
        "application/octet-stream",
        &[],
    );
    assert_eq!(st_missing, 404);

    // 2. Malformed digest -> 400
    let (st_bad_path, _) = send_raw_http_bytes(
        srv.port,
        "PUT",
        "/api/vibe/blobs/not_a_64_char_sha256",
        "application/octet-stream",
        &blob_payload,
    );
    assert_eq!(st_bad_path, 400);

    // 3. Mismatched SHA-256 upload -> 400 and nothing stored
    let (st_mismatch, _) = send_raw_http_bytes(
        srv.port,
        "PUT",
        &format!("/api/vibe/blobs/{wrong_sha}?session_id=m37blobsession"),
        "application/octet-stream",
        &blob_payload,
    );
    assert_eq!(st_mismatch, 400);
    let (st_still_missing, _) = send_raw_http_bytes(
        srv.port,
        "GET",
        &format!("/api/vibe/blobs/{wrong_sha}?session_id=m37blobsession"),
        "application/octet-stream",
        &[],
    );
    assert_eq!(st_still_missing, 404);

    // 4. Matching SHA-256 upload -> 200, followed by byte-exact GET -> 200
    let (st_put_ok, _) = send_raw_http_bytes(
        srv.port,
        "PUT",
        &format!("/api/vibe/blobs/{valid_sha}?session_id=m37blobsession"),
        "application/octet-stream",
        &blob_payload,
    );
    assert_eq!(st_put_ok, 200);

    let (st_get_ok, fetched_bytes) = send_raw_http_bytes(
        srv.port,
        "GET",
        &format!("/api/vibe/blobs/{valid_sha}?session_id=m37blobsession"),
        "application/octet-stream",
        &[],
    );
    assert_eq!(st_get_ok, 200);
    assert_eq!(fetched_bytes, blob_payload);

    // 5. Verify HTTP LoadWorkspaceFiles + ApplyWorkspaceSurgicalEdit on `tracks/bass.tona` syncs to collab session
    let mut track_sources = BTreeMap::new();
    track_sources.insert(
        String::from("bass"),
        String::from(
            r#"bass = Saw(cutoff: 410hz)
#intro {
    bass [C2 E2 G2 B2]
}
"#,
        ),
    );
    let load_cmd = serde_json::to_vec(&StudioBridgeRequest::LoadWorkspaceFiles {
        master_source: String::from(
            r#"bpm: 126
use "tracks/bass.tona"
#intro 4bars { }
song {
    #intro
}
"#,
        ),
        track_sources,
    })
    .expect("serialize LoadWorkspaceFiles");
    let (st_load, _) = send_raw_http_bytes(
        srv.port,
        "POST",
        "/api/vibe/command?session_id=m37httpsync01",
        "application/json",
        &load_cmd,
    );
    assert_eq!(st_load, 200);

    let bass_v1 = r#"bass = Saw(cutoff: 410hz)
#intro {
    bass [C2 E2 G2 B2]
}
"#;
    let cutoff_off = bass_v1.find("410hz").expect("find 410hz");
    let edit_cmd = serde_json::to_vec(&StudioBridgeRequest::ApplyWorkspaceSurgicalEdit {
        relative_path: String::from("tracks/bass.tona"),
        start_byte: cutoff_off,
        end_byte: cutoff_off + "410hz".len(),
        replacement_text: String::from("1450hz"),
    })
    .expect("serialize ApplyWorkspaceSurgicalEdit");
    let (st_edit, _) = send_raw_http_bytes(
        srv.port,
        "POST",
        "/api/vibe/command?session_id=m37httpsync01",
        "application/json",
        &edit_cmd,
    );
    assert_eq!(st_edit, 200);

    let (st_sess, sess_body) = send_raw_http_bytes(
        srv.port,
        "GET",
        "/api/sessions/m37httpsync01",
        "application/json",
        &[],
    );
    assert_eq!(st_sess, 200);
    let sess_txt = String::from_utf8_lossy(&sess_body);
    assert!(
        sess_txt.contains("1450hz"),
        "Collab session files must contain updated tracks/bass.tona (1450hz), got:\n{sess_txt}"
    );
}

#[test]
fn test_m37_1b_zero_tempdir_fallback_and_coproducer_no_port_probing() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut keys: Vec<&str> = vec![
        "TONA_SESSION_STORAGE_DIR",
        "TONA_STORAGE_DIR",
        "XDG_DATA_HOME",
        "HOME",
        "USERPROFILE",
        "LOCALAPPDATA",
    ];
    keys.extend_from_slice(LLM_ENDPOINT_ENV_KEYS);
    let _restore = EnvRestoreGuard::capture(&keys);

    let dir = tempdir().expect("create tempdir");
    let custom_xdg = dir.path().join("xdg_user_data");

    // 1. With all storage/home env vars unset, resolve_user_tona_data_dir and from_env MUST fail loudly (never /tmp!)
    for &k in &keys {
        // SAFETY: Serialized by ENV_MUTEX across environment-mutating tests.
        unsafe {
            std::env::remove_var(k);
        }
    }
    let missing_dir_err = resolve_user_tona_data_dir("sessions")
        .expect_err("Missing HOME and XDG_DATA_HOME must fail instead of falling back to /tmp");
    assert!(missing_dir_err.contains("Configuration error"));
    let from_env_err = CollabSessionManager::from_env()
        .expect_err("CollabSessionManager::from_env must fail when user data dir is unset");
    assert!(from_env_err.contains("Configuration error"));

    // 2. With XDG_DATA_HOME set, resolves under $XDG_DATA_HOME/tona/<subdir>
    // SAFETY: Serialized by ENV_MUTEX across environment-mutating tests.
    unsafe {
        std::env::set_var("XDG_DATA_HOME", &custom_xdg);
    }
    let resolved_data = resolve_user_tona_data_dir("sessions").expect("resolve XDG_DATA_HOME");
    assert_eq!(resolved_data, custom_xdg.join("tona").join("sessions"));

    // 3. With no LLM endpoint configured, RunCoProducerAgent fails loudly with ZERO localhost TCP port probing
    let probe_trap = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind probe trap");
    probe_trap.set_nonblocking(true).expect("nonblocking");
    let studio =
        TonaNativeStudioInstance::new(44_100.0, dir.path().join("studio")).expect("init studio");
    let unconfigured_resp = studio.execute_command(StudioBridgeRequest::RunCoProducerAgent {
        prompt: String::from("Add warm pad chords"),
        mode: Some(AgentTaskMode::Compose),
        source: Some(String::from("bpm: 124\n")),
        session_hash: Some(String::from("m37unconfigured")),
        endpoint_url: None,
        model: None,
        context_clip_id: None,
        request_id: None,
    });
    match unconfigured_resp {
        StudioBridgeResponse::AgentReply {
            agent_status,
            reply,
            ..
        } => {
            assert_eq!(agent_status, "error");
            assert!(
                reply.contains("Configuration error"),
                "Expected loud configuration error, got: {reply}"
            );
        }
        other => panic!("Expected AgentReply error, got: {other:?}"),
    }
    let trap_err = probe_trap.accept().expect_err(
        "Co-Producer must NEVER scan localhost TCP ports when endpoint is unconfigured",
    );
    assert_eq!(trap_err.kind(), std::io::ErrorKind::WouldBlock);
}

#[derive(Debug, Clone)]
struct CapturedMockHttpReq {
    request_line: String,
    body: String,
}

#[derive(Serialize)]
struct MockGeminiPart<'a> {
    text: &'a str,
}

#[derive(Serialize)]
struct MockGeminiContent<'a> {
    role: &'static str,
    parts: Vec<MockGeminiPart<'a>>,
}

#[derive(Serialize)]
struct MockGeminiCandidate<'a> {
    content: MockGeminiContent<'a>,
    #[serde(rename = "finishReason")]
    finish_reason: &'static str,
    index: usize,
}

#[derive(Serialize)]
struct MockGeminiUsage {
    #[serde(rename = "promptTokenCount")]
    prompt_token_count: u32,
    #[serde(rename = "candidatesTokenCount")]
    candidates_token_count: u32,
    #[serde(rename = "totalTokenCount")]
    total_token_count: u32,
}

#[derive(Serialize)]
struct MockGeminiGenerateResponse<'a> {
    candidates: Vec<MockGeminiCandidate<'a>>,
    #[serde(rename = "usageMetadata")]
    usage_metadata: MockGeminiUsage,
}

fn encode_mock_gemini_payload(reply_text: &str) -> String {
    serde_json::to_string(&MockGeminiGenerateResponse {
        candidates: vec![MockGeminiCandidate {
            content: MockGeminiContent {
                role: "model",
                parts: vec![MockGeminiPart { text: reply_text }],
            },
            finish_reason: "STOP",
            index: 0,
        }],
        usage_metadata: MockGeminiUsage {
            prompt_token_count: 16,
            candidates_token_count: 8,
            total_token_count: 24,
        },
    })
    .expect("serialize MockGeminiGenerateResponse")
}

struct EphemeralMockLlmServer {
    addr: std::net::SocketAddr,
    captured: Arc<Mutex<Vec<CapturedMockHttpReq>>>,
    stop: Arc<AtomicBool>,
    join_handle: Option<thread::JoinHandle<()>>,
}

impl EphemeralMockLlmServer {
    fn spawn(hold_stream_open: bool) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind mock LLM server");
        listener
            .set_nonblocking(true)
            .expect("set mock listener nonblocking");
        let addr = listener.local_addr().expect("mock addr");
        let captured = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let cap_clone = Arc::clone(&captured);
        let stop_clone = Arc::clone(&stop);

        let join_handle = thread::spawn(move || {
            let mut turn_num = 0usize;
            while !stop_clone.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream
                            .set_nonblocking(false)
                            .expect("set accepted stream blocking");
                        stream
                            .set_read_timeout(Some(Duration::from_secs(5)))
                            .expect("set accepted stream read timeout");
                        let mut reader = BufReader::new(
                            stream.try_clone().expect("clone accepted mock TCP stream"),
                        );
                        let mut req_line = String::new();
                        match reader.read_line(&mut req_line) {
                            Ok(0) => continue,
                            Ok(_) => {}
                            Err(err) => {
                                tracing::debug!("mock read_line notice: {err}");
                                continue;
                            }
                        }
                        let req_line = req_line.trim_end().to_string();
                        let mut content_len = 0usize;
                        loop {
                            let mut hdr = String::new();
                            let n = match reader.read_line(&mut hdr) {
                                Ok(n) => n,
                                Err(err) => {
                                    tracing::debug!("mock header read notice: {err}");
                                    break;
                                }
                            };
                            if n == 0 || hdr == "\r\n" || hdr == "\n" {
                                break;
                            }
                            if let Some((k, v)) = hdr.split_once(':')
                                && k.trim().eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse::<usize>().expect("Content-Length");
                            }
                        }
                        let mut body_bytes = vec![0u8; content_len];
                        if content_len > 0
                            && let Err(err) = reader.read_exact(&mut body_bytes)
                        {
                            tracing::debug!("mock body read notice: {err}");
                            continue;
                        }
                        let body_str = String::from_utf8_lossy(&body_bytes).into_owned();
                        if req_line.starts_with("POST ") {
                            turn_num += 1;
                            cap_clone
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .push(CapturedMockHttpReq {
                                    request_line: req_line.clone(),
                                    body: body_str,
                                });
                        }

                        if hold_stream_open && req_line.starts_with("POST ") {
                            let partial_json =
                                encode_mock_gemini_payload("STREAMING_PARTIAL_CHUNK");
                            let sse_chunk = format!("data: {partial_json}\n\n");
                            let hdr = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n";
                            let stop_inner = Arc::clone(&stop_clone);
                            thread::spawn(move || {
                                if let Err(err) = stream
                                    .write_all(hdr.as_bytes())
                                    .and_then(|()| stream.write_all(sse_chunk.as_bytes()))
                                    .and_then(|()| stream.flush())
                                {
                                    tracing::debug!("slow stream initial write closed: {err}");
                                    return;
                                }
                                let hold_until = Instant::now() + Duration::from_secs(30);
                                while Instant::now() < hold_until
                                    && !stop_inner.load(Ordering::SeqCst)
                                {
                                    thread::sleep(Duration::from_millis(25));
                                }
                            });
                            continue;
                        }

                        let reply_marker = format!("LOCKED_MOTIF_ACK_{turn_num}");
                        let json_body = encode_mock_gemini_payload(&reply_marker);
                        let http_resp = if req_line.contains("streamGenerateContent") {
                            let sse = format!("data: {json_body}\n\n");
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                                sse.len()
                            )
                        } else {
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json_body}",
                                json_body.len()
                            )
                        };
                        if let Err(err) = stream.write_all(http_resp.as_bytes()) {
                            tracing::debug!("mock write notice: {err}");
                        }
                        if let Err(err) = stream.flush() {
                            tracing::debug!("mock flush notice: {err}");
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(err) => {
                        tracing::debug!("mock listener accept stopped: {err}");
                        break;
                    }
                }
            }
        });

        Self {
            addr,
            captured,
            stop,
            join_handle: Some(join_handle),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn captured_requests(&self) -> Vec<CapturedMockHttpReq> {
        self.captured
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Drop for EphemeralMockLlmServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.join_handle.take()
            && let Err(err) = h.join()
        {
            eprintln!("mock server join notice: {err:?}");
        }
    }
}

#[derive(Deserialize)]
struct AgentHttpStatusOnly {
    status: String,
    backend: String,
    text: String,
}

#[test]
fn test_m37_1b_coproducer_explicit_endpoint_model_multiturn_history_and_midstream_cancel() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempdir().expect("create tempdir");
    let mut keys = vec!["TONA_STORAGE_DIR"];
    keys.extend_from_slice(LLM_ENDPOINT_ENV_KEYS);
    let _restore = EnvRestoreGuard::capture(&keys);
    for &k in LLM_ENDPOINT_ENV_KEYS {
        // SAFETY: Serialized by ENV_MUTEX across environment-mutating tests.
        unsafe {
            std::env::remove_var(k);
        }
    }
    // SAFETY: Serialized by ENV_MUTEX across environment-mutating tests.
    unsafe {
        std::env::set_var("TONA_STORAGE_DIR", dir.path());
    }

    // Part A: In-process StreamingCoProducerSession retains prior_turns across user prompts and honors cancel_token
    let ws = StudioWorkspaceState::new(
        r#"bpm: 128
root: C2
scale: #minor
"#,
        1,
    );
    let mut inproc = StreamingCoProducerSession::new(ws);
    let mut seen_prior_lens = Vec::new();
    let mut client = |req: &CoProducerTurnRequest| -> Result<CoProducerModelTurn, String> {
        seen_prior_lens.push(req.prior_turns.len());
        Ok(CoProducerModelTurn::new().with_text(format!("Reply to: {}", req.user_prompt)))
    };
    inproc
        .run_turn("t1", "First user prompt", &mut client, |_| {})
        .expect("turn 1");
    inproc
        .run_turn("t2", "Second user prompt", &mut client, |_| {})
        .expect("turn 2");
    assert_eq!(inproc.conversation_turns().len(), 2);
    assert_eq!(
        inproc.conversation_turns()[0].user_prompt,
        "First user prompt"
    );

    let cancel_tok = inproc.cancel_token();
    cancel_tok.store(true, Ordering::SeqCst);
    let cancelled_err = inproc
        .run_turn("t3", "Should abort", &mut client, |_| {})
        .expect_err("Cancelled turn must return Err");
    assert!(cancelled_err.contains("Cancelled"));
    assert_eq!(seen_prior_lens, vec![0, 1]);

    // Part B: End-to-end live FFI + HTTP against ephemeral mock server (`127.0.0.1:0`) with explicit endpoint_url + model + multi-turn history
    clear_coproducer_session_history("m37coprodsess");
    let mock = EphemeralMockLlmServer::spawn(false);
    let endpoint_url = mock.base_url();
    let custom_model = "gemini-2.5-pro-studio-custom";

    let studio = TonaNativeStudioInstance::new(44_100.0, dir.path().join("studio_live"))
        .expect("init studio");
    let turn1_resp = studio.execute_command(StudioBridgeRequest::RunCoProducerAgent {
        prompt: String::from("Remember secret motif JUNO_CHORUS_77"),
        mode: Some(AgentTaskMode::Compose),
        source: Some(String::from(
            r#"bpm: 128
lead = Saw(cutoff: 1200hz)
"#,
        )),
        session_hash: Some(String::from("m37coprodsess")),
        endpoint_url: Some(endpoint_url.clone()),
        model: Some(String::from(custom_model)),
        context_clip_id: Some(String::from("42")),
        request_id: Some(String::from("req_turn_1")),
    });
    match turn1_resp {
        StudioBridgeResponse::AgentReply {
            agent_status,
            reply,
            model,
            ..
        } => {
            assert_eq!(agent_status, "success", "Turn 1 failed: {reply}");
            assert_eq!(model, custom_model);
            assert!(
                reply.contains("LOCKED_MOTIF_ACK_1"),
                "Unexpected reply: {reply}"
            );
        }
        other => panic!("Expected AgentReply on Turn 1, got: {other:?}"),
    }

    let turn2_resp = studio.execute_command(StudioBridgeRequest::RunCoProducerAgent {
        prompt: String::from("Now transpose that motif up a fifth"),
        mode: Some(AgentTaskMode::Compose),
        source: Some(String::from(
            r#"bpm: 128
lead = Saw(cutoff: 1200hz)
"#,
        )),
        session_hash: Some(String::from("m37coprodsess")),
        endpoint_url: Some(endpoint_url),
        model: Some(String::from(custom_model)),
        context_clip_id: None,
        request_id: Some(String::from("req_turn_2")),
    });
    match turn2_resp {
        StudioBridgeResponse::AgentReply {
            agent_status,
            reply,
            model,
            ..
        } => {
            assert_eq!(agent_status, "success", "Turn 2 failed: {reply}");
            assert_eq!(model, custom_model);
            assert!(
                reply.contains("LOCKED_MOTIF_ACK_2"),
                "Unexpected reply: {reply}"
            );
        }
        other => panic!("Expected AgentReply on Turn 2, got: {other:?}"),
    }

    let captured = mock.captured_requests();
    assert!(
        captured.len() >= 2,
        "Expected >= 2 POST requests to ephemeral mock server, got {}",
        captured.len()
    );
    assert!(
        captured[0].request_line.contains(custom_model),
        "Turn 1 request path must target explicit model '{custom_model}', got: {}",
        captured[0].request_line
    );
    assert!(
        captured[0].body.contains("[Context Clip ID: 42]")
            && captured[0].body.contains("JUNO_CHORUS_77"),
        "Turn 1 request body must carry context_clip_id and prompt"
    );
    let last_body = &captured.last().expect("last captured request").body;
    assert!(
        last_body.contains("JUNO_CHORUS_77")
            && last_body.contains("LOCKED_MOTIF_ACK_1")
            && last_body.contains("Now transpose that motif up a fifth"),
        "Turn 2 HTTP request body must retain full Turn 1 user+assistant conversation history:\n{last_body}"
    );
    let stored_turns = get_coproducer_session_history("m37coprodsess");
    assert_eq!(stored_turns.len(), 2);
    clear_coproducer_session_history("m37coprodsess");

    // Part C: Mid-stream cancellation aborts promptly without waiting for stream timeout
    let slow_mock = EphemeralMockLlmServer::spawn(true);
    let slow_url = slow_mock.base_url();
    let slow_captured = Arc::clone(&slow_mock.captured);
    let cancel_thread = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let has_in_flight_post = !slow_captured
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty();
            if has_in_flight_post {
                thread::sleep(Duration::from_millis(60));
                if cancel_coproducer_session(Some("m37cancelsess"), Some("req_slow_cancel")) {
                    return;
                }
            }
            thread::sleep(Duration::from_millis(30));
        }
    });

    let cancel_start = Instant::now();
    let cancel_resp = studio.execute_command(StudioBridgeRequest::RunCoProducerAgent {
        prompt: String::from("Generate an 8-minute symphony"),
        mode: Some(AgentTaskMode::Compose),
        source: Some(String::from("bpm: 120\n")),
        session_hash: Some(String::from("m37cancelsess")),
        endpoint_url: Some(slow_url),
        model: Some(String::from(custom_model)),
        context_clip_id: None,
        request_id: Some(String::from("req_slow_cancel")),
    });
    let elapsed = cancel_start.elapsed();
    cancel_thread.join().expect("join cancel thread");

    assert!(
        elapsed < Duration::from_secs(10),
        "Mid-stream cancellation must abort promptly (< 10s vs 30s server hold), took {elapsed:?}"
    );
    match cancel_resp {
        StudioBridgeResponse::AgentReply { agent_status, .. } => {
            assert_eq!(agent_status, "cancelled");
        }
        other => panic!("Expected cancelled AgentReply, got: {other:?}"),
    }

    // Also verify HTTP POST /api/agent/cancel returns 200 cancelled JSON, unconfigured
    // loopback SSRF overrides are rejected with 400, and operator-configured endpoint + model work
    let mock_base = mock.base_url();
    let srv = spawn_tona_server_with_llm_endpoint(dir.path(), Some(&mock_base));
    let (st_cancel_http, cancel_http_body) = send_raw_http_bytes(
        srv.port,
        "POST",
        "/api/agent/cancel?session_id=m37cancelsess",
        "application/json",
        b"{}",
    );
    assert_eq!(st_cancel_http, 200);
    let cancel_txt = String::from_utf8_lossy(&cancel_http_body);
    assert!(cancel_txt.contains("\"cancelled\""));

    let (st_ssrf_http, _) = send_raw_http_bytes(
        srv.port,
        "POST",
        "/api/agent/chat?session_id=m37httpchat01",
        "application/json",
        br#"{"prompt":"ssrf probe","endpoint_url":"http://127.0.0.1:9"}"#,
    );
    assert_eq!(st_ssrf_http, 400);

    // Verify HTTP POST /api/agent/chat honors operator-configured endpoint_url + model too
    let http_chat_payload = format!(
        r#"{{"prompt":"Check HTTP endpoint routing","endpoint_url":"{mock_base}","model":"{custom_model}","context_clip_id":99}}"#,
    );
    let (st_chat_http, chat_http_body) = send_raw_http_bytes(
        srv.port,
        "POST",
        "/api/agent/chat?session_id=m37httpchat01",
        "application/json",
        http_chat_payload.as_bytes(),
    );
    assert_eq!(st_chat_http, 200);
    let parsed_http: AgentHttpStatusOnly =
        serde_json::from_slice(&chat_http_body).expect("parse /api/agent/chat response");
    assert_eq!(parsed_http.status, "success");
    assert_eq!(parsed_http.backend, custom_model);
    assert!(parsed_http.text.contains("LOCKED_MOTIF_ACK_"));
    clear_coproducer_session_history("m37httpchat01");
}
