use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_track_input_streaming() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode {
        current_speed_multiplier: 1.0,
        ..DjDeckNode::default()
    };

    let frames = 64;
    let mut in_buf = pool.get_audio_buffer(frames, 2);

    // Fill track_input with test data
    let in_raw = in_buf.as_raw_mut();
    for i in 0..frames {
        in_raw[i * 2] = (i as f32) * 0.1; // ch 0
        in_raw[i * 2 + 1] = (i as f32) * 0.2; // ch 1
    }

    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 1..15 {
        inputs.push(DataValue::Control(0.0));
    }
    inputs[1] = DataValue::Control(1.0); // speed
    inputs[2] = DataValue::Control(1.0); // play

    let batch = DataBatch::new(inputs);
    std::hint::black_box(deck.process_buffer(batch, frames, &mut pool, &ctx));

    // Assert the ring buffer was updated
    for i in 0..frames {
        assert_eq!(deck.ring_buffer[i * 2], (i as f32) * 0.1);
        assert_eq!(deck.ring_buffer[i * 2 + 1], (i as f32) * 0.2);
    }
}
