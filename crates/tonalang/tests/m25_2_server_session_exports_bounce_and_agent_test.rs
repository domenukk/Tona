//! `M25.2` end-to-end integration tests:
//! (a) `.tona` v3 `UncompressedPcm` import hydration into `state.runtime.sample_bank`
//! (b) `BounceInPlace` seeded with `sample_bank` + existing `mix { }` row without `DuplicateMixRow`
//! (c) `#s=<hash>` (`X-Tona-Session-Id`) HTTP + `/ws/session/<hash>` `CollabSessionManager` sync across
//!     `/api/vibe/command`, `/api/samples/upload`, and `/api/vibe/render` with `default00001` isolation
//! (d) Multi-file Co-Producer workspace preservation (`tracks/*.tona`, `rev`, `AgentTaskMode`),
//!     `join_lane_files` recomposition, and `StudioBridgeResponse::AgentReply.proposed_patches`
//! (e) Single-file `LoadScript` -> `.mid` & `.als` multi-track export & zero-warning re-import

#![cfg(feature = "server")]

use std::{
    fmt::Write as _,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use tonalang::{
    agent_tools::{
        ProposedAgentPatch, StudioWorkspaceState, WorkspaceToolSessionHandle,
        get_active_workspace_state, get_staged_workspace_patches, sync_thread_workspace_session,
    },
    collab::{CollabClientMessage, CollabServerEvent, SurgicalSpanEditOp},
    compile, compile_with_base_dir,
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_offline_render::parse_ableton_als_to_source,
    ffi_studio_state::StudioDomainEvent,
    prompts::{AgentTaskMode, render_coproducer_system_prompt},
    workspace::{
        LaneWorkspace, TonaBundleCompression, TonaBundleReader, import_midi_smf_to_workspace,
        join_lane_files,
    },
};
use tungstenite::Message;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempTargetDir {
    path: PathBuf,
}

impl TempTargetDir {
    fn new(slug: &str) -> Self {
        let raw_target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let repo_target = match raw_target.canonicalize() {
            Ok(canon) => canon,
            Err(err) => {
                std::fs::create_dir_all(&raw_target).unwrap_or_else(|mkdir_err| {
                    panic!("Failed to create target dir after canonicalize ({err}): {mkdir_err}")
                });
                raw_target
            }
        };
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = repo_target.join(format!("m25_2_test_{slug}_{pid}_{seq}"));
        if path.exists()
            && let Err(err) = std::fs::remove_dir_all(&path)
        {
            panic!(
                "Failed to clean stale test directory '{}': {err}",
                path.display()
            );
        }
        std::fs::create_dir_all(&path)
            .unwrap_or_else(|e| panic!("Failed to create '{}': {e}", path.display()));
        Self { path }
    }
}

impl Drop for TempTargetDir {
    fn drop(&mut self) {
        if self.path.exists()
            && let Err(err) = std::fs::remove_dir_all(&self.path)
        {
            eprintln!(
                "Warning: failed to remove TempTargetDir '{}': {err}",
                self.path.display()
            );
        }
    }
}

/// Builds a canonical 16-bit mono PCM RIFF `.wav` buffer containing a pure sine wave at `freq_hz`.
fn build_pcm16_mono_sine_wav(
    sample_rate: u32,
    num_frames: usize,
    freq_hz: f32,
    amplitude: f32,
) -> Vec<u8> {
    let data_bytes = (num_frames * 2) as u32;
    let riff_size = 36_u32.saturating_add(data_bytes);
    let byte_rate = sample_rate.saturating_mul(2);
    let mut wav = Vec::with_capacity(44 + num_frames * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1_u16.to_le_bytes()); // Mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes()); // block_align
    wav.extend_from_slice(&16_u16.to_le_bytes()); // bits_per_sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    let sr = sample_rate as f32;
    let clamped_amp = amplitude.clamp(0.0, 0.99);
    for i in 0..num_frames {
        let phase = 2.0 * core::f32::consts::PI * freq_hz * (i as f32) / sr;
        let sample = (phase.sin() * clamped_amp * 32_767.0).round() as i16;
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

/// Computes normalized Goertzel spectral magnitude squared at `target_freq_hz` over `samples`.
fn goertzel_power(samples: &[f32], sample_rate: f32, target_freq_hz: f32) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let omega = 2.0 * core::f64::consts::PI * f64::from(target_freq_hz) / f64::from(sample_rate);
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0_f64;
    let mut s_prev2 = 0.0_f64;
    for &x in samples {
        let s = f64::from(x) + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let power = s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2;
    let norm = (samples.len() as f64) * (samples.len() as f64);
    (power / norm).max(0.0)
}

fn peak_abs(samples: &[f32]) -> f32 {
    samples
        .iter()
        .copied()
        .fold(0.0_f32, |acc, v| acc.max(v.abs()))
}

#[test]
fn test_a_tona_v3_import_hydrates_uncompressed_pcm_into_sample_bank() {
    let dir_a = TempTargetDir::new("v3_export_a");
    let dir_b = TempTargetDir::new("v3_import_b");

    let inst_a = TonaNativeStudioInstance::new(44_100.0, dir_a.path.clone())
        .expect("create studio instance A");

    // Pure 997 Hz sine WAV (distinct from any synthesized drum frequencies)
    let wav_bytes = build_pcm16_mono_sine_wav(44_100, 44_100, 997.0, 0.85);
    let load_wav_resp = inst_a.execute_command(StudioBridgeRequest::LoadCustomSampleWav {
        sample_name: String::from("samples/custom_bell_997.wav"),
        wav_bytes,
    });
    assert!(
        matches!(
            load_wav_resp,
            StudioBridgeResponse::WaveformPyramidReady { .. }
        ),
        "Expected WaveformPyramidReady on A, got: {load_wav_resp:?}"
    );

    let script = "\
bpm: 120

bell = Sample(\"samples/custom_bell_997.wav\").slice(4)

#intro 1bar {
    bell [0 1 2 3]
}

song {
    bell 1 #intro
}
";
    let load_script_resp = inst_a.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(script),
        quantized: false,
    });
    match load_script_resp {
        StudioBridgeResponse::DocumentUpdated {
            holding_last_known_good,
            diagnostics,
            ..
        } => {
            assert!(
                !holding_last_known_good && diagnostics.is_empty(),
                "Expected clean compile on A with hydrated sample_bank, got diags={diagnostics:?}"
            );
        }
        other => panic!("Expected DocumentUpdated on A, got: {other:?}"),
    }

    let export_resp = inst_a.execute_command(StudioBridgeRequest::ExportSeekableTonaBundleV3 {
        session_hash: None,
        revision: None,
    });
    let StudioBridgeResponse::TonaBundleV3Exported {
        bundle_bytes,
        toc_entry_count,
    } = export_resp
    else {
        panic!("Expected TonaBundleV3Exported from A");
    };
    assert!(
        toc_entry_count >= 3,
        "Expected main.tona + project.json + UncompressedPcm entry, got {toc_entry_count}"
    );
    let reader = TonaBundleReader::open(&bundle_bytes).expect("open .tona v3 reader");
    assert!(
        reader
            .index
            .entries
            .iter()
            .any(|e| e.compression == TonaBundleCompression::UncompressedPcm),
        "Expected UncompressedPcm entry in .tona v3 TOC"
    );

    // Import into fresh instance B in an isolated empty directory
    let inst_b = TonaNativeStudioInstance::new(44_100.0, dir_b.path.clone())
        .expect("create studio instance B");
    let import_resp =
        inst_b.execute_command(StudioBridgeRequest::ImportSeekableTonaBundleV3 { bundle_bytes });
    match import_resp {
        StudioBridgeResponse::DocumentUpdated {
            holding_last_known_good,
            diagnostics,
            ..
        } => {
            assert!(
                !holding_last_known_good && diagnostics.is_empty(),
                "Expected clean import on B without MissingSampleFile, got diags={diagnostics:?}"
            );
        }
        other => panic!("Expected DocumentUpdated on B import, got: {other:?}"),
    }

    let render_resp = inst_b.execute_command(StudioBridgeRequest::RenderOfflineAudio {
        duration_seconds: Some(1.0),
        track_id: None,
        bit_depth: Some(16),
        sample_rate: Some(44_100),
        start_beat: Some(0.0),
        end_beat: Some(2.0),
        section_name: None,
    });
    let StudioBridgeResponse::OfflineAudioRendered { left, right, .. } = render_resp else {
        panic!("Expected OfflineAudioRendered from B");
    };
    let peak = peak_abs(&left).max(peak_abs(&right));
    assert!(
        peak > 0.05,
        "Expected audible PCM from imported .tona v3 UncompressedPcm entry on B, got peak={peak}"
    );
    let p_997 = goertzel_power(&left[..22_050], 44_100.0, 997.0);
    let p_311 = goertzel_power(&left[..22_050], 44_100.0, 311.0);
    assert!(
        p_997 > p_311 * 20.0 && p_997 > 1e-5,
        "Expected hydrated 997 Hz PCM energy ({p_997:.3e}) to dominate 311 Hz ({p_311:.3e})"
    );
}

#[test]
fn test_b_bounce_in_place_with_sample_bank_and_existing_mix_row() {
    let dir = TempTargetDir::new("bounce_mix_row");
    let inst =
        TonaNativeStudioInstance::new(44_100.0, dir.path.clone()).expect("create studio instance");

    let wav_bytes = build_pcm16_mono_sine_wav(44_100, 44_100, 997.0, 0.85);
    let wav_resp = inst.execute_command(StudioBridgeRequest::LoadCustomSampleWav {
        sample_name: String::from("samples/bounce_src_997.wav"),
        wav_bytes,
    });
    assert!(matches!(
        wav_resp,
        StudioBridgeResponse::WaveformPyramidReady { .. }
    ));

    // Script already contains a `mix { }` row for `bell`
    let script = "\
bpm: 120

bell = Sample(\"samples/bounce_src_997.wav\").slice(4)

#verse 1bar {
    bell [0 1 2 3]
}

song {
    bell 1 #verse
}

mix {
    bell -2db pan: -0.15
}
";
    let load_resp = inst.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(script),
        quantized: false,
    });
    assert!(matches!(
        load_resp,
        StudioBridgeResponse::DocumentUpdated {
            holding_last_known_good: false,
            ..
        }
    ));

    let bounce_resp = inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::BounceInPlace {
            track_id: String::from("bell"),
            start_beat: 0.0,
            duration_beats: 4.0,
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        code: updated_code,
        holding_last_known_good,
        diagnostics,
        ..
    } = bounce_resp
    else {
        panic!("Expected DocumentUpdated from BounceInPlace, got: {bounce_resp:?}");
    };
    assert!(
        !holding_last_known_good && diagnostics.is_empty(),
        "BounceInPlace produced diagnostics={diagnostics:?}\nupdated_code:\n{updated_code}"
    );
    assert!(
        updated_code.contains("bell_audio = Audio()"),
        "Expected bell_audio declaration in:\n{updated_code}"
    );
    assert!(
        updated_code.contains("\"audio/bounce/bell_bar1.wav\""),
        "Expected bounced clip row in:\n{updated_code}"
    );

    // Verify 0 errors and 0 warnings (specifically 0 DuplicateMixRow) when compiling against storage_dir
    let full_compile = compile_with_base_dir(&updated_code, &dir.path);
    let non_sample_diags: Vec<_> = full_compile
        .diagnostics
        .iter()
        .filter(|d| !d.message.contains("bounce_src_997.wav"))
        .collect();
    assert!(
        non_sample_diags.is_empty(),
        "Expected 0 errors and 0 warnings (0 DuplicateMixRow) on bounced script, got: {non_sample_diags:?}\nscript:\n{updated_code}"
    );

    // Count mix rows starting with `bell ` inside `mix { ... }`
    let mix_section = updated_code
        .split("mix {")
        .nth(1)
        .and_then(|s| s.split('}').next())
        .unwrap_or("");
    let bell_mix_rows = mix_section
        .lines()
        .filter(|line| line.split_whitespace().next() == Some("bell"))
        .count();
    assert_eq!(
        bell_mix_rows, 1,
        "Expected exactly 1 mix row for 'bell' (muted in place without DuplicateMixRow), got {bell_mix_rows} in:\n{updated_code}"
    );

    // Render offline audio from the studio instance: original `bell` is muted, so audible 997 Hz
    // audio MUST come from `bell_audio` playing the bounced stem in `sample_bank`!
    let render_resp = inst.execute_command(StudioBridgeRequest::RenderOfflineAudio {
        duration_seconds: Some(1.0),
        track_id: Some(String::from("bell_audio")),
        bit_depth: Some(16),
        sample_rate: Some(44_100),
        start_beat: Some(0.0),
        end_beat: Some(2.0),
        section_name: None,
    });
    let StudioBridgeResponse::OfflineAudioRendered { left, right, .. } = render_resp else {
        panic!("Expected OfflineAudioRendered after BounceInPlace");
    };
    let peak = peak_abs(&left).max(peak_abs(&right));
    assert!(
        peak > 0.05,
        "Expected audible bounced PCM from bell_audio in sample_bank, got peak={peak}"
    );
    let p_997 = goertzel_power(&left[..22_050], 44_100.0, 997.0);
    let p_311 = goertzel_power(&left[..22_050], 44_100.0, 311.0);
    assert!(
        p_997 > p_311 * 20.0 && p_997 > 1e-5,
        "Expected bounced stem 997 Hz energy ({p_997:.3e}) to dominate 311 Hz ({p_311:.3e})"
    );
}

struct ServerGuard {
    child: Child,
    port: u16,
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        if let Err(err) = self.child.kill() {
            eprintln!("Warning: failed to kill tona-server child: {err}");
        }
        if let Err(err) = self.child.wait() {
            eprintln!("Warning: failed to wait on tona-server child: {err}");
        }
    }
}

fn locate_tona_server_binary() -> PathBuf {
    if let Some(path) = std::env::var_os("CARGO_BIN_EXE_tona-server") {
        let p = PathBuf::from(path);
        if p.exists() {
            return p;
        }
    }
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let candidate = repo_root.join("target/debug/tona-server");
    if candidate.exists() {
        return candidate;
    }
    panic!(
        "Could not locate tona-server binary at '{}'; build with `cargo build -p tonalang --bin tona-server --features server`",
        candidate.display()
    );
}

fn spawn_isolated_server(storage_dir: &Path) -> ServerGuard {
    let bin = locate_tona_server_binary();
    for _ in 0..10 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().expect("ephemeral addr").port();
        drop(listener);

        let child = Command::new(&bin)
            .args([
                "--port",
                &port.to_string(),
                "--host",
                "127.0.0.1",
                "--storage-dir",
            ])
            .arg(storage_dir)
            .env("TONA_STORAGE_DIR", storage_dir)
            .env("TONA_SESSION_STORAGE_DIR", storage_dir)
            .spawn()
            .expect("spawn tona-server");

        let mut guard = ServerGuard { child, port };
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut stream) => {
                    let req =
                        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
                    if stream.write_all(req.as_bytes()).is_ok() {
                        let mut buf = [0_u8; 128];
                        match stream.read(&mut buf) {
                            Ok(n) if n > 0 => return guard,
                            Ok(_) => {}
                            Err(err)
                                if matches!(
                                    err.kind(),
                                    std::io::ErrorKind::ConnectionReset
                                        | std::io::ErrorKind::UnexpectedEof
                                        | std::io::ErrorKind::WouldBlock
                                        | std::io::ErrorKind::TimedOut
                                        | std::io::ErrorKind::Interrupted
                                ) => {}
                            Err(err) => {
                                panic!(
                                    "unexpected health read error while waiting for server: {err}"
                                )
                            }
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
            thread::sleep(Duration::from_millis(40));
        }
    }
    panic!("tona-server failed to start on an ephemeral port");
}

fn decode_http_chunked(mut src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    while !src.is_empty() {
        let Some(crlf) = src.windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_hex = std::str::from_utf8(&src[..crlf]).unwrap_or("").trim();
        let size_token = size_hex.split(';').next().unwrap_or("").trim();
        let Ok(chunk_len) = usize::from_str_radix(size_token, 16) else {
            break;
        };
        src = &src[crlf + 2..];
        if chunk_len == 0 {
            break;
        }
        let take = chunk_len.min(src.len());
        out.extend_from_slice(&src[..take]);
        src = &src[take..];
        if src.starts_with(b"\r\n") {
            src = &src[2..];
        }
    }
    out
}

fn raw_http_request(
    port: u16,
    method: &str,
    path: &str,
    body: &[u8],
    headers: &[(&str, &str)],
) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .unwrap_or_else(|e| panic!("connect 127.0.0.1:{port} failed: {e}"));
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        write!(head, "{k}: {v}\r\n").expect("write header");
    }
    head.push_str("\r\n");
    stream
        .write_all(head.as_bytes())
        .expect("write request head");
    if !body.is_empty() {
        stream.write_all(body).expect("write request body");
    }
    let mut resp_bytes = Vec::new();
    stream
        .read_to_end(&mut resp_bytes)
        .expect("read HTTP response");
    let header_end = resp_bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or(resp_bytes.len());
    let status_head = String::from_utf8_lossy(&resp_bytes[..header_end]);
    let raw_body = if header_end + 4 <= resp_bytes.len() {
        &resp_bytes[header_end + 4..]
    } else {
        &[]
    };
    let is_chunked = status_head.lines().any(|line| {
        line.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
        })
    });
    let resp_body = if is_chunked {
        String::from_utf8_lossy(&decode_http_chunked(raw_body)).into_owned()
    } else {
        String::from_utf8_lossy(raw_body).into_owned()
    };
    let status = status_head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .expect("HTTP status code token")
        .parse::<u16>()
        .expect("valid u16 HTTP status code");
    (status, resp_body)
}

#[test]
fn test_c_tona_server_session_hash_sync_upload_render_and_isolation() {
    let storage = TempTargetDir::new("tona_server_sessions");
    let server = spawn_isolated_server(&storage.path);

    // Capture default00001 baseline source before touching session_alpha
    let (def_status_0, def_body_0) = raw_http_request(
        server.port,
        "POST",
        "/api/vibe/command",
        br#"{"cmd":"get_studio_state"}"#,
        &[("Content-Type", "application/json")],
    );
    assert_eq!(
        def_status_0, 200,
        "default00001 initial state: {def_body_0}"
    );
    let def_json_0: serde_json::Value =
        serde_json::from_str(&def_body_0).expect("parse default00001 state");
    let baseline_default_code = def_json_0["code"]
        .as_str()
        .expect("default00001 initial code")
        .to_string();

    // 1. Seed `session_alpha` over WebSocket `/ws/session/session_alpha`
    let ws_url = format!("ws://127.0.0.1:{}/ws/session/session_alpha", server.port);
    let (mut ws, _) = tungstenite::connect(&ws_url).expect("connect /ws/session/session_alpha");

    let join_msg = serde_json::to_string(&CollabClientMessage::Join {
        peer_id: String::from("peer_alpha"),
        display_name: String::from("Alpha Producer"),
        color_hex: String::from("#00E5FF"),
        title: None,
    })
    .expect("serialize Join");
    ws.send(Message::Text(join_msg.into()))
        .expect("send WS Join");

    let mut initial_rev = 1_u64;
    let mut initial_len = 0_usize;
    for _ in 0..6 {
        let msg = ws.read().expect("read WS welcome");
        if let Message::Text(txt) = msg {
            let ev: CollabServerEvent =
                serde_json::from_str(txt.as_str()).expect("parse WS welcome CollabServerEvent");
            if let CollabServerEvent::SessionState { session } = ev {
                initial_rev = session.revision;
                initial_len = session.source.len();
                break;
            }
        }
    }
    assert!(initial_len > 0, "Expected non-empty initial session source");

    let alpha_script = "\
bpm: 120

alpha_smp = Sample(\"alpha_tone_997.wav\").slice(4)

#main 1bar {
    alpha_smp [0 1 2 3]
}

song {
    alpha_smp 1 #main
}
";
    let edit_msg = serde_json::to_string(&CollabClientMessage::SurgicalEdit {
        op: SurgicalSpanEditOp {
            peer_id: String::from("peer_alpha"),
            base_revision: initial_rev,
            start_byte: 0,
            end_byte: initial_len,
            replacement_text: String::from(alpha_script),
            description: String::from("Seed session_alpha script via WS"),
        },
    })
    .expect("serialize SurgicalEdit");
    ws.send(Message::Text(edit_msg.into()))
        .expect("send WS SurgicalEdit");

    let mut edit_confirmed = false;
    for _ in 0..6 {
        let msg = ws.read().expect("read WS EditApplied");
        if let Message::Text(txt) = msg {
            let ev: CollabServerEvent =
                serde_json::from_str(txt.as_str()).expect("parse WS EditApplied CollabServerEvent");
            if let CollabServerEvent::EditApplied { source, .. } = ev {
                assert!(source.contains("alpha_tone_997.wav"));
                edit_confirmed = true;
                break;
            }
        }
    }
    assert!(edit_confirmed, "Expected EditApplied over WS");
    drop(ws);

    // 2. Verify HTTP `/api/vibe/command` with `X-Tona-Session-Id: session_alpha` sees WS-seeded code
    let (alpha_cmd_status, alpha_cmd_body) = raw_http_request(
        server.port,
        "POST",
        "/api/vibe/command",
        br#"{"cmd":"get_studio_state"}"#,
        &[
            ("Content-Type", "application/json"),
            ("X-Tona-Session-Id", "session_alpha"),
        ],
    );
    assert_eq!(alpha_cmd_status, 200);
    let alpha_state_json: serde_json::Value =
        serde_json::from_str(&alpha_cmd_body).expect("parse session_alpha state");
    assert!(
        alpha_state_json["code"]
            .as_str()
            .is_some_and(|c| c.contains("alpha_tone_997.wav")),
        "Expected HTTP GetStudioState to hydrate from CollabSessionManager WS edit, got: {alpha_cmd_body}"
    );

    // 3. Upload custom WAV via `POST /api/samples/upload` scoped to `X-Tona-Session-Id: session_alpha`
    let wav_bytes = build_pcm16_mono_sine_wav(44_100, 44_100, 997.0, 0.85);
    let (up_status, up_body) = raw_http_request(
        server.port,
        "POST",
        "/api/samples/upload?name=alpha_tone_997.wav",
        &wav_bytes,
        &[
            ("Content-Type", "audio/wav"),
            ("X-Tona-Session-Id", "session_alpha"),
        ],
    );
    assert_eq!(up_status, 200, "upload failed: {up_body}");
    let up_json: serde_json::Value = serde_json::from_str(&up_body).expect("parse upload JSON");
    assert_eq!(up_json["status"].as_str(), Some("ok"));
    assert_eq!(up_json["session_id"].as_str(), Some("session_alpha"));

    // 4. Verify `POST /api/vibe/render` with `X-Tona-Session-Id: session_alpha` renders the WS-seeded
    //    script + uploaded WAV audibly (`peak > 0.05`) without needing `code` repeated in the body!
    let (ren_status, ren_body) = raw_http_request(
        server.port,
        "POST",
        "/api/vibe/render",
        br#"{"duration":1.0}"#,
        &[
            ("Content-Type", "application/json"),
            ("X-Tona-Session-Id", "session_alpha"),
        ],
    );
    assert_eq!(ren_status, 200, "session_alpha render failed: {ren_body}");
    let ren_json: serde_json::Value = serde_json::from_str(&ren_body).expect("parse render JSON");
    assert_eq!(ren_json["status"].as_str(), Some("success"));
    assert_eq!(ren_json["session_id"].as_str(), Some("session_alpha"));
    let left_peak = ren_json["left_peak"].as_f64().unwrap_or(0.0);
    let right_peak = ren_json["right_peak"].as_f64().unwrap_or(0.0);
    let max_peak = left_peak.max(right_peak);
    assert!(
        max_peak > 0.05,
        "Expected audible render of uploaded WAV on session_alpha, got peak={max_peak} ({ren_body})"
    );

    // 5. Verify `default00001` was NOT modified by `session_alpha`'s WS edits or sample upload
    let (def_status_1, def_body_1) = raw_http_request(
        server.port,
        "POST",
        "/api/vibe/command",
        br#"{"cmd":"get_studio_state"}"#,
        &[("Content-Type", "application/json")],
    );
    assert_eq!(def_status_1, 200);
    let def_json_1: serde_json::Value =
        serde_json::from_str(&def_body_1).expect("parse default00001 state after alpha");
    let after_default_code = def_json_1["code"]
        .as_str()
        .expect("default00001 code after alpha");
    assert_eq!(
        after_default_code, baseline_default_code,
        "default00001 code must NOT be mutated by session_alpha!"
    );
    assert!(!after_default_code.contains("alpha_tone_997.wav"));

    // Confirm `alpha_tone_997.wav` is NOT leaked into `default00001` (or global `/tmp`)
    let leak_probe = serde_json::json!({
        "code": alpha_script,
        "duration": 0.5,
    });
    let (leak_status, leak_body) = raw_http_request(
        server.port,
        "POST",
        "/api/vibe/render",
        leak_probe.to_string().as_bytes(),
        &[
            ("Content-Type", "application/json"),
            ("X-Tona-Session-Id", "default00001"),
        ],
    );
    assert_eq!(
        leak_status, 400,
        "default00001 must NOT resolve session_alpha's private uploaded sample: {leak_body}"
    );
}

#[test]
fn test_d_multifile_workspace_session_patch_recomposition_and_agent_reply() {
    let single_source = "\
bpm: 126
root: C
scale: #minor

bass = PolySynth(waveform: #saw, cutoff: 320hz)
lead = Saw().lpf(cutoff: 1.6khz)

#drop 1bar {
    bass [C2 _ _ _  C2 _ Eb2 _  G2 _ _ _  Bb1 _ _ _]
    lead [C4 _ Eb4 _  G4 _ Bb4 _  C5 _ Bb4 _  G4 _ Eb4 _]
}

song {
    bass 1 #drop
    lead 1 #drop
}
";
    let lane_ws = tonalang::workspace::lanes::explode_into_lane_files(single_source)
        .expect("explode_into_lane_files on 2-track project");
    let main_vs = lane_ws.main_source.clone();
    let mut ws = StudioWorkspaceState::new(&main_vs, 7);
    for lane in &lane_ws.lanes {
        ws = ws.with_file(&lane.path, &lane.source);
    }
    let orig_bass = ws
        .files
        .get("tracks/bass.tona")
        .expect("exploded tracks/bass.tona")
        .clone();
    let orig_bass_line_count = orig_bass.lines().count();

    let handle = WorkspaceToolSessionHandle::new(ws);
    sync_thread_workspace_session(&handle);

    // Verify shared `Arc` handle preserves `tracks/bass.tona`, `tracks/lead.tona`, and `rev = 7`
    let active_ws = get_active_workspace_state();
    assert_eq!(active_ws.rev, 7);
    assert!(active_ws.files.contains_key("main.tona"));
    assert!(active_ws.files.contains_key("tracks/bass.tona"));
    assert!(active_ws.files.contains_key("tracks/lead.tona"));

    // Verify non-Compose `AgentTaskMode` system prompt rendering
    let sys_prompt =
        render_coproducer_system_prompt(126.0, "C", "minor", AgentTaskMode::Arrange, &main_vs)
            .expect("render Arrange mode prompt");
    assert!(sys_prompt.contains(AgentTaskMode::Arrange.as_str()));

    // Propose a surgical edit on `tracks/bass.tona` at `base_rev = 7` through the shared handle
    let replacement_bass = orig_bass
        .replace("320hz", "640hz")
        .replace("C2 _ _ _", "C2 _ C2 _");
    let patch: ProposedAgentPatch = handle
        .with_workspace_mut(|workspace| {
            workspace.propose_workspace_edit(
                "tracks/bass.tona",
                7,
                1,
                orig_bass_line_count,
                replacement_bass.trim_end_matches('\n'),
                "Open bass filter cutoff to 640hz and tighten 16th groove",
            )
        })
        .expect("propose_workspace_edit on tracks/bass.tona at rev 7");

    assert_eq!(patch.path, "tracks/bass.tona");
    assert_eq!(patch.base_rev, 7);
    assert!(
        patch.diagnostics.is_empty(),
        "expected 0 diagnostics, got: {:?}",
        patch.diagnostics
    );
    assert!(patch.unified_diff.contains("640hz"));

    // Verify thread-local active session sees the staged patch via shared Arc
    let staged = get_staged_workspace_patches();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].path, "tracks/bass.tona");

    // Verify `recompose_main_vs_with_patch` recomposes single-file `main.tona` via `join_lane_files`
    let recomposed = get_active_workspace_state().recompose_main_vs_with_patch(&patch);
    assert!(
        recomposed.contains("640hz") && recomposed.contains("lead ="),
        "Recomposed main.tona must merge patched tracks/bass.tona + main.tona via join_lane_files:\n{recomposed}"
    );
    let recomposed_compile = compile(&recomposed);
    assert!(
        recomposed_compile.graph.is_some()
            && recomposed_compile
                .diagnostics
                .iter()
                .all(|d| d.severity != "error"),
        "Recomposed main.tona must compile cleanly, got: {:?}",
        recomposed_compile.diagnostics
    );

    // Verify `StudioBridgeResponse::AgentReply` serializes `mode` + `proposed_patches`
    let reply_envelope = StudioBridgeResponse::AgentReply {
        mode: AgentTaskMode::Arrange.as_str().to_string(),
        agent_status: String::from("success"),
        reply: String::from("Opened bass cutoff to 640hz in tracks/bass.tona."),
        proposed_code: Some(recomposed),
        proposed_patches: staged,
        tool_trace: Vec::new(),
        model: String::from("agy-bridge (streaming)"),
    };
    let json = serde_json::to_value(&reply_envelope).expect("serialize AgentReply");
    assert_eq!(json["status"].as_str(), Some("agent_reply"));
    assert_eq!(json["mode"].as_str(), Some(AgentTaskMode::Arrange.as_str()));
    let patches_arr = json["proposed_patches"]
        .as_array()
        .expect("proposed_patches JSON array");
    assert_eq!(patches_arr.len(), 1);
    assert_eq!(patches_arr[0]["path"].as_str(), Some("tracks/bass.tona"));
    assert_eq!(patches_arr[0]["base_rev"].as_u64(), Some(7));
}

#[test]
fn test_e_single_file_load_script_midi_and_als_multitrack_roundtrip_zero_warnings() {
    let dir = TempTargetDir::new("midi_als_roundtrip");
    let inst =
        TonaNativeStudioInstance::new(44_100.0, dir.path.clone()).expect("create studio instance");

    // Single-file multi-track `.tona` script with 3 custom tracks (NOT "01_drums" / "02_bass")
    let source = "\
bpm: 124
root: C3
scale: #minor

acid_bass = PolySynth(waveform: #saw, cutoff: 750hz)
arp_lead  = PolySynth(waveform: #square, cutoff: 1.8khz)
pad_chord = PolySynth(waveform: #triangle, cutoff: 1.2khz)

#groove 1bar {
    acid_bass [C2 _ C2 _  Eb2 _ G2 _  C2 _ Bb1 _  G1 _ Eb2 _]
    arp_lead  [C4 Eb4 G4 Bb4  C5 Bb4 G4 Eb4  C4 Eb4 G4 Bb4  C5 G4 Eb4 C4]
    pad_chord [C3:4  Eb3:4  G3:4  Bb3:4]
}

song {
    acid_bass 1 #groove
    arp_lead  1 #groove
    pad_chord 1 #groove
}
";
    let load_resp = inst.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(source),
        quantized: false,
    });
    assert!(matches!(
        load_resp,
        StudioBridgeResponse::DocumentUpdated {
            holding_last_known_good: false,
            ..
        }
    ));

    // 1. Export `.mid` SMF Format 1
    let midi_resp = inst.execute_command(StudioBridgeRequest::ExportMidiSmf { bpm: None });
    let StudioBridgeResponse::MidiSmfExported {
        midi_bytes,
        track_count: midi_track_count,
        bpm: midi_bpm,
    } = midi_resp
    else {
        panic!("Expected MidiSmfExported");
    };
    assert_eq!(
        midi_track_count, 4,
        "Expected 1 tempo track + 3 musical tracks = 4 MTrk chunks"
    );
    assert!((midi_bpm - 124.0).abs() < 1e-3);
    let midi_lossy = String::from_utf8_lossy(&midi_bytes);
    assert!(
        !midi_lossy.contains("01_drums") && !midi_lossy.contains("02_bass"),
        "Exported MIDI must not contain stale starter stubs 01_drums / 02_bass"
    );

    // Re-import `.mid` -> workspace -> canonical single-file `.tona` -> compile with 0 diagnostics & audible PCM
    let imported_midi_ws =
        import_midi_smf_to_workspace(&midi_bytes).expect("import_midi_smf_to_workspace");
    assert_eq!(
        imported_midi_ws.manifest.tracks.len(),
        3,
        "Expected all 3 user tracks in re-imported MIDI workspace, got: {:?}",
        imported_midi_ws
            .manifest
            .tracks
            .iter()
            .map(|t| &t.id)
            .collect::<Vec<_>>()
    );
    let midi_joined = join_lane_files(&LaneWorkspace::from_tona_workspace(&imported_midi_ws));
    for expected_track in ["acid_bass", "arp_lead", "pad_chord"] {
        assert!(
            midi_joined.contains(expected_track),
            "Re-imported MIDI source missing track '{expected_track}':\n{midi_joined}"
        );
    }
    let midi_compile = compile(&midi_joined);
    assert!(
        midi_compile.diagnostics.is_empty() && midi_compile.graph.is_some(),
        "Expected 0 errors and 0 warnings on re-imported MIDI source, got: {:?}\nsource:\n{midi_joined}",
        midi_compile.diagnostics
    );

    // Load re-imported MIDI into studio instance & verify audible PCM render
    let dir_midi = TempTargetDir::new("midi_reimport_render");
    let inst_midi = TonaNativeStudioInstance::new(44_100.0, dir_midi.path.clone())
        .expect("create MIDI render instance");
    let imp_midi_resp = inst_midi.execute_command(StudioBridgeRequest::ImportMidiBytes {
        midi_bytes,
        append: None,
        mode: None,
    });
    assert!(matches!(
        imp_midi_resp,
        StudioBridgeResponse::DocumentUpdated {
            holding_last_known_good: false,
            ..
        }
    ));
    let StudioBridgeResponse::OfflineAudioRendered { left: m_left, .. } = inst_midi
        .execute_command(StudioBridgeRequest::RenderOfflineAudio {
            duration_seconds: Some(1.0),
            track_id: None,
            bit_depth: Some(16),
            sample_rate: Some(44_100),
            start_beat: Some(0.0),
            end_beat: Some(2.0),
            section_name: None,
        })
    else {
        panic!("Expected OfflineAudioRendered from re-imported MIDI");
    };
    assert!(
        peak_abs(&m_left) > 0.05,
        "Expected audible PCM after MIDI round-trip, got peak={}",
        peak_abs(&m_left)
    );

    // 2. Export `.als` Ableton Live Set
    let als_resp = inst.execute_command(StudioBridgeRequest::ExportAbletonAls { bpm: None });
    let StudioBridgeResponse::AbletonAlsExported {
        als_xml,
        als_bytes,
        track_count: als_track_count,
        bpm: als_bpm,
    } = als_resp
    else {
        panic!("Expected AbletonAlsExported");
    };
    assert_eq!(als_track_count, 3, "Expected 3 musical tracks in .als");
    assert!((als_bpm - 124.0).abs() < 1e-3);
    assert!(
        !als_xml.contains("01_drums") && !als_xml.contains("02_bass"),
        "Exported .als XML must not contain stale starter stubs 01_drums / 02_bass:\n{als_xml}"
    );

    // Re-import `.als` from compressed `als_bytes` -> assert 0 errors & 0 warnings & audible PCM
    let als_source =
        parse_ableton_als_to_source(None, Some(als_bytes.clone())).expect("parse .als bytes");
    for expected_track in ["acid_bass", "arp_lead", "pad_chord"] {
        assert!(
            als_source.contains(expected_track),
            "Re-imported .als source missing track '{expected_track}':\n{als_source}"
        );
    }
    let als_compile = compile(&als_source);
    assert!(
        als_compile.diagnostics.is_empty() && als_compile.graph.is_some(),
        "Expected 0 errors and 0 warnings on re-imported .als source, got: {:?}\nsource:\n{als_source}",
        als_compile.diagnostics
    );

    let dir_als = TempTargetDir::new("als_reimport_render");
    let inst_als = TonaNativeStudioInstance::new(44_100.0, dir_als.path.clone())
        .expect("create ALS render instance");
    let imp_als_resp = inst_als.execute_command(StudioBridgeRequest::ImportAlsXml {
        als_xml: None,
        als_bytes: Some(als_bytes),
    });
    assert!(matches!(
        imp_als_resp,
        StudioBridgeResponse::DocumentUpdated {
            holding_last_known_good: false,
            ..
        }
    ));
    let StudioBridgeResponse::OfflineAudioRendered { left: a_left, .. } =
        inst_als.execute_command(StudioBridgeRequest::RenderOfflineAudio {
            duration_seconds: Some(1.0),
            track_id: None,
            bit_depth: Some(16),
            sample_rate: Some(44_100),
            start_beat: Some(0.0),
            end_beat: Some(2.0),
            section_name: None,
        })
    else {
        panic!("Expected OfflineAudioRendered from re-imported ALS");
    };
    assert!(
        peak_abs(&a_left) > 0.05,
        "Expected audible PCM after .als round-trip, got peak={}",
        peak_abs(&a_left)
    );
}
