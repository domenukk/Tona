use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_backwards_brake() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode {
        current_speed_multiplier: -2.0,
        ..DjDeckNode::default()
    };

    // Speed slews from -2.0 to target -1.0 at spin_up=1.0 (1.0 unit/s).
    // At 44_100 Hz: 44_100 / 128 ≈ 345 blocks to converge.
    let blocks_to_process = 350;

    for _ in 0..blocks_to_process {
        let in_buf = pool.get_audio_buffer(128, 1);
        let mut inputs = vec![DataValue::Audio(in_buf)];
        inputs.push(DataValue::Control(-1.0)); // 1 target speed
        inputs.push(DataValue::Control(1.0)); // 2 play
        inputs.push(DataValue::Control(0.0)); // 3 slip_mode
        inputs.push(DataValue::Control(0.0)); // 4 scratch_active
        inputs.push(DataValue::Control(0.0)); // 5 scratch_delta
        inputs.push(DataValue::Control(0.0)); // 6 loop_active
        inputs.push(DataValue::Control(0.0)); // 7 loop_start
        inputs.push(DataValue::Control(0.0)); // 8 loop_length
        inputs.push(DataValue::Control(1.0)); // 9 spin_up
        inputs.push(DataValue::Control(1.0)); // 10 brake
        for _ in 11..15 {
            inputs.push(DataValue::Control(0.0));
        }

        let batch = DataBatch::new(inputs);
        deck.process_buffer(batch, 128, &mut pool, &ctx);
    }

    assert_eq!(
        deck.current_speed_multiplier, -1.0,
        "Deck speed failed to reach target -1.0, stuck at {}",
        deck.current_speed_multiplier
    );
}
