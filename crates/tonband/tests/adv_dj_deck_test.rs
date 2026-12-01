use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_general() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode::default();

    // Reaching speed 0.5 with spin_up=0.5 takes ~22050 samples (~173 blocks of 128).
    // Process 180 blocks to ensure convergence.
    let blocks_to_process = 180;

    for _ in 0..blocks_to_process {
        let in_buf = pool.get_audio_buffer(128, 1);
        let mut inputs = vec![DataValue::Audio(in_buf)];
        inputs.push(DataValue::Control(0.5)); // speed target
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

        let out = deck.process_buffer(DataBatch::new(inputs), 128, &mut pool, &ctx);
        let mut output_iter = out.0.iter();
        assert!(output_iter.next().is_some());
    }

    assert_eq!(
        deck.current_speed_multiplier, 0.5,
        "Deck speed failed to reach target 0.5, stuck at {}",
        deck.current_speed_multiplier
    );
}
