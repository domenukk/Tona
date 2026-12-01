use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_deck::DjDeckNode,
};

fn run_dropout_drift() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };
    let mut deck = DjDeckNode {
        current_speed_multiplier: 1.0,
        ..DjDeckNode::default()
    };

    let in_frames = 32;
    let frames = 64;
    let in_buf = pool.get_audio_buffer(in_frames, 2);
    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 1..15 {
        inputs.push(DataValue::Control(0.0));
    }
    inputs[1] = DataValue::Control(1.0); // speed
    inputs[2] = DataValue::Control(1.0); // play
    inputs[14] = DataValue::Control(1.0); // time_stretch_ratio

    let batch = DataBatch::new(inputs);
    std::hint::black_box(deck.process_buffer(batch, frames, &mut pool, &ctx));

    assert_eq!(deck.ring_buffer_write_idx, 128); // 64 frames * 2 channels = 128 samples advanced
}

#[test]
fn test_dj_deck_track_dropout_drift() {
    run_dropout_drift();
}

#[test]
fn test_dj_deck_track_input_output_correctness() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };
    let mut deck = DjDeckNode {
        current_speed_multiplier: 1.0,
        ..DjDeckNode::default()
    };

    let frames = 64;
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    let in_raw = in_buf.as_raw_mut();
    for i in 0..frames {
        in_raw[i * 2] = (i as f32) + 1.0; // avoid 0.0
        in_raw[i * 2 + 1] = (i as f32) + 1.0;
    }

    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 1..15 {
        inputs.push(DataValue::Control(0.0));
    }
    inputs[1] = DataValue::Control(1.0); // speed
    inputs[2] = DataValue::Control(1.0); // play
    inputs[14] = DataValue::Control(1.0); // time_stretch_ratio

    let batch = DataBatch::new(inputs);
    let out_batch = deck.process_buffer(batch, frames, &mut pool, &ctx);
    let out_raw = match out_batch.get(0).unwrap() {
        DataValue::Audio(buf) => buf.as_raw(),
        _ => panic!(),
    };

    println!("out_raw[0] = {}, should be 1.0", out_raw[0]);
    println!("out_raw[2] = {}, should be 2.0", out_raw[2]);

    // We expect the output to exactly match the input
    assert_eq!(out_raw[0], 1.0);
    assert_eq!(out_raw[2], 2.0);
}
