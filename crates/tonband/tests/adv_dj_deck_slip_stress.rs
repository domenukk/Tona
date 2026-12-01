use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_slip_stress_subnano() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode::default();

    // Odd vector size
    let frames = 17;
    let in_buf = pool.get_audio_buffer(frames, 2);

    let mut inputs = vec![DataValue::Audio(in_buf)];
    inputs.push(DataValue::Control(1.0)); // speed. index 1
    inputs.push(DataValue::Control(1.0)); // play. index 2
    inputs.push(DataValue::Control(1.0)); // slip_mode. index 3
    inputs.push(DataValue::Control(1.0)); // scratch_active. index 4
    inputs.push(DataValue::Control(500.0)); // scratch_delta. index 5
    inputs.push(DataValue::Control(0.0)); // loop_active. index 6
    inputs.push(DataValue::Control(0.0)); // loop_start. index 7
    inputs.push(DataValue::Control(0.0)); // loop_length. index 8
    inputs.push(DataValue::Control(1e-15)); // spin_up. index 9 (sub-nanosecond)
    inputs.push(DataValue::Control(1e-15)); // brake. index 10 (sub-nanosecond)

    for _ in 11..15 {
        inputs.push(DataValue::Control(0.0));
    }

    let batch = DataBatch::new(inputs);
    // huge time differential could also mean huge duration.
    let _out = deck.process_buffer(batch, frames, &mut pool, &ctx);

    // Assert it survives
    assert!(!deck.current_speed_multiplier.is_nan());
    assert!(!deck.visible_playhead_samples.is_nan());
    assert!(!deck.absolute_playhead_samples.is_nan());
}
