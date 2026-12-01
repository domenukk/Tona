//! `M40.1` integration suite: durable generated-WAV CAS persistence (bounce/comp/take/empty-clip),
//! durable named-blob `jj` VCS history, project-independent global user device presets
//! (`__tona_user_device_presets__`), deduplicated `Arc<[u8]>` CAS memory, zero-duplicate FLAC &
//! streaming Stems ZIP export, and friendly `config_required` Co-Producer status.

use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};
use tona_studio_wasm::{
    WasmStudioWorker,
    opfs_store::{GLOBAL_USER_DEVICE_PRESETS_KEY, JJ_REPO_NAMED_BLOB},
    samples_sync::CompTakeSegmentSpec,
};
use tonalang::{
    ffi_offline_render::decode_wav_bytes_to_sample_buffer,
    workspace::{compute_sha256_bytes_hex, export_and_bundle::read_stems_zip_entries},
};

static GLOBAL_WORKER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn synthesize_sine_stereo(frames: usize, freq_hz: f32, sample_rate: f32) -> (Vec<f32>, Vec<f32>) {
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for idx in 0..frames {
        let phase = core::f32::consts::TAU * freq_hz * (idx as f32) / sample_rate;
        left.push(phase.sin() * 0.55);
        right.push((phase * 1.5).sin() * 0.45);
    }
    (left, right)
}

fn synthesize_wav16(frames: usize, freq_hz: f32, sample_rate: u32) -> Vec<u8> {
    let (l, r) = synthesize_sine_stereo(frames, freq_hz, sample_rate as f32);
    let interleaved: Vec<f32> = l.into_iter().zip(r).flat_map(<[f32; 2]>::from).collect();
    encode_wav_bytes(&interleaved, 2, sample_rate, WavEncodingFormat::Pcm16).0
}

#[test]
fn m40_1_generated_wavs_drain_to_cas_and_play_audible_audio_after_full_reload() {
    let mut worker = WasmStudioWorker::for_project("m40_cas_proj");
    let starter = "\
bpm: 120
lead = PolySynth(cutoff: 1800hz)
vox = Audio(in: 1)
gtr = Audio()

#verse 4bars {
    lead [C4 E4 G4 B4]
}

song {
    #verse
}
";
    let load_resp = worker.execute_bridge_command_json(
        &serde_json::json!({ "cmd": "load_script", "code": starter }).to_string(),
        "m40_cas_proj",
    );
    assert!(load_resp.contains("document_updated"));

    // 1. Bounce lead clip in place -> queues generated bounce WAV in pending CAS
    let bounce_resp_raw = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "bounce_in_place",
                "track_id": "lead",
                "start_beat": 0.0,
                "duration_beats": 4.0
            }
        })
        .to_string(),
        "m40_cas_proj",
    );
    assert!(
        bounce_resp_raw.contains("document_updated"),
        "bounce_in_place failed: {bounce_resp_raw}"
    );

    // 2. Record two loop auto-punch takes via immediate-envelope commit API
    let (take1_l, take1_r) = synthesize_sine_stereo(24_000, 330.0, 48_000.0);
    let commit1_raw = worker.register_recorded_take_pcm_with_envelope_json(
        "vox",
        "audio/rec/vox_take1.wav",
        &take1_l,
        &take1_r,
        48_000.0,
        Some(4.0),
    );
    let commit1: serde_json::Value = serde_json::from_str(&commit1_raw).expect("commit1 json");
    assert_eq!(commit1["ok"], true);
    assert_eq!(commit1["status"], "document_updated");
    assert!(commit1["envelope"]["state_delta"].is_object());
    assert!(
        commit1["code"]
            .as_str()
            .is_some_and(|c| c.contains("audio/rec/vox_take1.wav"))
    );

    let (take2_l, take2_r) = synthesize_sine_stereo(24_000, 440.0, 48_000.0);
    let commit2_raw = worker.register_recorded_take_pcm_with_envelope_json(
        "vox",
        "audio/rec/vox_take2.wav",
        &take2_l,
        &take2_r,
        48_000.0,
        Some(4.0),
    );
    let commit2: serde_json::Value = serde_json::from_str(&commit2_raw).expect("commit2 json");
    assert_eq!(commit2["ok"], true);

    // 3. Comp takes 1 & 2 into a composite WAV -> queues generated comp WAV in pending CAS
    let comp_res = worker
        .comp_takes_into_song(
            "vox",
            &[
                CompTakeSegmentSpec {
                    take_path: String::from("audio/rec/vox_take1.wav"),
                    start_beat: 0.0,
                    end_beat: 0.5,
                    source_offset_beats: 0.0,
                },
                CompTakeSegmentSpec {
                    take_path: String::from("audio/rec/vox_take2.wav"),
                    start_beat: 0.5,
                    end_beat: 1.0,
                    source_offset_beats: 0.0,
                },
            ],
            5.0,
        )
        .expect("comp_takes_into_song");
    assert!(
        std::path::Path::new(&comp_res.comp_path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
    );

    // 4. Create empty audio lane clip on Audio() track -> queues silence.wav in pending CAS
    let empty_clip_raw = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "create_empty_lane_clip",
                "track_id": "gtr",
                "start_beat": 8.0,
                "duration_beats": 2.0
            }
        })
        .to_string(),
        "m40_cas_proj",
    );
    assert!(empty_clip_raw.contains("document_updated"));

    // Drain all pending generated CAS blobs + manifest + state snapshot (simulating browser IDB/OPFS)
    let drained_cas = worker.take_pending_cas_blobs();
    assert!(
        drained_cas.len() >= 5,
        "expected >= 5 generated CAS WAVs (bounce + 2 takes + comp + silence), got {}",
        drained_cas.len()
    );
    assert!(
        worker.take_pending_cas_blobs().is_empty(),
        "second drain must be empty"
    );
    for (sha, bytes) in &drained_cas {
        assert_eq!(compute_sha256_bytes_hex(bytes), *sha);
        assert!(bytes.starts_with(b"RIFF"));
    }
    let saved_manifest = worker.save_samples_manifest_json();
    let saved_code = worker.core.state().code_text.clone();

    // Simulate full browser reload into a brand-new WasmStudioWorker with only persisted CAS + manifest + code
    let mut reloaded = WasmStudioWorker::for_project("m40_cas_proj_reloaded");
    for (sha, bytes) in &drained_cas {
        reloaded
            .opfs
            .save_cas_blob_with_pending(sha, bytes, false)
            .expect("hydrate CAS blob");
    }
    assert!(reloaded.load_samples_manifest_json(&saved_manifest));
    assert!(
        reloaded.take_pending_cas_blobs().is_empty(),
        "hydrating persisted CAS blobs must not re-mark them dirty"
    );
    reloaded.execute_bridge_command_json(
        &serde_json::json!({ "cmd": "load_script", "code": saved_code }).to_string(),
        "m40_cas_proj_reloaded",
    );

    // Export WAV on the reloaded worker -> bounced & comped clips MUST render real audible audio!
    let rendered_wav = reloaded
        .export_wav(48_000, 16, Some(String::from("vox")))
        .expect("export reloaded vox stem");
    let decoded = decode_wav_bytes_to_sample_buffer(&rendered_wav).expect("decode reloaded vox");
    let peak = decoded
        .data
        .iter()
        .copied()
        .fold(0.0_f32, |acc, s| acc.max(s.abs()));
    assert!(
        peak > 0.05,
        "reloaded comped/recorded audio clip must play real audible PCM, got peak={peak}"
    );
}

#[test]
fn m40_1_durable_named_blobs_preserve_jj_history_and_append_global_user_presets_across_reload() {
    let mut persisted_store = std::collections::BTreeMap::<String, Vec<u8>>::new();
    let flush_ops = |w: &mut WasmStudioWorker,
                     store: &mut std::collections::BTreeMap<String, Vec<u8>>| {
        for op in w.opfs.take_pending_named_blob_ops() {
            if op.op == "delete" {
                store.remove(&op.key);
            } else if op.op == "put" {
                store.insert(op.key, op.data);
            }
        }
    };

    // Session 1: create local jj snapshot, named bookmark, tag, fork branch, AND save user preset #1
    let (pre_reload_op_count, pre_reload_commit_count);
    {
        let mut w1 = WasmStudioWorker::for_project("song_alpha");
        w1.execute_bridge_command_json(
            &serde_json::json!({ "cmd": "load_script", "code": "bpm: 126\nlead = PolySynth()\n" })
                .to_string(),
            "song_alpha",
        );
        w1.execute_bridge_command_json(
            &serde_json::json!({ "cmd": "create_jj_snapshot", "label": "verse_sketch" })
                .to_string(),
            "song_alpha",
        );
        w1.execute_bridge_command_json(
            &serde_json::json!({
                "cmd": "create_named_snapshot_bookmark",
                "bookmark_name": "chorus_v1",
                "description": "Chorus hook arrangement"
            })
            .to_string(),
            "song_alpha",
        );
        w1.execute_bridge_command_json(
            &serde_json::json!({
                "cmd": "create_jj_tag",
                "bookmark_name": "v1.0-demo",
                "description": "Tagged demo milestone"
            })
            .to_string(),
            "song_alpha",
        );
        w1.execute_bridge_command_json(
            &serde_json::json!({ "cmd": "fork_jj_branch", "branch_name": "club_edit" }).to_string(),
            "song_alpha",
        );

        let p1_raw = w1.execute_bridge_command_json(
            &serde_json::json!({
                "cmd": "save_user_device_preset",
                "preset": "Deep Sub Filter",
                "module_type": "LowPass",
                "args_code": "cutoff: 110hz, res: 0.4"
            })
            .to_string(),
            "song_alpha",
        );
        assert!(p1_raw.contains("Deep Sub Filter"));

        // Verify named-blob delete also drains cleanly
        w1.opfs
            .save_named_blob("ephemeral.bin", b"temp")
            .expect("save temp");
        flush_ops(&mut w1, &mut persisted_store);
        assert!(persisted_store.contains_key("song_alpha/ephemeral.bin"));
        assert!(w1.opfs.delete_named_blob("ephemeral.bin"));
        flush_ops(&mut w1, &mut persisted_store);
        assert!(!persisted_store.contains_key("song_alpha/ephemeral.bin"));

        pre_reload_op_count = w1.jj_repo.op_log.len();
        pre_reload_commit_count = w1.jj_repo.commits.len();
        assert!(
            persisted_store.contains_key(&format!("song_alpha/{JJ_REPO_NAMED_BLOB}")),
            "jj_repo.json must flush as durable named blob"
        );
        assert!(
            persisted_store.contains_key(GLOBAL_USER_DEVICE_PRESETS_KEY),
            "user device presets must flush under global project-independent key"
        );
    }

    // Session 2 (cold reload): hydrate persisted named blobs BEFORE handling commands
    {
        let mut w2 = WasmStudioWorker::for_project("song_alpha");
        for (key, bytes) in &persisted_store {
            assert!(w2.hydrate_persisted_named_blob(key, bytes));
        }

        // Verify ALL jj commits, bookmarks, tags, branches, and op-log survived reload!
        assert_eq!(w2.jj_repo.op_log.len(), pre_reload_op_count);
        assert_eq!(w2.jj_repo.commits.len(), pre_reload_commit_count);
        for expected_ref in [
            "main",
            "verse_sketch",
            "chorus_v1",
            "v1.0-demo",
            "club_edit",
        ] {
            assert!(
                w2.jj_repo.bookmarks.contains_key(expected_ref),
                "missing jj ref '{expected_ref}' after reload"
            );
        }

        // Save preset #2 after reload -> MUST append to preset #1 (never wipe!)
        let p2_raw = w2.execute_bridge_command_json(
            &serde_json::json!({
                "cmd": "save_user_device_preset",
                "preset": "Lush Shimmer Hall",
                "module_type": "Reverb",
                "args_code": "mix: 0.38, decay: 3.5s"
            })
            .to_string(),
            "song_alpha",
        );
        let p2_val: serde_json::Value = serde_json::from_str(&p2_raw).expect("preset2 json");
        let names: Vec<&str> = p2_val["presets"]
            .as_array()
            .expect("presets array")
            .iter()
            .filter_map(|p| p["name"].as_str())
            .collect();
        assert_eq!(names, vec!["Deep Sub Filter", "Lush Shimmer Hall"]);

        // Switch to a completely different project `song_beta` -> BOTH global presets remain available!
        let list_beta_raw = w2.execute_bridge_command_json(
            &serde_json::json!({ "cmd": "list_user_device_presets" }).to_string(),
            "song_beta",
        );
        let list_beta: serde_json::Value = serde_json::from_str(&list_beta_raw).expect("list json");
        let beta_names: Vec<&str> = list_beta["presets"]
            .as_array()
            .expect("beta presets")
            .iter()
            .filter_map(|p| p["name"].as_str())
            .collect();
        assert_eq!(beta_names, vec!["Deep Sub Filter", "Lush Shimmer Hall"]);

        // Even deleting song_alpha's storage never deletes global user presets!
        w2.opfs.delete_project_data("song_alpha");
        let after_del = w2.load_user_device_presets_json();
        assert!(after_del.contains("Deep Sub Filter"));
        assert!(after_del.contains("Lush Shimmer Hall"));
    }
}

#[test]
fn m40_1_deduplicated_cas_memory_zero_duplicate_flac_streaming_stems_zip_and_config_required_ai() {
    let mut worker = WasmStudioWorker::for_project("m40_mem_proj");
    let wav = synthesize_wav16(4_800, 220.0, 48_000);
    let expected_sha = compute_sha256_bytes_hex(&wav);

    // Register identical WAV bytes across 3 paths via typed binary byte-slice entrypoint
    for path in ["stem.wav", "audio/stem.wav", "@samples/stem.wav"] {
        let resp_raw =
            worker.execute_load_custom_sample_wav_bytes(path, &wav, "m40_mem_proj", true);
        let resp: serde_json::Value = serde_json::from_str(&resp_raw).expect("pyramid resp");
        assert_eq!(resp["status"], "waveform_pyramid_ready");
        assert_eq!(resp["sha256_hex"], expected_sha);
    }

    // Only ONE canonical CAS blob, ZERO duplicate WAV payload bytes in idb.blobs (1-byte index marker only),
    // ZERO WAV copies in fallback_blobs, and at most ONE entry in sample_wav_blobs!
    assert_eq!(worker.canonical_cas_blob_count(), 1);
    assert_eq!(worker.idb.blob_count(), 1);
    assert_eq!(
        worker
            .idb
            .get_binary_blob(&expected_sha)
            .expect("idb cas marker")
            .byte_len,
        1,
        "IdbStore must hold only a 1-byte CAS presence marker, never a duplicate WAV copy"
    );
    assert_eq!(
        worker.sample_wav_blobs.len(),
        1,
        "alias paths with identical sha256 must not duplicate sample_wav_blobs"
    );
    assert_eq!(
        worker.opfs.raw_fallback_blob_count(),
        1,
        "only samples_manifest.json may live in fallback_blobs; WAV bytes must live strictly in CAS"
    );
    assert_eq!(
        worker.opfs.read_named_blob("samples/stem.wav").as_deref(),
        Some(wav.as_slice())
    );
    let arc_a = worker.opfs.read_cas_blob_arc(&expected_sha).expect("arc a");
    let arc_b = worker.opfs.read_cas_blob_arc(&expected_sha).expect("arc b");
    assert!(std::sync::Arc::ptr_eq(&arc_a, &arc_b));

    // Outbound worklet summary carries zero serialized JSON float samples (`"pcm":[]`)
    let outbox = worker.drain_audio_worklet_messages().join("\n");
    assert!(outbox.contains("\"type\":\"load_sample_pcm\""));
    assert!(outbox.contains("\"pcm\":[]"));

    // FLAC export must NOT duplicate flac_bytes into audio_bytes
    worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "load_script",
            "code": "bpm: 120\nbass = PolySynth()\nlead = Saw()\n#main 2bars {\n    bass [C2 _ G2 _]\n    lead [C4 E4 G4 C5]\n}\nsong {\n    #main\n}\n"
        })
        .to_string(),
        "m40_mem_proj",
    );
    let flac_raw = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "export_flac_audio",
            "duration_seconds": 0.5,
            "sample_rate": 44100,
            "bit_depth": 16
        })
        .to_string(),
        "m40_mem_proj",
    );
    let flac_val: serde_json::Value = serde_json::from_str(&flac_raw).expect("flac json");
    assert_eq!(flac_val["status"], "flac_audio_exported");
    assert!(
        flac_val["flac_bytes"]
            .as_array()
            .is_some_and(|a| a.len() > 64)
    );
    assert!(
        flac_val.get("audio_bytes").is_none(),
        "export_flac_audio must not clone duplicate audio_bytes alongside flac_bytes"
    );

    // Streaming Stems ZIP contains master.wav + bass.wav + lead.wav, all valid RIFF WAVs
    let zip_raw = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "export_stems_zip",
            "duration_seconds": 0.5,
            "sample_rate": 44100,
            "bit_depth": 16
        })
        .to_string(),
        "m40_mem_proj",
    );
    let zip_val: serde_json::Value = serde_json::from_str(&zip_raw).expect("zip json");
    assert_eq!(zip_val["status"], "stems_zip_exported");
    let zip_bytes: Vec<u8> = zip_val["zip_bytes"]
        .as_array()
        .expect("zip_bytes")
        .iter()
        .map(|b| b.as_u64().expect("u8") as u8)
        .collect();
    let entries = read_stems_zip_entries(&zip_bytes).expect("valid zip archive");
    for expected_stem in ["master.wav", "bass.wav", "lead.wav"] {
        let stem_data = entries.get(expected_stem).expect("stem entry present");
        assert!(stem_data.starts_with(b"RIFF"));
    }

    // Standalone WASM `run_co_producer_agent` returns structured `config_required` (zero error, zero internal strings)
    let ai_raw = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "run_co_producer_agent",
            "prompt": "suggest a bassline variation",
            "mode": "Compose"
        })
        .to_string(),
        "m40_mem_proj",
    );
    let ai_val: serde_json::Value = serde_json::from_str(&ai_raw).expect("ai json");
    assert_eq!(ai_val["status"], "config_required");
    assert_eq!(ai_val["agent_status"], "config_required");
    assert_eq!(ai_val["is_error"], false);
    let reply = ai_val["reply"].as_str().expect("reply text");
    assert!(reply.contains("Studio Settings"));
    assert!(reply.contains("TONA_LLM_ENDPOINT"));
    assert!(!reply.contains("/home/"));
}

#[test]
fn m40_1_save_as_preserves_dedup_aliases_worklet_sync_groups_aliases_presets_hydrate_and_surgical_consolidate_persists()
 {
    let mut worker = WasmStudioWorker::for_project("proj_origin");
    let shared_wav = synthesize_wav16(24_000, 523.25, 48_000);
    let second_wav = synthesize_wav16(24_000, 659.25, 48_000);

    // 1. Save a global user device preset BEFORE creating/saving-as new projects
    let save_preset = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "save_user_device_preset",
            "preset": "Velvet Tape Comp",
            "module_type": "Compressor",
            "args_code": "threshold: -16db, ratio: 3.0"
        })
        .to_string(),
        "proj_origin",
    );
    assert!(save_preset.contains("Velvet Tape Comp"));

    // 2. Register two distinct-basename logical sample paths sharing the exact same SHA-256 WAV bytes
    worker
        .register_sample_wav_bytes("audio/hook_a.wav", &shared_wav, false)
        .expect("register hook_a");
    worker
        .register_sample_wav_bytes("audio/hook_b.wav", &shared_wav, false)
        .expect("register hook_b");
    assert_eq!(worker.canonical_cas_blob_count(), 1);
    assert_eq!(worker.sample_wav_blobs.len(), 1);
    assert_eq!(worker.take_pending_cas_blobs().len(), 1);

    let script = "\
bpm: 120
vox = Audio()
song {
    vox 1 \"audio/hook_a.wav\"
    vox 2 \"audio/hook_b.wav\"
}
";
    worker.execute_bridge_command_json(
        &serde_json::json!({ "cmd": "load_script", "code": script }).to_string(),
        "proj_origin",
    );

    // 3. `save_project_as` must preserve BOTH same-SHA aliases in CAS index & manifest AND keep global preset visible!
    let save_as_raw = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "save_project_as",
            "new_name": "Hook Remix",
            "target_id": "proj_remix"
        })
        .to_string(),
        "proj_origin",
    );
    assert!(
        save_as_raw.contains("project_saved_as"),
        "save_project_as failed: {save_as_raw}"
    );
    assert!(
        worker
            .core
            .state()
            .preferences_json
            .contains("Velvet Tape Comp"),
        "save_project_as fresh project scope must immediately hydrate global user_device_presets"
    );
    assert!(worker.lookup_sample_cas_index("audio/hook_a.wav").is_some());
    assert!(
        worker.lookup_sample_cas_index("audio/hook_b.wav").is_some(),
        "deduplicated same-SHA alias audio/hook_b.wav must survive save_project_as"
    );
    let remix_manifest = worker.save_samples_manifest_json();
    assert!(remix_manifest.contains("audio/hook_a.wav"));
    assert!(remix_manifest.contains("audio/hook_b.wav"));

    // 4. Switch away and back to `proj_remix`, then run `sync_all_samples_to_audio_worklet` -> emits
    //    a SINGLE `load_sample_pcm` transfer carrying BOTH `["audio/hook_a.wav", "audio/hook_b.wav"]` aliases!
    worker.execute_bridge_command_json(
        &serde_json::json!({ "cmd": "switch_project", "target_id": "proj_origin" }).to_string(),
        "proj_remix",
    );
    worker.execute_bridge_command_json(
        &serde_json::json!({ "cmd": "switch_project", "target_id": "proj_remix" }).to_string(),
        "proj_origin",
    );
    assert!(worker.lookup_sample_cas_index("audio/hook_a.wav").is_some());
    assert!(worker.lookup_sample_cas_index("audio/hook_b.wav").is_some());
    let drained_prior = worker.drain_audio_worklet_messages();
    assert!(drained_prior.iter().any(|m| m.contains("load_sample_pcm")));
    worker.sync_all_samples_to_audio_worklet();
    let worklet_msgs = worker.drain_audio_worklet_messages();
    let sample_msgs: Vec<serde_json::Value> = worklet_msgs
        .iter()
        .map(|m| serde_json::from_str::<serde_json::Value>(m).expect("valid worklet JSON"))
        .filter(|v| v["type"] == "load_sample_pcm")
        .collect();
    assert_eq!(
        sample_msgs.len(),
        1,
        "shared SHA-256 aliases must post ONE binary Float32Array transfer, got: {sample_msgs:?}"
    );
    let sent_aliases: Vec<&str> = sample_msgs[0]["aliases"]
        .as_array()
        .expect("grouped aliases array")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert_eq!(sent_aliases, vec!["audio/hook_a.wav", "audio/hook_b.wav"]);

    // 5. Surgical `consolidate_clips` on two distinct audio clips renders WAV and registers it in binary CAS!
    worker
        .register_sample_wav_bytes("audio/bridge_c.wav", &second_wav, false)
        .expect("register bridge_c");
    assert_eq!(worker.take_pending_cas_blobs().len(), 1);
    let two_clip_src = "\
bpm: 120
vox = Audio()
song {
    vox 1 \"audio/hook_a.wav\"
    vox 1.3 \"audio/bridge_c.wav\"
}
";
    worker.execute_bridge_command_json(
        &serde_json::json!({ "cmd": "load_script", "code": two_clip_src }).to_string(),
        "proj_remix",
    );
    let consol_raw = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "consolidate_clips",
            "track_id": "vox",
            "start_beat": 0.0,
            "end_beat": 4.0
        })
        .to_string(),
        "proj_remix",
    );
    assert!(
        consol_raw.contains("document_updated"),
        "surgical consolidate_clips must render consolidated audio clip: {consol_raw}"
    );
    assert!(
        worker
            .core
            .state()
            .code_text
            .contains("audio/consolidated/"),
        "consolidated script must reference rendered WAV: {}",
        worker.core.state().code_text
    );
    let consol_cas = worker.take_pending_cas_blobs();
    assert_eq!(
        consol_cas.len(),
        1,
        "surgical consolidate_clips must queue rendered WAV in durable pending CAS"
    );
    assert!(consol_cas[0].1.starts_with(b"RIFF"));

    // 6. Fresh `create_project` also immediately preserves global user device presets in state!
    let new_proj_raw = worker.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "create_project",
            "new_name": "Fresh Blank Session",
            "target_id": "proj_fresh_blank"
        })
        .to_string(),
        "proj_remix",
    );
    assert!(new_proj_raw.contains("project_created"));
    assert!(
        worker
            .core
            .state()
            .preferences_json
            .contains("Velvet Tape Comp"),
        "create_project must immediately hydrate global user_device_presets"
    );
}

#[test]
fn m40_8b_multi_take_sample_cas_refs_comp_path_unfreeze_cas_deletes_and_note_off() {
    let mut w1 = WasmStudioWorker::for_project("#s=m40_8b_takes_and_comp");
    let init_raw = w1.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "load_script",
            "code": "bpm: 120\nvox = Audio()\nsong {\n    loop 1..2\n}\n"
        })
        .to_string(),
        "#s=m40_8b_takes_and_comp",
    );
    assert!(init_raw.contains("document_updated"));

    // 1. Auto-punch loop-rollover takes `vox_take1.wav..vox_take3.wav` emit typed `sample_cas_refs` live
    let mut expected_take_shas = std::collections::BTreeMap::new();
    for cycle in 1..=3usize {
        let (pcm_l, pcm_r) = synthesize_sine_stereo(48_000, 220.0 * (cycle as f32), 48_000.0);
        let commit_raw = w1.register_recorded_take_pcm_with_envelope_json(
            "vox",
            &format!("audio/rec/vox_take{cycle}.wav"),
            &pcm_l,
            &pcm_r,
            48_000.0,
            Some(0.0),
        );
        let commit: serde_json::Value =
            serde_json::from_str(&commit_raw).expect("take commit json");
        assert_eq!(commit["ok"].as_bool(), Some(true), "commit: {commit_raw}");
        let take_path = commit["take_path"].as_str().expect("take_path").to_owned();
        let take_sha = commit["sha256"].as_str().expect("sha256").to_owned();
        assert_eq!(take_path, format!("audio/rec/vox_take{cycle}.wav"));
        expected_take_shas.insert(take_path, take_sha);

        let refs = commit["document_updated"]["studio_state"]["metadata"]["sample_cas_refs"]
            .as_object()
            .expect("live document_updated must include studio_state.metadata.sample_cas_refs");
        for (p, sha) in &expected_take_shas {
            assert_eq!(
                refs.get(p).and_then(serde_json::Value::as_str),
                Some(sha.as_str()),
                "live sample_cas_refs missing loop-rollover take {p}"
            );
        }
    }

    // 2. Render first comp -> response returns canonical `comp_path` and updates `sample_cas_refs`
    let comp1_raw = w1.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "render_comp_takes",
                "track_id": "vox",
                "crossfade_ms": 5.0,
                "segments": [
                    { "take_path": "audio/rec/vox_take1.wav", "start_beat": 0.0, "end_beat": 1.0, "source_offset_beats": 0.0 },
                    { "take_path": "audio/rec/vox_take3.wav", "start_beat": 1.0, "end_beat": 2.0, "source_offset_beats": 0.0 }
                ]
            }
        })
        .to_string(),
        "#s=m40_8b_takes_and_comp",
    );
    let comp1: serde_json::Value = serde_json::from_str(&comp1_raw).expect("comp1 json");
    assert_eq!(
        comp1["comp_path"].as_str(),
        Some("audio/rec/vox_comp1.wav"),
        "render_comp_takes must return canonical allocated comp_path: {comp1_raw}"
    );
    let comp1_refs = comp1["studio_state"]["metadata"]["sample_cas_refs"]
        .as_object()
        .expect("comp1 sample_cas_refs");
    assert_eq!(comp1_refs.len(), 4);
    assert!(comp1_refs.contains_key("audio/rec/vox_comp1.wav"));

    // 3. Simulate browser page reload -> `get_studio_state` preserves all 3 takes + comp1 in `sample_cas_refs`,
    //    and a new `render_comp_takes` allocates `vox_comp2.wav` (not stale RAM-counter `vox_comp1.wav`)!
    let saved_state = serde_json::to_string(w1.core.state()).expect("serialize state");
    let saved_manifest = w1.save_samples_manifest_json();
    let flushed_cas = w1.take_pending_cas_blobs();
    assert_eq!(flushed_cas.len(), 4);

    let mut w2 = WasmStudioWorker::for_project("#s=m40_8b_takes_and_comp");
    w2.core = tona_studio_core::StudioCore::with_state(
        serde_json::from_str(&saved_state).expect("restore state"),
    );
    for (sha, bytes) in &flushed_cas {
        w2.opfs
            .save_cas_blob_with_pending(sha, bytes, false)
            .expect("hydrate CAS");
    }
    assert!(w2.load_samples_manifest_json(&saved_manifest));

    let state_raw =
        w2.execute_bridge_command_json(r#"{"cmd":"get_studio_state"}"#, "#s=m40_8b_takes_and_comp");
    let state_val: serde_json::Value = serde_json::from_str(&state_raw).expect("state json");
    let reloaded_refs = state_val["studio_state"]["metadata"]["sample_cas_refs"]
        .as_object()
        .expect("reloaded get_studio_state must emit sample_cas_refs");
    for (p, sha) in &expected_take_shas {
        assert_eq!(
            reloaded_refs.get(p).and_then(serde_json::Value::as_str),
            Some(sha.as_str()),
            "reloaded sample_cas_refs lost take {p}"
        );
    }
    assert!(reloaded_refs.contains_key("audio/rec/vox_comp1.wav"));

    let comp2_raw = w2.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "render_comp_takes",
            "event": {
                "track_id": "vox",
                "crossfade_ms": 4.0,
                "segments": [
                    { "take_path": "audio/rec/vox_take2.wav", "start_beat": 0.0, "end_beat": 1.5, "source_offset_beats": 0.0 }
                ]
            }
        })
        .to_string(),
        "#s=m40_8b_takes_and_comp",
    );
    let comp2: serde_json::Value = serde_json::from_str(&comp2_raw).expect("comp2 json");
    assert_eq!(
        comp2["comp_path"].as_str(),
        Some("audio/rec/vox_comp2.wav"),
        "post-reload render_comp_takes must return canonical vox_comp2.wav: {comp2_raw}"
    );

    // 4. Freeze -> flush -> Unfreeze queues retired hash in `pending_cas_deletes` & wasm_bindgen export,
    //    and re-storing the same hash before drain clears `pending_cas_deletes`!
    let mut wf = WasmStudioWorker::for_project("m40_8b_unfreeze_cas_evict");
    wf.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "load_script",
            "code": "bpm: 120\nlead = PolySynth()\n#main 2bars {\n    lead [C4 E4 G4 B4]\n}\nsong {\n    #main\n}\n"
        })
        .to_string(),
        "m40_8b_unfreeze_cas_evict",
    );
    let frz_raw = wf.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": { "event_kind": "freeze_track", "track_id": "lead" }
        })
        .to_string(),
        "m40_8b_unfreeze_cas_evict",
    );
    assert!(
        frz_raw.contains("document_updated"),
        "freeze failed: {frz_raw}"
    );
    let frozen_blobs = wf.take_pending_cas_blobs();
    assert_eq!(frozen_blobs.len(), 1);
    let (freeze_sha, freeze_bytes) = frozen_blobs[0].clone();
    assert_eq!(wf.opfs.take_pending_cas_deletes(), Vec::<String>::new());

    let unfrz_raw = wf.execute_bridge_command_json(
        &serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": { "event_kind": "unfreeze_track", "track_id": "lead" }
        })
        .to_string(),
        "m40_8b_unfreeze_cas_evict",
    );
    let unfrz_val: serde_json::Value = serde_json::from_str(&unfrz_raw).expect("unfreeze json");
    assert!(
        !unfrz_val["studio_state"]["metadata"]["sample_cas_refs"]
            .as_object()
            .expect("sample_cas_refs after unfreeze")
            .contains_key("audio/freeze/lead.wav"),
        "unfreeze must purge retired freeze path from sample_cas_refs"
    );
    let pending_dels = wf.opfs.take_pending_cas_deletes();
    assert_eq!(pending_dels, vec![freeze_sha.clone()]);
    assert_eq!(wf.opfs.take_pending_cas_deletes(), Vec::<String>::new());

    // Re-storing an evicted hash before drain clears it from pending_cas_deletes
    wf.opfs
        .save_cas_blob(&freeze_sha, &freeze_bytes)
        .expect("re-save cas");
    assert!(wf.opfs.evict_cas_blob(&freeze_sha));
    wf.opfs
        .save_cas_blob(&freeze_sha, &freeze_bytes)
        .expect("re-store before drain");
    assert_eq!(
        wf.opfs.take_pending_cas_deletes(),
        Vec::<String>::new(),
        "re-storing a hash before drain must clear it from pending_cas_deletes"
    );

    // Verify global #[wasm_bindgen] tona_studio_wasm_take_pending_cas_deletes_json export
    {
        let _global_worker_guard = GLOBAL_WORKER_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tona_studio_wasm::tona_studio_wasm_init_for_project("m40_8b_global_unfreeze");
        let g_load = tona_studio_wasm::tona_studio_wasm_execute_bridge_command_json(
            &serde_json::json!({
                "cmd": "load_script",
                "code": "bpm: 120\nlead = PolySynth()\n#main 1bar {\n    lead [C4 E4 G4 C5]\n}\nsong {\n    #main\n}\n"
            })
            .to_string(),
            "m40_8b_global_unfreeze",
        );
        assert!(g_load.contains("document_updated"));
        let g_frz = tona_studio_wasm::tona_studio_wasm_execute_bridge_command_json(
            r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"freeze_track","track_id":"lead"}}"#,
            "m40_8b_global_unfreeze",
        );
        assert!(g_frz.contains("document_updated"));
        let added_json =
            tona_studio_wasm::opfs_store::tona_studio_wasm_take_pending_cas_hashes_json();
        let added: Vec<String> = serde_json::from_str(&added_json).expect("added hashes");
        assert_eq!(added.len(), 1);
        let g_unfrz = tona_studio_wasm::tona_studio_wasm_execute_bridge_command_json(
            r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"unfreeze_track","track_id":"lead"}}"#,
            "m40_8b_global_unfreeze",
        );
        assert!(g_unfrz.contains("document_updated"));
        let deleted_json = tona_studio_wasm::tona_studio_wasm_take_pending_cas_deletes_json();
        let deleted: Vec<String> = serde_json::from_str(&deleted_json).expect("deleted hashes");
        assert_eq!(deleted, added);
        assert_eq!(
            tona_studio_wasm::tona_studio_wasm_take_pending_cas_deletes_json(),
            "[]"
        );
    }

    // 5. Defense-in-depth `note_off` bridge command returns ok without mutating state
    let (note_off_resp, note_off_mutated) = wf.execute_bridge_command(
        &serde_json::from_str::<tona_studio_wasm::BridgeCommandRequest>(
            r#"{"cmd":"note_off","note_name":"C4"}"#,
        )
        .expect("note_off req"),
        "m40_8b_unfreeze_cas_evict",
    );
    assert!(!note_off_mutated);
    assert_eq!(note_off_resp["status"].as_str(), Some("ok"));
}

#[test]
fn m40_8g_zero_copy_binary_midi_bundle_als_cas_and_fast_aspect_gif() {
    let mut exporter = WasmStudioWorker::for_project("m40_8g_src");
    let custom_wav = synthesize_wav16(4_800, 440.0, 48_000);
    exporter
        .register_sample_wav_bytes("audio/chop_loop.wav", &custom_wav, false)
        .expect("register custom wav");
    assert_eq!(exporter.take_pending_cas_blobs().len(), 1);
    let src_script = "\
bpm: 126
root: D3
scale: #minor
lead = PolySynth(waveform: #saw, cutoff: 1500hz, gain: 0.5)
#hook 2bars {
    lead [D4:4 F4:4 A4:4 C5:4]
}
song {
    #hook
    #hook
}
";
    let load_out = exporter.execute_bridge_command_json(
        &format!(
            r#"{{"cmd":"load_script","code":{}}}"#,
            serde_json::to_string(src_script).expect("quote src")
        ),
        "m40_8g_src",
    );
    assert!(load_out.contains("document_updated"));

    // Export real MIDI SMF, .tona v3 bundle (with embedded WAV), and gzipped .als bytes
    let midi_resp: serde_json::Value = serde_json::from_str(
        &exporter.execute_bridge_command_json(r#"{"cmd":"export_midi_smf"}"#, "m40_8g_src"),
    )
    .expect("midi json");
    let midi_bytes: Vec<u8> = midi_resp["midi_bytes"]
        .as_array()
        .expect("midi_bytes")
        .iter()
        .map(|v| v.as_u64().expect("u8") as u8)
        .collect();
    assert!(midi_bytes.starts_with(b"MThd"));

    let bundle_resp: serde_json::Value =
        serde_json::from_str(&exporter.execute_bridge_command_json(
            r#"{"cmd":"export_seekable_tona_bundle_v3"}"#,
            "m40_8g_src",
        ))
        .expect("bundle json");
    let bundle_bytes: Vec<u8> = bundle_resp["bundle_bytes"]
        .as_array()
        .expect("bundle_bytes")
        .iter()
        .map(|v| v.as_u64().expect("u8") as u8)
        .collect();
    assert!(bundle_bytes.starts_with(b"TONA"));

    let als_resp: serde_json::Value = serde_json::from_str(
        &exporter.execute_bridge_command_json(r#"{"cmd":"export_ableton_als"}"#, "m40_8g_src"),
    )
    .expect("als json");
    let als_bytes: Vec<u8> = als_resp["als_bytes"]
        .as_array()
        .expect("als_bytes")
        .iter()
        .map(|v| v.as_u64().expect("u8") as u8)
        .collect();
    assert_eq!(&als_bytes[..2], &[0x1F, 0x8B]);

    // 1. Binary import_midi_bytes with append_to_project: true preserves existing kick + appends lead_2
    let mut dst = WasmStudioWorker::for_project("m40_8g_dst");
    let base_code = "bpm: 120\nkick = Drum(#kick)\nlead = PolySynth(cutoff: 900hz)\n#a 1bar {\n    kick [X _ _ _]\n}\nsong {\n    #a\n}\n";
    dst.execute_bridge_command_json(
        &format!(
            r#"{{"cmd":"load_script","code":{}}}"#,
            serde_json::to_string(base_code).expect("quote base")
        ),
        "m40_8g_dst",
    );
    let midi_append = dst.execute_import_binary_payload(
        "import_midi_bytes",
        &midi_bytes,
        r#"{"requestId":"r_mid_app","append_to_project":true,"file_name":"hook_take.mid"}"#,
        "m40_8g_dst",
    );
    assert!(midi_append.should_persist);
    assert!(midi_append.persisted_state_json.is_some());
    let mid_inner = &midi_append.response.as_ref().expect("resp")["response"];
    assert_eq!(mid_inner["status"].as_str(), Some("document_updated"));
    let merged_code = mid_inner["code"].as_str().expect("merged code");
    assert!(
        merged_code.contains("cutoff: 900hz") && merged_code.contains("lead_2"),
        "append_to_project must keep original track and uniquify collision: {merged_code}"
    );

    // 2. Binary import_project_bundle restores source + embedded WAV sample + dirty samples manifest + pending CAS
    let bun_out = dst.execute_import_binary_payload(
        "import_project_bundle",
        &bundle_bytes,
        r#"{"requestId":"r_bun"}"#,
        "m40_8g_dst",
    );
    assert!(bun_out.should_persist);
    assert!(bun_out.persisted_state_json.is_some());
    let bun_manifest = bun_out
        .persisted_samples_json
        .as_deref()
        .expect("bundle with WAV must emit persistedSamplesJson");
    assert!(bun_manifest.contains("audio/chop_loop.wav"));
    assert_eq!(dst.take_pending_cas_blobs().len(), 1);
    let restored_bundle_src = &dst.core.state().code_text;
    assert!(
        restored_bundle_src.contains("cutoff: 1500hz")
            || restored_bundle_src.contains("cutoff: 1.5khz"),
        "bundle restore must preserve lead cutoff: {restored_bundle_src}"
    );

    // 3. Binary import_als_bytes decodes gzipped .als bytes and emits DocumentUpdated + persisted state
    let als_out = dst.execute_import_binary_payload(
        "import_als_bytes",
        &als_bytes,
        r#"{"requestId":"r_als"}"#,
        "m40_8g_dst",
    );
    assert!(als_out.should_persist);
    assert!(als_out.persisted_state_json.is_some());
    let als_inner = &als_out.response.as_ref().expect("als resp")["response"];
    assert_eq!(als_inner["status"].as_str(), Some("document_updated"));
    assert!(
        als_inner["code"]
            .as_str()
            .expect("als code")
            .contains("126"),
        "imported .als must preserve 126 BPM"
    );

    // 4. Global #[wasm_bindgen] tona_studio_wasm_import_binary_payload with open_as_new_project + file_name
    {
        let _global_worker_guard = GLOBAL_WORKER_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tona_studio_wasm::tona_studio_wasm_init_for_project("m40_8g_global");
        let new_mid_raw = tona_studio_wasm::tona_studio_wasm_import_binary_payload(
            "import_midi_bytes",
            &midi_bytes,
            r#"{"requestId":"r_mid_new","append":false,"open_as_new_project":true,"file_name":"aurora_lead.mid"}"#,
            "m40_8g_global",
        );
        let new_mid: serde_json::Value =
            serde_json::from_str(&new_mid_raw).expect("new_mid outcome");
        assert_eq!(new_mid["shouldPersist"].as_bool(), Some(true));
        assert_eq!(
            new_mid["response"]["response"]["status"].as_str(),
            Some("midi_project_imported")
        );
        assert_eq!(
            new_mid["response"]["response"]["project"]["title"].as_str(),
            Some("aurora lead")
        );
    }

    // 5. Fast aspect-preserving full-duration GIF89a export (384x216 @ 12 FPS, 8.0s song -> 96 frames, 800 cs)
    let started = std::time::Instant::now();
    let gif_raw = exporter.execute_bridge_command_json(
        r#"{"cmd":"export_video","format":"gif","width":384,"height":216,"fps":12.0,"duration_seconds":8.0}"#,
        "m40_8g_src",
    );
    let elapsed_s = started.elapsed().as_secs_f64();
    let gif_val: serde_json::Value = serde_json::from_str(&gif_raw).expect("gif json");
    assert_eq!(gif_val["status"].as_str(), Some("video_exported"));
    assert_eq!(gif_val["width"].as_u64(), Some(384));
    assert_eq!(gif_val["height"].as_u64(), Some(216));
    assert_eq!(gif_val["frame_count"].as_u64(), Some(96));
    assert!((gif_val["duration_seconds"].as_f64().expect("dur") - 8.0).abs() < 0.02);
    let gif_bytes: Vec<u8> = gif_val["video_bytes"]
        .as_array()
        .expect("video_bytes")
        .iter()
        .map(|v| v.as_u64().expect("u8") as u8)
        .collect();
    assert!(gif_bytes.starts_with(b"GIF89a"));
    assert_eq!(u16::from_le_bytes([gif_bytes[6], gif_bytes[7]]), 384);
    assert_eq!(u16::from_le_bytes([gif_bytes[8], gif_bytes[9]]), 216);
    assert_eq!(gif_bytes.last().copied(), Some(0x3B));
    assert!(
        elapsed_s < 5.0,
        "8s 384x216@12fps GIF export took too long: {elapsed_s:.2}s"
    );
}
