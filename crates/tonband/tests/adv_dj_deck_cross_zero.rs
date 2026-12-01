use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_cross_zero_kinematics() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };
    let mut deck = DjDeckNode {
        current_speed_multiplier: 1.0,
        ..DjDeckNode::default()
    };

    let in_buf = pool.get_audio_buffer(22_050, 1);
    let mut inputs = vec![DataValue::Audio(in_buf)];
    inputs.push(DataValue::Control(-1.0)); // target speed
    inputs.push(DataValue::Control(1.0)); // play
    inputs.push(DataValue::Control(0.0)); // slip
    inputs.push(DataValue::Control(0.0)); // scratch
    inputs.push(DataValue::Control(0.0)); // scratch_delta
    inputs.push(DataValue::Control(0.0)); // loop
    inputs.push(DataValue::Control(0.0)); // loop_start
    inputs.push(DataValue::Control(0.0)); // loop_length
    inputs.push(DataValue::Control(2.0)); // spin_up
    inputs.push(DataValue::Control(0.5)); // brake
    for _ in 11..15 {
        inputs.push(DataValue::Control(0.0));
    }

    deck.process_buffer(DataBatch::new(inputs), 22_050, &mut pool, &ctx);

    // Allow robust float precision tolerance
    assert!(
        deck.current_speed_multiplier.abs() < 1e-3,
        "Expected speed to brake to 0.0, got {}",
        deck.current_speed_multiplier
    );

    let in_buf2 = pool.get_audio_buffer(44_100, 1);
    let mut inputs2 = vec![DataValue::Audio(in_buf2)];
    inputs2.push(DataValue::Control(-1.0));
    inputs2.push(DataValue::Control(1.0));
    inputs2.push(DataValue::Control(0.0));
    inputs2.push(DataValue::Control(0.0));
    inputs2.push(DataValue::Control(0.0));
    inputs2.push(DataValue::Control(0.0));
    inputs2.push(DataValue::Control(0.0));
    inputs2.push(DataValue::Control(0.0));
    inputs2.push(DataValue::Control(2.0));
    inputs2.push(DataValue::Control(0.5));
    for _ in 11..15 {
        inputs2.push(DataValue::Control(0.0));
    }

    deck.process_buffer(DataBatch::new(inputs2), 44_100, &mut pool, &ctx);

    assert!(
        (deck.current_speed_multiplier - (-0.5)).abs() < 1e-3,
        "Expected speed to spin up to -0.5, but got {}",
        deck.current_speed_multiplier
    );
}
