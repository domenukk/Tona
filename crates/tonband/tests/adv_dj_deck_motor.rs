use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_motor_assertions() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode::default();

    // target speed=1.0, play=1.0, spin_up=0.5
    let blocks_to_process = 180; // (44_100 * 0.5 / 128) = 172.2 + overhead

    for _ in 0..blocks_to_process {
        let in_buf = pool.get_audio_buffer(128, 1);
        let mut inputs = vec![DataValue::Audio(in_buf)];
        inputs.push(DataValue::Control(1.0)); // speed target
        inputs.push(DataValue::Control(1.0)); // play
        inputs.push(DataValue::Control(0.0)); // slip_mode
        inputs.push(DataValue::Control(0.0)); // scratch_active
        inputs.push(DataValue::Control(0.0)); // scratch_delta
        inputs.push(DataValue::Control(0.0)); // loop_active
        inputs.push(DataValue::Control(0.0)); // loop_start
        inputs.push(DataValue::Control(0.0)); // loop_length
        inputs.push(DataValue::Control(0.5)); // spin_up
        inputs.push(DataValue::Control(1.0)); // brake
        for _ in 11..15 {
            inputs.push(DataValue::Control(0.0));
        }

        let batch = DataBatch::new(inputs);
        deck.process_buffer(batch, 128, &mut pool, &ctx);
    }

    assert_eq!(
        deck.current_speed_multiplier, 1.0,
        "Deck speed failed to reach target 1.0, stuck at {}",
        deck.current_speed_multiplier
    );
}
