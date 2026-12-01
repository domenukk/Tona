//! Comprehensive integration, protocol, and live resilience test suite for M0.
//!
//! Validates:
//! 1. All 12 command aliases, payload key compatibility, and UTF-16 / UTF-8 span mapping (M0.3).
//! 2. Last-Known-Good audio retention during syntax error and seamless recovery (M0.18).
//! 3. Property / fuzz testing for panic resistance against malformed inputs (M0.19).

#![cfg(feature = "server")]

use std::ffi::{CStr, CString};

use tonalang::{
    ffi::{
        StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance, tona_studio_create,
        tona_studio_destroy, tona_studio_execute_command_json, tona_studio_free_string,
    },
    ffi_studio_state::{MusicalConflictPrompt, StudioDomainEvent},
};

fn create_test_studio(test_name: &str) -> TonaNativeStudioInstance {
    let storage_dir = std::env::temp_dir().join(format!(
        "tona_resilience_{}_{}_{}",
        test_name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    TonaNativeStudioInstance::new(44_100.0, storage_dir).expect("Create studio instance")
}

#[test]
fn test_m0_all_12_command_aliases_and_payloads() {
    let instance = create_test_studio("cmd_aliases");

    // 1. play_test_tone and set_calibration_test_tone
    let json_play_tone =
        r#"{"cmd":"play_test_tone","frequency_hz":440.0,"duration_ms":100.0,"gain":0.5}"#;
    let req_play_tone: StudioBridgeRequest =
        serde_json::from_str(json_play_tone).expect("play_test_tone parse");
    let resp = instance.execute_command(req_play_tone);
    assert!(matches!(
        resp,
        StudioBridgeResponse::AudioRouteStatus { .. }
    ));

    let json_calib_tone = r#"{"cmd":"set_calibration_test_tone","enabled":true}"#;
    let req_calib_tone: StudioBridgeRequest =
        serde_json::from_str(json_calib_tone).expect("set_calibration_test_tone parse");
    let resp = instance.execute_command(req_calib_tone);
    assert!(matches!(
        resp,
        StudioBridgeResponse::AudioRouteStatus { .. }
    ));

    // 2. export_tona_bundle_v3 (with and without extra payload) and export_tona_bundle
    let json_export_bundle_unit = r#"{"cmd":"export_tona_bundle_v3"}"#;
    let req_bundle_unit: StudioBridgeRequest =
        serde_json::from_str(json_export_bundle_unit).expect("export_tona_bundle_v3 parse");
    let resp = instance.execute_command(req_bundle_unit);
    assert!(matches!(
        resp,
        StudioBridgeResponse::TonaBundleV3Exported { .. }
    ));

    let json_export_bundle_params =
        r#"{"cmd":"export_tona_bundle_v3","session_hash":"test_session","revision":2}"#;
    let req_bundle_params: StudioBridgeRequest = serde_json::from_str(json_export_bundle_params)
        .expect("export_tona_bundle_v3 with params parse");
    let resp = instance.execute_command(req_bundle_params);
    assert!(matches!(
        resp,
        StudioBridgeResponse::TonaBundleV3Exported { .. }
    ));

    let json_export_bundle_alias = r#"{"cmd":"export_tona_bundle"}"#;
    let req_bundle_alias: StudioBridgeRequest =
        serde_json::from_str(json_export_bundle_alias).expect("export_tona_bundle parse");
    let resp = instance.execute_command(req_bundle_alias);
    assert!(matches!(
        resp,
        StudioBridgeResponse::TonaBundleV3Exported { .. }
    ));

    // 3. export_ableton_als and export_als_xml
    let json_export_als = r#"{"cmd":"export_ableton_als","bpm":124.0}"#;
    let req_als: StudioBridgeRequest =
        serde_json::from_str(json_export_als).expect("export_ableton_als parse");
    let resp = instance.execute_command(req_als);
    match resp {
        StudioBridgeResponse::AbletonAlsExported {
            als_xml, als_bytes, ..
        } => {
            assert!(als_xml.contains("<Ableton"));
            assert!(!als_bytes.is_empty(), "expected non-empty");
        }
        other => panic!("Expected AbletonAlsExported, got {other:?}"),
    }

    let json_export_als_alias = r#"{"cmd":"export_als_xml"}"#;
    let req_als_alias: StudioBridgeRequest =
        serde_json::from_str(json_export_als_alias).expect("export_als_xml parse");
    let resp = instance.execute_command(req_als_alias);
    assert!(matches!(
        resp,
        StudioBridgeResponse::AbletonAlsExported { .. }
    ));

    // 4. export_midi_smf and export_smf_midi
    let json_export_midi = r#"{"cmd":"export_midi_smf","bpm":120.0}"#;
    let req_midi: StudioBridgeRequest =
        serde_json::from_str(json_export_midi).expect("export_midi_smf parse");
    let resp = instance.execute_command(req_midi);
    match resp {
        StudioBridgeResponse::MidiSmfExported {
            midi_bytes,
            track_count,
            bpm,
        } => {
            assert!(midi_bytes.starts_with(b"MThd"));
            assert!(track_count >= 1);
            assert_eq!(bpm, 120.0);
        }
        other => panic!("Expected MidiSmfExported, got {other:?}"),
    }

    let json_export_midi_alias = r#"{"cmd":"export_smf_midi"}"#;
    let req_midi_alias: StudioBridgeRequest =
        serde_json::from_str(json_export_midi_alias).expect("export_smf_midi parse");
    let resp = instance.execute_command(req_midi_alias);
    assert!(matches!(resp, StudioBridgeResponse::MidiSmfExported { .. }));

    // 5. preview_style_mutation
    let json_preview = r#"{"cmd":"preview_style_mutation","track_id":"01_drums","humanize_pct":0.4,"harmonic_tension_pct":0.2}"#;
    let req_preview: StudioBridgeRequest =
        serde_json::from_str(json_preview).expect("preview_style_mutation parse");
    let resp = instance.execute_command(req_preview);
    assert!(matches!(resp, StudioBridgeResponse::DocumentUpdated { .. }));

    // 6. resolve_musical_conflict
    let json_resolve =
        r#"{"cmd":"resolve_musical_conflict","conflict_id":"conflict_0","kept_side":"local"}"#;
    let req_resolve: StudioBridgeRequest =
        serde_json::from_str(json_resolve).expect("resolve_musical_conflict parse");
    let resp = instance.execute_command(req_resolve);
    assert!(matches!(resp, StudioBridgeResponse::DocumentUpdated { .. }));

    // 7. jj_checkout_revision (number and string, target_rev and change_id)
    let json_jj_int = r#"{"cmd":"jj_checkout_revision","target_rev":2}"#;
    let req_jj_int: StudioBridgeRequest =
        serde_json::from_str(json_jj_int).expect("jj_checkout_revision integer parse");
    let resp = instance.execute_command(req_jj_int);
    assert!(matches!(
        resp,
        StudioBridgeResponse::DocumentUpdated { .. } | StudioBridgeResponse::Error { .. }
    ));

    let json_jj_str = r#"{"cmd":"jj_checkout_revision","target_rev":"kpqxywon"}"#;
    let req_jj_str: StudioBridgeRequest =
        serde_json::from_str(json_jj_str).expect("jj_checkout_revision string parse");
    let resp = instance.execute_command(req_jj_str);
    assert!(matches!(
        resp,
        StudioBridgeResponse::DocumentUpdated { .. } | StudioBridgeResponse::Error { .. }
    ));

    let json_jj_change_id = r#"{"cmd":"jj_checkout_revision","change_id":"kpqxywon"}"#;
    let req_jj_change_id: StudioBridgeRequest =
        serde_json::from_str(json_jj_change_id).expect("jj_checkout_revision change_id parse");
    let resp = instance.execute_command(req_jj_change_id);
    assert!(matches!(
        resp,
        StudioBridgeResponse::DocumentUpdated { .. } | StudioBridgeResponse::Error { .. }
    ));

    // Also test domain event JjCheckoutRevision schema deserialization
    let domain_event_int: StudioDomainEvent =
        serde_json::from_str(r#"{"event_kind":"jj_checkout_revision","target_rev":42}"#)
            .expect("domain event int parse");
    match domain_event_int {
        StudioDomainEvent::JjCheckoutRevision { target_rev } => assert_eq!(target_rev, "42"),
        other => panic!("Expected JjCheckoutRevision, got {other:?}"),
    }
    let domain_event_str: StudioDomainEvent =
        serde_json::from_str(r#"{"event_kind":"jj_checkout_revision","target_rev":"rev_abc"}"#)
            .expect("domain event str parse");
    match domain_event_str {
        StudioDomainEvent::JjCheckoutRevision { target_rev } => assert_eq!(target_rev, "rev_abc"),
        other => panic!("Expected JjCheckoutRevision, got {other:?}"),
    }

    // 8. get_musical_conflicts and MusicalConflictPrompt PascalCase & snake_case schema
    let json_get_conflicts = r#"{"cmd":"get_musical_conflicts"}"#;
    let req_get_conflicts: StudioBridgeRequest =
        serde_json::from_str(json_get_conflicts).expect("get_musical_conflicts parse");
    let resp = instance.execute_command(req_get_conflicts);
    assert!(matches!(resp, StudioBridgeResponse::DocumentUpdated { .. }));

    // Verify MusicalConflictPrompt serializes both PascalCase and snake_case keys
    let conflict = MusicalConflictPrompt {
        conflict_id: "c1".to_string(),
        track_id: "02_bass".to_string(),
        beat: 16.0,
        local_peer_summary: "cutoff: 800.hz".to_string(),
        remote_peer_summary: "cutoff: 1200.hz".to_string(),
        resolved: false,
        section_id: "Chorus".to_string(),
        peer_name: "ProducerBob".to_string(),
        local_diff: "cutoff: 800.hz".to_string(),
        remote_diff: "cutoff: 1200.hz".to_string(),
        resolution_state: "unresolved".to_string(),
        section_id_pascal: "Chorus".to_string(),
        peer_name_pascal: "ProducerBob".to_string(),
        local_diff_pascal: "cutoff: 800.hz".to_string(),
        remote_diff_pascal: "cutoff: 1200.hz".to_string(),
        resolution_state_pascal: "unresolved".to_string(),
        parameter_name: "cutoff".to_string(),
        side_a_label: "Local".to_string(),
        side_a_expression: "cutoff: 800.hz".to_string(),
        side_b_label: "Remote".to_string(),
        side_b_expression: "cutoff: 1200.hz".to_string(),
        side_a_peer: "ProducerAlice".to_string(),
        side_b_peer: "ProducerBob".to_string(),
        file_path: "tracks/02_bass.tona".to_string(),
        base_source: "cutoff: 400.hz".to_string(),
        side_a_source: "cutoff: 800.hz".to_string(),
        side_b_source: "cutoff: 1200.hz".to_string(),
    };
    let serialized_conflict = serde_json::to_string(&conflict).expect("serialize conflict");
    assert!(serialized_conflict.contains("\"SectionId\":\"Chorus\""));
    assert!(serialized_conflict.contains("\"PeerName\":\"ProducerBob\""));
    assert!(serialized_conflict.contains("\"LocalDiff\":"));
    assert!(serialized_conflict.contains("\"RemoteDiff\":"));
    assert!(serialized_conflict.contains("\"ResolutionState\":\"unresolved\""));
    assert!(serialized_conflict.contains("\"section_id\":\"Chorus\""));
    assert!(serialized_conflict.contains("\"peer_name\":\"ProducerBob\""));

    let deserialized_conflict: MusicalConflictPrompt =
        serde_json::from_str(&serialized_conflict).expect("deserialize conflict");
    assert_eq!(deserialized_conflict.conflict_id, "c1");
    assert_eq!(deserialized_conflict.section_id, "Chorus");
    assert_eq!(deserialized_conflict.section_id_pascal, "Chorus");

    // 9. send_agent_prompt and run_co_producer_agent with 'prompt' and 'text', checking 'reply'
    let json_agent_prompt = r#"{"cmd":"send_agent_prompt","text":"add subtle warmth to bass"}"#;
    let req_agent_prompt: StudioBridgeRequest =
        serde_json::from_str(json_agent_prompt).expect("send_agent_prompt parse");
    let resp = instance.execute_command(req_agent_prompt);
    match resp {
        StudioBridgeResponse::AgentReply {
            reply,
            agent_status,
            ..
        } => {
            assert!(!agent_status.is_empty(), "expected non-empty");
            assert!(!reply.is_empty(), "expected non-empty");
        }
        other => panic!("Expected AgentReply, got {other:?}"),
    }

    let json_agent_run = r#"{"cmd":"run_co_producer_agent","prompt":"verify mix balance"}"#;
    let req_agent_run: StudioBridgeRequest =
        serde_json::from_str(json_agent_run).expect("run_co_producer_agent parse");
    let resp = instance.execute_command(req_agent_run);
    assert!(matches!(resp, StudioBridgeResponse::AgentReply { .. }));

    // Verify AgentReply serializes with reply and deserializes with agent_reply alias
    let reply_json = r#"{"status":"agent_reply","mode":"compose","agent_status":"ok","agent_reply":"Bass enhanced","proposed_code":null,"tool_trace":[],"model":"tona-coproducer"}"#;
    let parsed_reply: StudioBridgeResponse =
        serde_json::from_str(reply_json).expect("parse AgentReply with agent_reply alias");
    match parsed_reply {
        StudioBridgeResponse::AgentReply { reply, .. } => assert_eq!(reply, "Bass enhanced"),
        other => panic!("Expected AgentReply, got {other:?}"),
    }

    // 10. import_midi_bytes and import_als_xml
    let minimal_smf = vec![
        0x4d, 0x54, 0x68, 0x64, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x01, 0x00, 0x60, 0x4d,
        0x54, 0x72, 0x6b, 0x00, 0x00, 0x00, 0x04, 0x00, 0xff, 0x2f, 0x00,
    ];
    let smf_array_str = serde_json::to_string(&minimal_smf).unwrap();
    let json_import_midi = format!(r#"{{"cmd":"import_midi_bytes","midi_bytes":{smf_array_str}}}"#);
    let req_import_midi: StudioBridgeRequest =
        serde_json::from_str(&json_import_midi).expect("import_midi_bytes parse");
    let resp = instance.execute_command(req_import_midi);
    assert!(matches!(resp, StudioBridgeResponse::DocumentUpdated { .. }));

    let sample_als_xml = r#"<?xml version="1.0" encoding="UTF-8"?><Ableton MajorVersion="5" MinorVersion="11.0_433" SchemaChangeCount="3" Creator="Ableton Live 11.0" Revision=""><LiveSet><Tracks><MidiTrack><Name><EffectiveName Value="ImportedSynth"/></Name></MidiTrack></Tracks></LiveSet></Ableton>"#;
    let json_import_als = serde_json::json!({
        "cmd": "import_als_xml",
        "als_xml": sample_als_xml
    })
    .to_string();
    let req_import_als: StudioBridgeRequest =
        serde_json::from_str(&json_import_als).expect("import_als_xml parse");
    let resp = instance.execute_command(req_import_als);
    assert!(matches!(resp, StudioBridgeResponse::DocumentUpdated { .. }));

    // 11. apply_surgical_edit after multibyte characters
    // Multibyte string containing musical signs and emoji:
    let unicode_script = "bpm: 120\nroot: C3\nscale: #minor\n// C♯ major 🎵 groove\nlead = PolySynth(waveform: #saw, cutoff: 440hz)\nlead -> out\n#main 1bar {\n    lead [C4]\n}\n";
    let load_unicode_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: unicode_script.to_string(),
        quantized: false,
    });
    assert!(matches!(
        load_unicode_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    // In unicode_script:
    // '♯' is 3 UTF-8 bytes (0xE2, 0x99, 0xAF), 1 UTF-16 code unit
    // '🎵' is 4 UTF-8 bytes (0xF0, 0x9F, 0x8E, 0xB5), 2 UTF-16 code units (surrogate pair)
    // Protocol text positions are always UTF-8 byte offsets (core_sync_persistence.md §3.2),
    // so "440hz" is addressed by its byte span, which differs from its UTF-16 span here.
    let prefix = "bpm: 120\nroot: C3\nscale: #minor\n// C♯ major 🎵 groove\nlead = PolySynth(waveform: #saw, cutoff: ";
    let target = "440hz";
    let byte_start = prefix.len();
    let byte_end = byte_start + target.len();
    assert_ne!(
        byte_start,
        prefix.encode_utf16().count(),
        "The prefix must contain multibyte characters so byte and UTF-16 offsets differ"
    );

    // Call ApplySurgicalEdit passing the UTF-8 byte offsets
    let req_surgical = StudioBridgeRequest::ApplySurgicalEdit {
        start_byte: byte_start,
        end_byte: byte_end,
        replacement_text: "880hz".to_string(),
        relative_path: None,
    };
    let resp = instance.execute_command(req_surgical);
    match resp {
        StudioBridgeResponse::DocumentUpdated { code, .. } => {
            assert!(
                code.contains("lead = PolySynth(waveform: #saw, cutoff: 880hz)"),
                "Source was: {code}"
            );
            assert!(
                code.contains("// C♯ major 🎵 groove"),
                "Unicode comment preserved"
            );
        }
        other => panic!("Expected DocumentUpdated after surgical edit, got {other:?}"),
    }

    // 12. Verification of duplicate arm cleanup and clean C ABI dispatch
    let c_dir = std::env::temp_dir().join(format!("tona_c_abi_{}", std::process::id()));
    let c_dir_cstr = CString::new(c_dir.to_string_lossy().as_bytes()).unwrap();
    // SAFETY: Passing valid null-terminated C string pointers to test studio C ABI.
    unsafe {
        let handle = tona_studio_create(44_100.0, c_dir_cstr.as_ptr());
        assert!(!handle.is_null());

        let cmd_cstr = CString::new(r#"{"cmd":"get_studio_state"}"#).unwrap();
        let resp_ptr = tona_studio_execute_command_json(handle, cmd_cstr.as_ptr());
        assert!(!resp_ptr.is_null());
        let resp_str = CStr::from_ptr(resp_ptr).to_str().unwrap();
        assert!(resp_str.contains("\"status\":\"document_updated\""));
        tona_studio_free_string(resp_ptr);

        tona_studio_destroy(handle);
    }
}

#[test]
fn test_m0_last_known_good_audio_retention_and_recovery() {
    let instance = create_test_studio("lkg_retention");

    // 1. Load an initial valid script with active notes to render real PCM
    let initial_valid_script = "bpm: 120\nroot: C3\nscale: #minor\n\nlead = PolySynth(waveform: #saw, cutoff: 440hz)\n\n#intro 4bars {\n    lead [C4 E4 G4 B4]\n}\n";
    let init_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: initial_valid_script.to_string(),
        quantized: false,
    });
    let initial_rev = match init_resp {
        StudioBridgeResponse::DocumentUpdated {
            revision,
            holding_last_known_good,
            diagnostics,
            ..
        } => {
            assert!(
                !holding_last_known_good,
                "Initially not holding last known good"
            );
            assert!(diagnostics.is_empty(), "Initially no diagnostics");
            revision
        }
        other => panic!("Expected DocumentUpdated, got {other:?}"),
    };

    // Render audio block to confirm sound engine is active and rendering real PCM
    let step_resp1 =
        instance.execute_command(StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames: 512 });
    match step_resp1 {
        StudioBridgeResponse::Telemetry { telemetry } => {
            assert!(telemetry.is_running);
            assert_eq!(telemetry.bpm, 120.0);
            assert!(
                telemetry.peak_l > 0.0 || telemetry.peak_r > 0.0,
                "Real PCM must be rendered by audio engine during initial playback"
            );
            assert!(
                telemetry.scope_samples.iter().any(|&s| s.abs() > 0.0),
                "Real oscilloscope PCM samples must be populated"
            );
        }
        other => panic!("Expected Telemetry on step 1, got {other:?}"),
    }

    // 2. Introduce a syntax compile error
    let invalid_script = "bpm: 120\nroot: C3\nscale: #minor\nlead = PolySynth(waveform: #saw, cutoff: broken syntax )))\n";
    let broken_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: invalid_script.to_string(),
        quantized: false,
    });
    match broken_resp {
        StudioBridgeResponse::DocumentUpdated {
            revision,
            holding_last_known_good,
            last_known_good_rev,
            diagnostics,
            code,
            ..
        } => {
            assert_eq!(
                code, invalid_script,
                "Source contains the new broken code for the editor"
            );
            assert_eq!(revision, initial_rev + 1, "Revision incremented");
            assert!(
                holding_last_known_good,
                "Must be holding last-known-good audio engine"
            );
            assert_eq!(
                last_known_good_rev, initial_rev,
                "LKG rev points to last valid rev"
            );
            assert!(!diagnostics.is_empty(), "Must return compile diagnostics");
            let err = &diagnostics[0];
            assert_eq!(err.severity, "error");
            assert!(err.line >= 1, "Diagnostic line is 1-indexed");
            assert!(err.column >= 1, "Diagnostic column is 1-indexed");
            assert!(err.end_byte >= err.start_byte, "Span start <= end");
        }
        other => panic!("Expected DocumentUpdated on compile error, got {other:?}"),
    }

    // 3. CRITICAL: Step audio engine while in broken syntax state!
    // The audio engine must retain the last known good graph and NOT crash, panic, or silence!
    // It must continue rendering real non-zero PCM!
    let step_resp2 =
        instance.execute_command(StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames: 512 });
    match step_resp2 {
        StudioBridgeResponse::Telemetry { telemetry } => {
            assert!(telemetry.is_running);
            assert_eq!(telemetry.bpm, 120.0);
            assert!(
                telemetry.peak_l > 0.0 || telemetry.peak_r > 0.0,
                "Real PCM must continue rendering under LKG retention despite compile error"
            );
            assert!(
                telemetry.scope_samples.iter().any(|&s| s.abs() > 0.0),
                "Real oscilloscope PCM samples must continue streaming during LKG"
            );
        }
        other => panic!("Audio engine failed during compile error retention: {other:?}"),
    }

    // 4. Recover syntax by sending a new valid script
    let recovered_valid_script = "bpm: 136\nroot: D3\nscale: #minor\n\nlead = PolySynth(waveform: #saw, cutoff: 880hz)\n\n#main 4bars {\n    lead [D4 F4 A4 C5]\n}\n";
    let recovered_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: recovered_valid_script.to_string(),
        quantized: false,
    });
    match recovered_resp {
        StudioBridgeResponse::DocumentUpdated {
            revision,
            holding_last_known_good,
            last_known_good_rev,
            diagnostics,
            code,
            ..
        } => {
            assert_eq!(code, recovered_valid_script);
            assert!(
                !holding_last_known_good,
                "Holding LKG must be false after recovery"
            );
            assert!(
                diagnostics.is_empty(),
                "Diagnostics must clear upon valid compilation"
            );
            assert_eq!(
                last_known_good_rev, revision,
                "LKG rev updated to recovered rev"
            );
        }
        other => panic!("Expected DocumentUpdated on recovery, got {other:?}"),
    }

    // 5. Verify audio engine is hot-swapped to new tempo and continues rendering PCM
    let step_resp3 =
        instance.execute_command(StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames: 512 });
    match step_resp3 {
        StudioBridgeResponse::Telemetry { telemetry } => {
            assert_eq!(
                telemetry.bpm, 136.0,
                "Audio engine hot-swapped to recovered script tempo"
            );
            assert!(
                telemetry.peak_l > 0.0 || telemetry.peak_r > 0.0,
                "Real PCM continues after recovery"
            );
        }
        other => panic!("Expected Telemetry after recovery, got {other:?}"),
    }
}

#[test]
fn test_m0_property_and_fuzz_panic_resistance() {
    let instance = create_test_studio("fuzz_resilience");

    // 1. Fuzz JSON C ABI entrypoint with malformed and adversarial payloads
    let c_dir = std::env::temp_dir().join(format!("tona_c_fuzz_{}", std::process::id()));
    let c_dir_cstr = CString::new(c_dir.to_string_lossy().as_bytes()).unwrap();
    // SAFETY: Passing valid null-terminated C string pointers to test studio C ABI.
    unsafe {
        let handle = tona_studio_create(44_100.0, c_dir_cstr.as_ptr());
        assert!(!handle.is_null());

        let malformed_inputs = [
            "",
            "   ",
            "{",
            "}",
            "null",
            "12345",
            "-99999",
            "\"just a string\"",
            "[1, 2, 3]",
            "{\"cmd\": null}",
            "{\"cmd\": \"\"}",
            "{\"cmd\": \"totally_unknown_command_12345\"}",
            "{\"cmd\": \"load_script\"}", // missing code
            "{\"cmd\": \"play_test_tone\", \"frequency_hz\": -9999999.0}",
            "{\"cmd\": \"play_test_tone\", \"gain\": 1e30}",
            "{\"cmd\": \"step_audio_and_capture_telemetry\", \"frames\": 99999999}",
            "{\"cmd\": \"apply_surgical_edit\", \"start_byte\": 999999, \"end_byte\": 10, \"replacement_text\": \"abc\"}",
            "{\"cmd\": \"resolve_musical_conflict\", \"chosen_side_index\": 999999999}",
            "{\"cmd\": \"jj_checkout_revision\", \"target_rev\": -1}",
            "{\"cmd\": \"jj_checkout_revision\", \"target_rev\": null}",
            "{\"cmd\": \"run_co_producer_agent\", \"prompt\": \"\"}",
        ];

        for input in malformed_inputs {
            let cstr = CString::new(input).unwrap();
            let resp_ptr = tona_studio_execute_command_json(handle, cstr.as_ptr());
            assert!(
                !resp_ptr.is_null(),
                "Response pointer must never be null for input: {input}"
            );
            let resp_str = CStr::from_ptr(resp_ptr).to_str().unwrap();
            // Verify it is parseable JSON
            let parsed: Result<serde_json::Value, _> = serde_json::from_str(resp_str);
            assert!(parsed.is_ok(), "Response must be valid JSON: {resp_str}");
            tona_studio_free_string(resp_ptr);
        }

        // Null pointer handling
        let null_resp_1 = tona_studio_execute_command_json(
            core::ptr::null_mut(),
            CString::new("{}").unwrap().as_ptr(),
        );
        assert!(!null_resp_1.is_null());
        tona_studio_free_string(null_resp_1);

        let null_resp_2 = tona_studio_execute_command_json(handle, core::ptr::null());
        assert!(!null_resp_2.is_null());
        tona_studio_free_string(null_resp_2);

        tona_studio_destroy(handle);
    }

    // 2. Fuzz surgical edits on invalid / out-of-bound spans
    let test_src = "bpm: 120\nroot: C3\nscale: #minor\nlead = PolySynth(waveform: #saw, cutoff: 440hz)\nlead -> out\n#main 1bar {\n    lead [C4]\n}\n";
    let load_test_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: test_src.to_string(),
        quantized: false,
    });
    assert!(matches!(
        load_test_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    let edge_case_spans = [
        (0, 0, ""),
        (100, 200, "replacement"),
        (50, 10, "inverted"),
        (test_src.len() + 10, test_src.len() + 50, "beyond_end"),
        (0, test_src.len(), ""),
        (0, 5, "bpm 140;\n// long injection\n"),
    ];

    for (start, end, repl) in edge_case_spans {
        let resp = instance.execute_command(StudioBridgeRequest::ApplySurgicalEdit {
            start_byte: start,
            end_byte: end,
            replacement_text: repl.to_string(),
            relative_path: None,
        });
        // Must never panic! Must return either DocumentUpdated or Error
        assert!(matches!(
            resp,
            StudioBridgeResponse::DocumentUpdated { .. } | StudioBridgeResponse::Error { .. }
        ));
    }

    // 3. Fuzz domain events with extreme inputs
    let fuzz_events = [
        StudioDomainEvent::SetTrackMix {
            track_id: "nonexistent".to_string(),
            volume_db: Some(-999.0),
            pan: Some(1e20),
            muted: Some(true),
            soloed: Some(false),
            armed: None,
            send_reverb: None,
            send_delay: None,
            output_bus: None,
        },
        StudioDomainEvent::SetTrackMix {
            track_id: "01_drums".to_string(),
            volume_db: None,
            pan: Some(f64::NAN),
            muted: None,
            soloed: None,
            armed: None,
            send_reverb: None,
            send_delay: None,
            output_bus: None,
        },
        StudioDomainEvent::SetTrackMix {
            track_id: "01_drums".to_string(),
            volume_db: None,
            pan: Some(f64::INFINITY),
            muted: None,
            soloed: None,
            armed: None,
            send_reverb: None,
            send_delay: None,
            output_bus: None,
        },
        StudioDomainEvent::UpdateClipGainAndTension {
            track_id: "t".to_string(),
            clip_id: "c".to_string(),
            gain_db: -200.0,
            curve_tension: 999.0,
        },
        StudioDomainEvent::DuplicateArrangementClip {
            track_id: "t".to_string(),
            clip_id: "missing".to_string(),
        },
    ];

    for event in fuzz_events {
        let resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent { event });
        assert!(matches!(
            resp,
            StudioBridgeResponse::DocumentUpdated { .. } | StudioBridgeResponse::Error { .. }
        ));
    }
}

#[test]
fn test_m0_19_randomized_studio_domain_event_grammar_codegen_and_fmt_invariant() {
    use fast_rands::{Rand, StdRand};
    use tonalang::{compile, formatter::format_script, types::constants::SEVERITY_ERROR};

    let instance = create_test_studio("m0_19_grammar_fuzz");
    let fmt_resp = instance.execute_command(StudioBridgeRequest::FormatScript);
    if let StudioBridgeResponse::DocumentUpdated { code, .. } = fmt_resp {
        assert_eq!(
            format_script(&code),
            code,
            "Initial formatted script must be idempotent under format_script"
        );
    } else {
        panic!("FormatScript failed to return DocumentUpdated");
    }

    let mut rng = StdRand::with_seed(0x517C_C1B7_2722_0A95);
    let tracks = ["kick", "snare", "hat", "sub", "lead"];
    let curves = ["linear", "sCurve", "exponential", "holdStep"];

    for step in 0..220usize {
        let r = rng.next() as usize;
        let track_id = tracks[r % tracks.len()].to_string();
        let event = match r % 10 {
            0 => StudioDomainEvent::SetTrackMix {
                track_id,
                volume_db: Some(-24.0 + ((rng.next() % 280) as f64) * 0.1),
                pan: Some(-1.0 + ((rng.next() % 200) as f64) * 0.01),
                muted: Some(rng.next().is_multiple_of(2)),
                soloed: Some(rng.next().is_multiple_of(4)),
                armed: Some(rng.next().is_multiple_of(8)),
                send_reverb: Some(((rng.next() % 100) as f64) * 0.01),
                send_delay: Some(((rng.next() % 100) as f64) * 0.01),
                output_bus: None,
            },
            1 => StudioDomainEvent::ToggleTrackMute {
                track_id,
                muted: Some(!rng.next().is_multiple_of(2)),
            },
            2 => StudioDomainEvent::ToggleTrackSolo {
                track_id,
                soloed: Some(!rng.next().is_multiple_of(2)),
            },
            3 => StudioDomainEvent::SetTrackArm {
                track_id,
                armed: !rng.next().is_multiple_of(2),
            },
            4 => StudioDomainEvent::UpsertTempoNode {
                bar: 1.0 + ((rng.next() % 16) as f64),
                bpm: 90.0 + ((rng.next() % 70) as f64),
                curve_to_next: curves[(rng.next() as usize) % curves.len()].to_string(),
                time_signature: "4/4".to_string(),
            },
            5 => StudioDomainEvent::MoveArrangementClip {
                track_id: track_id.clone(),
                clip_id: format!("{track_id}_intro"),
                new_start_bar: 1.0 + ((rng.next() % 8) as f64),
                target_track_id: None,
            },
            6 => StudioDomainEvent::TrimArrangementClip {
                track_id: track_id.clone(),
                clip_id: format!("{track_id}_intro"),
                new_start_bar: 1.0 + ((rng.next() % 4) as f64),
                new_length_bars: 1.0 + ((rng.next() % 4) as f64),
            },
            7 => StudioDomainEvent::UpdateClipFade {
                track_id: track_id.clone(),
                clip_id: format!("{track_id}_intro"),
                fade_in_beats: ((rng.next() % 4) as f64) * 0.5,
                fade_out_beats: ((rng.next() % 4) as f64) * 0.5,
            },
            8 => StudioDomainEvent::SetClipMuted {
                track_id: track_id.clone(),
                clip_id: format!("{track_id}_intro"),
                muted: !rng.next().is_multiple_of(2),
            },
            _ => StudioDomainEvent::AddCommentPin {
                pin_id: format!("pin_{step}"),
                track_id,
                bar_position: 1.0 + ((rng.next() % 8) as f64),
                author_name: "Fuzzer".to_string(),
                author_color_hex: "#00E5FF".to_string(),
                summary: format!("Note {step}"),
            },
        };

        let resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent { event });
        match resp {
            StudioBridgeResponse::DocumentUpdated {
                code,
                holding_last_known_good,
                diagnostics,
                ..
            } => {
                assert!(
                    !holding_last_known_good,
                    "Step {step}: UI intent must never trigger LKG fallback"
                );
                assert!(
                    diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR),
                    "Step {step}: UI intent emitted error diagnostics: {diagnostics:?}"
                );
                let compiled = compile(&code);
                assert!(
                    compiled
                        .diagnostics
                        .iter()
                        .all(|d| d.severity != SEVERITY_ERROR),
                    "Step {step}: compile(&code) failed:\n{code}\nDiagnostics: {:?}",
                    compiled.diagnostics
                );
                assert!(
                    compiled.graph.is_some(),
                    "Step {step}: compile(&code) must produce a graph"
                );
                assert_eq!(
                    format_script(&code),
                    code,
                    "Step {step}: state.source must satisfy format_script(&state.source) == state.source"
                );
            }
            StudioBridgeResponse::Error { .. } => {
                // Verify rejected intent left state.source clean and formatted
                if let StudioBridgeResponse::DocumentUpdated { code, .. } =
                    instance.execute_command(StudioBridgeRequest::GetLens)
                {
                    let compiled = compile(&code);
                    assert!(
                        compiled
                            .diagnostics
                            .iter()
                            .all(|d| d.severity != SEVERITY_ERROR)
                    );
                    assert_eq!(format_script(&code), code);
                }
            }
            other => panic!("Unexpected response at step {step}: {other:?}"),
        }
    }
}
