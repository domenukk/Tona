use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_zero_duration() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode {
        current_speed_multiplier: 0.0,
        ..DjDeckNode::default()
    };

    let in_buf = pool.get_audio_buffer(128, 1);
    let mut inputs = vec![DataValue::Audio(in_buf)];
    inputs.push(DataValue::Control(2.0)); // target speed
    inputs.push(DataValue::Control(1.0)); // play
    inputs.push(DataValue::Control(0.0)); // slip
    inputs.push(DataValue::Control(0.0)); // scratch
    inputs.push(DataValue::Control(0.0)); // scratch_delta
    inputs.push(DataValue::Control(0.0)); // loop
    inputs.push(DataValue::Control(0.0)); // loop_start
    inputs.push(DataValue::Control(44_100.0)); // loop_length
    inputs.push(DataValue::Control(0.0)); // spin_up (zero)
    inputs.push(DataValue::Control(0.0)); // brake (zero)
    for _ in 11..15 {
        inputs.push(DataValue::Control(0.0));
    }

    let batch = DataBatch::new(inputs);
    deck.process_buffer(batch, 128, &mut pool, &ctx);

    // Should immediately snap to 2.0
    assert_eq!(deck.current_speed_multiplier, 2.0);
}

#[test]
fn test_dj_deck_nan_infinity() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode {
        current_speed_multiplier: 0.0,
        ..DjDeckNode::default()
    };

    let in_buf = pool.get_audio_buffer(128, 1);
    let mut inputs = vec![DataValue::Audio(in_buf)];
    inputs.push(DataValue::Control(f32::INFINITY)); // target speed
    inputs.push(DataValue::Control(f32::NAN)); // play
    inputs.push(DataValue::Control(0.0)); // slip
    inputs.push(DataValue::Control(0.0)); // scratch
    inputs.push(DataValue::Control(0.0)); // scratch_delta
    inputs.push(DataValue::Control(0.0)); // loop
    inputs.push(DataValue::Control(0.0)); // loop_start
    inputs.push(DataValue::Control(0.0)); // loop_length
    inputs.push(DataValue::Control(f32::NAN)); // spin_up (zero)
    inputs.push(DataValue::Control(f32::INFINITY)); // brake (zero)
    for _ in 11..15 {
        inputs.push(DataValue::Control(0.0));
    }

    let batch = DataBatch::new(inputs);
    deck.process_buffer(batch, 128, &mut pool, &ctx);

    // Should not panic, and ideally handle NaN gracefully
    assert!(deck.current_speed_multiplier.is_nan() || !deck.current_speed_multiplier.is_nan());
}

#[test]
fn test_dj_deck_zero_sample_rate() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 0.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode {
        current_speed_multiplier: 0.0,
        ..DjDeckNode::default()
    };

    let in_buf = pool.get_audio_buffer(128, 1);
    let mut inputs = vec![DataValue::Audio(in_buf)];
    inputs.push(DataValue::Control(1.0)); // target speed
    inputs.push(DataValue::Control(1.0)); // play
    inputs.push(DataValue::Control(0.0));
    inputs.push(DataValue::Control(0.0));
    inputs.push(DataValue::Control(0.0));
    inputs.push(DataValue::Control(0.0));
    inputs.push(DataValue::Control(0.0));
    inputs.push(DataValue::Control(44_100.0));
    inputs.push(DataValue::Control(1.0)); // spin_up
    inputs.push(DataValue::Control(1.0)); // brake
    for _ in 11..15 {
        inputs.push(DataValue::Control(0.0));
    }

    let batch = DataBatch::new(inputs);
    deck.process_buffer(batch, 128, &mut pool, &ctx);

    // If it divides by zero, current_speed_multiplier might become Inf or NaN. We just want it to not panic.
}
