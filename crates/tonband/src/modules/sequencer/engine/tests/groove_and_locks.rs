use super::*;

#[test]
fn test_ratchet_velocity_ramp_rising() {
    use crate::data_model::sequencer::pattern::VelocityRamp;
    let mut rng = fast_rands::StdRand::new();

    // 4 ratchets, rising velocity
    let v0 = SequencerEngine::calculate_ratchet_velocity(&mut rng, 1.0, 4, 0, VelocityRamp::Rising);
    let v1 = SequencerEngine::calculate_ratchet_velocity(&mut rng, 1.0, 4, 1, VelocityRamp::Rising);
    let v2 = SequencerEngine::calculate_ratchet_velocity(&mut rng, 1.0, 4, 2, VelocityRamp::Rising);
    let v3 = SequencerEngine::calculate_ratchet_velocity(&mut rng, 1.0, 4, 3, VelocityRamp::Rising);

    assert!(v0 < v1, "Rising: v0 should be < v1");
    assert!(v1 < v2, "Rising: v1 should be < v2");
    assert!(v2 < v3, "Rising: v2 should be < v3");
    assert!(
        (v3 - 1.0).abs() < 0.01,
        "Rising: last ratchet should be full velocity"
    );
}

#[test]
fn test_ratchet_velocity_ramp_falling() {
    use crate::data_model::sequencer::pattern::VelocityRamp;
    let mut rng = fast_rands::StdRand::new();

    let v0 =
        SequencerEngine::calculate_ratchet_velocity(&mut rng, 1.0, 4, 0, VelocityRamp::Falling);
    let v1 =
        SequencerEngine::calculate_ratchet_velocity(&mut rng, 1.0, 4, 1, VelocityRamp::Falling);
    let v2 =
        SequencerEngine::calculate_ratchet_velocity(&mut rng, 1.0, 4, 2, VelocityRamp::Falling);
    let v3 =
        SequencerEngine::calculate_ratchet_velocity(&mut rng, 1.0, 4, 3, VelocityRamp::Falling);

    assert!(v0 > v1, "Falling: v0 should be > v1");
    assert!(v1 > v2, "Falling: v1 should be > v2");
    assert!(v2 > v3, "Falling: v2 should be > v3");
    assert!(
        (v0 - 1.0).abs() < 0.01,
        "Falling: first ratchet should be full velocity"
    );
}

#[test]
fn test_ratchet_velocity_flat() {
    use crate::data_model::sequencer::pattern::VelocityRamp;
    let mut rng = fast_rands::StdRand::new();

    for r_idx in 0..4 {
        let v = SequencerEngine::calculate_ratchet_velocity(
            &mut rng,
            0.7,
            4,
            r_idx,
            VelocityRamp::Flat,
        );
        assert!(
            (v - 0.7).abs() < 0.01,
            "Flat ramp should maintain constant velocity, got {v} for ratchet {r_idx}"
        );
    }
}

#[test]
fn test_flush_active_notes_emits_all_note_offs() {
    let mut engine = SequencerEngine::new();

    // Add multiple active notes
    for note in [60, 64, 67] {
        engine.active_notes.push(PendingNote {
            channel: 0,
            note,
            remaining_samples: 500.0,
            total_samples: 1000.0,
            port_index: 0,
            target_bend: 0.0,
            target_pressure: 0.0,
            target_timbre: 0.0,
        });
    }

    let mut per_track_events = vec![vec![]];
    engine.flush_active_notes(&mut per_track_events);

    let note_offs: Vec<u8> = per_track_events[0]
        .iter()
        .filter_map(|e| {
            if let MidiEvent::NoteOff { note, .. } = e.event {
                Some(note)
            } else {
                None
            }
        })
        .collect();

    assert_eq!(note_offs.len(), 3, "Should flush all 3 active notes");
    assert!(note_offs.contains(&60));
    assert!(note_offs.contains(&64));
    assert!(note_offs.contains(&67));
    assert!(
        engine.active_notes.is_empty(),
        "Active notes should be empty after flush"
    );
}

#[test]
fn test_trigger_empty_step_produces_no_events() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);
    // No notes added to step 5

    let mut per_track_events = vec![vec![]];
    let mut per_track_cv_events = vec![vec![]];

    let mut ctx = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 5,
        frame_idx: 0,
        samples_per_step: 1000.0,
        swing: 0.0,
        humanize: 0.0,
        transpose: 0,
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };

    engine.trigger_step_notes_for_track(&mut ctx);

    assert!(
        per_track_events[0].is_empty(),
        "Empty step should produce no events"
    );
}

#[test]
fn test_multiple_notes_on_same_step() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);

    // Add two notes at the same step
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.8,
        duration: 1.0,
        ..NoteEvent::default()
    });
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 64,
        velocity: 0.6,
        duration: 1.0,
        ..NoteEvent::default()
    });

    let mut per_track_events = vec![vec![]];
    let mut per_track_cv_events = vec![vec![]];

    let mut ctx = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 0,
        frame_idx: 0,
        samples_per_step: 1000.0,
        swing: 0.0,
        humanize: 0.0,
        transpose: 0,
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };

    engine.trigger_step_notes_for_track(&mut ctx);

    let note_on_count = per_track_events[0]
        .iter()
        .filter(|e| matches!(e.event, MidiEvent::NoteOn { .. }))
        .count();
    assert_eq!(
        note_on_count, 2,
        "Should produce NoteOn for both notes on the same step"
    );
    assert_eq!(engine.active_notes.len(), 2, "Should have 2 active notes");
}

#[test]
fn test_mpc_swing_curve_timing_and_accenting() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);
    data.groove_amount = 0.5;

    // Even step (step 0): downbeat accent
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.8,
        duration: 1.0,
        trigger: true,
        ..NoteEvent::default()
    });
    // Odd step (step 1): syncopated groove dynamic
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 1.0,
        note: 62,
        velocity: 0.8,
        duration: 1.0,
        trigger: true,
        ..NoteEvent::default()
    });

    let mut per_track_events = vec![vec![]];
    let mut per_track_cv_events = vec![vec![]];

    let mut ctx_even = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 0,
        frame_idx: 0,
        samples_per_step: 1000.0,
        swing: 0.5,
        humanize: 0.0,
        transpose: 0,
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };

    engine.trigger_step_notes_for_track(&mut ctx_even);
    let Some(MidiEvent::NoteOn {
        velocity: v_even, ..
    }) = per_track_events[0].last().map(|e| e.event)
    else {
        panic!("Expected NoteOn");
    };

    let mut per_track_events2 = vec![vec![]];
    let mut per_track_cv_events2 = vec![vec![]];
    let mut ctx_odd = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 1,
        frame_idx: 0,
        samples_per_step: 1000.0,
        swing: 0.5,
        humanize: 0.0,
        transpose: 0,
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events2,
        per_track_cv_events: &mut per_track_cv_events2,
    };

    engine.trigger_step_notes_for_track(&mut ctx_odd);
    let Some(MidiEvent::NoteOn {
        velocity: v_odd, ..
    }) = per_track_events2[0].last().map(|e| e.event)
    else {
        panic!("Expected NoteOn");
    };

    assert!(v_even > 0.8, "Even step should receive MPC downbeat accent");
    assert!(
        v_odd < 0.8,
        "Odd step should receive MPC syncopated dynamic"
    );
}

#[test]
fn test_organic_velocity_and_timing_humanize() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);

    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.7,
        duration: 1.0,
        trigger: true,
        ..NoteEvent::default()
    });

    let mut velocities = Vec::new();
    for _ in 0..10 {
        let mut per_track_events = vec![vec![]];
        let mut per_track_cv_events = vec![vec![]];
        let mut ctx = TriggerContext {
            data: &data,
            track_idx: 0,
            pattern_index: 0,
            step: 0,
            frame_idx: 100,
            samples_per_step: 1000.0,
            swing: 0.0,
            humanize: 0.5,
            transpose: 0,
            velocity_multiplier: 1.0,
            active_harmony: None,
            per_track_events: &mut per_track_events,
            per_track_cv_events: &mut per_track_cv_events,
        };

        engine.trigger_step_notes_for_track(&mut ctx);
        if let Some(MidiEvent::NoteOn { velocity, .. }) =
            per_track_events[0].last().map(|e| e.event)
        {
            velocities.push(velocity);
        }
    }

    let any_diff = velocities.windows(2).any(|w| (w[0] - w[1]).abs() > 1e-4);
    assert!(
        any_diff,
        "Organic velocity humanization should produce variations across triggers"
    );
}

#[test]
fn test_resolve_micro_timing_384_ppqn_resolution() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);

    // Add note with 0.25 nudge (should snap to 24 micro-timing ticks = 240 samples for 960 samples/step)
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.8,
        duration: 1.0,
        nudge: 0.25,
        trigger: true,
        ..NoteEvent::default()
    });

    let mut per_track_events = vec![vec![]];
    let mut per_track_cv_events = vec![vec![]];
    let mut ctx = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 0,
        frame_idx: 0,
        samples_per_step: 960.0,
        swing: 0.0,
        humanize: 0.0,
        transpose: 0,
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };

    engine.trigger_step_notes_for_track(&mut ctx);
    let timing = per_track_events[0].last().map_or(0, |e| e.timing);
    assert_eq!(
        timing, 240,
        "Micro-timing offset should resolve to exact 384 PPQN tick grid"
    );
}

#[test]
fn test_trigless_parameter_lock_automation() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);

    let mut note = NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.8,
        duration: 1.0,
        trigger: false, // Trigless lock step
        ..NoteEvent::default()
    };
    note.parameter_locks.push(("cutoff".into(), 0.75));
    data.tracks[0].patterns[0].add_note(note);

    let mut per_track_events = vec![vec![]];
    let mut per_track_cv_events = vec![vec![]];
    let mut ctx = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 0,
        frame_idx: 0,
        samples_per_step: 1000.0,
        swing: 0.0,
        humanize: 0.0,
        transpose: 0,
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };

    engine.trigger_step_notes_for_track(&mut ctx);

    // Should emit CC 74 (cutoff) without emitting NoteOn
    let has_cc = per_track_events[0]
        .iter()
        .any(|e| matches!(e.event, MidiEvent::ControlChange { controller: 74, .. }));
    let has_note_on = per_track_events[0]
        .iter()
        .any(|e| matches!(e.event, MidiEvent::NoteOn { .. }));
    assert!(has_cc, "Trigless step should emit parameter lock CC");
    assert!(!has_note_on, "Trigless step should NOT emit NoteOn");
}

#[test]
fn test_parameter_slide_deduplication() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);

    let mut note1 = NoteEvent {
        step: 0.0,
        note: 60,
        trigger: false,
        ..NoteEvent::default()
    };
    note1.parameter_locks.push(("cutoff".into(), 0.5));
    note1.parameter_locks.push(("slide".into(), 1.0));

    let mut note2 = NoteEvent {
        step: 1.0,
        note: 60,
        trigger: false,
        ..NoteEvent::default()
    };
    note2.parameter_locks.push(("cutoff".into(), 1.0));
    note2.parameter_locks.push(("slide".into(), 1.0));

    data.tracks[0].patterns[0].add_note(note1);
    data.tracks[0].patterns[0].add_note(note2);

    let mut per_track_events = vec![vec![]];
    let mut per_track_cv_events = vec![vec![]];
    let mut ctx1 = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 0,
        frame_idx: 0,
        samples_per_step: 1000.0,
        swing: 0.0,
        humanize: 0.0,
        transpose: 0,
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };

    engine.trigger_step_notes_for_track(&mut ctx1);
    assert_eq!(engine.active_slides.len(), 1);

    let mut per_track_events2 = vec![vec![]];
    let mut per_track_cv_events2 = vec![vec![]];
    let mut ctx2 = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 1,
        frame_idx: 0,
        samples_per_step: 1000.0,
        swing: 0.0,
        humanize: 0.0,
        transpose: 0,
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events2,
        per_track_cv_events: &mut per_track_cv_events2,
    };

    engine.trigger_step_notes_for_track(&mut ctx2);
    assert_eq!(
        engine.active_slides.len(),
        1,
        "Should deduplicate overlapping slide on same controller"
    );
}

#[test]
fn test_b7_b9_b10_b11_swing_sample_start_slide_and_retrigger_rate() {
    assert_eq!(
        SequencerEngine::map_param_name_to_cc("sample_start"),
        SequencerEngine::CC_SAMPLE_START_OFFSET
    );
    assert_eq!(
        SequencerEngine::map_param_name_to_cc("slide"),
        SequencerEngine::CC_PORTAMENTO_TIME
    );

    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);
    data.groove_amount = 0.6;

    // Step 1 with slide + sample_start + ratchet=4 at 1/16 rate (retrigger_rate = 1.0 step)
    let mut note = NoteEvent {
        step: 1.0,
        note: 60,
        velocity: 0.8,
        duration: 1.0,
        ratchet: 4,
        retrigger_rate: 1.0,
        trigger: true,
        ..NoteEvent::default()
    };
    note.parameter_locks.push(("sample_start".into(), 0.4));
    note.parameter_locks.push(("slide".into(), 0.7));
    data.tracks[0].patterns[0].add_note(note);

    let mut per_track_events = vec![vec![]];
    let mut per_track_cv_events = vec![vec![]];
    let mut ctx = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 1,
        frame_idx: 0,
        samples_per_step: 1000.0,
        swing: 0.0, // pattern swing unset -> uses global groove_amount (0.6)
        humanize: 0.0,
        transpose: 0,
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };

    engine.trigger_step_notes_for_track(&mut ctx);

    let note_ons: Vec<_> = per_track_events[0]
        .iter()
        .filter(|e| matches!(e.event, MidiEvent::NoteOn { .. }))
        .collect();
    assert_eq!(
        note_ons.len(),
        1,
        "Rate 1/16 (1.0 step) with duration 1.0 must clamp to 1 retrigger within the step"
    );
    assert!(
        note_ons[0].timing > 0,
        "Global groove_amount=0.6 with pattern swing=0.0 must delay odd 16th steps"
    );
    assert!(per_track_events[0].iter().any(|e| matches!(
        e.event,
        MidiEvent::ControlChange {
            controller: SequencerEngine::CC_SAMPLE_START_OFFSET,
            value,
            ..
        } if (value - 0.4).abs() < 1e-4
    )));
    assert!(per_track_events[0].iter().any(|e| matches!(
        e.event,
        MidiEvent::ControlChange {
            controller: SequencerEngine::CC_PORTAMENTO_TIME,
            value,
            ..
        } if (value - 0.7).abs() < 1e-4
    )));
}

#[test]
fn test_e1a_swung_odd_step_defers_cv_plock_restore_mpe_and_active_slide_until_note_on() {
    use crate::{
        graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, Transport},
        modules::sequencer::SequencerNode,
    };

    const SR_HZ: f64 = 44_100.0;
    const BPM: f32 = 120.0;
    const BLOCK_FRAMES: usize = 64;
    const UNSWUNG_STEP1_SAMPLE: i64 = 5_513;
    const RENDER_END_SAMPLE: i64 = 12_800;
    const STEP0_CV1: f32 = 0.20;
    const STEP0_CV2: f32 = 0.30;
    const STEP1_CV1: f32 = 0.85;
    const STEP1_CV2: f32 = 0.75;
    const LOCKED_CUTOFF: f32 = 0.25;

    // Case 1: Step 0 locks cutoff=0.25 + CV=(0.20, 0.30); swung odd Step 1 is unlocked + CV=(0.85, 0.75) + MPE ramps.
    let mut seq = SequencerNode::default();
    seq.track_count = 1;
    seq.groove_amount = 0.65;
    seq.sequence_data.groove_amount = 0.65;
    seq.sequence_data.resize_tracks(1);
    seq.sequence_data.tracks[0].patterns[0].length = 16;

    let mut step0_note = NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.9,
        duration: 0.5,
        cv1: STEP0_CV1,
        cv2: STEP0_CV2,
        trigger: true,
        ..NoteEvent::default()
    };
    step0_note
        .parameter_locks
        .push(("cutoff".into(), LOCKED_CUTOFF));
    seq.sequence_data.tracks[0].patterns[0].add_note(step0_note);

    seq.sequence_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 1.0,
        note: 64,
        velocity: 0.9,
        duration: 1.0,
        cv1: STEP1_CV1,
        cv2: STEP1_CV2,
        pitch_bend: 0.6,
        pressure: 0.7,
        timbre: 0.5,
        trigger: true,
        ..NoteEvent::default()
    });

    let mut pool = AudioBufferPool::new();
    let mut pos_samples: i64 = 0;
    let mut swung_note_on_abs: Option<i64> = None;
    let mut step1_channel: Option<u8> = None;
    let mut restore_cc74_abs: Option<i64> = None;
    let mut first_cv1_jump_abs: Option<i64> = None;
    let mut first_step1_mpe_abs: Option<i64> = None;

    while pos_samples < RENDER_END_SAMPLE {
        let transport = Transport {
            playing: true,
            bpm: BPM,
            position_samples: pos_samples,
            position: (pos_samples as f64) / (SR_HZ * 60.0 / f64::from(BPM)),
            ..Transport::default()
        };
        let ctx = ProcessContext {
            transport: &transport,
            sample_rate: SR_HZ,
            ..ProcessContext::default()
        };
        let out = seq.process_buffer_impl(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);

        if let Some(DataValue::Midi(midi_buf)) = out.get(0) {
            for ev in midi_buf.as_vec() {
                let abs_t = pos_samples + i64::from(ev.timing);
                match ev.event {
                    MidiEvent::NoteOn {
                        note: 64,
                        velocity,
                        channel,
                    } if velocity > 0.0 => {
                        swung_note_on_abs = Some(abs_t);
                        step1_channel = Some(channel);
                    }
                    MidiEvent::ControlChange {
                        controller: 74,
                        value,
                        channel: 0,
                    } if (value - 1.0).abs() < 1e-5 && pos_samples >= UNSWUNG_STEP1_SAMPLE - 64 => {
                        restore_cc74_abs.get_or_insert(abs_t);
                    }
                    MidiEvent::PitchBend { channel, .. }
                    | MidiEvent::ChannelPressure { channel, .. }
                        if channel == 2 =>
                    {
                        first_step1_mpe_abs.get_or_insert(abs_t);
                    }
                    _ => {}
                }
            }
        }

        if let Some(DataValue::Automation(cv1_buf)) = out.get(1) {
            for (frame_offset, &v) in cv1_buf.as_raw().iter().enumerate() {
                if (v - STEP1_CV1).abs() < 1e-4 {
                    first_cv1_jump_abs.get_or_insert(pos_samples + frame_offset as i64);
                } else if pos_samples >= 64 && first_cv1_jump_abs.is_none() {
                    assert!(
                        (v - STEP0_CV1).abs() < 1e-4,
                        "CV1 must hold {STEP0_CV1} until swung NoteOn fires, got {v} at sample {}",
                        pos_samples + frame_offset as i64
                    );
                }
            }
        }

        out.return_to_pool(&mut pool);
        pos_samples += BLOCK_FRAMES as i64;
    }

    let note_on_abs = swung_note_on_abs.expect("swung step 1 NoteOn must fire");
    assert_eq!(step1_channel, Some(2));
    assert!(
        note_on_abs > UNSWUNG_STEP1_SAMPLE + 500,
        "swing=0.65 must delay odd step 1 well beyond unswung boundary {UNSWUNG_STEP1_SAMPLE}, got {note_on_abs}"
    );
    assert_eq!(
        first_cv1_jump_abs,
        Some(note_on_abs),
        "CV1 must transition to {STEP1_CV1} at exact swung NoteOn sample {note_on_abs}"
    );
    assert_eq!(
        restore_cc74_abs,
        Some(note_on_abs),
        "unlocked step 1 parameter-lock restore CC74=1.0 must fire at swung sample {note_on_abs}, not in the unswung block"
    );
    let mpe_abs = first_step1_mpe_abs.expect("step 1 MPE ramp must emit after swung NoteOn");
    assert!(
        mpe_abs >= note_on_abs,
        "step 1 MPE ramp must not emit before swung NoteOn sample {note_on_abs}, got {mpe_abs}"
    );

    // Case 2: Swung odd Step 1 with parameter slide must NOT emit slide CCs before swung NoteOn fires.
    let mut slide_seq = SequencerNode::default();
    slide_seq.track_count = 1;
    slide_seq.groove_amount = 0.65;
    slide_seq.sequence_data.groove_amount = 0.65;
    slide_seq.sequence_data.resize_tracks(1);
    slide_seq.sequence_data.tracks[0].patterns[0].length = 16;

    let mut s0 = NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.9,
        duration: 0.5,
        trigger: true,
        ..NoteEvent::default()
    };
    s0.parameter_locks.push(("cutoff".into(), 0.20));
    slide_seq.sequence_data.tracks[0].patterns[0].add_note(s0);

    let mut s1 = NoteEvent {
        step: 1.0,
        note: 64,
        velocity: 0.9,
        duration: 1.0,
        trigger: true,
        ..NoteEvent::default()
    };
    s1.parameter_locks.push(("cutoff".into(), 0.90));
    s1.parameter_locks.push(("slide".into(), 1.0));
    slide_seq.sequence_data.tracks[0].patterns[0].add_note(s1);

    let mut pos2: i64 = 0;
    let mut slide_note_on_abs: Option<i64> = None;
    let mut first_slide_cc_abs: Option<i64> = None;
    let mut saw_slide_reach_target = false;

    while pos2 < RENDER_END_SAMPLE + 4_000 {
        let transport = Transport {
            playing: true,
            bpm: BPM,
            position_samples: pos2,
            position: (pos2 as f64) / (SR_HZ * 60.0 / f64::from(BPM)),
            ..Transport::default()
        };
        let ctx = ProcessContext {
            transport: &transport,
            sample_rate: SR_HZ,
            ..ProcessContext::default()
        };
        let out =
            slide_seq.process_buffer_impl(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(DataValue::Midi(midi_buf)) = out.get(0) {
            for ev in midi_buf.as_vec() {
                let abs_t = pos2 + i64::from(ev.timing);
                match ev.event {
                    MidiEvent::NoteOn {
                        note: 64, velocity, ..
                    } if velocity > 0.0 => {
                        slide_note_on_abs = Some(abs_t);
                    }
                    MidiEvent::ControlChange {
                        controller: 74,
                        channel: 2,
                        value,
                    } => {
                        first_slide_cc_abs.get_or_insert(abs_t);
                        if (value - 0.90).abs() < 1e-4 {
                            saw_slide_reach_target = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        out.return_to_pool(&mut pool);
        pos2 += BLOCK_FRAMES as i64;
    }

    let s1_on = slide_note_on_abs.expect("swung slide NoteOn must fire");
    let s1_cc = first_slide_cc_abs.expect("ActiveSlide CC74 must emit on channel 2");
    assert!(
        s1_cc >= s1_on,
        "ActiveSlide CC74 must not fire before swung NoteOn ({s1_on}), got {s1_cc}"
    );
    assert!(
        saw_slide_reach_target,
        "ActiveSlide CC74 must complete ramp to target 0.90"
    );
}

#[test]
fn test_skipped_step_preserves_sustaining_plock_and_partial_skip_restores_cc() {
    use crate::data_model::TrigCondition;

    const CC_CUTOFF: u8 = 74;
    const STEP0_CUTOFF: f32 = 0.20;
    const SKIPPED_CUTOFF: f32 = 0.25;
    const RESTORED_CUTOFF: f32 = 1.0;
    const SLIDE_VAL: f32 = 0.50;
    const SPS: f64 = 1_000.0;
    const VEL: f32 = 0.9;
    const EPS: f32 = 1e-5;

    let run_step = |engine: &mut SequencerEngine,
                    data: &SequencerData,
                    step: usize,
                    events: &mut Vec<Vec<TimedMidiEvent>>,
                    cv: &mut Vec<Vec<crate::events::TimedCvEvent>>| {
        events[0].clear();
        let mut ctx = TriggerContext {
            data,
            track_idx: 0,
            pattern_index: 0,
            step,
            frame_idx: 0,
            samples_per_step: SPS,
            swing: 0.0,
            humanize: 0.0,
            transpose: 0,
            velocity_multiplier: 1.0,
            active_harmony: None,
            per_track_events: events,
            per_track_cv_events: cv,
        };
        engine.trigger_step_notes_for_track(&mut ctx);
    };

    // Case 1: Step 0 locks cutoff+slide across Steps 1 (Fill, !fill_mode) and 2 (prob=0.0); Step 3 restores.
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);
    let mut step0 = NoteEvent {
        step: 0.0,
        note: 60,
        velocity: VEL,
        duration: 3.0,
        trigger: true,
        ..NoteEvent::default()
    };
    step0.parameter_locks.push(("cutoff".into(), STEP0_CUTOFF));
    step0.parameter_locks.push(("slide".into(), SLIDE_VAL));
    data.tracks[0].patterns[0].add_note(step0);
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 1.0,
        note: 62,
        velocity: VEL,
        condition: TrigCondition::Fill,
        trigger: true,
        ..NoteEvent::default()
    });
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 2.0,
        note: 64,
        velocity: VEL,
        probability: 0.0,
        trigger: true,
        ..NoteEvent::default()
    });
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 3.0,
        note: 67,
        velocity: VEL,
        trigger: true,
        ..NoteEvent::default()
    });

    let (mut events, mut cv) = (vec![Vec::new()], vec![Vec::new()]);
    run_step(&mut engine, &data, 0, &mut events, &mut cv);
    for skipped_step in [1usize, 2] {
        run_step(&mut engine, &data, skipped_step, &mut events, &mut cv);
        assert!(
            events[0].is_empty(),
            "skipped step {skipped_step} must not emit restore CCs, got {:?}",
            events[0]
        );
    }
    run_step(&mut engine, &data, 3, &mut events, &mut cv);
    assert!(events[0].iter().any(|ev| matches!(
        ev.event,
        MidiEvent::ControlChange { controller: CC_CUTOFF, value, .. } if (value - RESTORED_CUTOFF).abs() < EPS
    )));
    assert!(events[0].iter().any(|ev| matches!(
        ev.event,
        MidiEvent::ControlChange { controller: SequencerEngine::CC_PORTAMENTO_SWITCH, value, .. } if value.abs() < EPS
    )));

    // Case 2: Step 1 has [Note A (cutoff+slide, Fill -> skipped), Note B (unlocked, Always -> fires)].
    let mut engine2 = SequencerEngine::new();
    let mut data2 = SequencerData::default();
    data2.resize_tracks(1);
    let mut s0 = NoteEvent {
        step: 0.0,
        note: 60,
        velocity: VEL,
        trigger: true,
        ..NoteEvent::default()
    };
    s0.parameter_locks.push(("cutoff".into(), STEP0_CUTOFF));
    s0.parameter_locks.push(("slide".into(), SLIDE_VAL));
    data2.tracks[0].patterns[0].add_note(s0);

    let mut skipped_a = NoteEvent {
        step: 1.0,
        note: 62,
        velocity: VEL,
        condition: TrigCondition::Fill,
        trigger: true,
        ..NoteEvent::default()
    };
    skipped_a
        .parameter_locks
        .push(("cutoff".into(), SKIPPED_CUTOFF));
    skipped_a.parameter_locks.push(("slide".into(), SLIDE_VAL));
    data2.tracks[0].patterns[0].add_note(skipped_a);
    data2.tracks[0].patterns[0].add_note(NoteEvent {
        step: 1.0,
        note: 64,
        velocity: VEL,
        condition: TrigCondition::Always,
        trigger: true,
        ..NoteEvent::default()
    });

    run_step(&mut engine2, &data2, 0, &mut events, &mut cv);
    run_step(&mut engine2, &data2, 1, &mut events, &mut cv);
    assert!(
        events[0].iter().any(|ev| matches!(
            ev.event,
            MidiEvent::ControlChange { controller: CC_CUTOFF, value, .. } if (value - RESTORED_CUTOFF).abs() < EPS
        )),
        "skipped Fill sibling must not suppress CC74 restore for firing sibling: {:?}",
        events[0]
    );
    assert!(events[0].iter().any(|ev| matches!(
        ev.event,
        MidiEvent::ControlChange { controller: SequencerEngine::CC_PORTAMENTO_SWITCH, value, .. } if value.abs() < EPS
    )));
}

#[test]
fn test_negative_nudge_orders_plock_restore_before_early_note_onset() {
    const CC_CUTOFF: u8 = 74;
    const LOCKED_CUTOFF: f32 = 0.20;
    const RESTORED_CUTOFF: f32 = 1.0;
    const SPS: f64 = 960.0;
    const STEP1_FRAME: usize = 500;
    const BLOCK_FRAMES: usize = 1_024;
    const EARLY_NUDGE: f32 = -0.25;
    const EXPECTED_EARLY_TIMING: u32 = 260;
    const NOTE_E4: u8 = 64;
    const EPS: f32 = 1e-5;

    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);
    let mut step0 = NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.9,
        trigger: true,
        ..NoteEvent::default()
    };
    step0.parameter_locks.push(("cutoff".into(), LOCKED_CUTOFF));
    data.tracks[0].patterns[0].add_note(step0);
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 1.0,
        note: NOTE_E4,
        velocity: 0.9,
        nudge: EARLY_NUDGE,
        trigger: true,
        ..NoteEvent::default()
    });

    let (mut events, mut cv) = (vec![Vec::new()], vec![Vec::new()]);
    for (step, frame_idx) in [(0usize, 0usize), (1, STEP1_FRAME)] {
        events[0].clear();
        let mut ctx = TriggerContext {
            data: &data,
            track_idx: 0,
            pattern_index: 0,
            step,
            frame_idx,
            samples_per_step: SPS,
            swing: 0.0,
            humanize: 0.0,
            transpose: 0,
            velocity_multiplier: 1.0,
            active_harmony: None,
            per_track_events: &mut events,
            per_track_cv_events: &mut cv,
        };
        engine.trigger_step_notes_for_track(&mut ctx);
    }
    engine.update_active_notes(BLOCK_FRAMES, &mut events);

    let restore_pos = events[0]
        .iter()
        .position(|ev| {
            matches!(
                ev.event,
                MidiEvent::ControlChange { controller: CC_CUTOFF, value, .. } if (value - RESTORED_CUTOFF).abs() < EPS
            )
        })
        .expect("unlocked step 1 must emit CC74 restore");
    let note_on_pos = events[0]
        .iter()
        .position(|ev| matches!(ev.event, MidiEvent::NoteOn { note: NOTE_E4, .. }))
        .expect("early-nudged step 1 NoteOn must emit");

    assert_eq!(events[0][note_on_pos].timing, EXPECTED_EARLY_TIMING);
    assert!(events[0][restore_pos].timing <= events[0][note_on_pos].timing);
    assert!(
        restore_pos < note_on_pos,
        "restore CC must precede early-nudged NoteOn: {:?}",
        events[0]
    );
}

#[test]
fn test_nonzero_track_plock_restore_targets_mpe_master_without_clobbering_member_channel() {
    const TRACKS: usize = 4;
    const TRACK_IDX: usize = 2;
    const MPE_MASTER_CH: u8 = 0;
    const MEMBER_CH_2: u8 = 2;
    const CC_CUTOFF: u8 = 74;
    const LOCKED_CUTOFF: f32 = 0.25;
    const TRIGLESS_CUTOFF: f32 = 0.60;
    const RESTORED_CUTOFF: f32 = 1.0;
    const SPS: f64 = 1_000.0;
    const EPS: f32 = 1e-5;

    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(TRACKS);

    let mut chord_a = NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.9,
        trigger: true,
        ..NoteEvent::default()
    };
    chord_a
        .parameter_locks
        .push(("cutoff".into(), LOCKED_CUTOFF));
    chord_a.parameter_locks.push(("slide".into(), 0.40));
    data.tracks[TRACK_IDX].patterns[0].add_note(chord_a);
    data.tracks[TRACK_IDX].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 64,
        velocity: 0.9,
        duration: 4.0,
        timbre: 0.35,
        trigger: true,
        ..NoteEvent::default()
    });
    data.tracks[TRACK_IDX].patterns[0].add_note(NoteEvent {
        step: 1.0,
        note: 67,
        velocity: 0.9,
        trigger: true,
        ..NoteEvent::default()
    });
    let mut trigless = NoteEvent {
        step: 2.0,
        note: 60,
        velocity: 0.9,
        trigger: false,
        ..NoteEvent::default()
    };
    trigless
        .parameter_locks
        .push(("cutoff".into(), TRIGLESS_CUTOFF));
    data.tracks[TRACK_IDX].patterns[0].add_note(trigless);

    let (mut events, mut cv) = (vec![Vec::new(); TRACKS], vec![Vec::new(); TRACKS]);
    let run_track_step = |engine: &mut SequencerEngine,
                          step: usize,
                          events: &mut Vec<Vec<TimedMidiEvent>>,
                          cv: &mut Vec<Vec<crate::events::TimedCvEvent>>| {
        events[TRACK_IDX].clear();
        let mut ctx = TriggerContext {
            data: &data,
            track_idx: TRACK_IDX,
            pattern_index: 0,
            step,
            frame_idx: 0,
            samples_per_step: SPS,
            swing: 0.0,
            humanize: 0.0,
            transpose: 0,
            velocity_multiplier: 1.0,
            active_harmony: None,
            per_track_events: events,
            per_track_cv_events: cv,
        };
        engine.trigger_step_notes_for_track(&mut ctx);
    };

    run_track_step(&mut engine, 0, &mut events, &mut cv);
    run_track_step(&mut engine, 1, &mut events, &mut cv);
    assert!(
        !events[TRACK_IDX].iter().any(|ev| matches!(
            ev.event,
            MidiEvent::ControlChange {
                channel: MEMBER_CH_2,
                ..
            }
        )),
        "Track {TRACK_IDX} restore CCs must not clobber MPE member ch {MEMBER_CH_2}: {:?}",
        events[TRACK_IDX]
    );
    assert!(events[TRACK_IDX].iter().any(|ev| matches!(
        ev.event,
        MidiEvent::ControlChange { channel: MPE_MASTER_CH, controller: CC_CUTOFF, value }
            if (value - RESTORED_CUTOFF).abs() < EPS
    )));

    run_track_step(&mut engine, 2, &mut events, &mut cv);
    assert!(events[TRACK_IDX].iter().any(|ev| matches!(
        ev.event,
        MidiEvent::ControlChange { channel: MPE_MASTER_CH, controller: CC_CUTOFF, value }
            if (value - TRIGLESS_CUTOFF).abs() < EPS
    )));
}
