use std::sync::Arc;

use tonband::{
    graph::{GraphMessage, GraphNode},
    modules::sequencer::{SequencerCommand, SequencerNode},
};

#[test]
fn test_sequencer_dynamic_resize() {
    let mut node = SequencerNode {
        track_count: 16,
        default_steps: 32,
        ..SequencerNode::default()
    };

    // 16 tracks * 4 ports + 18 aliases = 82 outputs
    assert_eq!(node.track_count, 16);
    let def = node.definition();
    assert_eq!(def.outputs.len(), 82);
    assert_eq!(def.outputs[81].name, "midi_synth_8");

    // Reduce to 4 tracks
    node.handle_message(GraphMessage::Custom(Arc::new(
        SequencerCommand::SetTrackCount(4),
    )));

    assert_eq!(node.track_count, 4);
    let def = node.definition();
    assert_eq!(def.outputs.len(), 34); // 4 * 4 + 18
    assert_eq!(def.outputs[16].name, "midi_drums_0");

    // Increase to 8 tracks
    node.handle_message(GraphMessage::Custom(Arc::new(
        SequencerCommand::SetTrackCount(8),
    )));
    assert_eq!(node.track_count, 8);
    let def = node.definition();
    assert_eq!(def.outputs.len(), 50); // 8 * 4 + 18

    // Reduce to 0 tracks
    node.handle_message(GraphMessage::Custom(Arc::new(
        SequencerCommand::SetTrackCount(0),
    )));
    assert_eq!(node.track_count, 0);
    let def = node.definition();
    assert_eq!(def.outputs.len(), 18); // 0 * 4 + 18
}

#[test]
fn test_sequencer_variable_length() {
    let mut node = SequencerNode::new();
    // Default length is 32
    assert_eq!(node.default_steps, 32);

    // Set global length to 64
    node.handle_message(GraphMessage::Custom(Arc::new(
        SequencerCommand::SetGlobalLength(64),
    )));

    // Verify specific pattern length (since `steps` field in struct is just a default/fallback or legacy?)
    // The `process_buffer` logic uses `pattern.length`.
    assert_eq!(node.sequence_data.tracks[0].patterns[0].length, 64);

    // Set global length to 16
    node.handle_message(GraphMessage::Custom(Arc::new(
        SequencerCommand::SetGlobalLength(16),
    )));
    assert_eq!(node.sequence_data.tracks[0].patterns[0].length, 16);
}

#[test]
fn test_sequencer_process_after_resize() {
    let mut node = SequencerNode::new();
    let mut pool = tonband::graph::AudioBufferPool::new();
    let context = tonband::graph::ProcessContext::default();

    // Increase to 32 tracks
    node.handle_message(GraphMessage::Custom(Arc::new(
        SequencerCommand::SetTrackCount(32),
    )));

    assert_eq!(node.track_count, 32);

    // Call process_buffer
    let inputs = tonband::graph::DataBatch::new(Vec::new());
    node.process_buffer(inputs, 64, &mut pool, &context);

    // If it didn't panic, it's a success!
}
