use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_ring_buffer_len_1() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode {
        ring_buffer: vec![0.0],
        ..DjDeckNode::default()
    };

    let in_buf = pool.get_audio_buffer(128, 2);
    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 0..14 {
        inputs.push(DataValue::Control(0.0));
    }
    let batch = DataBatch::new(inputs);
    let out = deck.process_buffer(batch, 128, &mut pool, &ctx);
    let outputs = out.into_inner();

    // Verify the DJ deck handled ring buffer of length 1 gracefully
    assert!(
        !outputs.is_empty(),
        "DjDeck should produce output with ring buffer len 1"
    );

    if let Some(DataValue::Audio(buf)) = outputs.first() {
        for &sample in buf.as_raw() {
            assert!(
                sample.is_finite(),
                "DjDeck produced non-finite sample with ring buffer len 1"
            );
        }
    }
}
