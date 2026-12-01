#![cfg(feature = "std")]

use std::time::Instant;

use tonband::{
    data_model::sequencer::{Pattern, SequencerData},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::sequencer::node::SequencerNode,
};

#[test]
fn test_sequencer_basic() {
    let mut data = SequencerData::default();
    let pat = Pattern {
        length: 16,
        ..Default::default()
    };
    data.tracks[0].patterns[0] = pat;

    let mut node = SequencerNode::new();
    node.sequence_data = data;

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let mut pos_buf = pool.get_audio_buffer(128, 1);
    pos_buf.as_raw_mut().fill(0.0);

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Audio(pos_buf)); // position

    let outputs = node.process_buffer(inputs, 128, &mut pool, &context);
    // At least 1 track, so it should output MIDI and maybe automation
    assert_ne!(outputs.len(), 0);
}

#[test]
fn bench_sequencer_process() {
    let mut node = SequencerNode::new();
    node.sequence_data = SequencerData::default();
    // Add patterns and tracks
    for track in node.sequence_data.tracks.iter_mut().take(16) {
        let pat = Pattern {
            length: 16,
            ..Default::default()
        };
        track.patterns[0] = pat;
    }

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let start = Instant::now();
    for i in 0..1000 {
        let mut in_batch = DataBatch::new(vec![]);
        let mut pos_buf = pool.get_audio_buffer(128, 1);
        pos_buf.as_raw_mut().fill(i as f32);
        in_batch.push(DataValue::Audio(pos_buf)); // global time
        // Add pattern selection cvs
        for _ in 0..16 {
            in_batch.push(DataValue::Control(0.0));
        }

        let out = node.process_buffer(in_batch, 128, &mut pool, &context);
        pool.return_data_batch(out);
    }
    let duration = start.elapsed();
    println!("Sequencer 1000x128 frames (16 tracks): {duration:?}");
}
