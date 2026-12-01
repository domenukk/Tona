//! `M41.4` Web WASM worker parity tests:
//! 1. Lightweight `note_off` & non-mutating `preview_sample` (clamped `<= 4.0 s`) post directly to
//!    `AudioWorklet` WITHOUT calling `build_document_updated_response` or reloading `.tona` script.
//! 2. `fast_lens_json.rs` always refreshes `sections` even on `exact_prefix && song_only_tail` hits.
//! 3. `delete_automation_point` mutates `track.automation_lanes` BEFORE building response AND
//!    restores `automation_lanes` cleanly across `undo()` / `redo()`.
//! 4. Multi-file `tracks/<lane>.tona` edits ignore stale `main_source`, `set_scene_follow_action`
//!    honors `repeats`, `set_session_recording_armed` commits recorded spans, and
//!    `render_mastered_offline_audio` renders valid WAV bytes.
//! 5. Full `768`-float `AudioWorklet` telemetry snapshot decodes `peak_l`, `peak_r`, `lufs`, and
//!    `track_peaks` into `ServerEnvelope::RealtimeTelemetry`.

use tona_studio_core::{AutomationLaneState, AutomationPointState};
use tona_studio_protocol::{ids::Beat, server::ServerEnvelope};
use tona_studio_wasm::{BridgeCommandRequest, WasmStudioWorker};

#[test]
fn m41_4_lightweight_note_off_and_preview_sample_never_reload_script() {
    let mut worker = WasmStudioWorker::new();
    let script = "\
bpm: 126
fm_crystal = FmSynth(ratio: 2.0)
amen = Sample(\"breaks/amen_168.wav\").slice(16).lpf(cutoff: 5200hz, res: 0.35)
#intro 4bars {
    fm_crystal [C4 Eb4 G4 Bb4]
}
";
    let (_, loaded) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(script)),
            ..BridgeCommandRequest::default()
        },
        "m41_4_proj",
    );
    assert!(loaded);
    let _initial_msgs = worker.drain_audio_worklet_messages();
    let rev_before = worker.core.state().revision;
    let code_before = worker.core.state().code_text.clone();

    // 1. Direct `cmd: "note_off"`
    let (resp1, m1) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("note_off"),
            instrument_id: Some(String::from("fm_crystal")),
            pitch: Some(64),
            ..BridgeCommandRequest::default()
        },
        "m41_4_proj",
    );
    assert!(!m1);
    assert_eq!(resp1.get("status").and_then(|v| v.as_str()), Some("ok"));
    assert!(
        resp1.get("lens").is_none(),
        "lightweight note_off must not serialize document_updated lens"
    );

    // 2. Studio event `event_kind: "note_off"`
    let (resp2, m2) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({
                "event_kind": "note_off",
                "instrument_id": "fm_crystal",
                "note_name": "G4",
            })),
            ..BridgeCommandRequest::default()
        },
        "m41_4_proj",
    );
    assert!(!m2);
    assert_eq!(resp2.get("status").and_then(|v| v.as_str()), Some("ok"));

    // 3. Non-mutating browser `preview_sample` (clamped to 4.0s)
    let (resp3, m3) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("preview_sample"),
            sample_name: Some(String::from("breaks/amen_168.wav")),
            duration_seconds: Some(12.0),
            ..BridgeCommandRequest::default()
        },
        "m41_4_proj",
    );
    assert!(!m3);
    assert_eq!(resp3.get("status").and_then(|v| v.as_str()), Some("ok"));
    assert_eq!(worker.core.state().revision, rev_before);
    assert_eq!(worker.core.state().code_text, code_before);

    let outbox = worker.drain_audio_worklet_messages();
    assert_eq!(outbox.len(), 3);
    assert!(
        outbox.iter().all(|m| !m.contains("\"load_script\"")),
        "note_off and preview_sample must never reload the full script: {outbox:?}"
    );
    let m_off_1: serde_json::Value = serde_json::from_str(&outbox[0]).expect("note_off 1 json");
    assert_eq!(m_off_1["type"], "note_off");
    assert_eq!(m_off_1["midiNote"], 64);
    assert_eq!(m_off_1["instrumentId"], "fm_crystal");

    let m_off_2: serde_json::Value = serde_json::from_str(&outbox[1]).expect("note_off 2 json");
    assert_eq!(m_off_2["type"], "note_off");
    assert_eq!(m_off_2["midiNote"], 67);
    assert_eq!(m_off_2["instrumentId"], "fm_crystal");

    let m_prev: serde_json::Value = serde_json::from_str(&outbox[2]).expect("preview_sample json");
    assert_eq!(m_prev["type"], "preview_sample");
    assert_eq!(m_prev["sampleName"], "breaks/amen_168.wav");
    assert_eq!(m_prev["maxDurationSec"], 4.0);
}

#[test]
fn m41_4_fast_lens_json_cache_updates_sections_on_song_only_tail_edits() {
    let mut worker = WasmStudioWorker::new();
    let v1 = "\
bpm: 128
lead = PolySynth(waveform: #saw)
#intro 2bars {
    lead [C4 Eb4 G4 Bb4]
}
#drop 4bars {
    lead [G4 Bb4 C5 Eb5]
}
song {
    1 #intro
    3 #drop
}
";
    let (resp1, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(v1)),
            ..BridgeCommandRequest::default()
        },
        "lens_sec_proj",
    );
    let secs1 = resp1["lens"]["sections"]
        .as_array()
        .expect("v1 lens sections array");
    assert_eq!(secs1.len(), 2);

    // Mutate ONLY the trailing `song {}` block so `exact_prefix && song_only_tail` hits in `LENS_JSON_CACHE`
    // while repeating `#intro` x2 (shifting `#drop`'s effective song placement / section arrangement).
    let v2 = "\
bpm: 128
lead = PolySynth(waveform: #saw)
#intro 2bars {
    lead [C4 Eb4 G4 Bb4]
}
#drop 4bars {
    lead [G4 Bb4 C5 Eb5]
}
song {
    1 #intro x2
    5 #drop
}
";
    let (resp2, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(v2)),
            ..BridgeCommandRequest::default()
        },
        "lens_sec_proj",
    );
    let fresh_lens = tonalang::lens::extract_document_lens(v2);
    let expected_sections =
        serde_json::to_value(&fresh_lens.sections).expect("fresh sections json");
    assert_eq!(
        resp2["lens"]["sections"], expected_sections,
        "LENS_JSON_CACHE hit on song-only tail edit must return fresh lens.sections, never stale v1"
    );
}

#[test]
fn m41_4_delete_automation_point_updates_immediate_response_and_restores_on_undo_redo() {
    let mut worker = WasmStudioWorker::new();
    let init = "\
bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 1200hz)
#intro 4bars {
    lead [C4 _ Eb4 _]
}
song {
    lead.gain 1: 0.25 5: 0.85
}
";
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(init)),
            ..BridgeCommandRequest::default()
        },
        "auto_undo_proj",
    );
    worker.core.seal_project_baseline();

    let lead_id = worker
        .core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead")
        .id;
    worker
        .core
        .state_mut()
        .find_track_mut(lead_id)
        .expect("lead mut")
        .automation_lanes = vec![AutomationLaneState {
        lane_id: 2,
        points: vec![
            AutomationPointState {
                position: Beat(0.0),
                value: 0.25,
                curve_type: String::from("smooth"),
                tension: 0.0,
            },
            AutomationPointState {
                position: Beat(16.0),
                value: 0.85,
                curve_type: String::from("smooth"),
                tension: 0.0,
            },
        ],
    }];

    let (resp, mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({
                "event_kind": "delete_automation_point",
                "track_id": "lead",
                "target": "lead.gain",
                "lane_id": 2,
                "point_index": 0,
            })),
            ..BridgeCommandRequest::default()
        },
        "auto_undo_proj",
    );
    assert!(mutated);

    // Verify the IMMEDIATE studio_state / core state has only 1 point remaining (0.85).
    let tracks_after = &worker.core.state().tracks;
    let lead_after = tracks_after
        .iter()
        .find(|t| t.id == lead_id)
        .expect("lead after");
    assert_eq!(lead_after.automation_lanes[0].points.len(), 1);
    assert!((lead_after.automation_lanes[0].points[0].value - 0.85).abs() < 1e-5);
    assert!(
        !resp["code"].as_str().unwrap_or("").contains("0.25"),
        "deleted point must be absent from returned code"
    );

    // Undo must restore BOTH points in `automation_lanes` AND `0.25` in `code_text`!
    assert!(worker.core.undo().is_some());
    let lead_undone = worker
        .core
        .state()
        .find_track(lead_id)
        .expect("lead undone");
    assert_eq!(
        lead_undone.automation_lanes[0].points.len(),
        2,
        "undo must restore deleted automation point in track.automation_lanes"
    );
    assert!(worker.core.state().code_text.contains("0.25"));

    // Redo re-deletes point 0 cleanly.
    assert!(worker.core.redo().is_some());
    let lead_redone = worker
        .core
        .state()
        .find_track(lead_id)
        .expect("lead redone");
    assert_eq!(lead_redone.automation_lanes[0].points.len(), 1);
}

#[test]
fn m41_4_multi_file_lane_edit_follow_action_repeats_session_rec_and_mastered_render() {
    let mut worker = WasmStudioWorker::new();
    let init = "\
bpm: 120
lead = PolySynth(waveform: #saw)
#intro 4bars {
    lead [C4 _ E4 _]
}
#drop 4bars {
    lead [G4 _ B4 _]
}
";
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(init)),
            ..BridgeCommandRequest::default()
        },
        "lane_parity_proj",
    );

    // Concurrent UI edit bumps BPM to 138 in authoritative worker `code_text`.
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({
                "event_kind": "set_bpm",
                "bpm": 138.0,
            })),
            ..BridgeCommandRequest::default()
        },
        "lane_parity_proj",
    );
    assert!(worker.core.state().code_text.contains("bpm: 138"));

    // Debounced lane edit on `tracks/lead.tona` arrives carrying a STALE `main_source` (`bpm: 120`).
    let (_, lane_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("apply_workspace_file_edit"),
            relative_path: Some(String::from("tracks/lead.tona")),
            content: Some(String::from(
                "lead = PolySynth(waveform: #saw)\n#intro 4bars {\n    lead [C4 D4 E4 G4]\n}\n#drop 4bars {\n    lead [G4 _ B4 _]\n}\n",
            )),
            main_source: Some(String::from(init)),
            ..BridgeCommandRequest::default()
        },
        "lane_parity_proj",
    );
    assert!(lane_mutated);
    let merged_code = &worker.core.state().code_text;
    assert!(
        merged_code.contains("bpm: 138") && merged_code.contains("C4 D4 E4 G4"),
        "lane edit must merge against authoritative worker code_text without reverting bpm: 138, got:\n{merged_code}"
    );

    // `set_scene_follow_action` with `repeats: 4` preserves `x4` in `live { ... }`.
    let (_, fa_mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({
                "event_kind": "set_scene_follow_action",
                "scene_index": 0,
                "action": "next",
                "repeats": 4,
            })),
            ..BridgeCommandRequest::default()
        },
        "lane_parity_proj",
    );
    assert!(fa_mutated);
    let norm_fa = worker
        .core
        .state()
        .code_text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        norm_fa.contains("#intro x4 then next"),
        "expected '#intro x4 then next', got:\n{}",
        worker.core.state().code_text
    );

    // `set_session_recording_armed`: arm -> launch clip slot -> disarm & commit_spans: true.
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({
                "event_kind": "set_session_recording_armed",
                "armed": true,
                "current_beat": 0.0,
            })),
            ..BridgeCommandRequest::default()
        },
        "lane_parity_proj",
    );
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({
                "event_kind": "launch_clip_slot",
                "track_id": "lead",
                "slot_index": 1,
                "section_name": "drop",
            })),
            ..BridgeCommandRequest::default()
        },
        "lane_parity_proj",
    );
    let (_, rec_committed) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(serde_json::json!({
                "event_kind": "set_session_recording_armed",
                "armed": false,
                "commit_spans": true,
            })),
            ..BridgeCommandRequest::default()
        },
        "lane_parity_proj",
    );
    assert!(rec_committed);
    assert!(
        worker.core.state().code_text.contains("song {")
            && worker.core.state().code_text.contains("#drop"),
        "disarming session recording with commit_spans must commit launched span to song block:\n{}",
        worker.core.state().code_text
    );

    // `render_mastered_offline_audio` parity with Native FFI.
    let (render_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("render_mastered_offline_audio"),
            duration_seconds: Some(0.25),
            ..BridgeCommandRequest::default()
        },
        "lane_parity_proj",
    );
    let wav_len = render_resp["wav_bytes"].as_array().map_or(0, Vec::len);
    assert!(
        wav_len > 44,
        "render_mastered_offline_audio must return valid RIFF WAV bytes, got: {render_resp}"
    );
}

#[test]
fn m41_4_telemetry_768_float_snapshot_populates_extended_server_envelope_fields() {
    let mut worker = WasmStudioWorker::new();
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(
                "bpm: 128\nlead = PolySynth(waveform: #saw)\n#intro 2bars {\n    lead [C4 E4 G4 B4]\n}\n",
            )),
            ..BridgeCommandRequest::default()
        },
        "telem_proj",
    );

    let mut snap = vec![0.0_f32; 768];
    snap[0] = 1.5; // current_beat
    snap[1] = 128.0; // bpm
    snap[2] = 0.62; // peak_l
    snap[3] = 0.58; // peak_r
    snap[4] = 0.31; // rms
    snap[7] = 8.0; // loop_length_beats
    snap[8] = 0.94; // phase_correlation
    snap[9] = -13.8; // momentary_lufs
    snap[10] = -14.2; // short_term_lufs
    snap[11] = -14.0; // integrated_lufs
    snap[460] = 1.0; // track_meter_count
    // Track 0 stereo peak at [464..466] -> maps to user track 0 (`lead`)
    snap[464] = 0.55;
    snap[465] = 0.51;

    assert!(worker.ingest_audio_worklet_telemetry_f32(&snap, true));
    let env_bytes = worker.tick_telemetry_bytes();
    let decoded: ServerEnvelope =
        serde_json::from_slice(&env_bytes).expect("decode RealtimeTelemetry json");
    let ServerEnvelope::RealtimeTelemetry {
        peak_l,
        peak_r,
        lufs,
        track_peaks,
        ..
    } = decoded
    else {
        panic!("expected ServerEnvelope::RealtimeTelemetry, got {decoded:?}");
    };
    assert_eq!(peak_l, Some(0.62));
    assert_eq!(peak_r, Some(0.58));
    assert_eq!(lufs, Some(-14.0));
    let lead_peaks = track_peaks.get("lead").expect("lead track_peaks entry");
    assert!((lead_peaks[0] - 0.55).abs() < 1e-5);
    assert!((lead_peaks[1] - 0.51).abs() < 1e-5);
}
