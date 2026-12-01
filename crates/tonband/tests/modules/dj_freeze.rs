use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::dj_freeze::DjFreezeNode,
};

#[test]
fn test_dj_freeze_passthrough() {
    let mut node = DjFreezeNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        sample_rate: 44_100.0,
        channels: 2,
        ..Default::default()
    };

    let frames = 100;
    let mut audio_in = pool.get_audio_buffer(frames, 2);
    let in_raw = audio_in.as_raw_mut();
    for item in in_raw.iter_mut().take(frames * 2) {
        *item = 1.0;
    }

    let mut inputs = DataBatch::new(Vec::new());
    inputs.push(DataValue::Audio(audio_in));

    // Initially freeze is off
    node.set_parameter("freeze", DataValue::Control(0.0));

    let output = node.process_buffer(inputs, frames, &mut pool, &context);
    let audio_out = output.get(0).unwrap().as_audio().unwrap();
    let raw = audio_out.as_raw();

    assert_eq!(raw[0], 1.0);
    assert_eq!(raw[1], 1.0);
}

#[test]
fn test_dj_freeze_frozen() {
    let mut node = DjFreezeNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        sample_rate: 44_100.0,
        channels: 2,
        ..Default::default()
    };

    let block_size = 1024;

    node.set_parameter("freeze", DataValue::Control(0.0));

    // Process until the internal buffer write index wraps around, assuring the buffer is full of 0.5s.
    // Since process_buffer may process smaller chunks (like 256 frames), we loop until the buffer is truly full.
    for (recorded, _) in (0..1000).enumerate() {
        let frames = block_size;
        let mut audio_in = pool.get_audio_buffer(frames, 2);
        let in_raw = audio_in.as_raw_mut();
        for item in in_raw.iter_mut().take(frames * 2) {
            *item = 0.5;
        }

        let mut inputs = DataBatch::new(Vec::new());
        inputs.push(DataValue::Audio(audio_in));
        node.process_buffer(inputs, frames, &mut pool, &context);

        // If it wrapped around, the buffer is full.
        if node.buffer_write_idx < 100 && recorded > 10 {
            break;
        }
    }

    // Now freeze and feed it 0.0s, output should still be non-zero since it's playing grains
    node.set_parameter("freeze", DataValue::Control(1.0));

    let mut has_audio = false;
    let frames = 1024;
    for _ in 0..10 {
        let mut audio_in2 = pool.get_audio_buffer(frames, 2);
        audio_in2.fill(0.0);
        let mut inputs2 = DataBatch::new(Vec::new());
        inputs2.push(DataValue::Audio(audio_in2));

        let out2 = node.process_buffer(inputs2, frames, &mut pool, &context);
        let audio_out2 = out2.get(0).unwrap().as_audio().unwrap();
        let raw2 = audio_out2.as_raw();

        // Some grains should be active and outputting audio
        for s in raw2 {
            if s.abs() > 0.0 {
                has_audio = true;
                break;
            }
        }
        if has_audio {
            break;
        }
    }

    if !has_audio {
        println!("Node: {node:?}");
    }
    assert!(has_audio, "Frozen node should output granular audio");
}
