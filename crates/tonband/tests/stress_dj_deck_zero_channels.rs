use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_zero_channels_input() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode::default();

    let in_buf = pool.get_audio_buffer(128, 0); // 0 channels!
    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 0..14 {
        inputs.push(DataValue::Control(0.0));
    }
    let batch = DataBatch::new(inputs);
    let out = deck.process_buffer(batch, 128, &mut pool, &ctx);
    let outputs = out.into_inner();

    // Verify the DJ deck handled zero-channel input gracefully
    assert!(
        !outputs.is_empty(),
        "DjDeck should produce output even with zero-channel input"
    );

    if let Some(DataValue::Audio(buf)) = outputs.first() {
        for &sample in buf.as_raw() {
            assert!(
                sample.is_finite(),
                "DjDeck produced non-finite sample with zero-channel input"
            );
        }
    }
}
