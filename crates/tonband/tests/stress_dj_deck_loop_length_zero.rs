use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_zero_loop_length() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode::default();

    let in_buf = pool.get_audio_buffer(128, 1);
    let mut inputs = vec![DataValue::Audio(in_buf)];
    inputs.push(DataValue::Control(1.0)); // target speed
    inputs.push(DataValue::Control(1.0)); // play
    inputs.push(DataValue::Control(0.0)); // slip
    inputs.push(DataValue::Control(0.0)); // scratch
    inputs.push(DataValue::Control(0.0)); // scratch delta
    inputs.push(DataValue::Control(1.0)); // loop_active!!!
    inputs.push(DataValue::Control(0.0)); // loop_start
    inputs.push(DataValue::Control(0.0)); // loop_length (ZERO)
    for _ in 9..15 {
        inputs.push(DataValue::Control(0.0));
    }

    let batch = DataBatch::new(inputs);
    let out = deck.process_buffer(batch, 128, &mut pool, &ctx);
    let outputs = out.into_inner();

    // Verify the DJ deck handled zero loop length gracefully
    assert!(
        !outputs.is_empty(),
        "DjDeck should produce output with zero loop length"
    );

    if let Some(DataValue::Audio(buf)) = outputs.first() {
        for &sample in buf.as_raw() {
            assert!(
                sample.is_finite(),
                "DjDeck produced non-finite sample with zero loop length"
            );
        }
    }
}
