//! `M41.10c` integration tests for:
//! 1. Empty `song {}` playing UI-added `#intro` tracks (`rms > 0.01`) while honoring `song`
//!    headers (`meter`), whereas non-empty `song { 1 #verse }` plays only scheduled `#verse`
//!    and keeps unscheduled `#unused` silent.
//! 2. Honest empty `#section {}` cells across clip derivation & `ArrangementSlice` (`0` fake
//!    `#groove · [x x _ x]` or `#drop · [x x _ x]` fallback clip cards), while preserving
//!    un-sectioned top-level patterns and continuous global beds.
//! 3. `tona-server` empty `"code": ""` overwrite of `main.tona` across `/api/agent/chat`,
//!    `/api/vibe/command` (`LoadScript`), and `/api/vibe/render`, cleanly distinguished from
//!    `code: None` (omitted -> preserve existing session source).

#![cfg(feature = "server")]

use std::{
    fmt::Write as _,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use tonalang::{
    compile,
    ffi_clip_derivation::{
        derive_arrangement_slice, extract_all_tracks_clips_from_source_with_samples,
        extract_clips_from_source_for_track,
    },
    lens::{extract_document_lens, extract_document_lens_with_compile_result},
    parser::parse_script,
    runtime::AudioRuntime,
};

const OFFLINE_SAMPLE_RATE_HZ: f32 = 48_000.0;

fn compute_stereo_rms(left: &[f32], right: &[f32]) -> f64 {
    let n = left.len().min(right.len());
    if n == 0 {
        return 0.0;
    }
    let mut sum_sq = 0.0_f64;
    for i in 0..n {
        let l = f64::from(left[i]);
        let r = f64::from(right[i]);
        sum_sq += f64::midpoint(l * l, r * r);
    }
    (sum_sq / (n as f64)).sqrt()
}

fn render_script_rms(source: &str, duration_secs: f32) -> (tonalang::types::CompiledGraph, f64) {
    let compiled = compile(source);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|d| d.severity != tonalang::types::constants::SEVERITY_ERROR),
        "expected error-free compilation, got diagnostics: {:?}\nsource:\n{source}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph must be present");
    let mut runtime = AudioRuntime::new(OFFLINE_SAMPLE_RATE_HZ);
    runtime.load_graph(graph.clone(), false);
    let (left, right) = runtime.render_offline(duration_secs);
    let rms = compute_stereo_rms(&left, &right);
    (graph, rms)
}

#[test]
fn test_m41_10c_empty_song_block_plays_ui_added_intro_tracks_while_scheduled_song_isolates_verse() {
    // 1. Explicit empty `song {}` alongside UI-added `#intro { ... }` MUST play `#intro` audibly!
    let intro_with_empty_song = "\
bpm: 120
kick = Drum(#kick, punch: 0.9)
hats = Drum(#hat_closed, decay: 60ms)

#intro 1bar {
    kick [X _ X _  X _ X _  X _ X _  X _ X _]
    hats [x x x x  x x x x  x x x x  x x x x]
}

song {
}
";
    let (intro_graph, intro_rms) = render_script_rms(intro_with_empty_song, 2.0);
    assert!(
        intro_rms > 0.01,
        "empty `song {{}}` must play UI-added `#intro` tracks audibly (expected rms > 0.01, got {intro_rms})"
    );
    assert!(
        intro_graph
            .events
            .iter()
            .any(|e| e.target_id == "kick" && e.event_type == "note_on"),
        "expected scheduled kick note_on events for `#intro` + empty `song {{}}`"
    );

    // 2. `song { meter 1: 3/4 }` with 0 scheduled section/clip rows MUST play `#intro` AND honor `meter`!
    let intro_with_meter_only_song = "\
bpm: 120
kick = Drum(#kick, punch: 0.9)

#intro 1bar {
    kick [X _ X _  X _ X _  X _ X _]
}

song {
    meter  1: 3/4
}
";
    let (meter_graph, meter_rms) = render_script_rms(intro_with_meter_only_song, 1.5);
    assert!(
        meter_rms > 0.01,
        "`song {{ meter 1: 3/4 }}` with 0 section/clip placements must still play `#intro` (got rms={meter_rms})"
    );
    assert!(
        meter_graph.events.iter().any(|e| {
            e.params.get("parameter").and_then(|v| v.as_str()) == Some("meter")
                && e.params.get("numerator").and_then(|v| v.as_u64()) == Some(3)
                && e.params.get("denominator").and_then(|v| v.as_u64()) == Some(4)
        }),
        "meter header inside `song {{}}` must still schedule master meter automation: {:?}",
        meter_graph.events
    );

    // 3. Non-empty `song { 1 #verse }` MUST play ONLY `#verse` and keep unscheduled `#unused` silent!
    let scheduled_verse_vs_unused = "\
bpm: 120
kick = Drum(#kick, punch: 0.95)
hats = Drum(#hat_closed, decay: 55ms)

#unused 1bar {
    kick [X X X X  X X X X  X X X X  X X X X]
}

#verse 1bar {
    hats [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
}

song {
    1 #verse
}
";
    let (verse_graph, verse_rms) = render_script_rms(scheduled_verse_vs_unused, 2.0);
    assert!(
        verse_rms > 0.001,
        "scheduled `#verse` must render audibly (got rms={verse_rms})"
    );
    assert!(
        !verse_graph.events.iter().any(|e| e.target_id == "kick"),
        "unscheduled `#unused` kick must emit 0 events when `song {{ 1 #verse }}` is non-empty"
    );

    let silent_verse_with_loud_unused = "\
bpm: 120
kick = Drum(#kick, punch: 0.95)

#unused 1bar {
    kick [X X X X  X X X X  X X X X  X X X X]
}

#verse 1bar {
}

song {
    1 #verse
}
";
    let (_silent_graph, silent_rms) = render_script_rms(silent_verse_with_loud_unused, 2.0);
    assert!(
        silent_rms < 1.0e-6,
        "non-empty `song {{ 1 #verse }}` referencing empty `#verse {{}}` must keep `#unused` completely silent, got rms={silent_rms}"
    );
}

#[test]
fn test_m41_10c_honest_empty_sections_emit_zero_fake_fallback_clip_cards() {
    let source = "\
bpm: 128
kick = Drum(#kick)

#intro 2bars {
    kick [x x _ x]
}

#groove 2bars {
}

#drop 4bars {
}

song {
    1 #intro
    3 #groove
    5 #drop
}
";
    let compiled = compile(source);
    let lens = extract_document_lens_with_compile_result(source, &compiled);
    let ast = parse_script(source).expect("valid AST");
    let maybe_sb = ast.body.iter().find_map(|s| match s {
        tonalang::types::ast::Statement::Song(sb) => Some(sb),
        _ => None,
    });

    let single_clips =
        extract_clips_from_source_for_track("kick", source, &lens, compiled.graph.as_ref());
    assert_eq!(
        single_clips.len(),
        1,
        "empty `#groove {{}}` and `#drop {{}}` must emit 0 fake fallback clip cards: {single_clips:?}"
    );
    assert_eq!(single_clips[0].label, "#intro · kick [x x _ x]");

    let batched = extract_all_tracks_clips_from_source_with_samples(
        &[String::from("kick")],
        source,
        &lens,
        compiled.graph.as_ref(),
        maybe_sb,
        |_| None,
    );
    assert_eq!(batched.len(), 1);
    assert_eq!(
        batched[0].1.len(),
        1,
        "batched clip derivation must emit 0 fake `#groove`/`#drop` fallback clips: {:?}",
        batched[0].1
    );

    let slice = derive_arrangement_slice(source, &ast);
    assert_eq!(slice.sections.len(), 3);
    assert_eq!(
        slice.clips.len(),
        1,
        "ArrangementSlice must emit 0 fake clip items for empty `#groove {{}}` / `#drop {{}}`: {:?}",
        slice.clips
    );
    assert_eq!(slice.clips[0].label, "#intro · kick");

    // Without `song {}`: sequential fallback must ALSO skip empty `#groove {}` & `#drop {}`.
    let no_song_src = "\
bpm: 128
kick = Drum(#kick)

#intro 2bars {
    kick [x x _ x]
}

#groove 2bars {
}

#drop 4bars {
}
";
    let no_song_lens = extract_document_lens(no_song_src);
    let no_song_ast = parse_script(no_song_src).expect("valid AST without song");
    let no_song_clips =
        extract_clips_from_source_for_track("kick", no_song_src, &no_song_lens, None);
    assert_eq!(no_song_clips.len(), 1);
    assert_eq!(no_song_clips[0].label, "#intro · kick [x x _ x]");
    let no_song_slice = derive_arrangement_slice(no_song_src, &no_song_ast);
    assert_eq!(no_song_slice.sections.len(), 3);
    assert_eq!(no_song_slice.clips.len(), 1);

    // Top-level un-sectioned pattern (no `#section` blocks) must still materialize `kick_loop`.
    let top_only = "bpm: 124\nkick = Drum(#kick)\nkick [x _ x _]\n";
    let top_res = compile(top_only);
    let top_lens = extract_document_lens_with_compile_result(top_only, &top_res);
    let top_clips =
        extract_clips_from_source_for_track("kick", top_only, &top_lens, top_res.graph.as_ref());
    assert_eq!(top_clips.len(), 1);
    assert_eq!(top_clips[0].clip_id, "kick_loop");

    // Global top-level bed alongside empty `#groove 2bars {}` plays continuously, so clip is honest.
    let global_bed = "\
bpm: 124
kick = Drum(#kick)
kick [x _ x _]

#groove 2bars {
}

song {
    1 #groove
}
";
    let bed_res = compile(global_bed);
    let bed_lens = extract_document_lens_with_compile_result(global_bed, &bed_res);
    let bed_clips =
        extract_clips_from_source_for_track("kick", global_bed, &bed_lens, bed_res.graph.as_ref());
    assert_eq!(bed_clips.len(), 1);
    assert_eq!(bed_clips[0].clip_id, "kick_groove");
}

struct ServerGuard {
    child: Child,
    port: u16,
    storage_dir: PathBuf,
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        match self.child.kill() {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::InvalidInput => {}
            Err(err) => eprintln!("kill tona-server in Drop failed: {err}"),
        }
        if let Err(err) = self.child.wait() {
            eprintln!("wait tona-server in Drop failed: {err}");
        }
        if self.storage_dir.exists()
            && let Err(err) = std::fs::remove_dir_all(&self.storage_dir)
        {
            eprintln!("remove test storage_dir in Drop failed: {err}");
        }
    }
}

struct MockLlmGuard {
    stop: Arc<AtomicBool>,
    port: u16,
    handle: Option<JoinHandle<()>>,
}

impl Drop for MockLlmGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        match TcpStream::connect(("127.0.0.1", self.port)) {
            Ok(mut wake) => {
                if let Err(err) = wake.write_all(b"GET / HTTP/1.1\r\n\r\n") {
                    eprintln!("wake write notice: {err}");
                }
            }
            Err(err) => {
                eprintln!("wake connect notice: {err}");
            }
        }
        if let Some(h) = self.handle.take()
            && let Err(err) = h.join()
        {
            eprintln!("mock llm join notice: {err:?}");
        }
    }
}

fn spawn_mock_sse_llm() -> MockLlmGuard {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock llm port");
    let port = listener.local_addr().expect("mock llm local addr").port();
    listener
        .set_nonblocking(true)
        .expect("set_nonblocking on mock llm listener");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let handle = thread::spawn(move || {
        while !stop_bg.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    if stop_bg.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Err(err) = stream.set_read_timeout(Some(Duration::from_millis(500))) {
                        eprintln!("mock llm read timeout err: {err}");
                    }
                    let mut req_buf = [0_u8; 8192];
                    if let Err(err) = stream.read(&mut req_buf) {
                        eprintln!("mock llm read notice: {err}");
                    }
                    let sse_body = concat!(
                        "event: response.output_text.delta\n",
                        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Ready.\"}\n\n",
                        "event: response.completed\n",
                        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\"}}\n\n"
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse_body}",
                        sse_body.len()
                    );
                    if let Err(err) = stream.write_all(resp.as_bytes()) {
                        eprintln!("mock llm write notice: {err}");
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(15));
                }
                Err(err) => {
                    eprintln!("mock llm accept error: {err}");
                    break;
                }
            }
        }
    });
    MockLlmGuard {
        stop,
        port,
        handle: Some(handle),
    }
}

fn spawn_tona_server(llm_endpoint: &str) -> ServerGuard {
    for _ in 0..8 {
        let port = TcpListener::bind("127.0.0.1:0")
            .expect("bind ephemeral port")
            .local_addr()
            .expect("local addr")
            .port();
        let storage_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("m41_10c_srv_{}_{port}", std::process::id()));
        std::fs::create_dir_all(&storage_dir).expect("create storage_dir");
        let child = Command::new(env!("CARGO_BIN_EXE_tona-server"))
            .env("TONA_STORAGE_DIR", &storage_dir)
            .env("TONA_LLM_ENDPOINT", llm_endpoint)
            .env_remove("TONA_SERVER_AUTH_TOKEN")
            .args(["--port", &port.to_string(), "--host", "127.0.0.1"])
            .spawn()
            .expect("spawn tona-server");
        let mut guard = ServerGuard {
            child,
            port,
            storage_dir,
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut s) => {
                    let req =
                        b"GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
                    match s.write_all(req) {
                        Ok(()) => {
                            let mut out = String::new();
                            match s.read_to_string(&mut out) {
                                Ok(n) if n > 0 && out.contains("200") => return guard,
                                Ok(_) => {}
                                Err(err) => {
                                    eprintln!("startup health read retry: {err}");
                                }
                            }
                        }
                        Err(err) => {
                            eprintln!("startup health write retry: {err}");
                            thread::sleep(Duration::from_millis(40));
                            continue;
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
                Err(err) => panic!("unexpected connect error while waiting for tona-server: {err}"),
            }
            match guard.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {}
                Err(err) => panic!("try_wait on tona-server failed: {err}"),
            }
            thread::sleep(Duration::from_millis(40));
        }
    }
    panic!("tona-server failed to start across retry attempts");
}

fn http_json(port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, serde_json::Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to tona-server");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("set_read_timeout");
    let payload = body.unwrap_or("");
    let mut raw_req = String::new();
    write!(
        &mut raw_req,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n"
    )
    .expect("format req line");
    if body.is_some() {
        write!(
            &mut raw_req,
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        )
        .expect("format content headers");
    }
    raw_req.push_str("\r\n");
    raw_req.push_str(payload);
    stream.write_all(raw_req.as_bytes()).expect("write request");

    let mut raw_resp = String::new();
    stream
        .read_to_string(&mut raw_resp)
        .expect("read HTTP response");
    let (hdr_block, body_str) = raw_resp
        .split_once("\r\n\r\n")
        .expect("HTTP header/body split");
    let status_line = hdr_block.lines().next().expect("HTTP status line");
    let code_str = status_line
        .split_whitespace()
        .nth(1)
        .expect("HTTP status code token");
    let status: u16 = code_str.parse().expect("parse HTTP status u16");
    let parsed: serde_json::Value = serde_json::from_str(body_str.trim())
        .unwrap_or_else(|e| panic!("invalid JSON body ({e}): {body_str}"));
    (status, parsed)
}

#[test]
fn test_m41_10c_server_empty_code_overwrites_main_vs_while_none_preserves_session_source() {
    let mock_llm = spawn_mock_sse_llm();
    let endpoint_url = format!("http://127.0.0.1:{}/v1", mock_llm.port);
    let srv = spawn_tona_server(&endpoint_url);

    // 1. Seed session `sess_m41_10c` with an audible script via `LoadScript`.
    let seed_payload = serde_json::json!({
        "cmd": "load_script",
        "code": "bpm: 120\nkick = Drum(#kick, punch: 0.9)\n#intro 1bar {\n    kick [X _ X _  X _ X _]\n}\n",
        "quantized": true,
        "session_id": "sess_m41_10c"
    })
    .to_string();
    let (st_seed, _) = http_json(
        srv.port,
        "POST",
        "/api/vibe/command?session_id=sess_m41_10c",
        Some(&seed_payload),
    );
    assert_eq!(st_seed, 200);

    // 2. `/api/vibe/render` with omitted `code` (`None`) renders the active session (`peak > 0.05`),
    //    whereas explicit `"code": ""` (`Some("")`) renders silent empty override (`peak == 0.0`).
    let (st_r1, render_none) = http_json(
        srv.port,
        "POST",
        "/api/vibe/render",
        Some(r#"{"session_id":"sess_m41_10c","duration":0.5}"#),
    );
    assert_eq!(st_r1, 200);
    assert!(
        render_none["peak"].as_f64().expect("peak f64") > 0.05,
        "omitted `code` must render active session audio: {render_none}"
    );

    let (st_r2, render_empty) = http_json(
        srv.port,
        "POST",
        "/api/vibe/render",
        Some(r#"{"session_id":"sess_m41_10c","code":"","duration":0.5}"#),
    );
    assert_eq!(st_r2, 200);
    assert_eq!(render_empty["events_count"], 0);
    assert!(
        render_empty["peak"].as_f64().expect("peak f64") < 1.0e-6,
        "explicit `\"code\": \"\"` in `/api/vibe/render` must render silent empty script: {render_empty}"
    );

    // 3. `/api/agent/chat` with omitted `code` (`None`) preserves existing session `main.tona`.
    let chat_omitted = serde_json::json!({
        "prompt": "check current session",
        "session_id": "sess_m41_10c",
        "model": "mock-local"
    })
    .to_string();
    let (st_c1, _) = http_json(srv.port, "POST", "/api/agent/chat", Some(&chat_omitted));
    assert!(matches!(st_c1, 200 | 502));

    let (_, state_after_none) = http_json(
        srv.port,
        "POST",
        "/api/vibe/command?session_id=sess_m41_10c",
        Some(r#"{"cmd":"get_studio_state"}"#),
    );
    assert!(
        state_after_none["code"]
            .as_str()
            .expect("code str")
            .contains("kick = Drum(#kick"),
        "omitted `code` on `/api/agent/chat` must keep existing session `main.tona`: {state_after_none}"
    );

    // 4. `/api/agent/chat` with explicit `"code": ""` (`Some("")`) MUST overwrite `main.tona` with `""`!
    let chat_empty_code = serde_json::json!({
        "prompt": "I cleared the buffer",
        "code": "",
        "session_id": "sess_m41_10c",
        "model": "mock-local"
    })
    .to_string();
    let (st_c2, _) = http_json(srv.port, "POST", "/api/agent/chat", Some(&chat_empty_code));
    assert!(matches!(st_c2, 200 | 502));

    let (_, state_after_clear) = http_json(
        srv.port,
        "POST",
        "/api/vibe/command?session_id=sess_m41_10c",
        Some(r#"{"cmd":"get_studio_state"}"#),
    );
    assert_eq!(
        state_after_clear["code"].as_str(),
        Some(""),
        "explicit `\"code\": \"\"` on `/api/agent/chat` must overwrite studio `main.tona` with `\"\"`"
    );
    let (st_collab, collab_view) = http_json(srv.port, "GET", "/api/sessions/sess_m41_10c", None);
    assert_eq!(st_collab, 200);
    let collab_src = collab_view["source"]
        .as_str()
        .or_else(|| collab_view["session"]["source"].as_str());
    assert_eq!(
        collab_src,
        Some(""),
        "explicit `\"code\": \"\"` on `/api/agent/chat` must overwrite collab `main.tona` with `\"\"`: {collab_view}"
    );

    // 5. Re-seed and verify `LoadScript { code: "" }` on `/api/vibe/command` also clears `main.tona` to `""`.
    let (st_reseed, _) = http_json(
        srv.port,
        "POST",
        "/api/vibe/command?session_id=sess_m41_10c",
        Some(&seed_payload),
    );
    assert_eq!(st_reseed, 200);
    let (st_clear_cmd, clear_cmd_resp) = http_json(
        srv.port,
        "POST",
        "/api/vibe/command?session_id=sess_m41_10c",
        Some(r#"{"cmd":"load_script","code":"","quantized":true,"session_id":"sess_m41_10c"}"#),
    );
    assert_eq!(st_clear_cmd, 200);
    assert_eq!(clear_cmd_resp["code"].as_str(), Some(""));
    let (_, collab_after_cmd_clear) =
        http_json(srv.port, "GET", "/api/sessions/sess_m41_10c", None);
    assert_eq!(
        collab_after_cmd_clear["source"].as_str(),
        Some(""),
        "LoadScript with `code: \"\"` must also clear collab `source` to `\"\"`"
    );
}
