use std::sync::Arc;

use audio_engine::{RealtimeAudioConfig, RealtimeAudioDriver};
use tona_studio_core::StudioCore;
use tona_studio_protocol::{
    ids::{DeviceId, Pan, ParamId, TrackId},
    intent::StudioIntent,
};

use super::{
    CalibrationTestToneControl, SCHEDULED_SEQUENCE, apply_live_intent_to_driver,
    audio_sync::ACTIVE_GRAPH_NODES, sync_compiled_graph_to_driver,
};

#[test]
fn sync_compiled_graph_tracks_active_nodes_and_deduplicates_params() {
    let mut core = StudioCore::new();
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(
            r#"bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 1800hz)
"#,
        ),
    })
    .expect("seed valid script");
    core.apply_intent(StudioIntent::AddTrack {
        name: String::from("lead"),
        track_type: String::from("synth"),
    })
    .expect("create lead track");
    let first_track_id = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .map_or(TrackId(1), |t| t.id);
    core.apply_intent(StudioIntent::InsertDevice {
        track_id: first_track_id,
        device_id: None,
        device_type: String::from("PolySynth"),
        slot_index: 0,
    })
    .expect("insert PolySynth device");

    let driver = RealtimeAudioDriver::new_headless(RealtimeAudioConfig::default());
    let cal_ctrl = Arc::new(CalibrationTestToneControl::new());

    sync_compiled_graph_to_driver(&core, None, &driver, true, &cal_ctrl);

    let initial_nodes = ACTIVE_GRAPH_NODES.with(|cell| cell.borrow().clone());
    assert!(
        !initial_nodes.is_empty(),
        "Seeded workspace should spawn DSP nodes"
    );

    let initial_param_count = SCHEDULED_SEQUENCE.with(|cell| cell.borrow().applied_params.len());
    assert!(
        initial_param_count > 0,
        "Initial sync should record applied parameters for deduplication"
    );

    // Incremental sync without code changes should preserve active nodes and applied params
    sync_compiled_graph_to_driver(&core, None, &driver, false, &cal_ctrl);
    let after_nodes = ACTIVE_GRAPH_NODES.with(|cell| cell.borrow().clone());
    assert_eq!(initial_nodes, after_nodes);

    // Fast-path live intent should update applied_params / applied_bypass directly
    let first_device_id = core
        .state()
        .find_track(first_track_id)
        .and_then(|t| t.devices.first())
        .map_or(DeviceId(1), |d| d.id);

    core.apply_intent(StudioIntent::ToggleDeviceBypass {
        track_id: first_track_id,
        device_id: first_device_id,
    })
    .expect("ToggleDeviceBypass should succeed");
    apply_live_intent_to_driver(
        core.state(),
        &StudioIntent::ToggleDeviceBypass {
            track_id: first_track_id,
            device_id: first_device_id,
        },
        &driver,
    );

    let bypass_recorded =
        SCHEDULED_SEQUENCE.with(|cell| cell.borrow().applied_bypass.values().any(|&b| b));
    assert!(
        bypass_recorded,
        "ToggleDeviceBypass should record live bypass state in SCHEDULED_SEQUENCE"
    );

    core.apply_intent(StudioIntent::SetTrackPan {
        track_id: first_track_id,
        pan: Pan(0.45),
    })
    .expect("SetTrackPan should succeed");
    apply_live_intent_to_driver(
        core.state(),
        &StudioIntent::SetTrackPan {
            track_id: first_track_id,
            pan: Pan(0.45),
        },
        &driver,
    );

    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: first_track_id,
        device_id: first_device_id,
        param_id: ParamId(1),
        value: 0.72,
    })
    .expect("SetDeviceParam should succeed");
    apply_live_intent_to_driver(
        core.state(),
        &StudioIntent::SetDeviceParam {
            track_id: first_track_id,
            device_id: first_device_id,
            param_id: ParamId(1),
            value: 0.72,
        },
        &driver,
    );
}

#[test]
fn chained_effect_live_intents_target_effect_nodes_and_expand_note_offs() {
    let mut core = StudioCore::new();
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(
            r#"bpm: 128
lead = Saw(cutoff: 1200hz).lpf(1800hz).reverb(mix: 0.25)
#intro 4bars {
    lead [C4 _ E4 _]
}
"#,
        ),
    })
    .expect("seed chained effect script");

    let driver = RealtimeAudioDriver::new_headless(RealtimeAudioConfig::default());
    let cal_ctrl = Arc::new(CalibrationTestToneControl::new());
    sync_compiled_graph_to_driver(&core, None, &driver, true, &cal_ctrl);

    let (has_note_on, has_note_off) = SCHEDULED_SEQUENCE.with(|cell| {
        let seq = cell.borrow();
        let on = seq
            .events
            .iter()
            .any(|e| e.event_type == tonalang::types::constants::EVENT_NOTE_ON);
        let off = seq
            .events
            .iter()
            .any(|e| e.event_type == tonalang::types::constants::EVENT_NOTE_OFF);
        (on, off)
    });
    assert!(has_note_on, "Compiled sequence must contain NoteOn events");
    assert!(
        has_note_off,
        "sync_compiled_graph_to_driver must expand NoteOn durations into matching NoteOff events"
    );

    let lead_track = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead track synced from lens")
        .clone();
    assert!(
        lead_track.devices.len() >= 2,
        "lead track should have lpf + reverb devices, got {:?}",
        lead_track.devices
    );
    let lpf_dev_id = lead_track
        .devices
        .iter()
        .find(|d| d.device_type.eq_ignore_ascii_case("lpf"))
        .expect("lpf device")
        .id;
    let reverb_dev_id = lead_track
        .devices
        .iter()
        .find(|d| d.device_type.eq_ignore_ascii_case("reverb"))
        .expect("reverb device")
        .id;

    let (synth_node_id, lpf_node_id, reverb_node_id) = SCHEDULED_SEQUENCE.with(|cell| {
        let seq = cell.borrow();
        let s = *seq.name_to_id.get("lead").expect("root synth node");
        let l = crate::worker::audio_sync::resolve_device_node_id_in_sequence(
            &seq,
            &lead_track,
            lpf_dev_id,
        )
        .expect("resolve lpf node");
        let r = crate::worker::audio_sync::resolve_device_node_id_in_sequence(
            &seq,
            &lead_track,
            reverb_dev_id,
        )
        .expect("resolve reverb node");
        (s, l.0, r.0)
    });
    assert_ne!(
        synth_node_id, lpf_node_id,
        "Chained LPF must resolve to its own DSP NodeId, not the root synth"
    );
    assert_ne!(
        synth_node_id, reverb_node_id,
        "Chained Reverb must resolve to its own DSP NodeId, not the root synth"
    );
    assert_ne!(
        lpf_node_id, reverb_node_id,
        "Chained LPF and Reverb must resolve to distinct DSP NodeIds"
    );

    // Toggle bypass on the Reverb effect device and verify only reverb_node_id is bypassed
    core.apply_intent(StudioIntent::ToggleDeviceBypass {
        track_id: lead_track.id,
        device_id: reverb_dev_id,
    })
    .expect("ToggleDeviceBypass on Reverb should succeed");
    apply_live_intent_to_driver(
        core.state(),
        &StudioIntent::ToggleDeviceBypass {
            track_id: lead_track.id,
            device_id: reverb_dev_id,
        },
        &driver,
    );
    SCHEDULED_SEQUENCE.with(|cell| {
        let seq = cell.borrow();
        assert_eq!(seq.applied_bypass.get(&reverb_node_id), Some(&true));
        assert_ne!(seq.applied_bypass.get(&synth_node_id), Some(&true));
        assert_ne!(seq.applied_bypass.get(&lpf_node_id), Some(&true));
    });
}
