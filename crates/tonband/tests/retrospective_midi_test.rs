#![cfg(feature = "std")]

use std::sync::Arc;

use tonband::{
    data_model::{SequencerData, SequencerState},
    events::{CapturedMidiEvent, MidiEvent},
    graph::{AudioBufferPool, DataBatch, GraphMessage, GraphNode, ProcessContext},
    modules::sequencer::{commands::SequencerCommand, node::SequencerNode},
};

#[test]
fn test_retrospective_midi_capture() {
    let retro_buffer = tonband::events::get_retro_midi_buffer();

    // Clear the buffer first just in case
    while retro_buffer.events.pop().is_some() {}

    // Push some mock MIDI events into the global ring buffer
    // NoteOn 60 at beat 1.0
    let note_on = MidiEvent::NoteOn {
        channel: 0,
        note: 60,
        velocity: 0.8,
    };
    retro_buffer
        .events
        .push(CapturedMidiEvent {
            raw: note_on.to_raw(),
            system_timestamp_micros: 0,
            known_transport_beat: 1.0,
            bpm_at_time: 120.0,
        })
        .unwrap();

    // NoteOff 60 at beat 2.0
    let note_off = MidiEvent::NoteOff {
        channel: 0,
        note: 60,
        velocity: 0.0,
    };
    retro_buffer
        .events
        .push(CapturedMidiEvent {
            raw: note_off.to_raw(),
            system_timestamp_micros: 0,
            known_transport_beat: 2.0,
            bpm_at_time: 120.0,
        })
        .unwrap();

    let mut sequencer = SequencerNode::new();
    let mut state = SequencerState::default();

    // Set up a track and arm it
    let mut seq_data = SequencerData::default();
    seq_data.tracks[0].armed = true; // Arm track 0
    // Ensure tracks and patterns exist
    while seq_data.tracks.is_empty() {
        seq_data
            .tracks
            .push(tonband::data_model::TrackData::default());
    }
    while seq_data.tracks[0].patterns.is_empty() {
        seq_data.tracks[0]
            .patterns
            .push(tonband::data_model::sequencer::pattern::Pattern::default());
    }

    state.sequencer_data = seq_data;
    sequencer.handle_message(GraphMessage::Custom(Arc::new(state)));

    // Send the Dump command
    sequencer.handle_message(GraphMessage::Custom(Arc::new(
        SequencerCommand::DumpRetrospectiveMidi,
    )));

    // Verify that the notes were added to the pattern
    let pattern = &sequencer.sequence_data.tracks[0].patterns[0];
    assert_eq!(pattern.notes.len(), 1);
    let note = &pattern.notes[0];
    assert_eq!(note.note, 60);
    assert_eq!(note.step, 4.0);
    assert_eq!(note.duration, 4.0);

    // Process a block
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let data_batch = DataBatch::new(Vec::new());
    sequencer.process_buffer(data_batch, 0, &mut pool, &context);
}
