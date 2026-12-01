use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_sync_phase_algebraic() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode {
        current_speed_multiplier: 1.0,
        visible_playhead_samples: 0.0,
        ..DjDeckNode::default()
    };

    let frames = 128;
    let in_buf = pool.get_audio_buffer(frames, 1);

    let mut inputs = vec![DataValue::Audio(in_buf)];
    inputs.push(DataValue::Control(1.0)); // speed
    inputs.push(DataValue::Control(1.0)); // play
    inputs.push(DataValue::Control(0.0)); // slip_mode
    inputs.push(DataValue::Control(0.0)); // scratch_active
    inputs.push(DataValue::Control(0.0)); // scratch_delta
    inputs.push(DataValue::Control(0.0)); // loop_active
    inputs.push(DataValue::Control(0.0)); // loop_start
    inputs.push(DataValue::Control(44_100.0)); // loop_length
    inputs.push(DataValue::Control(0.0)); // spin_up
    inputs.push(DataValue::Control(0.0)); // brake
    inputs.push(DataValue::Control(1.0)); // sync active
    inputs.push(DataValue::Control(100.0)); // target_db
    inputs.push(DataValue::Control(50.0)); // current_db
    inputs.push(DataValue::Control(1.0)); // time_stretch_ratio

    // sync_diff=50 * PHASE_SYNC_GAIN=0.0005 => adjustment=0.025
    // Effective time-stretch ratio = 1.0 + 0.025 = 1.025

    let batch = DataBatch::new(inputs);
    std::hint::black_box(deck.process_buffer(batch, frames, &mut pool, &ctx));

    let tolerance = 1e-4;
    let expected = 128.0 * 1.025; // per frame effectively 1.025 speed

    let diff = (deck.visible_playhead_samples - expected).abs();
    assert!(
        diff < tolerance,
        "Phase sync failure: expected {}, got {}",
        expected,
        deck.visible_playhead_samples
    );
}
