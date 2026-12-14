use alloc::string::{String, ToString};

use super::*;

#[test]
fn test_m25_3_samples_manifest_recorded_take_pcm_and_vibe_v3_hydration() {
    let mut worker = WasmStudioWorker::for_project("#s=m25_3_samples");
    worker.drain_audio_worklet_messages();

    // 1. Register a stereo recorded microphone take PCM buffer
    let pcm_l: Vec<f32> = (0..512).map(|i| ((i as f32) * 0.1).sin() * 0.6).collect();
    let pcm_r: Vec<f32> = (0..512).map(|i| ((i as f32) * 0.1).cos() * 0.5).collect();
    assert!(worker.register_recorded_take_pcm("vox", "vox_take_01", &pcm_l, &pcm_r, 48_000.0));
    assert!(worker.sample_bank.contains_key("vox_take_01.wav"));
    assert!(worker.sample_bank.contains_key("vox_take_01"));
    assert!(worker.sample_bank.contains_key("vox"));
    assert!(worker.sample_wav_blobs.contains_key("vox_take_01.wav"));
    assert!(
        worker
            .opfs
            .read_named_blob("samples/vox_take_01.wav")
            .is_some(),
        "Recorded take WAV blob must be persisted in OpfsStore"
    );
    let outbox = worker.drain_audio_worklet_messages().join("\n");
    assert!(
        outbox.contains("\"type\":\"load_sample_pcm\"") && outbox.contains("vox_take_01.wav"),
        "Recorded take must be forwarded over AUDIO_WORKLET_PORT: {outbox}"
    );

    // 2. Save samples_manifest JSON and reload into a fresh worker
    let manifest_json = worker.save_samples_manifest_json();
    assert!(manifest_json.contains("vox_take_01.wav"));

    let mut restored_worker = WasmStudioWorker::for_project("#s=m25_3_samples_restored");
    restored_worker.drain_audio_worklet_messages();
    assert!(restored_worker.load_samples_manifest_json(&manifest_json));
    assert!(restored_worker.sample_bank.contains_key("vox_take_01.wav"));
    assert!(restored_worker.sample_bank.contains_key("vox_take_01"));
    let restored_outbox = restored_worker.drain_audio_worklet_messages().join("\n");
    assert!(
        restored_outbox.contains("\"type\":\"load_sample_pcm\"")
            && restored_outbox.contains("vox_take_01.wav"),
        "Loading samples_manifest must forward PCM to AudioWorklet: {restored_outbox}"
    );

    // 3. Export .tona v3 bundle containing the custom sample and import into a clean worker
    let (exp_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_seekable_tona_bundle_v3"),
            code: Some(String::from(
                r#"bpm: 128
vox = Audio("vox_take_01.wav")
#intro 4bars {
    vox [x _ _ _]
}
"#,
            )),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_samples",
    );
    assert_eq!(exp_resp["status"], "tona_bundle_v3_exported");
    let bundle_bytes: Vec<u8> = exp_resp["bundle_bytes"]
        .as_array()
        .expect("bundle_bytes array")
        .iter()
        .map(|v| v.as_u64().expect("byte") as u8)
        .collect();

    let mut v3_worker = WasmStudioWorker::for_project("#s=m25_3_v3_import");
    v3_worker.drain_audio_worklet_messages();
    let outcome = v3_worker.dispatch_worker_message_json(
        &serde_json::json!({
            "type": "bridge_command",
            "requestId": "req_v3",
            "request": {
                "cmd": "import_seekable_tona_bundle_v3",
                "bundle_bytes": bundle_bytes,
            }
        })
        .to_string(),
        "#s=m25_3_v3_import",
    );
    assert!(
        outcome
            .persisted_samples_json
            .as_deref()
            .is_some_and(|s| s.contains("vox_take_01.wav")),
        "Importing .tona v3 custom samples must emit persistedSamplesJson"
    );
    assert!(v3_worker.sample_bank.contains_key("vox_take_01.wav"));
    let v3_outbox = v3_worker.drain_audio_worklet_messages().join("\n");
    assert!(
        v3_outbox.contains("\"type\":\"load_sample_pcm\"") && v3_outbox.contains("vox_take_01.wav"),
        "Imported .tona v3 UncompressedPcm samples must forward load_sample_pcm to AudioWorklet"
    );
}

#[test]
fn test_m25_3_ingest_audio_telemetry_authoritative_playhead_scope_and_spectrum() {
    let mut worker = WasmStudioWorker::new();
    assert!(!worker.core.state().transport.is_playing);

    let telemetry_payload = serde_json::json!({
        "type": "telemetry",
        "currentBeat": 6.75,
        "telemetryJson": serde_json::json!({
            "current_beat": 6.75,
            "bpm": 134.0,
            "is_running": true,
            "cpu_load_percent": 18.5,
            "peak_l": 0.8,
            "peak_r": 0.7,
            "rms_l": 0.4,
            "rms_r": 0.35,
            "scope_samples_l": [0.1, -0.2, 0.3, -0.4],
            "spectrum_bins": [-24.0, -18.0, -12.0, -30.0]
        }).to_string()
    })
    .to_string();

    assert!(worker.ingest_audio_worklet_telemetry_json(&telemetry_payload));
    assert!(worker.core.state().transport.is_playing);
    assert!((worker.core.state().transport.playhead.0 - 6.75).abs() < 1e-6);
    assert!((worker.core.state().transport.bpm - 134.0).abs() < 1e-6);

    let snap = worker
        .last_audio_telemetry
        .as_ref()
        .expect("ingested telemetry snapshot");
    assert_eq!(snap.scope_samples.len(), 4);
    assert_eq!(snap.spectrum_bins.len(), 4);

    // Subsequent tick_telemetry_bytes must preserve authoritative playhead 6.75 without synthetic drift
    let tick_bytes = worker.tick_telemetry_bytes();
    let env: tona_studio_protocol::server::ServerEnvelope =
        serde_json::from_slice(&tick_bytes).expect("RealtimeTelemetry JSON");
    let tona_studio_protocol::server::ServerEnvelope::RealtimeTelemetry {
        playhead_beat,
        is_playing,
        bpm,
        cpu_load,
        ..
    } = env
    else {
        panic!("Expected RealtimeTelemetry");
    };
    assert!(is_playing);
    assert!((playhead_beat.0 - 6.75).abs() < 1e-6);
    assert!((bpm - 134.0).abs() < 1e-6);
    assert!((cpu_load - 18.5).abs() < 1e-3);
}

#[test]
fn test_m25_3_render_video_stage_frame_and_export_video_mp4_and_gif() {
    let mut worker = WasmStudioWorker::new();
    worker.ingest_audio_worklet_telemetry_json(
        r#"{"current_beat":2.25,"is_running":true,"peak_l":0.85,"rms_l":0.42,"spectrum_bins":[-12.0,-18.0,-24.0,-9.0],"scope_samples":[0.25,-0.3,0.4,-0.2]}"#,
    );

    let (frame1, mut1) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("render_video_stage_frame"),
            width: Some(64),
            height: Some(36),
            preset: Some(String::from("#cyberpunk_spectrum")),
            shader_params: Some(vec![0.8, 0.2]),
            ..BridgeCommandRequest::default()
        },
        "video_proj",
    );
    assert!(!mut1);
    assert_eq!(frame1["status"], "video_stage_frame_rendered");
    assert_eq!(frame1["width"], 64);
    assert_eq!(frame1["height"], 36);
    assert_eq!(frame1["preset"], "cyberpunk_spectrum");
    assert_eq!(frame1["frame_index"], 1);
    let rgba1: Vec<u8> = frame1["rgba_bytes"]
        .as_array()
        .expect("rgba_bytes")
        .iter()
        .map(|v| v.as_u64().expect("byte") as u8)
        .collect();
    assert_eq!(rgba1.len(), 64 * 36 * 4);
    assert!(rgba1.iter().any(|&b| b > 20 && b < 250));

    let (frame2, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("render_video_stage_frame"),
            width: Some(64),
            height: Some(36),
            preset: Some(String::from("acid_oscilloscope")),
            shader_params: Some(vec![0.4, 0.0]),
            ..BridgeCommandRequest::default()
        },
        "video_proj",
    );
    let rgba2: Vec<u8> = frame2["rgba_bytes"]
        .as_array()
        .expect("rgba_bytes 2")
        .iter()
        .map(|v| v.as_u64().expect("byte") as u8)
        .collect();
    assert_ne!(
        rgba1, rgba2,
        "Changing preset/params must alter rendered RGBA pixels"
    );

    let (mp4_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_video"),
            format: Some(String::from("mp4")),
            width: Some(64),
            height: Some(36),
            fps: Some(12.0),
            video_duration_seconds: Some(0.5),
            ..BridgeCommandRequest::default()
        },
        "video_proj",
    );
    assert_eq!(mp4_resp["status"], "error");
    assert_eq!(mp4_resp["code"], "web_video_muxer_required");
    assert!(
        mp4_resp["message"]
            .as_str()
            .unwrap_or("")
            .contains("web_video_muxer"),
        "Removed unplayable raw RGB565 MP4 must direct callers to browser web_video_muxer: {mp4_resp}"
    );

    let (gif_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_video"),
            format: Some(String::from("gif")),
            width: Some(48),
            height: Some(32),
            fps: Some(10.0),
            video_duration_seconds: Some(0.3),
            ..BridgeCommandRequest::default()
        },
        "video_proj",
    );
    assert_eq!(gif_resp["status"], "video_exported");
    assert_eq!(gif_resp["format"], "gif");
    let gif_bytes: Vec<u8> = gif_resp["video_bytes"]
        .as_array()
        .expect("gif video_bytes")
        .iter()
        .map(|v| v.as_u64().expect("byte") as u8)
        .collect();
    assert_eq!(&gif_bytes[..6], b"GIF89a");
    assert_eq!(gif_bytes.last().copied(), Some(0x3B));
}

#[test]
fn test_m25_3_embedded_tona_jj_repo_snapshots_checkout_restore_fork_and_conflicts() {
    let mut worker = WasmStudioWorker::for_project("#s=m25_3_jj");
    let v1_src = r#"bpm: 120
lead = PolySynth(cutoff: 1200hz)
#intro 4bars {
    lead [C4 E4 G4 B4]
}
"#;
    let v2_src = r#"bpm: 140
lead = PolySynth(cutoff: 3400hz)
#intro 4bars {
    lead [D4 F4 A4 C5]
}
"#;

    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(v1_src)),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_jj",
    );
    let (snap1_resp, snap1_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("create_named_snapshot_bookmark"),
            bookmark_name: Some(String::from("v1_chill")),
            description: Some(String::from("Chill 120 BPM draft")),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_jj",
    );
    assert!(snap1_mut);
    let base_cid = snap1_resp["commit_id"]
        .as_str()
        .expect("v1 commit_id")
        .to_string();

    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(v2_src)),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_jj",
    );
    let (snap2_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("create_jj_snapshot"),
            label: Some(String::from("v2_fast")),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_jj",
    );
    let side_a_cid = snap2_resp["commit_id"]
        .as_str()
        .expect("v2 commit_id")
        .to_string();
    assert!(worker.core.state().code_text.contains("bpm: 140"));

    // Checkout v1_chill bookmark -> restores 120 BPM working copy
    let (co_resp, co_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("checkout_snapshot_bookmark"),
            bookmark_name: Some(String::from("v1_chill")),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_jj",
    );
    assert!(co_mut);
    assert!(co_resp["code"].as_str().unwrap().contains("bpm: 120"));

    // Fork a remix branch from v1_chill and edit to 132 BPM
    let (fork_resp, fork_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("fork_jj_branch"),
            fork_name: Some(String::from("remix_132")),
            target_rev: Some(String::from("v1_chill")),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_jj",
    );
    assert!(fork_mut && fork_resp["forked"] == true);
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(
                r#"bpm: 132
lead = PolySynth(cutoff: 2100hz)
#intro 4bars {
    lead [E4 G4 B4 D5]
}
"#,
            )),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_jj",
    );
    let side_b_cid = worker.jj_repo.wc_commit_id.as_str().to_string();

    // 3-way merge creating a real musical conflict on main.tona
    let (merge_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("merge_jj_commits"),
            base_commit_id: Some(base_cid),
            side_a_commit_id: Some(side_a_cid),
            side_b_commit_id: Some(side_b_cid),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_jj",
    );
    assert_eq!(merge_resp["has_conflicts"], true);
    assert_ne!(
        merge_resp["studio_state"]["musical_conflicts"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // Audition conflict side 0 non-destructively
    let (aud_resp, aud_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("audition_merge_conflict"),
            file_path: Some(String::from("main.tona")),
            side_index: Some(0),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_jj",
    );
    assert!(!aud_mut);
    assert_eq!(aud_resp["auditioned_file_path"], "main.tona");
    assert!(aud_resp["cue_audition_rms"].as_f64().is_some());

    // Resolve merge conflict choosing side 0 (140 BPM)
    let (res_resp, res_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("resolve_merge_conflict"),
            file_path: Some(String::from("main.tona")),
            chosen_side_index: Some(0),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_jj",
    );
    assert!(res_mut);
    assert!(res_resp["code"].as_str().unwrap().contains("bpm: 140"));
    assert_eq!(
        res_resp["studio_state"]["active_conflicts"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // Restore v1_chill snapshot back into @
    let (rest_resp, rest_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("restore_jj_snapshot"),
            target_rev: Some(String::from("v1_chill")),
            ..BridgeCommandRequest::default()
        },
        "#s=m25_3_jj",
    );
    assert!(rest_mut);
    assert!(rest_resp["code"].as_str().unwrap().contains("bpm: 120"));
}

#[test]
fn test_m25_3_surgical_at_line_commands_and_unknown_cmd_structured_error() {
    let mut worker = WasmStudioWorker::new();
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(
                r#"bpm: 128
scale: #minor
lead = PolySynth(cutoff: 1500hz)
#intro 4bars {
    lead [C4 E4 G4 B4]
}
"#,
            )),
            ..BridgeCommandRequest::default()
        },
        "surg_proj",
    );

    let (scrub_resp, scrub_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("scrub_in_code_value_at_line"),
            line: Some(3),
            target_id: Some(String::from("lead")),
            var_name: Some(String::from("cutoff")),
            new_value: Some(2600.0),
            ..BridgeCommandRequest::default()
        },
        "surg_proj",
    );
    let scrubbed_src = scrub_resp["code"].as_str().unwrap();
    assert!(
        scrub_mut && (scrubbed_src.contains("2.6khz") || scrubbed_src.contains("2600")),
        "Expected scrubbed cutoff 2.6khz / 2600 in: {scrubbed_src}"
    );

    let (tag_resp, tag_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("select_in_code_tag_at_line"),
            line: Some(2),
            new_tag: Some(String::from("#dorian")),
            ..BridgeCommandRequest::default()
        },
        "surg_proj",
    );
    assert!(tag_mut && tag_resp["code"].as_str().unwrap().contains("#dorian"));

    let (fx_resp, fx_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("insert_effect_at_slot"),
            instrument_id: Some(String::from("lead")),
            effect_module: Some(String::from("Chorus")),
            slot_index: Some(0),
            ..BridgeCommandRequest::default()
        },
        "surg_proj",
    );
    assert!(
        fx_mut
            && fx_resp["code"]
                .as_str()
                .unwrap()
                .to_ascii_lowercase()
                .contains(".chorus(")
    );

    let (flt_resp, flt_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("insert_effect_at_slot"),
            instrument_id: Some(String::from("lead")),
            effect_module: Some(String::from("Filter")),
            slot_index: Some(0),
            ..BridgeCommandRequest::default()
        },
        "surg_proj",
    );
    let flt_code = flt_resp["code"].as_str().unwrap();
    assert!(flt_mut && flt_code.contains(".lpf(") && !flt_code.contains(".filter("));

    // Unknown cmd must return structured status="error" instead of silent "ok"
    let (err_resp, err_mut) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("nonexistent_bogus_command_xyz"),
            ..BridgeCommandRequest::default()
        },
        "surg_proj",
    );
    assert!(!err_mut);
    assert_eq!(err_resp["status"], "error");
    assert!(
        err_resp["message"]
            .as_str()
            .unwrap()
            .contains("Unknown studio bridge command: nonexistent_bogus_command_xyz")
    );
}

#[test]
fn test_extract_in_code_values_assigns_clap_and_vst3_owners_and_spawns_fm() {
    let src = r#"bpm: 128
lead = PolySynth(cutoff: 2400hz, res: 0.30)
tonarack_clap = Clap("TonaRack.clap", cutoff: 2200hz, res: 0.35, detune: 0.18, drive: 0.20)
tonarack_vst3 = Vst3("TonaRack.vst3", cutoff: 1800hz, res: 0.40, detune: 0.22, release: 0.35s)
#intro 4bars {
    tonarack_vst3 [C3 _ Eb3 _]
}
"#;
    let is_unexpected_diag = |d: &tonalang::types::Diagnostic| {
        !(d.severity == "warning" && d.message.starts_with("W011:"))
    };
    let unexpected_diags: Vec<_> = tonalang::compile(src)
        .diagnostics
        .into_iter()
        .filter(is_unexpected_diag)
        .collect();
    assert_eq!(
        unexpected_diags.len(),
        0,
        "Expected zero compile errors/non-W011 warnings, got: {unexpected_diags:?}"
    );
    let tokens = tonalang::lexer::Lexer::new(src)
        .tokenize()
        .expect("tokenize should succeed");
    let values = tonalang::lens::extract_in_code_values(src, &tokens);
    let clap_res = values
        .iter()
        .find(|v| v.owner_id == "tonarack_clap" && v.param_name == "res");
    assert!(
        clap_res.is_some(),
        "tonarack_clap res must have owner_id == tonarack_clap, got: {values:?}"
    );
    let vst3_res = values
        .iter()
        .find(|v| v.owner_id == "tonarack_vst3" && v.param_name == "res")
        .expect("tonarack_vst3 res must have owner_id == tonarack_vst3");
    let scrubbed = tonalang::lens::apply_value_scrub(
        src,
        vst3_res.span.start_byte,
        vst3_res.span.end_byte,
        0.77,
        vst3_res.unit.as_deref(),
    )
    .expect("scrubbing tonarack_vst3 res should succeed");
    assert!(
        scrubbed.new_source.starts_with("bpm: 128\n"),
        "bpm: 128 on line 1 must never be clobbered: {}",
        scrubbed.new_source
    );
    assert!(
        scrubbed.new_source.contains("res: 0.77") && !scrubbed.new_source.contains("resonance:"),
        "tonarack_vst3 res must be updated to 0.77: {}",
        scrubbed.new_source
    );
    assert_eq!(
        tonalang::compile(&scrubbed.new_source)
            .diagnostics
            .iter()
            .filter(|d| is_unexpected_diag(d))
            .count(),
        0
    );

    let spawned_fm = tonalang::lens::spawn_instrument_in_script(src, "fm_lead", "FmSynth")
        .expect("spawn FmSynth should succeed");
    assert!(
        spawned_fm.new_source.contains(
            "fm_lead = Fm(cutoff: 3.8khz, res: 0.14, op1_ratio: 2, op1_level: 0.6, attack: 8ms, decay: 240ms, sustain: 0.2, release: 260ms, gain: 0.54)"
        ) && !tonalang::compile(&spawned_fm.new_source)
            .diagnostics
            .iter()
            .any(is_unexpected_diag),
        "spawned FmSynth must include default parameters and compile cleanly: {}",
        spawned_fm.new_source
    );
}

#[test]
fn test_dsl_1_2_3_meter_4_4_modulator_exclusion_and_shifted_span_scrub() {
    let src = r#"bpm: 128
meter: 4/4
kick = Drum(#kick, punch: 0.80)
wobble = Lfo(rate: 1/4, shape: #sine)
stage = VideoOut(scene: #cyberpunk_spectrum)
#intro 4bars {
    kick [x _ _ _]
}
#drop 16bars {
    kick [x _ x _]
}
song {
    #intro
    #drop
    loop 5..13
}
"#;
    let compiled = tonalang::compile(src);
    let graph = compiled.graph.as_ref().expect("compiled graph");
    assert_eq!(graph.loop_length_beats, 80.0);
    assert_eq!(graph.loop_region_beats, Some((16.0, 48.0)));

    let lens = tonalang::lens::extract_document_lens_with_compile_result(src, &compiled);
    let names: Vec<&str> = lens
        .instruments
        .iter()
        .map(|i| i.instrument_id.as_str())
        .collect();
    assert_eq!(names, vec!["kick", "stage"]);
    assert!(!names.contains(&"wobble"));
    assert_eq!(lens.instruments[1].module_type, "VideoOut");

    let mut worker = WasmStudioWorker::new();
    worker.apply_mutated_code_verbatim(String::from(src));
    // Pass a stale/shifted span (pointing to bpm: 128 on line 1) along with target_id="kick", var_name="punch"
    let (resp, mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("scrub_in_code_value"),
            start_byte: Some(5),
            end_byte: Some(8),
            target_id: Some(String::from("kick")),
            var_name: Some(String::from("punch")),
            new_value: Some(0.95),
            ..BridgeCommandRequest::default()
        },
        "test_proj",
    );
    assert!(mutated);
    let updated_code = resp["code"].as_str().expect("updated code");
    assert!(updated_code.contains("bpm: 128"));
    assert!(updated_code.contains("punch: 0.95"));
}

#[test]
fn test_step4_wasm_apply_device_preset_brace_positional_and_slot0_generator_bypass() {
    let mut worker = WasmStudioWorker::new();
    let src = r#"bpm: 124
keys = ElectricPiano { tine: 0.4, decay: 0.9s }.reverb(room: 0.35)
brk = Sample("amen.wav", gain: 0.8)
#intro 2bars {
    keys [C4 E4 G4 B4]
    brk [x _ x _]
}
"#;
    worker.apply_mutated_code_verbatim(String::from(src));

    // 1. Toggle slot 0 generator bypass via numeric track_id + simultaneous track_name/instrument_id.
    let bypass_req: BridgeCommandRequest = serde_json::from_value(serde_json::json!({
        "cmd": "toggle_device_bypass",
        "track_id": 1,
        "device_id": 101,
        "track_name": "keys",
        "instrument_id": "keys",
        "slot_index": 0,
        "bypassed": true
    }))
    .expect("deserialize toggle_device_bypass");
    let (_, mut_b1) = worker.execute_bridge_command(&bypass_req, "step4_proj");
    assert!(mut_b1);
    assert!(
        worker
            .core
            .state()
            .code_text
            .contains("ElectricPiano { tine: 0.4, decay: 0.9s, bypass: true }"),
        "expected brace-body bypass on slot 0 generator: {}",
        worker.core.state().code_text
    );
    assert!(
        worker
            .core
            .state()
            .tracks
            .iter()
            .find(|t| t.name == "keys")
            .expect("keys track")
            .devices[0]
            .bypassed,
        "StudioState slot 0 generator must reflect bypassed = true"
    );

    // 2. Apply preset to bypassed brace-body slot 0 generator -> preserves braces AND bypass: true!
    let preset_req: BridgeCommandRequest = serde_json::from_value(serde_json::json!({
        "cmd": "apply_device_preset",
        "track_name": "keys",
        "instrument_id": "keys",
        "slot_index": 0,
        "device_type": "ElectricPiano",
        "preset_args": "tine: 0.82, bark: 0.35"
    }))
    .expect("deserialize apply_device_preset");
    let (_, mut_p1) = worker.execute_bridge_command(&preset_req, "step4_proj");
    assert!(mut_p1);
    assert!(
        worker
            .core
            .state()
            .code_text
            .contains("ElectricPiano { tine: 0.82, bark: 0.35, bypass: true }"),
        "preset on bypassed brace-body generator must preserve braces and bypass: {}",
        worker.core.state().code_text
    );

    // 3. Un-bypass slot 0 generator, bypass slot 1 FX, and apply preset to Sample("amen.wav", ...).
    let unbypass_req: BridgeCommandRequest = serde_json::from_value(serde_json::json!({
        "cmd": "toggle_device_bypass",
        "track_id": 1,
        "device_id": 101,
        "track_name": "keys",
        "instrument_id": "keys",
        "slot_index": 0,
        "bypassed": false
    }))
    .expect("deserialize unbypass");
    let (_, mut_b2) = worker.execute_bridge_command(&unbypass_req, "step4_proj");
    assert!(mut_b2);
    assert!(
        !worker
            .core
            .state()
            .tracks
            .iter()
            .find(|t| t.name == "keys")
            .expect("keys track")
            .devices[0]
            .bypassed
    );

    let sample_preset_req: BridgeCommandRequest = serde_json::from_value(serde_json::json!({
        "cmd": "apply_device_preset",
        "track_name": "brk",
        "instrument_id": "brk",
        "slot_index": 0,
        "device_type": "Sample",
        "preset_args": "gain: 0.92, pitch: -2"
    }))
    .expect("deserialize sample apply_device_preset");
    let (_, mut_p2) = worker.execute_bridge_command(&sample_preset_req, "step4_proj");
    assert!(mut_p2);
    assert!(
        worker
            .core
            .state()
            .code_text
            .contains("Sample(\"amen.wav\", gain: 0.92, pitch: -2)"),
        "preset on Sample must preserve leading positional sample path: {}",
        worker.core.state().code_text
    );
}
