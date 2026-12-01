use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_output_audio_data_batch() {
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
    deck.activate(ctx.sample_rate, 2);

    // Explicitly populate the ring buffer logically
    for i in 0..2048 {
        deck.ring_buffer[i * 2] = i as f32 * 0.1; // Ch0
    }
    deck.ring_buffer_write_idx = 0;

    // We'll set write index far ahead
    deck.ring_buffer_write_idx = 512;
    deck.visible_playhead_samples = 5.5; // Start fractional

    // Ring buffer ch0 values: idx N => N * 0.1 (e.g., idx 5 => 0.5)

    let frames = 2;
    let in_buf = pool.get_audio_buffer(frames, 1);

    let mut inputs = vec![DataValue::Audio(in_buf)];
    inputs.push(DataValue::Control(1.0)); // 1 speed target 
    inputs.push(DataValue::Control(1.0)); // 2 play
    inputs.push(DataValue::Control(0.0)); // 3 slip_mode
    inputs.push(DataValue::Control(0.0)); // 4 scratch_active
    inputs.push(DataValue::Control(0.0)); // 5 scratch_delta
    inputs.push(DataValue::Control(0.0)); // 6 loop_active 
    inputs.push(DataValue::Control(0.0)); // 7 loop_start
    inputs.push(DataValue::Control(44_100.0)); // 8 loop_length
    inputs.push(DataValue::Control(0.0)); // 9 spin_up
    inputs.push(DataValue::Control(0.0)); // 10 brake
    inputs.push(DataValue::Control(0.0)); // 11 sync
    inputs.push(DataValue::Control(0.0)); // 12 target_db
    inputs.push(DataValue::Control(0.0)); // 13 current_db
    inputs.push(DataValue::Control(1.0)); // 14 time_stretch_ratio

    let batch = DataBatch::new(inputs);
    let out = deck.process_buffer(batch, frames, &mut pool, &ctx);

    let mut out_iter = out.0.iter();
    if let Some(DataValue::Audio(out_buf)) = out_iter.next() {
        let raw = out_buf.as_raw();
        let expected_samples = [
            // Frame 0: playhead=5.5, lerp(ring[5], ring[6], 0.5) = 0.55
            0.55, // Frame 1: playhead=6.5, lerp(ring[6], ring[7], 0.5) = 0.65
            0.65,
        ];

        let tolerance = 1e-5;
        for (i, &expected) in expected_samples.iter().enumerate() {
            assert!(
                (raw[i] - expected).abs() < tolerance,
                "Frame {}: expected {}, got {}",
                i,
                expected,
                raw[i]
            );
        }
    } else {
        panic!("Missing output audio value");
    }
}
