use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_negative_speed() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode::default();

    // Process exactly enough frames to reach max negative speed
    let blocks_to_process = 350; // (44_100 samples spin_up / 128 block_size) + overhead

    for _ in 0..blocks_to_process {
        let in_buf = pool.get_audio_buffer(128, 1);
        let mut inputs = vec![DataValue::Audio(in_buf)];
        inputs.push(DataValue::Control(-1.0)); // 1 speed (target -1.0)
        inputs.push(DataValue::Control(1.0)); // 2 play
        inputs.push(DataValue::Control(0.0)); // 3 slip_mode
        inputs.push(DataValue::Control(0.0)); // 4 scratch_active
        inputs.push(DataValue::Control(0.0)); // 5 scratch_delta
        inputs.push(DataValue::Control(0.0)); // 6 loop_active
        inputs.push(DataValue::Control(0.0)); // 7 loop_start
        inputs.push(DataValue::Control(0.0)); // 8 loop_length
        inputs.push(DataValue::Control(1.0)); // 9 spin_up (1 second)
        inputs.push(DataValue::Control(1.0)); // 10 brake
        inputs.push(DataValue::Control(0.0)); // 11 sync
        inputs.push(DataValue::Control(0.0)); // 12 target_db
        inputs.push(DataValue::Control(0.0)); // 13 current_db
        inputs.push(DataValue::Control(1.0)); // 14 time_stretch_ratio

        let batch = DataBatch::new(inputs);
        std::hint::black_box(deck.process_buffer(batch, 128, &mut pool, &ctx));
    }

    assert_eq!(
        deck.current_speed_multiplier, -1.0,
        "Deck speed failed to reach target -1.0, stuck at {}",
        deck.current_speed_multiplier
    );
}
