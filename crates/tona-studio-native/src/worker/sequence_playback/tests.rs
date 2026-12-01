use std::sync::Arc;

use audio_engine::{
    RealtimeAudioConfig, RealtimeAudioDriver,
    engine::input_capture::{WavEncodingFormat, encode_wav_bytes},
};
use parking_lot::RwLock;
use tona_studio_core::StudioCore;
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand},
    ids::{ClientSeq, Db, Pan, ParamId, Rev},
    intent::StudioIntent,
};
use tonalang::lens::mix::{
    TrackMixMutation, set_track_phase_invert_in_source, set_track_send_pre_fader_in_source,
    set_track_stereo_width_in_source, update_mix_row,
};

use super::*;
use crate::{
    persistence::WorkerPersistence,
    worker::{
        audio_sync::{SCHEDULED_SEQUENCE, sync_compiled_graph_to_driver},
        process_envelope,
    },
};

#[test]
fn test_native_modulations_automations_glides_spans_and_zero_live_recompiles() {
    let mut core = StudioCore::new();
    let script = "\
bpm: 120
wobble = Lfo(rate: 4hz, shape: #sine)
lead = Saw(cutoff: 800hz)
wobble * 0.35 > lead.cutoff
#intro 2bars {
    lead [C3->G3 _ Eb3 _]
    lead.cutoff 400hz -> 3200hz over 4beats
}
mix {
    lead -3db pan: 0.0
    master 0db
}
";
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(script),
    })
    .expect("seed script");

    let mut driver = RealtimeAudioDriver::new_headless(RealtimeAudioConfig::default());
    let cal_ctrl = Arc::new(crate::worker::CalibrationTestToneControl::new());
    sync_compiled_graph_to_driver(&core, None, &driver, true, &cal_ctrl);

    let (initial_compiles, mod_count, auto_count, span_non_empty) =
        SCHEDULED_SEQUENCE.with(|cell| {
            let seq = cell.borrow();
            (
                seq.graph_compile_count,
                seq.last_modulations.len(),
                seq.automations.len(),
                !seq.active_span_index.query_at_beat(0.1).is_empty(),
            )
        });
    assert!(mod_count >= 1);
    assert!(auto_count >= 1);
    assert!(span_non_empty);

    let (cutoff_at_start, glide_beat) = SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        let gb = seq
            .events
            .iter()
            .find(|e| e.event_type == EVENT_NOTE_GLIDE)
            .expect("C3->G3 must emit EVENT_NOTE_GLIDE")
            .time_in_beats;
        dispatch_events_in_window(&mut seq, -1e-6, 0.05, &driver);
        let lead_id = *seq.name_to_id.get("lead").expect("lead node");
        let c0 = *seq
            .applied_params
            .get(&(lead_id, String::from("cutoff")))
            .expect("cutoff applied at beat 0.05");
        (c0, gb)
    });
    SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        dispatch_events_in_window(&mut seq, 0.05, glide_beat + 0.01, &driver);
        assert!(!seq.active_glides.is_empty());
    });
    let cutoff_mid_ramp = SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        dispatch_events_in_window(&mut seq, glide_beat + 0.01, 2.0, &driver);
        let lead_id = *seq.name_to_id.get("lead").expect("lead node");
        *seq.applied_params
            .get(&(lead_id, String::from("cutoff")))
            .expect("cutoff interpolated at beat 2.0")
    });
    assert!(cutoff_mid_ramp > cutoff_at_start + 500.0);

    let lead_track = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead track")
        .clone();
    let dev_id = lead_track.devices.first().expect("lead device").id;
    let mut persistence = WorkerPersistence::new();
    let cb_slot = Arc::new(RwLock::new(None));

    for (seq_no, intent) in [
        StudioIntent::SetTrackVolumeDb {
            track_id: lead_track.id,
            volume: Db(-6.0),
        },
        StudioIntent::SetTrackPan {
            track_id: lead_track.id,
            pan: Pan(-0.3),
        },
        StudioIntent::SetDeviceParam {
            track_id: lead_track.id,
            device_id: dev_id,
            param_id: ParamId(1),
            value: 1400.0,
        },
    ]
    .into_iter()
    .enumerate()
    {
        let env = ClientEnvelope::new(
            ClientSeq((seq_no + 1) as u64),
            Rev(seq_no as u64),
            StudioCommand::ApplyIntent(intent),
        );
        let mut live_state =
            crate::worker::live_audition_and_stop::NativeLiveAuditionAndMeters::default();
        process_envelope(
            &mut core,
            &mut persistence,
            &mut live_state,
            &env,
            &cb_slot,
            &mut driver,
            &cal_ctrl,
        );
    }

    assert_eq!(
        SCHEDULED_SEQUENCE.with(|cell| cell.borrow().graph_compile_count),
        initial_compiles
    );
}

#[test]
fn test_native_step_locks_apply_and_restore_baselines() {
    let mut core = StudioCore::new();
    let chop_path = format!(
        "{}/../tonalang/tests/assets/chop4.wav",
        env!("CARGO_MANIFEST_DIR")
    )
    .replace('\\', "/");
    let script = format!(
        "bpm: 120\nlead = Saw(cutoff: 4200hz, res: 0.25)\nbrk = Sample(\"{chop_path}\").slice(4)\n#main 1bar {{\n    lead [C4(cutoff: 220hz, res: 0.80, bend: 12.0) C4 _ _]\n    brk [0(pitch: 7.0, sample_offset: 0.35, reverse: true) 1 _ _]\n}}\n"
    );
    core.apply_intent(StudioIntent::EditCodeText { new_text: script })
        .expect("seed script");
    let driver = RealtimeAudioDriver::new_headless(RealtimeAudioConfig::default());
    let cal_ctrl = Arc::new(crate::worker::CalibrationTestToneControl::new());
    sync_compiled_graph_to_driver(&core, None, &driver, true, &cal_ctrl);

    SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        let lead_id = *seq.name_to_id.get("lead").expect("lead");
        let brk_id = *seq.name_to_id.get("brk").expect("brk");
        let get_p = |s: &NativeScheduledSequence, nid: NodeId, name: &str| {
            *s.applied_params
                .get(&(nid, String::from(name)))
                .expect(name)
        };
        dispatch_events_in_window(&mut seq, 0.25, 1.05, &driver);
        assert!((get_p(&seq, lead_id, "cutoff") - 220.0).abs() < 1.0);
        assert!((get_p(&seq, brk_id, "pitch_offset") - 7.0).abs() < 1e-4);
        assert!((get_p(&seq, brk_id, "sample_start") - 0.35).abs() < 1e-4);
        assert!((get_p(&seq, brk_id, "reverse") - 1.0).abs() < 1e-4);

        dispatch_events_in_window(&mut seq, 1.05, 1.30, &driver);
        assert!((get_p(&seq, lead_id, "cutoff") - 4200.0).abs() < 1.0);
        assert!(get_p(&seq, brk_id, "pitch_offset").abs() < 1e-4);
        assert!(get_p(&seq, brk_id, "sample_start").abs() < 1e-4);
        assert!(get_p(&seq, brk_id, "reverse").abs() < 1e-4);
    });
}

#[test]
fn test_m40_2_native_driver_invert_phase_prefader_crossfade_zones_and_warp_markers() {
    let tmp = std::env::temp_dir().join(format!("tona_native_m40_2_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).expect("mkdir");
    let (wa, _) = encode_wav_bytes(
        &vec![0.4_f32; 48_000 * 2],
        2,
        48_000,
        WavEncodingFormat::Float32,
    );
    let (wb, _) = encode_wav_bytes(
        &vec![0.3_f32; 48_000 * 2],
        2,
        48_000,
        WavEncodingFormat::Float32,
    );
    let pa = tmp.join("n_xa.wav");
    let pb = tmp.join("n_xb.wav");
    std::fs::write(&pa, wa).expect("wa");
    std::fs::write(&pb, wb).expect("wb");

    let pa_vs = pa.to_string_lossy().replace('\\', "/");
    let pb_vs = pb.to_string_lossy().replace('\\', "/");
    let base = format!(
        "bpm: 120\nsend_1 = Amplifier(gain: 1.0)\nlead = Sine()\nvox = Audio(warp: #beats)\n#p 1bar {{\n    lead [A4:1bar]\n}}\nsong {{\n    lead 1 #p dur: 2bars\n    vox 1 \"{pa_vs}\" dur: 3beats warp_markers: \"0->0, 0.5->1.2, 2.0->2.0\"\n    vox 1.3 \"{pb_vs}\" dur: 3beats\n}}\nmix {{\n    lead: 0db\n    send_1: 0db\n}}\n"
    );
    let with_send = update_mix_row(
        &base,
        "lead",
        &TrackMixMutation {
            volume_db: Some(-60.0),
            sends: vec![(String::from("send_1"), 0.0)],
            ..TrackMixMutation::default()
        },
    )
    .expect("mix");
    let with_inv = set_track_phase_invert_in_source(&with_send, "lead", true).expect("inv");
    let with_w = set_track_stereo_width_in_source(&with_inv, "lead", 1.35).expect("width");
    let full = set_track_send_pre_fader_in_source(&with_w, "lead", "send_1", true).expect("pre");

    let mut core = StudioCore::new();
    core.open_project_baseline(full).expect("open baseline");
    let driver = RealtimeAudioDriver::new_headless(RealtimeAudioConfig::default());
    let cal_ctrl = Arc::new(crate::worker::CalibrationTestToneControl::new());
    sync_compiled_graph_to_driver(&core, None, &driver, true, &cal_ctrl);

    SCHEDULED_SEQUENCE.with(|cell| {
        let mut seq = cell.borrow_mut();
        let ext_id = *seq
            .name_to_id
            .get("lead_mix_ext")
            .expect("native driver must spawn lead_mix_ext for invert_phase + width");
        let inv_applied = seq
            .applied_params
            .get(&(ext_id, String::from("invert_phase")))
            .copied();
        let w_applied = seq
            .applied_params
            .get(&(ext_id, String::from("stereo_width")))
            .copied();
        assert_eq!(inv_applied, Some(1.0));
        assert!((w_applied.expect("width") - 1.35).abs() < 1.0e-4);

        // Verify pre_fader send taps `lead_mix_ext` ahead of `lead_strip`!
        let graph = seq.last_compiled_graph.as_ref().expect("compiled graph");
        let send_conn = graph
            .connections
            .iter()
            .find(|c| c.target_id == "lead_send_send_1" && !c.is_modulation)
            .expect("pre-fader send connection");
        assert_eq!(send_conn.source_id, "lead_mix_ext");

        // Verify distinct per-clip crossfade zones uploaded for `vox` & second voice dispatches cleanly!
        let vox_id = *seq.name_to_id.get("vox").expect("vox sampler");
        let vox_zone_count = seq
            .clip_zone_slots
            .iter()
            .filter_map(|((nid, _), &(slot, _, _))| (*nid == vox_id).then_some(slot).flatten())
            .count();
        assert_eq!(
            vox_zone_count, 2,
            "overlapping clips must own isolated zones"
        );
        dispatch_events_in_window(&mut seq, 0.25, 2.5, &driver);
    });
    std::fs::remove_dir_all(&tmp).expect("cleanup native test tmp dir");
}
