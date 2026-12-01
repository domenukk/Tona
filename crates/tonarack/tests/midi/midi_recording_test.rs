use audio_engine::{
    data_model::arranger::{ArrangerState, ClipData},
    events::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
};
use bevy::prelude::*;
use tonarack::{
    audio::music::{RecordingContext, Transport, flush_recording},
    core::state::TonaRackState,
};
use uuid::Uuid;

#[test]
fn test_flush_recording_creates_clip() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();

    // Setup resources
    let transport = Transport {
        is_recording: true,
        ..Default::default()
    };
    app.insert_resource(transport);

    app.insert_resource(RecordingContext::default());

    let state = TonaRackState::new_default();
    app.insert_resource(state);

    // Add system
    app.add_systems(Update, flush_recording);

    // Run once to initialize 'was_recording' Local in the system
    app.update();

    // 1. Simulate some recorded events
    let node_id = NodeId(Uuid::new_v4());
    {
        let mut rec_context = app.world_mut().resource_mut::<RecordingContext>();

        rec_context.pending_events.push((
            node_id,
            1.18,
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.8,
                },
            },
        ));

        // Event at 2.45 beats -> 2.45 * 4 = 9.8 -> round to 10 -> 10/4 = 2.5.
        rec_context.pending_events.push((
            node_id,
            2.45,
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 64,
                    velocity: 0.9,
                },
            },
        ));
    }

    // 2. Stop recording
    {
        let mut transport = app.world_mut().resource_mut::<Transport>();
        transport.is_recording = false;
    }

    // 3. Trigger flush_recording
    app.update();

    // 4. Verify ArrangerState
    let state = app.world().resource::<TonaRackState>();
    let arranger = state.get_global::<ArrangerState>().unwrap();

    assert_eq!(
        arranger.clips.len(),
        1,
        "Should have created exactly one clip"
    );

    let clip = &arranger.clips[0];
    // first_beat_raw = 1.18
    // last_beat_raw = 2.45
    assert_eq!(clip.start_beat, 1.18);
    assert!(
        (clip.length_beats - 1.27).abs() < 1e-5,
        "Expected length_beats to be approx 1.27, got {}",
        clip.length_beats
    );

    if let ClipData::Midi(midi_events) = &clip.data {
        assert_eq!(midi_events.len(), 2);

        // First event beat_offset should be 0.0 (1.18 - 1.18)
        assert_eq!(midi_events[0].beat_offset, 0.0);

        // Second event beat_offset should be 1.27 (2.45 - 1.18)
        assert!(
            (midi_events[1].beat_offset - 1.27).abs() < 1e-5,
            "Expected beat_offset to be approx 1.27, got {}",
            midi_events[1].beat_offset
        );
    } else {
        panic!("Clip data should be Midi");
    }

    // 5. Verify pending_events cleared
    let rec_context = app.world().resource::<RecordingContext>();
    assert!(
        rec_context.pending_events.is_empty(),
        "Pending events should be cleared after flush"
    );
}
