//! Integration tests for multi-file workspace lens, surgical edits, JJ undo, and studio domain events.

#![cfg(feature = "server")]

use tonalang::{
    compile,
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_studio_state::{HybridSyncChannelKind, StudioDomainEvent},
};

fn cleanup_temp_dir(path: &std::path::Path) {
    match std::fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", path.display()),
    }
}

fn assert_studio_ok(resp: &StudioBridgeResponse) {
    assert!(
        !matches!(resp, StudioBridgeResponse::Error { .. }),
        "Unexpected StudioBridgeResponse::Error: {resp:?}"
    );
}

#[test]
fn test_ffi_workspace_lens_and_surgical_edit_roundtrip() {
    let storage_dir = std::env::temp_dir().join(format!("tona_ffi_ws_test_{}", std::process::id()));
    let instance =
        TonaNativeStudioInstance::new(44_100.0, storage_dir).expect("Create FFI instance");

    // 1. Inspect initial multi-file workspace lens via GetWorkspaceLens
    let resp = instance.execute_command(StudioBridgeRequest::GetWorkspaceLens);
    let StudioBridgeResponse::WorkspaceUpdated {
        workspace_lens,
        track_sources,
        ..
    } = resp
    else {
        panic!("Expected WorkspaceUpdated response, got {resp:?}");
    };
    let drums_before = track_sources["01_drums"].clone();
    let bass_before = track_sources["02_bass"].clone();
    assert!(bass_before.contains("// Sub Bass"));
    assert!(bass_before.contains("cutoff: 420.hz"));

    let bass_lens = &workspace_lens.track_lenses["02_bass"];
    let cutoff_val = bass_lens
        .in_code_values
        .iter()
        .find(|v| v.param_name == "cutoff")
        .expect("cutoff value lens in 02_bass");

    // 2. Apply surgical edit to tracks/02_bass.tona via ApplyWorkspaceSurgicalEdit
    let edit_resp = instance.execute_command(StudioBridgeRequest::ApplyWorkspaceSurgicalEdit {
        relative_path: String::from("tracks/02_bass.tona"),
        start_byte: cutoff_val.span.start_byte,
        end_byte: cutoff_val.span.end_byte,
        replacement_text: String::from("960hz"),
    });

    let StudioBridgeResponse::WorkspaceUpdated {
        workspace_lens: updated_lens,
        track_sources: updated_sources,
        ..
    } = edit_resp
    else {
        panic!("Expected WorkspaceUpdated after surgical edit, got {edit_resp:?}");
    };

    assert_eq!(
        updated_sources["01_drums"], drums_before,
        "Sibling track 01_drums must remain untouched"
    );
    assert!(
        updated_sources["02_bass"].starts_with("// Sub Bass\n"),
        "Comments in 02_bass must remain byte-identical"
    );
    assert!(updated_sources["02_bass"].contains("cutoff: 960hz"));

    let updated_cutoff = updated_lens.track_lenses["02_bass"]
        .in_code_values
        .iter()
        .find(|v| v.param_name == "cutoff")
        .expect("updated cutoff value lens");
    assert_eq!(updated_cutoff.numeric_value, Some(960.0));
}

#[test]
fn test_studio_events_disk_persistence_across_reboot_jj_undo_and_hybrid_sync() {
    let storage_dir = std::env::temp_dir().join(format!(
        "tona_ffi_reboot_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64)
    ));
    let instance = TonaNativeStudioInstance::new(44_100.0, storage_dir.clone())
        .expect("Create studio instance");

    // 1. Mutate mixer strip via SetTrackMix (DEFAULT_INITIAL_SCRIPT has no send_1/send_2 return
    //    buses declared by default, so fader/pan/solo/arm/output_bus update cleanly under §19.1).
    let mix_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::SetTrackMix {
            track_id: String::from("kick"),
            volume_db: Some(-6.5),
            pan: Some(0.25),
            muted: Some(false),
            soloed: Some(true),
            armed: Some(true),
            send_reverb: None,
            send_delay: None,
            output_bus: Some(String::from("Stems")),
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(s1),
        ..
    } = mix_resp
    else {
        panic!("Expected DocumentUpdated with studio_state, got {mix_resp:?}");
    };
    let drums_mix = s1
        .metadata
        .track_mix_states
        .iter()
        .find(|t| t.track_id == "kick")
        .expect("kick mix");
    assert!((drums_mix.volume_db - -6.5).abs() < 1e-6);
    assert!(drums_mix.soloed);
    assert_eq!(drums_mix.output_bus, "Stems");
    assert_eq!(
        s1.recent_events.last().map(|e| e.sync_channel),
        Some(HybridSyncChannelKind::LiveWebSocketEphemeral)
    );

    // 2. Split arrangement clip, upsert tempo node, register CAS asset, spawn canonical track file
    let kick_clips_before = &s1.metadata.arrangement_clips["kick"];
    let kick_clip_count_before = kick_clips_before.len();
    let first_kick_clip = kick_clips_before
        .first()
        .expect("kick must have at least one arrangement clip");
    let split_bar = first_kick_clip.start_bar + (first_kick_clip.length_bars * 0.5);
    assert_studio_ok(
        &instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::SplitArrangementClip {
                track_id: String::from("kick"),
                clip_id: first_kick_clip.clip_id.clone(),
                split_bar,
            },
        }),
    );
    assert_studio_ok(
        &instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::UpsertTempoNode {
                bar: 3.0,
                bpm: 136.0,
                curve_to_next: String::from("sCurve"),
                time_signature: String::from("5/4"),
            },
        }),
    );
    assert_studio_ok(
        &instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::RegisterSampleCasAsset {
                logical_path: String::from("samples/custom_chop.wav"),
                sha256_hex: String::new(),
                byte_data: Some(b"RIFF_CUSTOM_WAV_PAYLOAD".to_vec()),
            },
        }),
    );
    let spawn_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::SpawnTrackFile {
            file_path: String::from("tracks/arp.tona"),
            track_id: String::from("arp"),
            track_name: String::from("Arp Pluck"),
            color_hex: String::from("#5B9BD5"),
            initial_source: String::from(
                r#"// Arp
arp = PolySynth()
"#,
            ),
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(s_before_reboot),
        ..
    } = spawn_resp
    else {
        panic!("Expected DocumentUpdated after SpawnTrackFile, got {spawn_resp:?}");
    };
    assert_eq!(
        s_before_reboot.metadata.arrangement_clips["kick"].len(),
        kick_clip_count_before + 1
    );
    assert!(
        s_before_reboot
            .metadata
            .workspace_track_files
            .contains(&String::from("tracks/arp.tona"))
    );
    assert!(storage_dir.join("studio_state.json").exists());
    assert!(storage_dir.join("workspace").join("main.tona").exists());

    // 3. Simulate machine/server reboot by dropping instance and constructing a new one on same storage_dir
    drop(instance);
    let rebooted = TonaNativeStudioInstance::new(44_100.0, storage_dir.clone())
        .expect("Reload studio instance after reboot");
    let state_resp = rebooted.execute_command(StudioBridgeRequest::GetStudioState);
    let StudioBridgeResponse::DocumentUpdated {
        code: code_before_edit,
        studio_state: Some(s_after_reboot),
        ..
    } = state_resp
    else {
        panic!("Expected DocumentUpdated after reboot");
    };
    assert_eq!(s_after_reboot.revision, s_before_reboot.revision);
    assert_eq!(
        s_after_reboot.metadata.arrangement_clips["kick"].len(),
        kick_clip_count_before + 1,
        "Split clips must survive reboot"
    );
    assert!(
        s_after_reboot
            .metadata
            .master_tempo_map
            .iter()
            .any(|n| (n.bpm - 136.0).abs() < 1e-6),
        "Tempo map nodes must survive reboot"
    );
    assert!(
        s_after_reboot
            .metadata
            .sample_cas_refs
            .contains_key("samples/custom_chop.wav"),
        "CAS asset references must survive reboot"
    );

    // 4. Verify JjUndo genuinely undoes both LoadScript source edits AND project metadata mutations without tainting prior commits
    assert_studio_ok(&rebooted.execute_command(StudioBridgeRequest::LoadScript {
        code: format!("{code_before_edit}\n// EXPERIMENTAL_EDIT_TO_UNDO\n"),
        quantized: true,
    }));
    let undo_code_resp = rebooted.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::JjUndo,
    });
    let StudioBridgeResponse::DocumentUpdated {
        code: code_after_undo,
        ..
    } = undo_code_resp
    else {
        panic!("Expected DocumentUpdated after JjUndo of SetCode");
    };
    assert_eq!(
        code_after_undo, code_before_edit,
        "JjUndo must restore exact untainted prior main.tona source code"
    );

    assert_studio_ok(
        &rebooted.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: StudioDomainEvent::UpsertTempoNode {
                bar: 5.0,
                bpm: 148.0,
                curve_to_next: String::from("linear"),
                time_signature: String::from("4/4"),
            },
        }),
    );
    let undo_resp = rebooted.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::JjUndo,
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(s_after_undo),
        ..
    } = undo_resp
    else {
        panic!("Expected DocumentUpdated after JjUndo");
    };
    assert!(
        !s_after_undo
            .metadata
            .master_tempo_map
            .iter()
            .any(|n| (n.bpm - 148.0).abs() < 1e-6),
        "JjUndo must revert the 148.0 BPM tempo node"
    );

    // 5. Verify JjSyncBundle keyframe export and import into a remote peer instance
    let peer_dir = storage_dir.join("remote_peer");
    let peer_instance =
        TonaNativeStudioInstance::new(44_100.0, peer_dir).expect("Create peer instance");
    let bundle = s_after_undo
        .latest_sync_bundle
        .expect("latest_sync_bundle present");
    let import_resp = peer_instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::JjImportSyncBundle { bundle },
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(peer_state),
        ..
    } = import_resp
    else {
        panic!("Expected DocumentUpdated after JjImportSyncBundle");
    };
    assert_eq!(
        peer_state.metadata.arrangement_clips["kick"].len(),
        kick_clip_count_before + 1,
        "Peer must receive split arrangement clips via JjSyncBundle"
    );
    cleanup_temp_dir(&storage_dir);
}

#[test]
fn test_studio_ui_dsl_methods_and_event_statements_compile_cleanly() {
    let script = r"
bpm: 128

drums = Drum(#kick)
bass  = PolySynth(waveform: #saw, cutoff: 400hz, res: 0.45, drive: 0.3)
    .eq(low: 2.5db, low_freq: 120hz)

mix {
    drums   -2.5db
    bass    -3db    pan: 0.25
}

#c_drums_1 4bars {
    drums [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    at(3bars, dur: 1bar) {
        drums.stutter(1/16, dur: 1bar)
    }
}

#c_bass_1 4bars {
    bass [C2 _ Eb2 _  G2 _ Bb2 _  C2 _ Eb2 _  G2 _ Bb2 _]
}

song {
    #c_drums_1
    drums  1  #c_drums_1  from: 1beat  dur: 4bars  fade_in: 100ms  fade_out: 200ms  gain: -2.5db
    bass   1  #c_bass_1   dur: 4bars
    bpm          1: 128  5: 136 #lin
    bass.cutoff  1: 1.4khz #smooth  3: 1.8khz #step  5: 800hz
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Canonical Studio UI blocks and lanes must compile with 0 diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    assert!(!graph.nodes["drums"].params.contains_key("clip_at"));
    assert!(graph.nodes["bass"].params.contains_key("cutoff"));
    assert!(!graph.events.is_empty(), "expected non-empty");
}
