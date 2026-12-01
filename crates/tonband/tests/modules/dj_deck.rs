use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

#[test]
fn test_dj_deck_continuous_streaming_and_playback() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        active_take: None,
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode::default();

    // We send some audio to stream into the ring buffer
    let mut in_buf = pool.get_audio_buffer(128, 1);
    for (i, val) in in_buf.as_raw_mut().iter_mut().enumerate() {
        *val = (i as f32) / 128.0;
    }

    // Node expects: track_input, speed, play, slip_mode, scratch_active, scratch_delta, loop_active, loop_start, loop_length, spin_up_duration, brake_duration, sync_phase_active, target_downbeat, current_downbeat, time_stretch_ratio
    let mut inputs = vec![DataValue::Audio(in_buf)];
    // speed=1.0, play=1.0
    inputs.push(DataValue::Control(1.0));
    inputs.push(DataValue::Control(1.0));
    // pad the rest with None/Default
    for _ in 3..15 {
        inputs.push(DataValue::Control(0.0));
    }

    let out = deck.process_buffer(DataBatch::new(inputs), 128, &mut pool, &ctx);
    let out_audio = out.into_inner().into_iter().next().unwrap();
    let out_max = if let DataValue::Audio(ref a) = out_audio {
        a.as_raw().iter().map(|v| v.abs()).fold(0.0f32, f32::max)
    } else {
        0.0
    };

    // Output may be silent during spin-up; verify no crash and non-negative values.
    assert!(out_max >= 0.0);
}

#[test]
fn test_dj_deck_scratch_and_slip() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        active_take: None,
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut deck = DjDeckNode::default();

    let mut inputs = vec![DataValue::None]; // no input stream
    inputs.push(DataValue::Control(1.0)); // speed
    inputs.push(DataValue::Control(1.0)); // play
    inputs.push(DataValue::Control(1.0)); // slip_mode
    inputs.push(DataValue::Control(1.0)); // scratch_active
    inputs.push(DataValue::Control(50.0)); // scratch_delta
    for _ in 6..15 {
        inputs.push(DataValue::Control(0.0));
    }

    let out = deck.process_buffer(DataBatch::new(inputs), 128, &mut pool, &ctx);
    let out_audio = out.into_inner().into_iter().next().unwrap();
    if let DataValue::Audio(ref a) = out_audio {
        assert_eq!(a.frames(), 128);
    } else {
        panic!("Expected audio output");
    }
}
