use crate::worker::WasmStudioWorker;

#[test]
fn test_m39_10_wasm_hover_definition_and_client_ot_rebase_events() {
    let mut worker = WasmStudioWorker::new();
    let script = r#"bpm: 128
lead = PolySynth(cutoff: 1200hz)

#drop 4bars {
    lead [C4 Eb4 G4]
}

song {
    #drop x2
}
"#;
    let load_resp = worker.execute_bridge_command_json(
        &serde_json::json!({ "cmd": "load_script", "code": script }).to_string(),
        "m39_10_test",
    );
    assert!(load_resp.contains("document_updated"));

    // 1. get_hover_info on `cutoff`
    let cutoff_col = script
        .lines()
        .nth(1)
        .expect("line 2")
        .find("cutoff")
        .expect("cutoff");
    let hover_raw = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "get_hover_info",
                "line": 2,
                "column": cutoff_col + 2
            }
        })
        .to_string(),
        "m39_10_test",
    );
    let hover_val: serde_json::Value = serde_json::from_str(&hover_raw).expect("hover json");
    assert_eq!(hover_val["status"], "hover_info");
    assert_eq!(hover_val["found"], true);
    assert!(
        hover_val["contents"]
            .as_str()
            .is_some_and(|c| c.contains("Range:"))
    );

    // 2. get_definition_span on `#drop`
    let def_raw = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "get_definition_span",
                "symbol": "#drop"
            }
        })
        .to_string(),
        "m39_10_test",
    );
    let def_val: serde_json::Value = serde_json::from_str(&def_raw).expect("def json");
    assert_eq!(def_val["status"], "definition_span");
    assert_eq!(def_val["found"], true);
    assert_eq!(def_val["definition"]["line"], 4);

    // 3. rebase_client_pending_edits against remote prepend
    let base = r#"bpm: 120
lead = Saw()
"#;
    let saw_pos = base.find("Saw").expect("Saw pos");
    let remote_prefix = "// peer\n";
    let rebase_raw = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "rebase_client_pending_edits",
                "remote_source": format!("{remote_prefix}{base}"),
                "relative_path": "main.tona",
                "remote_revision": 2,
                "remote_author_peer_id": "peer_b",
                "local_peer_id": "peer_a",
                "remote_start_byte": 0,
                "remote_end_byte": 0,
                "remote_replacement_len": remote_prefix.len(),
                "local_cursor_byte": saw_pos + 3,
                "pending_edits": [{
                    "op_id": "local_1",
                    "relative_path": "main.tona",
                    "base_revision": 1,
                    "start_byte": saw_pos,
                    "end_byte": saw_pos + 3,
                    "replacement_text": "PolySynth"
                }]
            }
        })
        .to_string(),
        "m39_10_test",
    );
    let rebase_val: serde_json::Value = serde_json::from_str(&rebase_raw).expect("rebase json");
    assert_eq!(rebase_val["status"], "rebased_client_edits");
    assert_eq!(
        rebase_val["outcome"]["composed_source"],
        r#"// peer
bpm: 120
lead = PolySynth()
"#
    );
    assert_eq!(
        rebase_val["outcome"]["rebased_cursor_byte"],
        saw_pos + 3 + remote_prefix.len()
    );
}

#[test]
fn test_m40_2_wasm_consolidate_freeze_unfreeze_diamond_ot_and_rev1_baseline_undo() {
    use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};

    let call = |w: &mut WasmStudioWorker, proj: &str, body: serde_json::Value| {
        let raw = w.execute_bridge_command_json(&body.to_string(), proj);
        serde_json::from_str::<serde_json::Value>(&raw).expect("valid JSON response")
    };

    // 1. Web WASM `load_script(revision: 1) -> edit -> undo -> undo -> redo -> undo`
    let mut undo_w = WasmStudioWorker::new();
    let starter = r#"bpm: 124
kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hihat)
bass = Saw()
lead = Saw()
pad = Sine()
#m 2bars {
    kick [x _ x _]
}
"#;
    let l0 = call(
        &mut undo_w,
        "m40_2_rev1",
        serde_json::json!({"cmd": "load_script", "code": starter, "revision": 1}),
    );
    assert_eq!(l0["revision"], 1);
    assert!(!undo_w.core.can_undo());
    assert_eq!(
        tonalang::lens::extract_document_lens(&undo_w.core.state().code_text)
            .instruments
            .len(),
        6
    );

    let edited = call(
        &mut undo_w,
        "m40_2_rev1",
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {"event_kind": "duplicate_track", "track_id": "lead"}
        }),
    );
    assert_eq!(
        tonalang::lens::extract_document_lens(edited["code"].as_str().expect("code"))
            .instruments
            .len(),
        7
    );
    assert!(undo_w.core.can_undo());

    // 1st undo restores exact 6-track baseline; 2nd undo stops at 6 tracks; redo restores 7!
    let u1 = call(
        &mut undo_w,
        "m40_2_rev1",
        serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "undo"}}),
    );
    assert_eq!(
        tonalang::lens::extract_document_lens(u1["code"].as_str().expect("u1"))
            .instruments
            .len(),
        6
    );
    assert!(!undo_w.core.can_undo() && undo_w.core.can_redo());

    let u2 = call(
        &mut undo_w,
        "m40_2_rev1",
        serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "undo"}}),
    );
    assert_eq!(
        tonalang::lens::extract_document_lens(u2["code"].as_str().expect("u2"))
            .instruments
            .len(),
        6
    );
    assert!(undo_w.core.can_redo());

    let redo = call(
        &mut undo_w,
        "m40_2_rev1",
        serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "jj_redo"}}),
    );
    assert_eq!(
        tonalang::lens::extract_document_lens(redo["code"].as_str().expect("redo"))
            .instruments
            .len(),
        7
    );
    let u3 = call(
        &mut undo_w,
        "m40_2_rev1",
        serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "undo"}}),
    );
    assert_eq!(
        tonalang::lens::extract_document_lens(u3["code"].as_str().expect("u3"))
            .instruments
            .len(),
        6
    );

    // 2. Web WASM `consolidate_selection` & `consolidate_clips` render 32f WAV into CAS + bank!
    let mut cons_w = WasmStudioWorker::for_project("m40_2_cons");
    let sr = 48_000_u32;
    let spb = 24_000_usize;
    let (wav_a, _) = encode_wav_bytes(
        &vec![0.5_f32; 2 * spb * 2],
        2,
        sr,
        WavEncodingFormat::Float32,
    );
    let (wav_b, _) = encode_wav_bytes(
        &vec![0.25_f32; 2 * spb * 2],
        2,
        sr,
        WavEncodingFormat::Float32,
    );
    cons_w
        .register_sample_wav_bytes("samples/wa.wav", &wav_a, true)
        .expect("reg wa");
    cons_w
        .register_sample_wav_bytes("samples/wb.wav", &wav_b, true)
        .expect("reg wb");
    assert_eq!(cons_w.opfs.take_pending_cas_blobs().len(), 2);

    let audio_src = r#"bpm: 120
vox = Audio()
song {
    vox 1 "samples/wa.wav" dur: 1beat fade_out: 0.25beats name: "a"
    vox 1.3 "samples/wb.wav" dur: 1beat fade_in: 0.25beats name: "b"
}
"#;
    call(
        &mut cons_w,
        "m40_2_cons",
        serde_json::json!({"cmd": "load_script", "code": audio_src}),
    );
    let c_resp = call(
        &mut cons_w,
        "m40_2_cons",
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {"event_kind": "consolidate_selection", "track_id": "vox", "clip_ids": ["a", "b"]}
        }),
    );
    assert_ne!(c_resp["status"], "error", "{c_resp}");
    let cons_path = "audio/consolidated/vox_0b_3b.wav";
    assert!(c_resp["code"].as_str().expect("c").contains(cons_path));
    assert!(cons_w.sample_bank.contains_key(cons_path));
    let cons_entry = cons_w
        .opfs
        .active_sample_cas_index()
        .and_then(|idx| idx.get(cons_path))
        .cloned()
        .expect("consolidated WAV indexed in OPFS CAS");
    let drained = cons_w.opfs.take_pending_cas_blobs();
    assert!(
        drained
            .iter()
            .any(|(sha, bytes)| sha == &cons_entry.sha256 && bytes.starts_with(b"RIFF")),
        "Consolidated 32f WAV must drain to durable binary CAS"
    );

    // 3. Web WASM `freeze_track` (32f CAS + missing-sample rollback) & `unfreeze_track` (purge!)
    let mut frz_w = WasmStudioWorker::new();
    let bad_src = r#"bpm: 120
vox = Sample("missing_wasm.wav")
#a 1bar {
    vox [C4]
}
"#;
    call(
        &mut frz_w,
        "m40_2_frz_bad",
        serde_json::json!({"cmd": "load_script", "code": bad_src}),
    );
    let before_bad = frz_w.core.state().code_text.clone();
    let bad_frz = call(
        &mut frz_w,
        "m40_2_frz_bad",
        serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "freeze_track", "track_id": "vox"}}),
    );
    assert_eq!(bad_frz["status"], "error");
    assert_eq!(frz_w.core.state().code_text, before_bad);
    assert!(frz_w.sample_wav_blobs.is_empty());

    let mut ok_frz_w = WasmStudioWorker::new();
    let frz_song = r#"bpm: 120
lead = Saw(cutoff: 1600hz).reverb(decay: 0.85, mix: 0.4)
#v 2bars {
    lead [C4 E4 G4 B4]
}
song {
    #v x2
}
"#;
    call(
        &mut ok_frz_w,
        "m40_2_frz_ok",
        serde_json::json!({"cmd": "load_script", "code": frz_song}),
    );
    let f_resp = call(
        &mut ok_frz_w,
        "m40_2_frz_ok",
        serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "freeze_track", "track_id": "lead"}}),
    );
    assert_ne!(f_resp["status"], "error", "{f_resp}");
    let frz_path = "audio/freeze/lead.wav";
    let f_code = f_resp["code"].as_str().expect("frozen code");
    assert!(f_code.contains("dur: 6bars") && f_code.contains("warp: #off"));
    assert!(ok_frz_w.sample_bank.contains_key(frz_path));
    assert!(ok_frz_w.sample_wav_blobs.contains_key(frz_path));
    let frz_sha = ok_frz_w
        .opfs
        .active_sample_cas_index()
        .and_then(|idx| idx.get(frz_path))
        .expect("frozen CAS entry")
        .sha256
        .clone();
    assert!(ok_frz_w.opfs.has_cas_blob(&frz_sha) && ok_frz_w.idb.has_binary_blob(&frz_sha));

    let uf_resp = call(
        &mut ok_frz_w,
        "m40_2_frz_ok",
        serde_json::json!({"cmd": "dispatch_studio_event", "event": {"event_kind": "unfreeze_track", "track_id": "lead"}}),
    );
    assert_eq!(uf_resp["retired_wav_path"], frz_path);
    assert_eq!(uf_resp["code"], frz_song);
    assert!(!ok_frz_w.sample_bank.contains_key(frz_path));
    assert!(!ok_frz_w.sample_bank.contains_key("audio/freeze/lead"));
    assert!(
        ok_frz_w.sample_bank.is_empty(),
        "Synth unfreeze leaked aliases: {:?}",
        ok_frz_w.sample_bank.keys().collect::<Vec<_>>()
    );
    assert!(!ok_frz_w.sample_wav_blobs.contains_key(frz_path));
    assert!(
        ok_frz_w
            .opfs
            .active_sample_cas_index()
            .is_none_or(|idx| !idx.contains_key(frz_path))
    );
    assert!(!ok_frz_w.opfs.has_cas_blob(&frz_sha) && !ok_frz_w.idb.has_binary_blob(&frz_sha));
    assert!(
        ok_frz_w.opfs.take_pending_cas_hashes().is_empty(),
        "Unfreeze CAS eviction must purge unreferenced pending_cas_hashes"
    );

    // 3b. Freeze + unfreeze `vox = Sample("samples/vox.wav")` preserves user sample aliases!
    let mut vox_frz_w = WasmStudioWorker::for_project("m40_2_frz_vox");
    let orig_vox_pcm: Vec<f32> = (0..4800)
        .map(|i| ((i as f32) * core::f32::consts::TAU * 330.0 / (sr as f32)).sin() * 0.42)
        .collect();
    let (vox_wav, vox_sha) = encode_wav_bytes(&orig_vox_pcm, 1, sr, WavEncodingFormat::Float32);
    vox_frz_w
        .register_sample_wav_bytes("samples/vox.wav", &vox_wav, true)
        .expect("reg vox");
    assert_eq!(vox_frz_w.sample_bank["samples/vox.wav"].data, orig_vox_pcm);
    assert_eq!(vox_frz_w.sample_bank["vox.wav"].data, orig_vox_pcm);
    let vox_song = r#"bpm: 120
vox = Sample("samples/vox.wav").lpf(cutoff: 900hz)
#a 1bar {
    vox [C4 _ C4 _]
}
song {
    #a
}
"#;
    call(
        &mut vox_frz_w,
        "m40_2_frz_vox",
        serde_json::json!({"cmd": "load_script", "code": vox_song}),
    );
    for custom in [serde_json::Value::Null, serde_json::json!("custom/vox.wav")] {
        let retired = custom.as_str().unwrap_or("audio/freeze/vox.wav");
        let retired_stem = retired.strip_suffix(".wav").expect("wav");
        let vf = call(
            &mut vox_frz_w,
            "m40_2_frz_vox",
            serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {"event_kind": "freeze_track", "track_id": "vox", "freeze_wav_path": custom}
            }),
        );
        assert_ne!(vf["status"], "error", "{vf}");
        assert!(vox_frz_w.sample_bank.contains_key(retired));
        if retired.starts_with("audio/freeze/") {
            assert_eq!(vox_frz_w.sample_bank["samples/vox.wav"].data, orig_vox_pcm);
            assert_eq!(vox_frz_w.sample_bank["vox.wav"].data, orig_vox_pcm);
        }
        let vu = call(
            &mut vox_frz_w,
            "m40_2_frz_vox",
            serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {"event_kind": "unfreeze_track", "track_id": "vox"}
            }),
        );
        assert_eq!(vu["retired_wav_path"], retired);
        assert!(!vox_frz_w.sample_bank.contains_key(retired));
        assert!(!vox_frz_w.sample_bank.contains_key(retired_stem));
        assert_eq!(vox_frz_w.sample_bank["samples/vox.wav"].data, orig_vox_pcm);
        assert_eq!(vox_frz_w.sample_bank["vox.wav"].data, orig_vox_pcm);
        assert_eq!(vox_frz_w.sample_bank["vox"].data, orig_vox_pcm);
    }
    assert_eq!(vox_frz_w.opfs.take_pending_cas_hashes(), vec![vox_sha]);

    // 3c. Surgical `consolidate_clips` honors preferences sample_rate + hydrated WAV blobs!
    let mut surg_w = WasmStudioWorker::for_project("m40_2_surg_cons");
    surg_w.core.state_mut().preferences.device.sample_rate = 44_100;
    let (sa, _) = encode_wav_bytes(
        &vec![0.4_f32; 44_100],
        2,
        44_100,
        WavEncodingFormat::Float32,
    );
    let (sb, _) = encode_wav_bytes(
        &vec![0.2_f32; 44_100],
        2,
        44_100,
        WavEncodingFormat::Float32,
    );
    surg_w.sample_wav_blobs.insert("samples/sa.wav".into(), sa);
    surg_w.sample_wav_blobs.insert("samples/sb.wav".into(), sb);
    call(
        &mut surg_w,
        "m40_2_surg_cons",
        serde_json::json!({
            "cmd": "load_script",
            "code": r#"bpm: 120
vox = Audio()
song {
    vox 1 "samples/sa.wav" dur: 1beat name: "a"
    vox 1.3 "samples/sb.wav" dur: 1beat name: "b"
}
"#
        }),
    );
    let sc = call(
        &mut surg_w,
        "m40_2_surg_cons",
        serde_json::json!({"cmd": "consolidate_clips", "track_id": "vox", "clip_ids": ["a", "b"]}),
    );
    assert_ne!(sc["status"], "error", "{sc}");
    assert_eq!(
        surg_w.sample_bank["audio/consolidated/vox_0b_3b.wav"].sample_rate as u32,
        44_100
    );

    // 4. Web WASM `rebase_client_pending_edits`: `remote_op_id` + chained +3/-3 + insert+backspace!
    let ot_resp = call(
        &mut ok_frz_w,
        "m40_2_frz_ok",
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "rebase_client_pending_edits",
                "remote_source": "aXYbcd",
                "relative_path": "main.tona",
                "remote_revision": 2,
                "remote_author_peer_id": "alice",
                "remote_op_id": "other_tab",
                "local_peer_id": "alice",
                "remote_start_byte": 1,
                "remote_end_byte": 1,
                "remote_replacement_len": 2,
                "local_cursor_byte": 5,
                "pending_edits": [
                    {"op_id": "op_ins", "start_byte": 1, "end_byte": 1, "replacement_text": "hello"},
                    {"op_id": "op_bs", "start_byte": 5, "end_byte": 6, "replacement_text": ""}
                ]
            }
        }),
    );
    assert_eq!(ot_resp["outcome"]["acked_op_ids"], serde_json::json!([]));
    assert_eq!(ot_resp["outcome"]["composed_source"], "aXYhellbcd");
    let ot_ack = call(
        &mut ok_frz_w,
        "m40_2_frz_ok",
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "rebase_client_pending_edits",
                "remote_source": "aXYhellobcd",
                "relative_path": "main.tona",
                "remote_revision": 3,
                "remote_author_peer_id": "alice",
                "remote_op_id": "op_ins",
                "local_peer_id": "alice",
                "remote_start_byte": 3,
                "remote_end_byte": 3,
                "remote_replacement_len": 5,
                "local_cursor_byte": 7,
                "pending_edits": ot_resp["outcome"]["rebased_pending_edits"]
            }
        }),
    );
    assert_eq!(
        ot_ack["outcome"]["acked_op_ids"],
        serde_json::json!(["op_ins"])
    );
    assert_eq!(ot_ack["outcome"]["composed_source"], "aXYhellbcd");

    // 4b. Web WASM 3 sequentially chained edits with +3 and -3 length deltas vs remote insert & delete
    let ot_chain = call(
        &mut ok_frz_w,
        "m40_2_frz_ok",
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "rebase_client_pending_edits",
                "remote_source": r#"// r
bpm: 120
lead = SawOsc()
bass = Sine()
"#,
                "relative_path": "main.tona",
                "remote_revision": 4,
                "remote_author_peer_id": "bob",
                "remote_op_id": "bob_4",
                "local_peer_id": "alice",
                "remote_start_byte": 0,
                "remote_end_byte": 0,
                "remote_replacement_len": 5,
                "local_cursor_byte": 40,
                "pending_edits": [
                    {"op_id": "c0_p3", "start_byte": 5, "end_byte": 8, "replacement_text": "128.50"},
                    {"op_id": "c1_m3", "start_byte": 19, "end_byte": 25, "replacement_text": "Saw"},
                    {"op_id": "c2_p3", "start_byte": 32, "end_byte": 36, "replacement_text": "FmSynth"}
                ]
            }
        }),
    );
    assert_eq!(
        ot_chain["outcome"]["composed_source"],
        r#"// r
bpm: 128.50
lead = Saw()
bass = FmSynth()
"#
    );
}
