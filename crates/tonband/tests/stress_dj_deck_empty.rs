use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_empty_ring_buffer() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode {
        ring_buffer: vec![],
        ..DjDeckNode::default()
    };

    let in_buf = pool.get_audio_buffer(128, 2);
    let mut inputs = vec![DataValue::Audio(in_buf)]; // Track input

    // Add 14 controls
    for _ in 0..14 {
        inputs.push(DataValue::Control(0.0));
    }

    let batch = DataBatch::new(inputs);
    // This will panic on `% len()` if len is 0 during track_input writing
    let out = deck.process_buffer(batch, 128, &mut pool, &ctx);
    let outputs = out.into_inner();

    // Verify the DJ deck handled empty ring buffer gracefully
    assert!(
        !outputs.is_empty(),
        "DjDeck should produce output even with empty ring buffer"
    );

    // Verify output samples are finite (no NaN/Inf from division by zero)
    if let Some(DataValue::Audio(buf)) = outputs.first() {
        for &sample in buf.as_raw() {
            assert!(
                sample.is_finite(),
                "DjDeck produced non-finite sample with empty ring buffer"
            );
        }
    }
}
