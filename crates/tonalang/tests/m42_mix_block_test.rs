//! Integration tests for M4.2: Canonical `mix { }` block for faders, pan, sends, buses, returns,
//! and session-local solo (`SPEC.md` §10, `ML.11`).

#![cfg(feature = "server")]

use tonalang::{
    compile,
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_studio_state::StudioDomainEvent,
    lens::mix::{TrackMixMutation, materialize_and_update_mix, update_mix_row},
    runtime::AudioRuntime,
};

fn create_test_studio(test_name: &str, initial_script: &str) -> TonaNativeStudioInstance {
    let storage_dir = std::env::temp_dir().join(format!(
        "tona_m42_{}_{}_{}",
        test_name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let instance =
        TonaNativeStudioInstance::new(44_100.0, storage_dir).expect("Create studio instance");

    let req_load = StudioBridgeRequest::LoadWorkspaceFiles {
        master_source: initial_script.to_string(),
        track_sources: std::collections::BTreeMap::new(),
    };
    let load_resp = instance.execute_command(req_load);
    assert!(
        !matches!(load_resp, StudioBridgeResponse::Error { .. }),
        "Unexpected LoadWorkspaceFiles error: {load_resp:?}"
    );
    instance
}

fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|&s| s * s).sum();
    (sum / samples.len() as f32).sqrt()
}

#[test]
fn test_adjusting_volume_updates_mix_block_in_place_zero_eof_gain_db() {
    let script = r#"bpm: 120
kick = Drum(#kick)
snare = Drum(#snare)

mix {
    kick    0db
    snare   0db
    master  0db
}
"#;

    let studio = create_test_studio("vol_in_place", script);

    let event = StudioDomainEvent::SetTrackMix {
        track_id: "kick".to_string(),
        volume_db: Some(-6.0),
        pan: None,
        muted: None,
        soloed: None,
        armed: None,
        send_reverb: None,
        send_delay: None,
        output_bus: None,
    };

    let resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent { event });
    let StudioBridgeResponse::DocumentUpdated { code, .. } = resp else {
        panic!("Expected DocumentUpdated response, got {:?}", resp);
    };

    // Must update kick in mix { } in place
    assert!(
        code.contains("kick    -6db"),
        "mix {{ }} must contain updated volume for kick: {code}"
    );

    // MUST NOT append imperative .gain_db( to EOF
    assert!(
        !code.contains(".gain_db("),
        "Source must have zero EOF .gain_db( calls, found:\n{code}"
    );

    // Formatted code must compile cleanly
    let res = compile(&code);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_adjusting_pan_updates_mix_block_in_place_zero_eof_pan() {
    let script = r#"bpm: 120
hats = Drum(#hat_closed)

mix {
    hats    0db
    master  0db
}
"#;

    let studio = create_test_studio("pan_in_place", script);

    let event = StudioDomainEvent::SetTrackMix {
        track_id: "hats".to_string(),
        volume_db: None,
        pan: Some(0.3),
        muted: None,
        soloed: None,
        armed: None,
        send_reverb: None,
        send_delay: None,
        output_bus: None,
    };

    let resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent { event });
    let StudioBridgeResponse::DocumentUpdated { code, .. } = resp else {
        panic!("Expected DocumentUpdated response, got {:?}", resp);
    };

    assert!(
        code.contains("pan: 0.3"),
        "mix {{ }} must contain updated pan: 0.3, got:\n{code}"
    );

    // MUST NOT append imperative .pan( to EOF
    assert!(
        !code.contains("hats.pan("),
        "Source must have zero EOF hats.pan( calls, found:\n{code}"
    );

    let res = compile(&code);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_adjusting_mute_updates_mix_block_in_place_zero_eof_mute() {
    let script = r#"bpm: 120
pad = Saw(cutoff: 500hz)

mix {
    pad     -4db
    master  0db
}
"#;

    let studio = create_test_studio("mute_in_place", script);

    let event = StudioDomainEvent::ToggleTrackMute {
        track_id: "pad".to_string(),
        muted: Some(true),
    };

    let resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent { event });
    let StudioBridgeResponse::DocumentUpdated { code, .. } = resp else {
        panic!("Expected DocumentUpdated response, got {:?}", resp);
    };

    assert!(
        code.contains("pad") && code.contains("mute"),
        "mix {{ }} must contain mute keyword for pad, got:\n{code}"
    );

    // MUST NOT append imperative .mute( to EOF
    assert!(
        !code.contains(".mute("),
        "Source must have zero EOF .mute( calls, found:\n{code}"
    );

    let res = compile(&code);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_adjusting_send_updates_mix_block_in_place() {
    let script = r#"bpm: 120
snare = Drum(#snare)
space = Bus().reverb(room: 0.9, mix: 1.0)

mix {
    snare   -3db
    space   -6db
    master  0db
}
"#;

    let mut mutation = TrackMixMutation::default();
    mutation.sends.push(("space".to_string(), -12.0));

    let updated = update_mix_row(script, "snare", &mutation).expect("update_mix_row succeeds");

    assert!(
        updated.contains("space: -12db"),
        "mix {{ }} must contain updated send 'space: -12db', got:\n{updated}"
    );
    assert!(
        !updated.contains(".send("),
        "Zero imperative .send( calls, found:\n{updated}"
    );

    let res = compile(&updated);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_soloing_toggles_live_state_without_modifying_source_text() {
    let script = r#"bpm: 120
kick = Drum(#kick)
bass = Saw(cutoff: 300hz)

mix {
    kick    -1.5db
    bass    -4db
    master  0db
}
"#;

    let studio = create_test_studio("solo_session_local", script);

    // 1. Toggle solo on kick
    let event = StudioDomainEvent::ToggleTrackSolo {
        track_id: "kick".to_string(),
        soloed: Some(true),
    };

    let resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent { event });
    let StudioBridgeResponse::DocumentUpdated {
        code, studio_state, ..
    } = resp
    else {
        panic!("Expected DocumentUpdated response, got {:?}", resp);
    };

    // CRITICAL SPEC §10 INVARIANT:
    // Solo NEVER writes into source code! (collaborators never commit a soloed track that silences the project).
    assert_eq!(
        code.trim(),
        script.trim(),
        "Source code must be strictly untouched on solo toggle!"
    );
    assert!(
        !code.contains("solo"),
        "Source code must never contain 'solo':\n{code}"
    );

    // Live session metadata state must record soloed: true
    let snap = studio_state.expect("Studio state snapshot must exist");
    let kick_strip = snap
        .metadata
        .track_mix_states
        .iter()
        .find(|t| t.track_id == "kick")
        .expect("kick strip must exist in metadata");
    assert!(
        kick_strip.soloed,
        "Live session metadata must have kick.soloed == true"
    );

    // 2. Toggle solo off
    let event_off = StudioDomainEvent::ToggleTrackSolo {
        track_id: "kick".to_string(),
        soloed: Some(false),
    };
    let resp_off =
        studio.execute_command(StudioBridgeRequest::DispatchStudioEvent { event: event_off });
    let StudioBridgeResponse::DocumentUpdated {
        code: code_off,
        studio_state: studio_state_off,
        ..
    } = resp_off
    else {
        panic!("Expected DocumentUpdated response, got {:?}", resp_off);
    };

    assert_eq!(
        code_off.trim(),
        script.trim(),
        "Source code must remain strictly untouched when solo is toggled off!"
    );
    let snap_off = studio_state_off.expect("Studio state snapshot must exist");
    let kick_strip_off = snap_off
        .metadata
        .track_mix_states
        .iter()
        .find(|t| t.track_id == "kick")
        .expect("kick strip must exist in metadata");
    assert!(
        !kick_strip_off.soloed,
        "Live session metadata must have kick.soloed == false"
    );
}

#[test]
fn test_return_bus_routing_space_bus_receives_sends_audio_render() {
    // 0dB send to space vs -24dB send to space
    let script_heavy_send = r#"mastering: #raw
lead = Saw(cutoff: 800hz)
space = Bus().reverb(room: 0.95, mix: 1.0)
#beat 1bar {
    lead [C4 _ _ _]
}
mix {
    lead    -6db   space: 0db
    space   0db
    master  0db
}
"#;

    let script_dry_send = r#"mastering: #raw
lead = Saw(cutoff: 800hz)
space = Bus().reverb(room: 0.95, mix: 1.0)
#beat 1bar {
    lead [C4 _ _ _]
}
mix {
    lead    -6db   space: -24db
    space   0db
    master  0db
}
"#;

    let sr = 44100.0;
    let res_heavy = compile(script_heavy_send);
    assert!(
        res_heavy.diagnostics.is_empty(),
        "{:?}",
        res_heavy.diagnostics
    );
    let mut rt_heavy = AudioRuntime::new(sr);
    rt_heavy.load_graph(res_heavy.graph.unwrap(), false);
    let (l_heavy, r_heavy) = rt_heavy.render_offline(1.5);
    let rms_heavy = compute_rms(&l_heavy).max(compute_rms(&r_heavy));

    let res_dry = compile(script_dry_send);
    assert!(res_dry.diagnostics.is_empty(), "{:?}", res_dry.diagnostics);
    let mut rt_dry = AudioRuntime::new(sr);
    rt_dry.load_graph(res_dry.graph.unwrap(), false);
    let (l_dry, r_dry) = rt_dry.render_offline(1.5);
    let rms_dry = compute_rms(&l_dry).max(compute_rms(&r_dry));

    assert!(
        rms_heavy > 0.01,
        "Heavy reverb send should be audible: {rms_heavy}"
    );
    assert!(
        rms_heavy > rms_dry,
        "Heavy return bus send should produce more energy than attenuated send (heavy: {rms_heavy}, dry: {rms_dry})"
    );
}

#[test]
fn test_materialize_default_mix_block_when_absent() {
    let script = r#"bpm: 128
kick = Drum(#kick)
bass = Saw(cutoff: 300hz)
"#;

    let mut mutation = TrackMixMutation::default();
    mutation.volume_db = Some(-6.0);
    mutation.pan = Some(-0.25);

    let doc_lens = tonalang::lens::extract_document_lens(script);
    let updated = materialize_and_update_mix(script, "kick", &mutation, &doc_lens)
        .expect("materialize_and_update_mix succeeds");

    assert!(updated.contains("mix {"));
    assert!(updated.contains("kick"));
    assert!(updated.contains("-6db"), "Expected -6db in:\n{updated}");
    assert!(updated.contains("pan: -0.25"));
    assert!(updated.contains("master"));

    let res = compile(&updated);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_colon_syntax_mix_and_song_rows_parse_and_mutate_cleanly() {
    let script = r#"bpm: 138
root: F2
scale: #phrygian

sub = PolySynth(waveform: #square, cutoff: 1.85khz, res: 0.72)

#drop 4bars {
    sub [F2 _ Ab2 C3]
}

song {
    1 #drop dur: 4bars
    loop 2..6
}

mix {
    sub: -5.5db pan: -0.35 mute
    master: -1.5db
}
"#;

    let studio = create_test_studio("colon_mix_and_song", script);
    let mix_event = StudioDomainEvent::SetTrackMix {
        track_id: "sub".to_string(),
        volume_db: Some(-3.0),
        pan: Some(0.50),
        muted: None,
        soloed: None,
        armed: None,
        send_reverb: None,
        send_delay: None,
        output_bus: None,
    };
    let resp =
        studio.execute_command(StudioBridgeRequest::DispatchStudioEvent { event: mix_event });
    let StudioBridgeResponse::DocumentUpdated { code, .. } = resp else {
        panic!("Expected DocumentUpdated response, got {resp:?}");
    };
    assert!(code.contains("-3db"), "Expected -3db in code:\n{code}");
    assert!(
        code.contains("pan: 0.5"),
        "Expected pan: 0.5 in code:\n{code}"
    );

    let wave_event = StudioDomainEvent::SetTrackWaveform {
        track_id: "sub".to_string(),
        waveform: "#triangle".to_string(),
    };
    let resp2 =
        studio.execute_command(StudioBridgeRequest::DispatchStudioEvent { event: wave_event });
    let StudioBridgeResponse::DocumentUpdated { code: code2, .. } = resp2 else {
        panic!("Expected DocumentUpdated response, got {resp2:?}");
    };
    assert!(
        code2.contains("#triangle"),
        "Expected #triangle in code:\n{code2}"
    );
}
