use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_loop_active() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode {
        visible_playhead_samples: 15.0,
        current_speed_multiplier: 1.0,
        ..DjDeckNode::default()
    };

    // loop=10..20, playhead=15.0, speed=1.0, 128 frames/block.
    // 128 % 10 = 8 frames wrapped per block; verify exact loop trajectory.
    let expected_trajectories = vec![13.0, 11.0, 19.0, 17.0, 15.0, 13.0, 11.0, 19.0, 17.0, 15.0];

    for (i, &expected_pos) in expected_trajectories.iter().enumerate() {
        let in_buf = pool.get_audio_buffer(128, 1);
        let mut inputs = vec![DataValue::Audio(in_buf)];
        inputs.push(DataValue::Control(1.0)); // 1 speed target (already 1.0)
        inputs.push(DataValue::Control(1.0)); // 2 play
        inputs.push(DataValue::Control(0.0)); // 3 slip_mode
        inputs.push(DataValue::Control(0.0)); // 4 scratch_active
        inputs.push(DataValue::Control(0.0)); // 5 scratch_delta
        inputs.push(DataValue::Control(1.0)); // 6 loop_active = TRUE
        inputs.push(DataValue::Control(10.0)); // 7 loop_start
        inputs.push(DataValue::Control(10.0)); // 8 loop_length
        inputs.push(DataValue::Control(0.0)); // 9 spin_up
        inputs.push(DataValue::Control(0.0)); // 10 brake
        inputs.push(DataValue::Control(0.0)); // 11 sync
        inputs.push(DataValue::Control(0.0)); // 12 target_db
        inputs.push(DataValue::Control(0.0)); // 13 current_db
        inputs.push(DataValue::Control(1.0)); // 14 time_stretch_ratio

        let batch = DataBatch::new(inputs);
        std::hint::black_box(deck.process_buffer(batch, 128, &mut pool, &ctx));

        let tolerance = 1e-6;
        assert!(
            (deck.visible_playhead_samples - expected_pos).abs() < tolerance,
            "Block {}: Expected playhead {}, got {}",
            i,
            expected_pos,
            deck.visible_playhead_samples
        );
    }
}
