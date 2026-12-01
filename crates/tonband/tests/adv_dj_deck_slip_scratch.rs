use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_slip_scratch() {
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

    // Block 1
    let in_buf = pool.get_audio_buffer(128, 1);
    let mut inputs = vec![DataValue::Audio(in_buf)]; // 0
    inputs.push(DataValue::Control(1.0)); // 1 target speed
    inputs.push(DataValue::Control(1.0)); // 2 play
    inputs.push(DataValue::Control(1.0)); // 3 slip
    inputs.push(DataValue::Control(1.0)); // 4 scratch
    inputs.push(DataValue::Control(-50.0)); // 5 scratch_delta
    inputs.push(DataValue::Control(0.0)); // 6 loop
    inputs.push(DataValue::Control(0.0)); // 7 loop_start
    inputs.push(DataValue::Control(44_100.0)); // 8 loop_length
    inputs.push(DataValue::Control(0.0)); // 9 spin_up
    inputs.push(DataValue::Control(0.0)); // 10 brake
    inputs.push(DataValue::Control(0.0)); // 11 sync
    inputs.push(DataValue::Control(0.0)); // 12 target db
    inputs.push(DataValue::Control(0.0)); // 13 current db
    inputs.push(DataValue::Control(1.0)); // 14 time stretch ratio!

    deck.process_buffer(DataBatch::new(inputs), 128, &mut pool, &ctx);

    // Absolute: 128
    assert_eq!(deck.absolute_playhead_samples, 128.0);
    // Visible: was scratch, so affected by scratch inertia
    assert_ne!(
        deck.visible_playhead_samples,
        deck.absolute_playhead_samples
    );

    // Block 2: scratch off, slip still on. Should snap.
    let in_buf = pool.get_audio_buffer(128, 1);
    let mut inputs2 = vec![DataValue::Audio(in_buf)];
    inputs2.push(DataValue::Control(1.0)); // 1
    inputs2.push(DataValue::Control(1.0)); // 2
    inputs2.push(DataValue::Control(1.0)); // 3 slip ON
    inputs2.push(DataValue::Control(0.0)); // 4 scratch OFF
    inputs2.push(DataValue::Control(-50.0)); // 5
    inputs2.push(DataValue::Control(0.0)); // 6
    inputs2.push(DataValue::Control(0.0)); // 7
    inputs2.push(DataValue::Control(44_100.0)); // 8
    inputs2.push(DataValue::Control(0.0)); // 9
    inputs2.push(DataValue::Control(0.0)); // 10
    inputs2.push(DataValue::Control(0.0)); // 11
    inputs2.push(DataValue::Control(0.0)); // 12
    inputs2.push(DataValue::Control(0.0)); // 13
    inputs2.push(DataValue::Control(1.0)); // 14 time stretch ratio!

    deck.process_buffer(DataBatch::new(inputs2), 128, &mut pool, &ctx);

    // absolute should be 256. visible should ALSO be 256
    assert_eq!(deck.absolute_playhead_samples, 256.0);

    let diff = (deck.visible_playhead_samples - 256.0).abs();
    assert!(
        diff < 1e-5,
        "Expected visible 256.0, got {}",
        deck.visible_playhead_samples
    );
}
