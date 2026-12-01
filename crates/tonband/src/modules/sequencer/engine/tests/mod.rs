mod groove_and_locks;

use super::*;
use crate::{
    data_model::{NoteEvent, SequencerData},
    events::MidiEvent,
};

#[test]
fn test_parameter_slide_interpolation() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();

    // Ensure we have at least one track and pattern
    data.resize_tracks(1);

    // Setup a note with a parameter lock and a slide
    let mut note = NoteEvent {
        step: 0.0,
        note: 60,
        ..NoteEvent::default()
    };
    note.parameter_locks.push(("cutoff".into(), 0.5));
    note.parameter_locks.push(("slide".into(), 1.0));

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

    // Trigger the step
    engine.trigger_step_notes_for_track(&mut ctx);

    // Verify slide is active
    assert_eq!(engine.active_slides.len(), 1);
    let slide = &engine.active_slides[0];
    assert_eq!(slide.controller, 74); // cutoff maps to 74
    assert_eq!(slide.target_value, 0.5);

    // Update active notes (simulating time passing)
    // Let's advance by 500 samples (half step)
    engine.update_active_notes(500, &mut per_track_events);

    // Verify interpolated CC event (start 0.0, target 0.5, progress 0.5 -> expected 0.25).

    let events = &per_track_events[0];
    let cc_events: Vec<_> = events
        .iter()
        .filter_map(|e| {
            if let MidiEvent::ControlChange {
                controller, value, ..
            } = e.event
                && controller == 74
            {
                return Some(value);
            }
            None
        })
        .collect();

    assert!(!cc_events.is_empty(), "Should produce CC events");
    // The last event should be the most recent one
    let last_val = cc_events.last().unwrap();
    assert!(
        (last_val - 0.25).abs() < 0.01,
        "Value should be interpolated to ~0.25, got {last_val}"
    );
}

#[test]
fn test_evaluate_condition_always() {
    assert!(SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::Always,
        0,
        false,
        false,
        false,
        0.5,
    ));
}

#[test]
fn test_evaluate_condition_cycle() {
    // Cycle(1,2): fires on cycle 0 (1st of 2)
    assert!(SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::Cycle(1, 2),
        0,
        false,
        false,
        false,
        0.5,
    ));

    // Cycle(1,2): does NOT fire on cycle 1 (2nd of 2)
    assert!(!SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::Cycle(1, 2),
        1,
        false,
        false,
        false,
        0.5,
    ));

    // Cycle(2,4): fires on cycle 1 (2nd of 4)
    assert!(SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::Cycle(2, 4),
        1,
        false,
        false,
        false,
        0.5,
    ));
}

#[test]
fn test_evaluate_condition_first_not_first() {
    // cycle_count == 0 → First is true
    assert!(SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::First,
        0,
        false,
        false,
        false,
        0.5,
    ));
    assert!(!SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::NotFirst,
        0,
        false,
        false,
        false,
        0.5,
    ));

    // cycle_count > 0 → First is false
    assert!(!SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::First,
        3,
        false,
        false,
        false,
        0.5,
    ));
    assert!(SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::NotFirst,
        3,
        false,
        false,
        false,
        0.5,
    ));
}

#[test]
fn test_evaluate_condition_fill() {
    // fill_mode = true
    assert!(SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::Fill,
        0,
        false,
        false,
        true,
        0.5,
    ));
    assert!(!SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::NotFill,
        0,
        false,
        false,
        true,
        0.5,
    ));

    // fill_mode = false
    assert!(!SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::Fill,
        0,
        false,
        false,
        false,
        0.5,
    ));
    assert!(SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::NotFill,
        0,
        false,
        false,
        false,
        0.5,
    ));
}

#[test]
fn test_evaluate_condition_random() {
    // random_coin < 0.5 → true
    assert!(SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::Random,
        0,
        false,
        false,
        false,
        0.3,
    ));

    // random_coin >= 0.5 → false
    assert!(!SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::Random,
        0,
        false,
        false,
        false,
        0.7,
    ));
}

#[test]
fn test_evaluate_condition_pre() {
    // last_fired = true → Pre is true
    assert!(SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::Pre,
        0,
        true,
        false,
        false,
        0.5,
    ));
    assert!(!SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::NotPre,
        0,
        true,
        false,
        false,
        0.5,
    ));

    // last_fired = false → Pre is false
    assert!(!SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::Pre,
        0,
        false,
        false,
        false,
        0.5,
    ));
    assert!(SequencerEngine::evaluate_condition(
        crate::data_model::TrigCondition::NotPre,
        0,
        false,
        false,
        false,
        0.5,
    ));
}

#[test]
fn test_trig_condition_display() {
    use crate::data_model::TrigCondition;
    assert_eq!(format!("{}", TrigCondition::Always), "ALWAYS");
    assert_eq!(format!("{}", TrigCondition::Cycle(1, 4)), "1:4");
    assert_eq!(format!("{}", TrigCondition::Cycle(3, 4)), "3:4");
    assert_eq!(format!("{}", TrigCondition::First), "1ST");
    assert_eq!(format!("{}", TrigCondition::NotFirst), "!1ST");
    assert_eq!(format!("{}", TrigCondition::Fill), "FILL");
    assert_eq!(format!("{}", TrigCondition::NotFill), "!FILL");
    assert_eq!(format!("{}", TrigCondition::Pre), "PRE");
    assert_eq!(format!("{}", TrigCondition::NotPre), "!PRE");
    assert_eq!(format!("{}", TrigCondition::Random), "RND");
    assert_eq!(format!("{}", TrigCondition::Neighbour), "NEI");
    assert_eq!(format!("{}", TrigCondition::NotNeighbour), "!NEI");
}

#[test]
fn test_trigger_step_produces_note_on() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);

    // Add a note at step 0
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.8,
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

    // Should produce a NoteOn event
    let events = &per_track_events[0];
    let note_ons: Vec<_> = events
        .iter()
        .filter(|e| matches!(e.event, MidiEvent::NoteOn { .. }))
        .collect();
    assert_eq!(note_ons.len(), 1, "Should produce exactly 1 NoteOn event");
    if let MidiEvent::NoteOn { note, velocity, .. } = note_ons[0].event {
        assert_eq!(note, 60);
        assert!((velocity - 0.8).abs() < 0.01);
    }

    // Should have an active note pending
    assert_eq!(engine.active_notes.len(), 1, "Should have 1 active note");
}

#[test]
fn test_update_active_notes_produces_note_off() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);

    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.8,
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

    // Advance by more than the duration (1000 samples)
    per_track_events[0].clear();
    engine.update_active_notes(1100, &mut per_track_events);

    // Should produce a NoteOff
    let note_off_count = per_track_events[0]
        .iter()
        .filter(|e| matches!(e.event, MidiEvent::NoteOff { .. }))
        .count();
    assert_eq!(
        note_off_count, 1,
        "Should produce exactly 1 NoteOff after duration expires"
    );

    // Active notes should be cleared
    assert_eq!(
        engine.active_notes.len(),
        0,
        "Active notes should be empty after NoteOff"
    );
}

#[test]
fn test_slide_interpolation_produces_correct_cc_values() {
    let mut engine = SequencerEngine::new();

    // Manually insert a slide: CC 74 from 0.0 to 1.0 over 1000 samples
    engine.active_slides.push(ActiveSlide {
        channel: 1,
        controller: 74,
        start_value: 0.0,
        target_value: 1.0,
        remaining_samples: 1000.0,
        total_samples: 1000.0,
        port_index: 0,
    });

    let mut per_track_events = vec![vec![]];

    // Advance by 500 samples (50%)
    engine.update_active_notes(500, &mut per_track_events);

    // Should have a CC event
    let cc_events: Vec<f32> = per_track_events[0]
        .iter()
        .filter_map(|e| {
            if let MidiEvent::ControlChange {
                controller, value, ..
            } = e.event
                && controller == 74
            {
                return Some(value);
            }
            None
        })
        .collect();

    assert!(
        !cc_events.is_empty(),
        "Should produce CC events during slide"
    );
    let last_val = cc_events.last().unwrap();
    // At 50% progress: 0.0 + 0.5 * (1.0 - 0.0) = 0.5
    assert!(
        (last_val - 0.5).abs() < 0.05,
        "At 50% progress, CC should be ~0.5, got {last_val}"
    );

    // Slide should still be active
    assert_eq!(
        engine.active_slides.len(),
        1,
        "Slide should still be active at 50%"
    );

    // Advance past end
    per_track_events[0].clear();
    engine.update_active_notes(600, &mut per_track_events);

    // Slide should be removed
    assert_eq!(
        engine.active_slides.len(),
        0,
        "Slide should be done after 1100 total samples"
    );
}

#[test]
fn test_trigger_step_with_transpose() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);

    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.8,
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
        transpose: 5, // Transpose up 5 semitones
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };

    engine.trigger_step_notes_for_track(&mut ctx);

    let note_ons: Vec<_> = per_track_events[0]
        .iter()
        .filter_map(|e| {
            if let MidiEvent::NoteOn { note, .. } = e.event {
                Some(note)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(note_ons.len(), 1);
    assert_eq!(note_ons[0], 65, "Note 60 transposed by +5 should be 65");
}

#[test]
fn test_trigger_step_velocity_multiplier() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);

    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 1.0,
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
        velocity_multiplier: 0.5,
        active_harmony: None,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };

    engine.trigger_step_notes_for_track(&mut ctx);

    let velocities: Vec<f32> = per_track_events[0]
        .iter()
        .filter_map(|e| {
            if let MidiEvent::NoteOn { velocity, .. } = e.event {
                Some(velocity)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(velocities.len(), 1);
    assert!(
        (velocities[0] - 0.5).abs() < 0.01,
        "Velocity 1.0 * multiplier 0.5 should be 0.5, got {}",
        velocities[0]
    );
}

#[test]
fn test_muted_track_produces_no_events() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);

    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.8,
        duration: 1.0,
        ..NoteEvent::default()
    });

    // Mute track 0
    data.tracks[0].muted = true;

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

    assert!(
        per_track_events[0].is_empty(),
        "Muted track should produce no events"
    );
}

#[test]
fn test_soloed_track_audibility() {
    let mut data = SequencerData::default();
    data.resize_tracks(2);

    // Solo track 1 only
    data.tracks[0].soloed = false;
    data.tracks[1].soloed = true;

    // Track 0 should be inaudible (another track is soloed)
    assert!(!SequencerEngine::is_track_audible(&data, 0));
    // Track 1 (soloed) should be audible
    assert!(SequencerEngine::is_track_audible(&data, 1));
}

#[test]
fn test_fill_mode_falls_back_to_main_pattern_when_fill_pattern_empty() {
    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.9,
        duration: 1.0,
        condition: crate::data_model::TrigCondition::Fill,
        ..NoteEvent::default()
    });
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 64,
        velocity: 0.9,
        duration: 1.0,
        condition: crate::data_model::TrigCondition::NotFill,
        ..NoteEvent::default()
    });
    data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 67,
        velocity: 0.9,
        duration: 1.0,
        condition: crate::data_model::TrigCondition::Always,
        ..NoteEvent::default()
    });

    let emitted_notes = |engine: &mut SequencerEngine, seq: &SequencerData| -> Vec<u8> {
        let mut events = vec![vec![]];
        let mut cv = vec![vec![]];
        let mut ctx = TriggerContext {
            data: seq,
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
            per_track_events: &mut events,
            per_track_cv_events: &mut cv,
        };
        engine.trigger_step_notes_for_track(&mut ctx);
        events[0]
            .iter()
            .filter_map(|t| match t.event {
                crate::events::MidiEvent::NoteOn { note, .. } => Some(note),
                _ => None,
            })
            .collect()
    };

    // With fill_mode = false: NotFill (64) & Always (67) fire; Fill (60) is muted.
    data.fill_mode = false;
    assert_eq!(emitted_notes(&mut engine, &data), vec![64, 67]);

    // With fill_mode = true and empty fill_patterns[0]: fallback to main pattern so
    // Fill (60) & Always (67) fire and NotFill (64) is muted.
    data.fill_mode = true;
    assert_eq!(emitted_notes(&mut engine, &data), vec![60, 67]);

    // With fill_mode = true and non-empty fill_patterns[0]: play the dedicated fill pattern.
    data.tracks[0].fill_patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 72,
        velocity: 0.9,
        duration: 1.0,
        condition: crate::data_model::TrigCondition::Always,
        ..NoteEvent::default()
    });
    assert_eq!(emitted_notes(&mut engine, &data), vec![72]);
}
