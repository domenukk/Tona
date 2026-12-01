//! Wave 1B regression tests for `tona-studio-wasm`:
//! - Per-project `jj_undo` / `jj_repo` isolation, `save_project_as` samples persistence,
//!   `delete_project` storage cleanup, and `jj_undo`/`redo` transport + `jj_repo` sync.
//! - Non-corrupting `bounce_in_place` error handling.
//! - Multi-take comping start-beat sort, overlap trim, timeline silence gap padding,
//!   and abutting-only equal-power crossfades.
//! - `audition_note` `duration_ms`, nested `"warp"` `metronomeVolumeDb`, `morph_to_section`
//!   `curve`/`quantized_beats`, and honest `GIF89a` `frame_count`/`duration_seconds` metadata.

use serde_json::json;
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand},
    ids::{ClientSeq, Rev},
};
use tona_studio_wasm::{BridgeCommandRequest, WasmStudioWorker, samples_sync::CompTakeSegmentSpec};

fn dispatch_domain_event(
    worker: &mut WasmStudioWorker,
    event: serde_json::Value,
    project_id: &str,
) -> (serde_json::Value, bool) {
    let req = BridgeCommandRequest {
        cmd: String::from("dispatch_studio_event"),
        event: Some(event),
        ..BridgeCommandRequest::default()
    };
    worker.execute_bridge_command(&req, project_id)
}

#[test]
fn multi_project_jj_undo_isolation_save_as_samples_delete_cleanup_and_undo_transport_sync() {
    let mut worker = WasmStudioWorker::for_project("proj_a");

    // Author Project A and perform two edits (with tempo, meter, and loop changes).
    let a_v1 = "bpm: 118\nmeter: 4/4\nbass_a = Saw()\n#intro 4bars {\n    bass_a [C2 E2 G2 B2]\n}\nsong {\n    #intro\n    loop 1..5\n}\n";
    let a_v2 = "bpm: 144\nmeter: 3/4\nbass_a = Saw()\n#intro 4bars {\n    bass_a [C2 F2 G2]\n}\nsong {\n    #intro\n    loop 2..4 off\n}\n";
    let (_, m1) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(a_v1)),
            ..BridgeCommandRequest::default()
        },
        "proj_a",
    );
    assert!(m1);
    let (_, m2) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(a_v2)),
            ..BridgeCommandRequest::default()
        },
        "proj_a",
    );
    assert!(m2);
    let initial_drained = worker.drain_audio_worklet_messages();
    assert_ne!(initial_drained, Vec::<String>::new());

    // Test jj_undo & jj_redo sync both self.jj_repo and AudioWorklet transport (bpm, loop, meter).
    let (undo_resp, undo_mut) =
        dispatch_domain_event(&mut worker, json!({ "event_kind": "jj_undo" }), "proj_a");
    assert!(undo_mut, "jj_undo must undo a_v2 -> a_v1");
    assert!((undo_resp["bpm"].as_f64().expect("bpm") - 118.0).abs() < 1e-6);
    assert_eq!(undo_resp["meter"], "4/4");
    assert_eq!(undo_resp["loop_enabled"], true);
    let wc_after_undo = worker
        .jj_repo
        .working_copy_commit()
        .expect("working copy commit")
        .tree
        .files
        .get("main.tona")
        .expect("main.tona in jj_repo")
        .active_value()
        .to_owned();
    assert!(
        wc_after_undo.contains("bpm: 118"),
        "self.jj_repo must reflect undone source, got:\n{wc_after_undo}"
    );
    let undo_outbox = worker.drain_audio_worklet_messages();
    assert!(
        undo_outbox
            .iter()
            .any(|m| m.contains("\"type\":\"transport\"") && m.contains("\"bpm\":118")),
        "jj_undo must push updated transport to AudioWorklet, got: {undo_outbox:?}"
    );

    let (redo_resp, redo_mut) =
        dispatch_domain_event(&mut worker, json!({ "event_kind": "jj_redo" }), "proj_a");
    assert!(redo_mut, "jj_redo must redo a_v1 -> a_v2");
    assert!((redo_resp["bpm"].as_f64().expect("bpm") - 144.0).abs() < 1e-6);
    assert_eq!(redo_resp["meter"], "3/4");
    assert_eq!(redo_resp["loop_enabled"], false);
    let redo_outbox = worker.drain_audio_worklet_messages();
    assert!(
        redo_outbox
            .iter()
            .any(|m| m.contains("\"type\":\"transport\"")
                && m.contains("\"bpm\":144")
                && m.contains("\"beatsPerBar\":3")),
        "jj_redo must push updated 3/4 transport to AudioWorklet, got: {redo_outbox:?}"
    );

    // Register a recorded sample take on Project A, then Save As -> must flag samples_manifest_dirty
    // and isolate jj_undo so Ctrl+Z never leaks Project A's earlier revision.
    let pcm_l = vec![0.4_f32; 2400];
    let pcm_r = vec![0.4_f32; 2400];
    assert!(worker.register_recorded_take_pcm(
        "vox",
        "audio/rec/vox_take1.wav",
        &pcm_l,
        &pcm_r,
        48_000.0
    ));
    let save_as_msg = json!({
        "type": "bridge_command",
        "requestId": "sa1",
        "request": {
            "cmd": "save_project_as",
            "new_name": "Saved Copy",
            "target_id": "proj_saved_copy"
        }
    })
    .to_string();
    let save_as_outcome = worker.dispatch_worker_message_json(&save_as_msg, "proj_a");
    let samples_json = save_as_outcome
        .persisted_samples_json
        .expect("save_project_as must emit persistedSamplesJson for cloned samples");
    assert!(samples_json.contains("vox_take1.wav"));

    // Create brand-new Project B with distinct song; pressing jj_undo MUST NOT leak Project A!
    let proj_b_src = "bpm: 96\npad_b = PolySynth(waveform: #tri)\n#ambient 4bars {\n    pad_b [A3 C4 E4]\n}\nsong {\n    #ambient\n}\n";
    let (create_b_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("create_project"),
            new_name: Some(String::from("Ambient B")),
            code: Some(String::from(proj_b_src)),
            ..BridgeCommandRequest::default()
        },
        "proj_saved_copy",
    );
    let proj_b_id = create_b_resp["active_project_id"]
        .as_str()
        .expect("proj_b id")
        .to_owned();

    let (b_undo_resp, b_undo_mutated) =
        dispatch_domain_event(&mut worker, json!({ "event_kind": "jj_undo" }), &proj_b_id);
    assert!(
        !b_undo_mutated,
        "jj_undo immediately after create_project must be a clean no-op"
    );
    let b_code = b_undo_resp["code"].as_str().expect("b code");
    assert!(
        b_code.contains("pad_b") && !b_code.contains("bass_a"),
        "Project B code after jj_undo must never leak Project A's bass_a:\n{b_code}"
    );
    for entry in worker.jj_repo.commits.values() {
        let main_txt = entry
            .tree
            .files
            .get("main.tona")
            .map_or("", |m| m.active_value());
        assert!(
            !main_txt.contains("bass_a"),
            "Project B jj_repo history must never contain Project A commits"
        );
    }

    // Delete proj_saved_copy -> removes its IDB snapshot & samples_manifest and OPFS fallback data.
    let (del_resp, del_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("delete_project"),
            target_id: Some(String::from("proj_saved_copy")),
            ..BridgeCommandRequest::default()
        },
        &proj_b_id,
    );
    assert!(del_mut);
    assert_eq!(del_resp["deleted_project_id"], "proj_saved_copy");
    assert!(worker.idb.get("project:proj_saved_copy:snapshot").is_none());
    assert!(worker.idb.get("proj_saved_copy/samples_manifest").is_none());
}

#[test]
fn bounce_in_place_error_leaves_source_untouched_without_broken_wav_reference() {
    let mut worker = WasmStudioWorker::for_project("bounce_err_proj");
    let original = "bpm: 128\nsmp = Sample(\"missing_unloaded_file.wav\")\n#intro 4bars {\n    smp [C4 _ _ _]\n}\nsong {\n    #intro\n}\n";
    let (_, loaded) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(original)),
            ..BridgeCommandRequest::default()
        },
        "bounce_err_proj",
    );
    assert!(loaded);
    let before = worker.core.state().code_text.clone();

    // Attempt bounce on a non-existent track identifier so bounce_clip_in_place_with_samples errors.
    let (resp, should_persist) = dispatch_domain_event(
        &mut worker,
        json!({
            "event_kind": "bounce_in_place",
            "track_id": "nonexistent_ghost_track",
            "start_beat": 0.0,
            "duration_beats": 8.0
        }),
        "bounce_err_proj",
    );
    assert_eq!(
        resp["status"], "error",
        "failed bounce must return error: {resp}"
    );
    assert!(!should_persist, "failed bounce must not mark state dirty");
    assert_eq!(
        worker.core.state().code_text,
        before,
        "failed bounce must leave .tona completely untouched"
    );
    assert!(
        !worker.core.state().code_text.contains("audio/bounce/"),
        "failed bounce must never inject broken audio/bounce/*.wav path"
    );
}

#[test]
fn comp_takes_sorts_segments_zero_pads_timeline_gaps_and_crossfades_only_abutting_edges() {
    let mut worker = WasmStudioWorker::for_project("comp_gap_proj");
    // 120 BPM @ 8000 Hz => 1 beat = 0.5 s = 4000 frames.
    let (_, ok) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from("bpm: 120\nvox = Synth()\nsong {\n}\n")),
            ..BridgeCommandRequest::default()
        },
        "comp_gap_proj",
    );
    assert!(ok);

    let sr = 8_000.0_f32;
    let frames_per_beat = 4_000_usize;
    let take_a = vec![0.5_f32; frames_per_beat * 4];
    let take_b = vec![-0.5_f32; frames_per_beat * 4];
    assert!(worker.register_recorded_take_pcm(
        "vox",
        "audio/rec/vox_take1.wav",
        &take_a,
        &take_a,
        sr
    ));
    assert!(worker.register_recorded_take_pcm(
        "vox",
        "audio/rec/vox_take2.wav",
        &take_b,
        &take_b,
        sr
    ));

    // Deliberately pass unsorted segments with a 2-beat silence gap [1.0..3.0]
    // and an overlapping pair [3.0..4.5] + [4.0..5.0] (which trims to abutting [3.0..4.5] + [4.5..5.0]):
    let segments = vec![
        CompTakeSegmentSpec {
            take_path: String::from("audio/rec/vox_take1.wav"),
            start_beat: 4.0,
            end_beat: 5.0,
            source_offset_beats: 0.0,
        },
        CompTakeSegmentSpec {
            take_path: String::from("audio/rec/vox_take2.wav"),
            start_beat: 3.0,
            end_beat: 4.5,
            source_offset_beats: 0.0,
        },
        CompTakeSegmentSpec {
            take_path: String::from("audio/rec/vox_take1.wav"),
            start_beat: 0.0,
            end_beat: 1.0,
            source_offset_beats: 0.0,
        },
    ];
    let res = worker
        .comp_takes_into_song("vox", &segments, 10.0)
        .expect("comp_takes_into_song must succeed");

    // Span is [0.0..5.0] = 5.0 beats = 20,000 stereo frames (NOT 1.0 + 1.5 + 1.0 = 3.5 beats!).
    assert!((res.start_beat - 0.0).abs() < 1e-6);
    assert!((res.duration_beats - 5.0).abs() < 1e-6);
    assert_eq!(res.total_frames, 5 * frames_per_beat);

    let comp_buf = worker
        .sample_bank
        .get(&res.comp_path)
        .expect("comp buffer registered in sample_bank");
    let ch = comp_buf.channels;
    assert_eq!(ch, 2);

    // Beat 0.5 (frame 2000): from take1 (+0.5), untouched by any crossfade into silence at beat 0.999.
    assert!((comp_buf.data[2_000 * ch] - 0.5).abs() < 1e-3);
    assert!(
        (comp_buf.data[(frames_per_beat - 2) * ch] - 0.5).abs() < 1e-3,
        "end of segment before gap must NOT crossfade with post-gap segment"
    );
    // Gap [1.0..3.0] (frames 4000..12000): exact zero-padded silence!
    for f in (frames_per_beat + 4)..(3 * frames_per_beat - 4) {
        assert!(
            comp_buf.data[f * ch].abs() < 1e-4,
            "expected silence inside timeline gap at frame {f}, got {}",
            comp_buf.data[f * ch]
        );
    }
    // Beat 3.5 (frame 14000): from take2 (-0.5).
    assert!((comp_buf.data[14_000 * ch] - (-0.5)).abs() < 1e-3);
    // Beat 4.8 (frame 19200): from trimmed overlap of take1 (+0.5).
    assert!((comp_buf.data[19_200 * ch] - 0.5).abs() < 1e-3);
}

#[test]
fn audition_duration_ms_warp_metronome_morph_options_and_honest_gif_metadata() {
    let mut worker = WasmStudioWorker::for_project("parity_proj");
    let initial_drained = worker.drain_audio_worklet_messages();
    assert_eq!(initial_drained, Vec::<String>::new());

    // 1. audition_note with duration_ms: 250 -> durationSec: 0.25
    let (aud_resp, _) = dispatch_domain_event(
        &mut worker,
        json!({
            "event_kind": "audition_note",
            "note_name": "E4",
            "duration_ms": 250.0,
            "velocity": 0.8
        }),
        "parity_proj",
    );
    assert_eq!(aud_resp["status"], "ok");
    let aud_msgs = worker.drain_audio_worklet_messages();
    assert!(
        aud_msgs
            .iter()
            .any(|m| m.contains("\"type\":\"play_note\"") && m.contains("\"durationSec\":0.25")),
        "audition_note must convert duration_ms=250 to durationSec=0.25, got: {aud_msgs:?}"
    );

    // 2. Metronome volume nested under `"warp"` in both UpdatePreferences and save_preferences
    let pref_env = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(1),
        Rev(1),
        StudioCommand::UpdatePreferences {
            preferences_json: String::from(r#"{"warp":{"metronomeVolumeDb":-15.5}}"#),
        },
    ));
    assert!(matches!(
        pref_env,
        tona_studio_protocol::server::ServerEnvelope::StateDelta(_)
    ));
    assert!((worker.core.state().transport.metronome_volume_db - (-15.5)).abs() < 1e-4);
    let initial_drained = worker.drain_audio_worklet_messages();
    assert_ne!(initial_drained, Vec::<String>::new());

    let (_, pref_mut) = dispatch_domain_event(
        &mut worker,
        json!({
            "event_kind": "save_preferences",
            "warp": { "metronomeEnabled": true, "metronomeVolumeDb": -9.25 }
        }),
        "parity_proj",
    );
    assert!(pref_mut);
    assert!(worker.core.state().transport.metronome_enabled);
    assert!((worker.core.state().transport.metronome_volume_db - (-9.25)).abs() < 1e-4);
    let pref_msgs = worker.drain_audio_worklet_messages();
    assert!(
        pref_msgs
            .iter()
            .any(|m| m.contains("\"type\":\"set_metronome\"") && m.contains("-9.25")),
        "save_preferences with warp.metronomeVolumeDb must emit set_metronome, got: {pref_msgs:?}"
    );

    // 3. morph_to_section forwards curve & quantized_beats
    let (morph_resp, morph_mut) = dispatch_domain_event(
        &mut worker,
        json!({
            "event_kind": "morph_to_section",
            "section_name": "#drop",
            "morph_bars": 2.0,
            "curve": "exponential",
            "quantized_beats": 3.0
        }),
        "parity_proj",
    );
    assert!(morph_mut);
    assert_eq!(morph_resp["status"], "document_updated");
    let morph_msgs = worker.drain_audio_worklet_messages();
    assert!(
        morph_msgs
            .iter()
            .any(|m| m.contains("\"type\":\"morph_to_section\"")
                && m.contains("\"curve\":\"exp\"")
                && m.contains("\"quantizedBeats\":3")),
        "morph_to_section must forward normalized curve and quantizedBeats, got: {morph_msgs:?}"
    );

    // 4. GIF export reports exact honest rendered frame_count & duration_seconds (never fabricated 300/10!)
    let (gif_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_video"),
            code: Some(String::from(
                "bpm: 120\nlead = Saw()\n#intro 4bars {\n    lead [C4 E4 G4 B4]\n}\nsong {\n    #intro\n}\n",
            )),
            format: Some(String::from("gif")),
            width: Some(32),
            height: Some(24),
            fps: Some(30.0),
            video_duration_seconds: Some(10.0),
            ..BridgeCommandRequest::default()
        },
        "parity_proj",
    );
    assert_eq!(gif_resp["status"], "video_exported");
    let reported_frames = gif_resp["frame_count"].as_u64().expect("frame_count") as usize;
    let reported_dur = gif_resp["duration_seconds"]
        .as_f64()
        .expect("duration_seconds");
    let gif_bytes: Vec<u8> = gif_resp["video_bytes"]
        .as_array()
        .expect("gif bytes")
        .iter()
        .map(|v| v.as_u64().expect("byte") as u8)
        .collect();
    // Count actual Graphics Control Extensions (0x21, 0xF9, 0x04) and sum actual delay_cs in GIF89a bytes!
    let mut gce_count = 0_usize;
    let mut total_delay_cs = 0_u64;
    let mut i = 0_usize;
    while i + 7 < gif_bytes.len() {
        if gif_bytes[i] == 0x21 && gif_bytes[i + 1] == 0xF9 && gif_bytes[i + 2] == 0x04 {
            let d = u16::from_le_bytes([gif_bytes[i + 4], gif_bytes[i + 5]]);
            gce_count += 1;
            total_delay_cs += u64::from(d);
            i += 8;
        } else {
            i += 1;
        }
    }
    assert_eq!(
        reported_frames, gce_count,
        "reported frame_count ({reported_frames}) must equal actual encoded GIF frame count ({gce_count})"
    );
    let actual_gif_dur_sec = (total_delay_cs as f64) / 100.0;
    assert!(
        (reported_dur - actual_gif_dur_sec).abs() < 1e-6,
        "reported duration_seconds ({reported_dur}) must equal actual encoded GIF duration ({actual_gif_dur_sec})"
    );
}

#[test]
fn initial_load_script_establishes_undo_floor_and_protects_distinct_audio_consolidate() {
    let mut worker = WasmStudioWorker::for_project("undo_floor_proj");
    let boot_src = "\
bpm: 126
vox = Audio()

song {
    vox 1 \"samples/intro.wav\" dur: 2bars name: \"intro_take\"
    vox 3 \"samples/hook.wav\" dur: 2bars name: \"hook_take\"
}
";
    let load_resp_str = worker.execute_bridge_command_json(
        &json!({
            "cmd": "load_script",
            "code": boot_src,
            "project_id": "undo_floor_proj"
        })
        .to_string(),
        "undo_floor_proj",
    );
    let load_resp: serde_json::Value = serde_json::from_str(&load_resp_str).expect("load json");
    assert_eq!(load_resp["status"], "document_updated");

    // Repeated Ctrl+Z at initial baseline MUST NOT wipe the project to 0 tracks / empty source.
    let (undo_at_floor, did_mutate) = dispatch_domain_event(
        &mut worker,
        json!({ "event_kind": "jj_undo" }),
        "undo_floor_proj",
    );
    assert!(
        !did_mutate,
        "undo at project bootstrap baseline must be a no-op"
    );
    assert!(
        worker.core.state().code_text.contains("vox = Audio()"),
        "undo at floor must preserve loaded project tracks, got: {:?} / {}",
        undo_at_floor["status"],
        worker.core.state().code_text
    );

    // One real edit (BPM -> 134) undoes back to BPM 126, then a second undo stays at BPM 126.
    let (_, bpm_mut) = dispatch_domain_event(
        &mut worker,
        json!({ "event_kind": "set_bpm", "bpm": 134.0 }),
        "undo_floor_proj",
    );
    assert!(bpm_mut);
    assert!(worker.core.state().code_text.contains("bpm: 134"));
    let (_, undo_one) = dispatch_domain_event(
        &mut worker,
        json!({ "event_kind": "jj_undo" }),
        "undo_floor_proj",
    );
    assert!(undo_one);
    assert!(worker.core.state().code_text.contains("bpm: 126"));
    let (_, undo_two) = dispatch_domain_event(
        &mut worker,
        json!({ "event_kind": "jj_undo" }),
        "undo_floor_proj",
    );
    assert!(!undo_two, "second undo must stop at bootstrap baseline");
    assert!(worker.core.state().code_text.contains("vox = Audio()"));

    // Consolidating distinct audio sample clips MUST refuse destructive clip-2 deletion.
    let (cons_resp, cons_mut) = dispatch_domain_event(
        &mut worker,
        json!({ "event_kind": "consolidate_selection", "track_id": "vox" }),
        "undo_floor_proj",
    );
    assert!(!cons_mut);
    assert_eq!(cons_resp["status"], "error");
    let code_after = &worker.core.state().code_text;
    assert!(
        code_after.contains("samples/intro.wav") && code_after.contains("samples/hook.wav"),
        "both distinct audio clips must remain intact: {code_after}"
    );
}
