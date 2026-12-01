//! Integration tests for `M38.2`:
//! 1. `WarpMode::parse("false") == WarpMode::Off` and unwarped `calculate_clip_time_stretch`,
//! 2. Real `// role_lock:` enforcement in `CollabSessionManager::apply_surgical_edit` and `StudioCore::apply_intent`,
//! 3. `// sampler_bounds:` directive hydration into compiled `Sampler` nodes and audible PCM trimming/fading,
//! 4. Brand-free `STANDARD_DRUM_KITS` on `GET /api/samples` in `tona-server`.

#![cfg(feature = "server")]

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

use tempfile::tempdir;
use tonalang::{
    collab::{
        CollabServerEvent, CollabSessionManager, SessionRejectReason, SessionStorageBackend,
        SurgicalSpanEditOp,
    },
    compile,
    evaluator::{Evaluator, audio_tracks::WarpMode},
    lens::workspace::{
        SamplerBoundsDirective, TrackRoleLockDirective, parse_sampler_bounds_directives,
        parse_track_role_locks, set_sampler_bounds_in_source, set_track_role_lock_in_source,
        track_role_lock_for,
    },
    runtime::AudioRuntime,
};

const SR: f32 = 44_100.0;

fn chop4_asset_path() -> String {
    format!("{}/tests/assets/chop4.wav", env!("CARGO_MANIFEST_DIR"))
}

fn rms(buf: &[f32]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt()
}

fn goertzel(buf: &[f32], sr: f32, freq_hz: f64) -> f64 {
    let coeff = 2.0 * (2.0 * core::f64::consts::PI * freq_hz / f64::from(sr)).cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &x in buf {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    s1 * s1 + s2 * s2 - coeff * s1 * s2
}

fn dominant_freq(buf: &[f32]) -> f64 {
    let mut best_f = 0.0;
    let mut best_p = f64::NEG_INFINITY;
    for k in 30..=960 {
        let f = f64::from(k) * 5.0;
        let p = goertzel(buf, SR, f);
        if p > best_p {
            best_p = p;
            best_f = f;
        }
    }
    best_f
}

struct ServerProcessGuard {
    child: Child,
    port: u16,
    storage_dir: PathBuf,
}

impl Drop for ServerProcessGuard {
    fn drop(&mut self) {
        if let Err(err) = self.child.kill() {
            eprintln!("Warning killing tona-server in Drop: {err}");
        }
        if let Err(err) = self.child.wait() {
            eprintln!("Warning waiting on tona-server in Drop: {err}");
        }
        if self.storage_dir.exists()
            && let Err(err) = std::fs::remove_dir_all(&self.storage_dir)
        {
            eprintln!("Warning removing test storage_dir in Drop: {err}");
        }
    }
}

fn spawn_test_tona_server() -> ServerProcessGuard {
    for _ in 0..8 {
        let port = TcpListener::bind("127.0.0.1:0")
            .expect("bind ephemeral port")
            .local_addr()
            .expect("ephemeral local_addr")
            .port();
        let storage_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("m38_2_srv_{}_{port}", std::process::id()));
        std::fs::create_dir_all(&storage_dir).expect("create storage_dir");
        let child = Command::new(env!("CARGO_BIN_EXE_tona-server"))
            .env("TONA_STORAGE_DIR", &storage_dir)
            .env_remove("TONA_SERVER_AUTH_TOKEN")
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .spawn()
            .expect("spawn tona-server");
        let guard = ServerProcessGuard {
            child,
            port,
            storage_dir,
        };
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut stream) => {
                    let probe =
                        b"GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
                    match stream.write_all(probe) {
                        Ok(()) => {
                            let mut buf = [0_u8; 128];
                            match stream.read(&mut buf) {
                                Ok(n) if n > 0 => return guard,
                                Ok(_) => {}
                                Err(err) => {
                                    assert_ne!(err.to_string(), "");
                                }
                            }
                        }
                        Err(err) => {
                            assert_ne!(err.to_string(), "");
                        }
                    }
                }
                Err(err) => {
                    assert_ne!(err.to_string(), "");
                }
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
    panic!("Failed to start tona-server within timeout");
}

fn decode_chunked_body(raw_body: &str) -> String {
    let mut rest = raw_body;
    let mut out = String::new();
    while let Some((len_hex, after_len)) = rest.split_once("\r\n") {
        let trimmed = len_hex.split(';').next().unwrap_or(len_hex).trim();
        let Ok(chunk_len) = usize::from_str_radix(trimmed, 16) else {
            return String::from(raw_body);
        };
        if chunk_len == 0 {
            break;
        }
        let Some(chunk) = after_len.get(..chunk_len) else {
            return String::from(raw_body);
        };
        out.push_str(chunk);
        rest = after_len
            .get(chunk_len..)
            .and_then(|tail| tail.strip_prefix("\r\n"))
            .unwrap_or("");
    }
    out
}

fn http_get_body(port: u16, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to tona-server");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("set_read_timeout");
    let req = format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).expect("write GET request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read HTTP response");
    let text = String::from_utf8(raw).expect("UTF-8 HTTP response");
    let (headers, body) = text.split_once("\r\n\r\n").expect("HTTP header/body split");
    let status_line = headers.lines().next().expect("HTTP status line");
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .expect("HTTP status code token")
        .parse::<u16>()
        .expect("valid u16 status code");
    let is_chunked = headers.lines().any(|line| {
        line.to_ascii_lowercase().starts_with("transfer-encoding:")
            && line.to_ascii_lowercase().contains("chunked")
    });
    let decoded_body = if is_chunked {
        decode_chunked_body(body)
    } else {
        String::from(body)
    };
    (status_code, decoded_body)
}

#[test]
fn test_m38_2_warp_mode_parse_false_and_unwarped_clip_time_stretch() {
    assert_eq!(WarpMode::parse("false"), WarpMode::Off);
    assert_eq!(WarpMode::parse("FALSE"), WarpMode::Off);
    assert_eq!(WarpMode::parse("0"), WarpMode::Off);
    assert_eq!(WarpMode::parse("off"), WarpMode::Off);
    assert_eq!(WarpMode::parse("#off"), WarpMode::Off);
    assert_eq!(WarpMode::parse("none"), WarpMode::Off);
    assert_eq!(WarpMode::parse("#beats"), WarpMode::Beats);
    assert_eq!(WarpMode::parse("#complex"), WarpMode::Complex);
    assert_eq!(WarpMode::parse("#complex_pro"), WarpMode::ComplexPro);

    let evaluator = Evaluator::new();
    let unwarped = evaluator.calculate_clip_time_stretch(120.0, 90.0, 4.0, "false");
    assert!(
        (unwarped.playback_rate - 1.0).abs() < 1e-9,
        "warp='false' must keep native playback_rate=1.0, got {}",
        unwarped.playback_rate
    );
    assert!((unwarped.stretch_ratio - 1.0).abs() < 1e-9);
    assert!((unwarped.effective_beats - 4.0).abs() < 1e-9);

    let warped = evaluator.calculate_clip_time_stretch(120.0, 90.0, 4.0, "#beats");
    assert!((warped.playback_rate - (120.0 / 90.0)).abs() < 1e-9);
    assert!((warped.stretch_ratio - (90.0 / 120.0)).abs() < 1e-9);
}

#[test]
fn test_m38_2_role_lock_enforced_in_collab_session_manager_and_studio_core() {
    let dir = tempdir().expect("create tempdir");
    let storage = SessionStorageBackend::new(dir.path(), None).expect("init storage");
    let manager = CollabSessionManager::new(storage);

    let base_src = "\
bpm: 128
kick = Drum(#kick, punch: 0.60)
lead = PolySynth(waveform: #saw, cutoff: 1000hz)
mix {
    kick 0db
    lead -3db pan: 0.0
}
#intro 2bars {
    kick [x _ _ _]
    lead [C4 E4 G4 B4]
}
";
    let locked_src = set_track_role_lock_in_source(base_src, "lead", "locked");
    let parsed_locks = parse_track_role_locks(&locked_src);
    assert_eq!(
        parsed_locks,
        vec![TrackRoleLockDirective {
            track_id: String::from("lead"),
            role: String::from("locked"),
        }]
    );
    assert_eq!(track_role_lock_for(&parsed_locks, "lead"), Some("locked"));

    let session_view = manager
        .create_or_get_session(
            Some("m382rolelock01"),
            Some("Role Lock Session"),
            Some(&locked_src),
        )
        .expect("create session");
    let base_rev = session_view.revision;

    // 1. Unauthorized edit to `lead` while `// role_lock: lead locked` -> REJECTED!
    let cutoff_start = locked_src.find("1000hz").expect("1000hz in locked_src");
    let cutoff_end = cutoff_start + "1000hz".len();
    let reject_locked = manager
        .apply_surgical_edit(
            "m382rolelock01",
            SurgicalSpanEditOp {
                peer_id: String::from("@bob"),
                base_revision: base_rev,
                start_byte: cutoff_start,
                end_byte: cutoff_end,
                replacement_text: String::from("2400hz"),
                description: String::from("op_bob_locked_lead"),
            },
        )
        .expect("apply_surgical_edit on locked lead");
    assert!(
        matches!(
            reject_locked,
            CollabServerEvent::Reject {
                reason: SessionRejectReason::TrackLockedByPeer {
                    ref track_id,
                    ref owner,
                },
                ..
            } if track_id == "lead" && owner == "locked"
        ),
        "Expected TrackLockedByPeer(lead, locked), got {reject_locked:?}"
    );

    // 2. Edit to unlocked `kick` succeeds cleanly!
    let punch_start = locked_src.find("0.60").expect("0.60 in locked_src");
    let punch_end = punch_start + "0.60".len();
    let kick_applied = manager
        .apply_surgical_edit(
            "m382rolelock01",
            SurgicalSpanEditOp {
                peer_id: String::from("@bob"),
                base_revision: base_rev,
                start_byte: punch_start,
                end_byte: punch_end,
                replacement_text: String::from("0.85"),
                description: String::from("op_bob_kick"),
            },
        )
        .expect("apply_surgical_edit on unlocked kick");
    let (rev_after_kick, src_after_kick) = match kick_applied {
        CollabServerEvent::EditApplied {
            revision, source, ..
        } => (revision, source),
        other => panic!("Expected EditApplied on unlocked kick, got {other:?}"),
    };

    // 3. Updating `// role_lock: lead locked` -> `// role_lock: lead alice` succeeds,
    //    then `@bob` is rejected while `@alice` is authorized!
    let lock_line = "// role_lock: lead locked";
    let lock_start = src_after_kick.find(lock_line).expect("role_lock line");
    let lock_end = lock_start + lock_line.len();
    let set_alice_ev = manager
        .apply_surgical_edit(
            "m382rolelock01",
            SurgicalSpanEditOp {
                peer_id: String::from("@alice"),
                base_revision: rev_after_kick,
                start_byte: lock_start,
                end_byte: lock_end,
                replacement_text: String::from("// role_lock: lead alice"),
                description: String::from("op_lock_to_alice"),
            },
        )
        .expect("update role_lock to alice");
    let (rev_alice_lock, src_alice_lock) = match set_alice_ev {
        CollabServerEvent::EditApplied {
            revision, source, ..
        } => (revision, source),
        other => panic!("Expected EditApplied updating // role_lock:, got {other:?}"),
    };

    let c_start2 = src_alice_lock
        .find("1000hz")
        .expect("1000hz in src_alice_lock");
    let c_end2 = c_start2 + "1000hz".len();
    let bob_rejected = manager
        .apply_surgical_edit(
            "m382rolelock01",
            SurgicalSpanEditOp {
                peer_id: String::from("@bob"),
                base_revision: rev_alice_lock,
                start_byte: c_start2,
                end_byte: c_end2,
                replacement_text: String::from("1800hz"),
                description: String::from("op_bob_vs_alice"),
            },
        )
        .expect("bob edit against alice role_lock");
    assert!(
        matches!(
            bob_rejected,
            CollabServerEvent::Reject {
                reason: SessionRejectReason::TrackLockedByPeer {
                    ref track_id,
                    ref owner,
                },
                ..
            } if track_id == "lead" && owner == "alice"
        ),
        "Expected TrackLockedByPeer(lead, alice) for @bob, got {bob_rejected:?}"
    );

    let alice_allowed = manager
        .apply_surgical_edit(
            "m382rolelock01",
            SurgicalSpanEditOp {
                peer_id: String::from("@alice"),
                base_revision: rev_alice_lock,
                start_byte: c_start2,
                end_byte: c_end2,
                replacement_text: String::from("1800hz"),
                description: String::from("op_alice_authorized"),
            },
        )
        .expect("alice edit on own role_lock");
    assert!(
        matches!(alice_allowed, CollabServerEvent::EditApplied { ref source, .. } if source.contains("1800hz")),
        "Authorized @alice edit must apply cleanly, got {alice_allowed:?}"
    );
}

#[test]
fn test_m38_2_sampler_bounds_directive_hydrates_compiled_sampler_and_shapes_pcm() {
    let base_script = format!(
        "\
bpm: 120
mastering: #raw
automix: false
amen = Sample(\"{}\")
amen -> out
#main 1bar {{
    amen [C4:1bar]
}}
",
        chop4_asset_path()
    );
    let full_bounds_script =
        set_sampler_bounds_in_source(&base_script, "amen", 0.00, 1.00, 0.00, 0.00);
    let cropped_bounds_script =
        set_sampler_bounds_in_source(&base_script, "amen", 0.25, 0.75, 0.05, 0.10);

    let parsed = parse_sampler_bounds_directives(&cropped_bounds_script);
    assert_eq!(
        parsed,
        vec![(
            String::from("amen"),
            SamplerBoundsDirective {
                loop_start: 0.25,
                loop_end: 0.75,
                fade_in: 0.05,
                fade_out: 0.10,
            }
        )]
    );

    let full_graph = compile(&full_bounds_script)
        .graph
        .expect("compile full_bounds_script");
    let cropped_graph = compile(&cropped_bounds_script)
        .graph
        .expect("compile cropped_bounds_script");

    let amen_cfg = cropped_graph.nodes.get("amen").expect("amen Sampler node");
    assert_eq!(
        amen_cfg
            .params
            .get("sample_start")
            .and_then(serde_json::Value::as_f64),
        Some(0.25)
    );
    assert_eq!(
        amen_cfg
            .params
            .get("sample_end")
            .and_then(serde_json::Value::as_f64),
        Some(0.75)
    );
    assert_eq!(
        amen_cfg
            .params
            .get("loop_start")
            .and_then(serde_json::Value::as_f64),
        Some(0.25)
    );
    assert_eq!(
        amen_cfg
            .params
            .get("loop_end")
            .and_then(serde_json::Value::as_f64),
        Some(0.75)
    );
    assert_eq!(
        amen_cfg
            .params
            .get("attack")
            .and_then(serde_json::Value::as_f64),
        Some(0.05)
    );
    assert_eq!(
        amen_cfg
            .params
            .get("release")
            .and_then(serde_json::Value::as_f64),
        Some(0.10)
    );

    let mut rt_full = AudioRuntime::new(SR);
    rt_full.load_graph(full_graph, false);
    let (pcm_full, _) = rt_full.render_offline(1.0);

    let mut rt_cropped = AudioRuntime::new(SR);
    rt_cropped.load_graph(cropped_graph, false);
    let (pcm_cropped, _) = rt_cropped.render_offline(1.0);

    // chop4.wav has 4 segments of 0.25 s each: [0..0.25s = 300 Hz, 0.25..0.50s = 700 Hz, 0.50..0.75s = 1500 Hz, 0.75..1.00s = 3300 Hz].
    // With `loop=0.00..1.00`, the first 0.25 s window plays the 300 Hz segment, and 0.75..0.95 s plays the 3300 Hz segment.
    // With `loop=0.25..0.75 fade=0.05..0.10`, playback starts at 0.25 (700 Hz segment!) with a 50 ms attack fade,
    // and ends after 0.50 s of audio (silent in 0.75..0.95 s)!
    let win_first = (0.06 * SR) as usize..(0.22 * SR) as usize;
    let freq_full_first = dominant_freq(&pcm_full[win_first.clone()]);
    let freq_cropped_first = dominant_freq(&pcm_cropped[win_first]);
    assert!(
        (240.0..=420.0).contains(&freq_full_first),
        "0.00..1.00 bounds should start on 300 Hz segment, got {freq_full_first} Hz"
    );
    assert!(
        (560.0..=980.0).contains(&freq_cropped_first),
        "0.25..0.75 bounds should start on 700 Hz segment, got {freq_cropped_first} Hz"
    );

    let tail_win = (0.78 * SR) as usize..(0.96 * SR) as usize;
    let full_tail_rms = rms(&pcm_full[tail_win.clone()]);
    let cropped_tail_rms = rms(&pcm_cropped[tail_win]);
    assert!(
        full_tail_rms > 0.02 && cropped_tail_rms < full_tail_rms * 0.15,
        "0.25..0.75 bounds must stop at sample_end=0.75 (0.50 s elapsed), got full_tail_rms={full_tail_rms}, cropped_tail_rms={cropped_tail_rms}"
    );
}

#[test]
fn test_m38_2_standard_drum_kits_on_api_samples_are_100_percent_brand_free() {
    let srv = spawn_test_tona_server();
    let (status, body) = http_get_body(srv.port, "/api/samples");
    assert_eq!(status, 200, "GET /api/samples must return 200 OK");

    let parsed: serde_json::Value = serde_json::from_str(&body).expect("valid /api/samples JSON");
    let kits = parsed["kits"]
        .as_array()
        .expect("/api/samples must include kits array");
    assert!(
        kits.len() >= 5,
        "Expected standard drum kits in /api/samples"
    );

    let kit_808 = kits
        .iter()
        .find(|k| k["id"].as_str() == Some("808"))
        .expect("kit id '808' preserved for backwards compatibility");
    let kit_909 = kits
        .iter()
        .find(|k| k["id"].as_str() == Some("909"))
        .expect("kit id '909' preserved for backwards compatibility");
    assert_eq!(kit_808["name"].as_str(), Some("Sub-Boom Analog Kit"));
    assert_eq!(kit_909["name"].as_str(), Some("Punchy Dance Kit"));

    let kits_json_lower = serde_json::to_string(kits)
        .expect("serialize kits")
        .to_ascii_lowercase();
    for forbidden in ["roland", "tr-808", "tr-909"] {
        assert!(
            !kits_json_lower.contains(forbidden),
            "STANDARD_DRUM_KITS must contain zero '{forbidden}' brand strings, got: {kits_json_lower}"
        );
    }
}
