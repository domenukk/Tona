//! Integration tests for Milestone M5.4: Live Audio Input (`Audio(in:)`), Take Recording,
//! CAS/alias WAV persistence, and Bounce-in-Place.

use std::collections::BTreeMap;

use tonalang::{
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_studio_state::StudioDomainEvent,
};

fn extract_source_and_cas_refs(
    resp: StudioBridgeResponse,
) -> (String, BTreeMap<String, String>, bool) {
    match resp {
        StudioBridgeResponse::DocumentUpdated {
            code,
            studio_state,
            telemetry,
            ..
        } => {
            let st = studio_state.expect("DocumentUpdated must include studio_state");
            (code, st.metadata.sample_cas_refs, telemetry.is_running)
        }
        other => panic!("Expected DocumentUpdated, got: {other:?}"),
    }
}

#[test]
fn test_m54_live_audio_input_take_recording_persists_cas_wav_and_inserts_song_clip() {
    let temp_dir =
        std::env::temp_dir().join(format!("tona_m54_take_rec_test_{}", std::process::id()));
    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
    std::fs::create_dir_all(&temp_dir).expect("create temp project dir");

    let initial_source = "\
bpm: 120
vox = Audio(in: 1, warp: #beats)

#verse 4bars {
    vox \"seed_take.wav\"
}

song {
    vox 1 #verse
}
";

    let studio =
        TonaNativeStudioInstance::new(48_000.0, temp_dir.clone()).expect("init studio instance");
    let load_resp = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(initial_source),
        quantized: false,
    });
    let (loaded_src, _, _) = extract_source_and_cas_refs(load_resp);
    assert!(loaded_src.contains("Audio(in: 1, warp: #beats)"));

    // 1. Arm the `vox` track for recording
    let arm_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::SetTrackArm {
            track_id: String::from("vox"),
            armed: true,
        },
    });
    let (_, _, _) = extract_source_and_cas_refs(arm_resp);

    // 2. Start take recording at t=1000ms
    let start_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::StartTakeRecording {
            timestamp_ms: 1_000,
        },
    });
    let (_, _, is_playing_during) = extract_source_and_cas_refs(start_resp);
    assert!(
        is_playing_during,
        "runtime must be playing during take recording"
    );

    // 3. Stop take recording at t=3000ms (2 seconds = 4 beats at 120 BPM)
    let stop_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::StopTakeRecording {
            timestamp_ms: 3_000,
        },
    });
    let (updated_src, cas_refs, _) = extract_source_and_cas_refs(stop_resp);

    // Verify `song { }` block in `.tona` source contains the newly recorded take clip row
    assert!(
        updated_src.contains("audio/rec/vox_take1.wav"),
        "Updated .tona source must contain recorded take alias path, got:\n{updated_src}"
    );
    let compiled = tonalang::compile(&updated_src);
    assert!(
        compiled.diagnostics.is_empty() && compiled.graph.is_some(),
        "Updated .tona source after take recording must compile cleanly: {:?}",
        compiled.diagnostics
    );

    // Verify `sample_cas_refs` contains the recorded take entry
    let take_cas_rel = cas_refs
        .get("audio/rec/vox_take1.wav")
        .expect("sample_cas_refs must contain audio/rec/vox_take1.wav");
    assert!(
        take_cas_rel.starts_with(".tona/samples/sha256/"),
        "CAS relative path must start with .tona/samples/sha256/, got: {take_cas_rel}"
    );

    // Verify both `.tona/samples/sha256/<xx>/<hash>.wav` and `audio/rec/vox_take1.wav` exist on disk with valid RIFF/WAVE headers
    let cas_wav_path = temp_dir.join(take_cas_rel);
    let alias_wav_path = temp_dir.join("audio").join("rec").join("vox_take1.wav");

    assert!(
        cas_wav_path.exists(),
        "CAS WAV file must exist at {}",
        cas_wav_path.display()
    );
    assert!(
        alias_wav_path.exists(),
        "Alias WAV file must exist at {}",
        alias_wav_path.display()
    );

    let wav_bytes = std::fs::read(&cas_wav_path).expect("read CAS WAV file");
    assert!(
        wav_bytes.len() > 44,
        "WAV file must contain header + PCM payload"
    );
    assert_eq!(&wav_bytes[0..4], b"RIFF");
    assert_eq!(&wav_bytes[8..12], b"WAVE");

    // 4. Record a second take and verify it increments to `vox_take2.wav`
    let start2_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::StartTakeRecording {
            timestamp_ms: 4_000,
        },
    });
    assert!(
        !matches!(start2_resp, StudioBridgeResponse::Error { .. }),
        "StartTakeRecording failed: {start2_resp:?}"
    );
    let stop2_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::StopTakeRecording {
            timestamp_ms: 5_000,
        },
    });
    let (updated_src_2, cas_refs_2, _) = extract_source_and_cas_refs(stop2_resp);
    assert!(
        updated_src_2.contains("audio/rec/vox_take2.wav"),
        "Second take must be named audio/rec/vox_take2.wav, got:\n{updated_src_2}"
    );
    assert!(
        cas_refs_2.contains_key("audio/rec/vox_take2.wav"),
        "sample_cas_refs must include second take"
    );
    assert!(temp_dir.join("audio/rec/vox_take2.wav").exists());

    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
}

#[test]
fn test_m54_bounce_in_place_writes_cas_and_alias_wav_to_disk() {
    let temp_dir =
        std::env::temp_dir().join(format!("tona_m54_bounce_test_{}", std::process::id()));
    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
    std::fs::create_dir_all(&temp_dir).expect("create temp project dir");

    let initial_source = "\
bpm: 128
lead = PolySynth(waveform: #saw)

#main 1bar {
    lead [C4 E4 G4 B4]
}
";

    let studio =
        TonaNativeStudioInstance::new(48_000.0, temp_dir.clone()).expect("init studio instance");
    let load_resp = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(initial_source),
        quantized: false,
    });
    assert!(
        !matches!(load_resp, StudioBridgeResponse::Error { .. }),
        "LoadScript failed: {load_resp:?}"
    );

    let bounce_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::BounceInPlace {
            track_id: String::from("lead"),
            start_beat: 0.0,
            duration_beats: 4.0,
        },
    });
    let (bounced_src, cas_refs, _) = extract_source_and_cas_refs(bounce_resp);
    assert!(
        bounced_src.contains("audio/bounce/lead_bar1.wav"),
        "BounceInPlace must reference bounced WAV alias in source, got:\n{bounced_src}"
    );
    let bounce_cas_rel = cas_refs
        .get("audio/bounce/lead_bar1.wav")
        .expect("sample_cas_refs must contain bounced WAV ref");

    let bounce_alias_path = temp_dir.join("audio/bounce/lead_bar1.wav");
    assert!(
        bounce_alias_path.exists(),
        "Bounced alias WAV must be written to disk at {}",
        bounce_alias_path.display()
    );
    let cas_path = temp_dir.join(bounce_cas_rel);
    assert!(
        cas_path.exists(),
        "Bounced CAS WAV must be written to disk at {}",
        cas_path.display()
    );

    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
}
