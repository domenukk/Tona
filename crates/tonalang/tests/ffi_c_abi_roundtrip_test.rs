//! Integration test for Track `VS.5.1`:
//! Thread-safe C-ABI FFI surface (`tona_studio_create`, `tona_studio_execute_command_json`,
//! `tona_studio_free_string`, `tona_studio_destroy`) and `StudioBridgeRequest` / `StudioBridgeResponse`.

#![cfg(feature = "server")]

use std::ffi::{CStr, CString};

use tonalang::{
    ffi::{
        StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance, tona_studio_create,
        tona_studio_destroy, tona_studio_execute_command_json, tona_studio_free_string,
    },
    lens::DrumStepState,
    runtime::PunchInFxKind,
};

fn cleanup_temp_dir(path: &std::path::Path) {
    match std::fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", path.display()),
    }
}

fn assert_ffi_ok(resp: &StudioBridgeResponse) {
    assert!(
        !matches!(resp, StudioBridgeResponse::Error { .. }),
        "Unexpected FFI Error response: {resp:?}"
    );
}

fn call_ffi(
    handle: *mut TonaNativeStudioInstance,
    request: &StudioBridgeRequest,
) -> StudioBridgeResponse {
    let req_json = serde_json::to_string(request).expect("Serialize StudioBridgeRequest");
    let req_cstr = CString::new(req_json).expect("CString::new");
    // SAFETY: `handle` is a valid studio pointer and `req_cstr` is a valid NUL-terminated string.
    let resp_ptr = unsafe { tona_studio_execute_command_json(handle, req_cstr.as_ptr()) };
    assert!(!resp_ptr.is_null(), "FFI returned null response string");

    // SAFETY: `resp_ptr` is a valid NUL-terminated string allocated by `tona_studio_execute_command_json`.
    let resp_str = unsafe { CStr::from_ptr(resp_ptr).to_string_lossy().into_owned() };
    // SAFETY: `resp_ptr` was allocated by `tona_studio_execute_command_json` and is freed once here.
    unsafe {
        tona_studio_free_string(resp_ptr);
    }

    serde_json::from_str::<StudioBridgeResponse>(&resp_str)
        .unwrap_or_else(|e| panic!("Failed to parse StudioBridgeResponse '{resp_str}': {e}"))
}

#[test]
fn test_ffi_c_abi_roundtrip_lens_surgical_edit_audio_render_and_collab() {
    let unique_suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let storage_dir = std::env::temp_dir().join(format!("tona_ffi_c_abi_test_{unique_suffix}"));
    let dir_cstr =
        CString::new(storage_dir.to_string_lossy().into_owned()).expect("CString storage_dir");

    // SAFETY: `dir_cstr` is a valid NUL-terminated path string.
    let handle = unsafe { tona_studio_create(44_100.0, dir_cstr.as_ptr()) };
    assert!(!handle.is_null(), "tona_studio_create returned null");

    // 1. Load a multi-section script
    let script = "bpm: 132\nroot: D3\nscale: #dorian\nkit: #punchy_dance\n\nlead = PolySynth(waveform: #saw, cutoff: 640hz, res: 0.45)\nkick = Drum(#kick)\n\n#intro 2bars {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    lead [D3 _ F3 A3]\n}\n\n#drop 2bars {\n    kick [x _ X _  x _ X _]\n    lead [D4 A3 F3 D3]\n}\n";

    let load_resp = call_ffi(
        handle,
        &StudioBridgeRequest::LoadScript {
            code: script.to_string(),
            quantized: false,
        },
    );
    let lens = match load_resp {
        StudioBridgeResponse::DocumentUpdated {
            code,
            revision,
            lens,
            ..
        } => {
            assert_eq!(code, script);
            assert_eq!(revision, 2);
            assert!((lens.bpm - 132.0).abs() < 1e-6);
            assert!(
                lens.diagnostics.is_empty(),
                "Expected zero diagnostics on canonical script, got: {:?}",
                lens.diagnostics
            );
            assert_eq!(lens.melodic_sequences.len(), 2);
            assert_eq!(lens.drum_patterns.len(), 2);
            assert_eq!(lens.sections.len(), 2);
            lens
        }
        other => panic!("Expected DocumentUpdated, got {other:?}"),
    };

    // 2. Surgically scrub `640hz` -> `1.48khz` via FFI
    let cutoff_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.param_name == "cutoff")
        .expect("cutoff value lens");
    let scrub_resp = call_ffi(
        handle,
        &StudioBridgeRequest::ScrubInCodeValue {
            start_byte: cutoff_lens.span.start_byte,
            end_byte: cutoff_lens.span.end_byte,
            new_value: 1480.0,
            unit: cutoff_lens.unit.clone(),
        },
    );
    match scrub_resp {
        StudioBridgeResponse::DocumentUpdated { code, lens, .. } => {
            assert!(code.contains("cutoff: 1.48khz"), "Code was: {code}");
            assert!(lens.diagnostics.is_empty(), "expected empty");
        }
        other => panic!("Expected DocumentUpdated after scrub, got {other:?}"),
    }

    // 3. Surgically edit Piano Roll step 0 in sequence 0
    let pr_resp = call_ffi(
        handle,
        &StudioBridgeRequest::UpdatePianoRollStep {
            seq_index: 0,
            step_index: 0,
            note_names: vec!["F3".to_string(), "A3".to_string()],
            velocity: 0.92,
            duration_steps: 2.0,
            probability: 0.85,
        },
    );
    match pr_resp {
        StudioBridgeResponse::DocumentUpdated { code, lens, .. } => {
            assert!(
                code.contains("<F3 A3>:2@0.92?0.85") || code.contains("<F3 A3>@0.92*2?0.85"),
                "Code was: {code}"
            );
            assert!(lens.diagnostics.is_empty(), "expected empty");
        }
        other => panic!("Expected DocumentUpdated after piano roll edit, got {other:?}"),
    }

    // 4. Surgically toggle a drum step and insert an effect into `lead`'s chain
    let drum_resp = call_ffi(
        handle,
        &StudioBridgeRequest::SetDrumStep {
            pattern_index: 1,
            step_index: 1,
            state: DrumStepState::Ghost,
            velocity: 0.35,
        },
    );
    assert!(matches!(
        drum_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    let fx_resp = call_ffi(
        handle,
        &StudioBridgeRequest::InsertEffect {
            instrument_id: "lead".to_string(),
            effect_module: "Chorus".to_string(),
            slot_index: None,
        },
    );
    match fx_resp {
        StudioBridgeResponse::DocumentUpdated { code, lens, .. } => {
            // SPEC §9 / §19: inserting a device adds it to the track's method chain; `>` device
            // pipes and generated ids are removed spellings (Appendix B, §19).
            assert!(
                code.lines()
                    .any(|line| line.starts_with("lead") && line.contains(".chorus()")),
                "Code was: {code}"
            );
            assert!(lens.diagnostics.is_empty(), "expected empty");
        }
        other => panic!("Expected DocumentUpdated after InsertEffect, got {other:?}"),
    }

    // 5. Jump to `#drop`, trigger Punch-In FX, and step audio telemetry
    let jump_resp = call_ffi(
        handle,
        &StudioBridgeRequest::JumpToSection {
            section_name: "drop".to_string(),
            quantized_beats: 0.0,
        },
    );
    match jump_resp {
        StudioBridgeResponse::Telemetry { telemetry } => {
            assert_eq!(telemetry.active_section.as_deref(), Some("drop"));
        }
        other => panic!("Expected Telemetry after JumpToSection, got {other:?}"),
    }

    let punch_resp = call_ffi(
        handle,
        &StudioBridgeRequest::TriggerPunchInFx {
            fx: PunchInFxKind::Stutter16,
            active: true,
            intensity: 0.9,
        },
    );
    assert!(matches!(punch_resp, StudioBridgeResponse::Telemetry { .. }));

    let step_resp = call_ffi(
        handle,
        &StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames: 1024 },
    );
    match step_resp {
        StudioBridgeResponse::Telemetry { telemetry } => {
            assert_eq!(telemetry.scope_samples.len(), 128);
            assert_eq!(telemetry.spectrum_bins.len(), 64);
            assert!(telemetry.peak_l > 0.0 || telemetry.peak_r > 0.0);
        }
        other => panic!("Expected Telemetry after StepAudio, got {other:?}"),
    }

    // 6. Query 157-module catalog & join a collaborative `#<hash>` session
    let cat_resp = call_ffi(handle, &StudioBridgeRequest::GetModuleCatalog);
    match cat_resp {
        StudioBridgeResponse::Catalog {
            modules,
            scales,
            presets,
            library,
        } => {
            assert!(modules.len() >= 120, "modules len was {}", modules.len());
            assert!(scales.contains(&"dorian".to_string()));
            assert!(!presets.is_empty(), "presets should not be empty");
            assert!(
                library.iter().any(|entry| entry.name == "Strings"),
                "the stdlib catalog must list the Strings instrument"
            );
        }
        other => panic!("Expected Catalog, got {other:?}"),
    }

    let collab_resp = call_ffi(
        handle,
        &StudioBridgeRequest::CollabCreateOrJoin {
            session_hash: Some("#s=a1b2c3d4e5f6".to_string()),
            title: Some("FFI Studio Jam".to_string()),
            peer_id: "ffi_peer_1".to_string(),
            display_name: "FFI Producer".to_string(),
            color_hex: "#38BDF8".to_string(),
        },
    );
    assert!(matches!(
        collab_resp,
        StudioBridgeResponse::CollabEvent { .. }
    ));

    // SAFETY: `handle` was allocated by `tona_studio_create` and is destroyed once here.
    unsafe {
        tona_studio_destroy(handle);
    }
    cleanup_temp_dir(&storage_dir);
}

#[test]
fn test_ffi_c_abi_distributed_sync_warm_seek_and_section_ops() {
    let unique_suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let storage_dir = std::env::temp_dir().join(format!("tona_ffi_sync_test_{unique_suffix}"));
    let dir_cstr =
        CString::new(storage_dir.to_string_lossy().into_owned()).expect("CString storage_dir");

    // SAFETY: `dir_cstr` is a valid NUL-terminated path string.
    let handle = unsafe { tona_studio_create(44_100.0, dir_cstr.as_ptr()) };
    assert!(!handle.is_null(), "tona_studio_create returned null");

    let script = "bpm: 128\nroot: C3\nscale: #minor\n\npad = PolySynth(waveform: #saw, cutoff: 1.2khz)\n\n#intro 2bars {\n    pad [<C3 Eb3 G3>:1bar]\n}\n\n#verse 2bars {\n    pad [<F3 Ab3 C4>:1bar]\n}\n";

    let load_resp = call_ffi(
        handle,
        &StudioBridgeRequest::LoadScript {
            code: script.to_string(),
            quantized: false,
        },
    );
    let lens = match load_resp {
        StudioBridgeResponse::DocumentUpdated { lens, .. } => {
            assert!(
                lens.diagnostics.is_empty(),
                "Expected zero diagnostics on canonical sync script, got: {:?}",
                lens.diagnostics
            );
            lens
        }
        other => panic!("Expected DocumentUpdated, got {other:?}"),
    };

    // 1. Ingest NTP TimingSync exchange over FFI C-ABI
    let sync_resp = call_ffi(
        handle,
        &StudioBridgeRequest::IngestTimingSyncSample {
            client_send_ms: 1000.0,
            server_recv_ms: 1045.0,
            server_send_ms: 1046.0,
            client_recv_ms: 1092.0,
        },
    );
    match sync_resp {
        StudioBridgeResponse::TimingSyncResult {
            estimated_clock_offset_ms,
            min_rtt_ms,
        } => {
            assert!((estimated_clock_offset_ms - (-0.5)).abs() < 1e-6);
            assert!((min_rtt_ms - 91.0).abs() < 1e-6);
        }
        other => panic!("Expected TimingSyncResult, got {other:?}"),
    }

    // 2. Query Quantized Peer Join Plan over FFI C-ABI
    let plan_resp = call_ffi(
        handle,
        &StudioBridgeRequest::PlanQuantizedPeerJoin {
            master_beat: 14.2,
            network_one_way_ms: 35.0,
            quantize_beats: 4.0,
            min_headroom_ms: 200.0,
            max_tail_beats: 4.0,
        },
    );
    match plan_resp {
        StudioBridgeResponse::JoinPlan { plan } => {
            assert_eq!(plan.target_join_beat, 16.0);
            assert!(plan.wall_clock_wait_ms >= 200.0);
            assert_eq!(plan.wire_payload_bytes, 150);
            assert!(plan.warm_preroll_beats >= 1.0);
        }
        other => panic!("Expected JoinPlan, got {other:?}"),
    }

    // 3. Perform Two-Stage Bounded Tail Warm Seek over FFI C-ABI
    let warm_resp = call_ffi(
        handle,
        &StudioBridgeRequest::SeekToBeatWarm {
            target_beat: 8.0,
            tail_beats: 2.0,
        },
    );
    match warm_resp {
        StudioBridgeResponse::Telemetry { telemetry } => {
            assert!(
                telemetry.current_beat >= 8.0,
                "Expected beat >= 8.0, got {}",
                telemetry.current_beat
            );
            assert_eq!(telemetry.active_section.as_deref(), Some("verse"));
        }
        other => panic!("Expected Telemetry after SeekToBeatWarm, got {other:?}"),
    }

    // 4. Select In-Code Tag over FFI C-ABI
    let scale_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.param_name == "scale" || v.raw_text.contains("#minor"))
        .expect("scale tag lens");
    let tag_resp = call_ffi(
        handle,
        &StudioBridgeRequest::SelectInCodeTag {
            start_byte: scale_lens.span.start_byte,
            end_byte: scale_lens.span.end_byte,
            new_tag: "#dorian".to_string(),
        },
    );
    match tag_resp {
        StudioBridgeResponse::DocumentUpdated { lens, .. } => {
            assert_eq!(lens.scale, "dorian");
        }
        other => panic!("Expected DocumentUpdated after SelectInCodeTag, got {other:?}"),
    }

    // 5. Section Operations: Duplicate, Resize, Reorder over FFI C-ABI
    let dup_resp = call_ffi(
        handle,
        &StudioBridgeRequest::DuplicateSection {
            section_idx: 0,
            new_name: "intro_copy".to_string(),
        },
    );
    match dup_resp {
        StudioBridgeResponse::DocumentUpdated { lens, .. } => {
            assert_eq!(lens.sections.len(), 3);
        }
        other => panic!("Expected DocumentUpdated after DuplicateSection, got {other:?}"),
    }

    let resize_resp = call_ffi(
        handle,
        &StudioBridgeRequest::ResizeSection {
            section_idx: 0,
            new_duration_beats: 16.0,
        },
    );
    match resize_resp {
        StudioBridgeResponse::DocumentUpdated { lens, .. } => {
            assert!((lens.sections[0].duration_beats - 16.0).abs() < 1e-6);
        }
        other => panic!("Expected DocumentUpdated after ResizeSection, got {other:?}"),
    }

    let reorder_resp = call_ffi(
        handle,
        &StudioBridgeRequest::ReorderSections {
            from_idx: 0,
            to_idx: 1,
        },
    );
    match reorder_resp {
        StudioBridgeResponse::DocumentUpdated { lens, .. } => {
            assert_eq!(lens.sections.len(), 3);
        }
        other => panic!("Expected DocumentUpdated after ReorderSections, got {other:?}"),
    }

    // SAFETY: `handle` is destroyed once here.
    unsafe {
        tona_studio_destroy(handle);
    }
    cleanup_temp_dir(&storage_dir);
}

#[test]
fn test_ffi_c_abi_offline_edits_do_not_clobber_saved_sessions() {
    let unique_suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let storage_dir =
        std::env::temp_dir().join(format!("tona_ffi_session_isolation_{unique_suffix}"));
    let dir_cstr =
        CString::new(storage_dir.to_string_lossy().into_owned()).expect("CString storage_dir");

    let script_a = "bpm: 120\nroot: C3\nscale: #minor\n";
    let script_b = "bpm: 145\nroot: F#2\nscale: #phrygian\n";
    let script_offline = "bpm: 95\nroot: G3\nscale: #major\n";

    // Phase 1: Populate two distinct persisted sessions (#s=aaaa11112222 and #s=bbbb33334444) on disk.
    {
        // SAFETY: `dir_cstr` is a valid NUL-terminated path string.
        let handle = unsafe { tona_studio_create(44_100.0, dir_cstr.as_ptr()) };
        assert!(!handle.is_null());

        assert_ffi_ok(&call_ffi(
            handle,
            &StudioBridgeRequest::CollabCreateOrJoin {
                session_hash: Some("#s=aaaa11112222".to_string()),
                title: Some("Session A".to_string()),
                peer_id: "peer_a".to_string(),
                display_name: "Alice".to_string(),
                color_hex: "#38BDF8".to_string(),
            },
        ));
        assert_ffi_ok(&call_ffi(
            handle,
            &StudioBridgeRequest::LoadScript {
                code: script_a.to_string(),
                quantized: false,
            },
        ));

        assert_ffi_ok(&call_ffi(
            handle,
            &StudioBridgeRequest::CollabCreateOrJoin {
                session_hash: Some("#s=bbbb33334444".to_string()),
                title: Some("Session B".to_string()),
                peer_id: "peer_b".to_string(),
                display_name: "Bob".to_string(),
                color_hex: "#F472B6".to_string(),
            },
        ));
        assert_ffi_ok(&call_ffi(
            handle,
            &StudioBridgeRequest::LoadScript {
                code: script_b.to_string(),
                quantized: false,
            },
        ));

        // SAFETY: `handle` is destroyed once here.
        unsafe {
            tona_studio_destroy(handle);
        }
    }

    // Phase 2: Create a fresh studio instance (which preloads all saved sessions into memory
    // with `active_session_hash == None`) and perform offline edits before joining any session.
    {
        // SAFETY: `dir_cstr` is a valid NUL-terminated path string.
        let handle = unsafe { tona_studio_create(44_100.0, dir_cstr.as_ptr()) };
        assert!(!handle.is_null());

        assert_ffi_ok(&call_ffi(
            handle,
            &StudioBridgeRequest::LoadScript {
                code: script_offline.to_string(),
                quantized: false,
            },
        ));

        // Verify both preloaded sessions retained their original scripts untouched.
        let join_a = call_ffi(
            handle,
            &StudioBridgeRequest::CollabCreateOrJoin {
                session_hash: Some("#s=aaaa11112222".to_string()),
                title: None,
                peer_id: "peer_a2".to_string(),
                display_name: "Alice".to_string(),
                color_hex: "#38BDF8".to_string(),
            },
        );
        match join_a {
            StudioBridgeResponse::CollabEvent { event } => match *event {
                tonalang::collab::CollabServerEvent::SessionState { session } => {
                    assert_eq!(session.source, script_a);
                }
                other => panic!("Expected SessionState for #s=aaaa11112222, got {other:?}"),
            },
            other => panic!("Expected CollabEvent for #s=aaaa11112222, got {other:?}"),
        }

        // Edit while connected to #s=aaaa11112222 and verify #s=bbbb33334444 is still untouched.
        let updated_a = "bpm: 124\nroot: C3\nscale: #minor\n";
        assert_ffi_ok(&call_ffi(
            handle,
            &StudioBridgeRequest::LoadScript {
                code: updated_a.to_string(),
                quantized: false,
            },
        ));

        let join_b = call_ffi(
            handle,
            &StudioBridgeRequest::CollabCreateOrJoin {
                session_hash: Some("#s=bbbb33334444".to_string()),
                title: None,
                peer_id: "peer_b2".to_string(),
                display_name: "Bob".to_string(),
                color_hex: "#F472B6".to_string(),
            },
        );
        match join_b {
            StudioBridgeResponse::CollabEvent { event } => match *event {
                tonalang::collab::CollabServerEvent::SessionState { session } => {
                    assert_eq!(session.source, script_b);
                }
                other => panic!("Expected SessionState for #s=bbbb33334444, got {other:?}"),
            },
            other => panic!("Expected CollabEvent for #s=bbbb33334444, got {other:?}"),
        }

        // Re-join #s=aaaa11112222 and verify its update persisted.
        let rejoin_a = call_ffi(
            handle,
            &StudioBridgeRequest::CollabCreateOrJoin {
                session_hash: Some("#s=aaaa11112222".to_string()),
                title: None,
                peer_id: "peer_a3".to_string(),
                display_name: "Alice".to_string(),
                color_hex: "#38BDF8".to_string(),
            },
        );
        match rejoin_a {
            StudioBridgeResponse::CollabEvent { event } => match *event {
                tonalang::collab::CollabServerEvent::SessionState { session } => {
                    assert_eq!(session.source, updated_a);
                }
                other => panic!("Expected SessionState for #s=aaaa11112222, got {other:?}"),
            },
            other => panic!("Expected CollabEvent for #s=aaaa11112222, got {other:?}"),
        }

        // SAFETY: `handle` is destroyed once here.
        unsafe {
            tona_studio_destroy(handle);
        }
    }

    cleanup_temp_dir(&storage_dir);
}
