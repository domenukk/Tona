use tonband::{
    data_model::{NoteEvent, SequencerData},
    events::MidiEvent,
    modules::sequencer::engine::{SequencerEngine, TriggerContext},
};

#[test]
fn test_mpe_glides() {
    let mut data = SequencerData::default();
    let mut engine = SequencerEngine::new();

    // Create a NoteEvent with MPE data
    let note = NoteEvent {
        step: 0.0,
        trigger: true,
        note: 60,
        note_index: 0,
        duration: 4.0, // 4 steps long
        velocity: 0.8,
        pitch_bend: 0.5,
        pressure: 0.8,
        timbre: 0.4,
        ..Default::default()
    };

    data.tracks[0].patterns[0].add_note(note);

    let mut per_track_events = vec![vec![]; 16];
    let mut per_track_cv_events = vec![vec![]; 16];

    let mut ctx = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 0,
        frame_idx: 0,
        samples_per_step: 100.0,
        swing: 0.0,
        humanize: 0.0,
        transpose: 0,
        active_harmony: None,
        velocity_multiplier: 1.0,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };

    // Trigger the note
    engine.trigger_step_notes_for_track(&mut ctx);

    // Check NoteOn
    let track_events = &per_track_events[0];
    assert_eq!(track_events.len(), 1);
    if let MidiEvent::NoteOn {
        note,
        velocity: _,
        channel,
    } = track_events[0].event
    {
        assert_eq!(note, 60);
        assert_eq!(channel, 1);
    } else {
        panic!("Expected NoteOn event");
    }

    per_track_events[0].clear();

    // Now update active notes (simulate 1 step = 100 samples)
    engine.update_active_notes(100, &mut per_track_events);

    // Should emit PitchBend, Pressure, and ControlChange
    let track_events = &per_track_events[0];
    assert_eq!(track_events.len(), 3);

    let mut has_bend = false;
    let mut has_pressure = false;
    let mut has_timbre = false;

    for event in track_events {
        match event.event {
            MidiEvent::PitchBend { channel, value } => {
                assert_eq!(channel, 1);
                assert!(value > 0.0 && value < 0.5); // Should be interpolated
                has_bend = true;
            }
            MidiEvent::ChannelPressure { channel, pressure } => {
                assert_eq!(channel, 1);
                assert!(pressure > 0.0 && pressure < 0.8);
                has_pressure = true;
            }
            MidiEvent::ControlChange {
                channel,
                controller,
                value,
            } => {
                assert_eq!(channel, 1);
                assert_eq!(controller, 74);
                assert!(value > 0.0 && value < 0.4);
                has_timbre = true;
            }
            _ => {}
        }
    }

    assert!(has_bend);
    assert!(has_pressure);
    assert!(has_timbre);
}
