use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_loop_backwards() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode {
        visible_playhead_samples: 15.0,
        current_speed_multiplier: -1.0,
        ..DjDeckNode::default()
    };

    let frames = 128;
    for _ in 0..10 {
        let in_buf = pool.get_audio_buffer(frames, 1);
        let mut inputs = vec![DataValue::Audio(in_buf)];
        inputs.push(DataValue::Control(-1.0)); // 1 speed target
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
        let pre_playhead = deck.visible_playhead_samples;

        let expected_playhead = 10.0 + (pre_playhead - 10.0 - (frames as f64)).rem_euclid(10.0);

        std::hint::black_box(deck.process_buffer(batch, frames, &mut pool, &ctx));

        assert!(
            (deck.visible_playhead_samples - expected_playhead).abs() < 1e-6,
            "Playhead math error backwards loop: expected {} got {}",
            expected_playhead,
            deck.visible_playhead_samples
        );
    }
}
