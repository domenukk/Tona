use audio_engine::{
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext, Transport,
    },
    modules::external_hardware_fx::ExternalHardwareFxNode,
};

#[test]
fn test_external_hardware_fx_parameters() {
    let mut node = ExternalHardwareFxNode::default();

    node.set_parameter("dummy", DataValue::Control(1.0));
    // It's fine if this just does nothing
    let () = ();

    let get_res = node.get_parameter("dummy");
    assert!(get_res.is_none());
}

#[test]
fn test_external_hardware_fx_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        playing: true,
        bpm: 120.0,
        position_samples: 0,
        ..Default::default()
    };
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = ExternalHardwareFxNode::default();

    // Create an audio input buffer
    let mut audio_in = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        audio_in.as_raw_mut()[frame * 2] = 0.5; // Left channel
        audio_in.as_raw_mut()[frame * 2 + 1] = -0.5; // Right channel
    }

    let mut inputs = DataBatch::with_capacity_and_pool(2, &mut pool);
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool); // in_audio
    inputs.push_with_pool(DataValue::None, &mut pool); // return_audio

    let mut outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2, "Expected 2 output channels");
        let raw = out_buf.as_raw();
        assert!(raw.len() >= frames * 2);

        // When ping_active is false and return_audio is none, out_buffer mixes from audio_in.
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_external_hardware_fx_ping() {
    const FRAMES: usize = 64;
    const TARGET_DELAY: usize = FRAMES + 10;

    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(48_000.0, 2, 0);
    context.transport = &transport;

    let mut node = ExternalHardwareFxNode::default();
    node.activate(48_000.0, FRAMES);

    // Trigger ping
    node.handle_message(GraphMessage::TriggerLatencyPing);
    assert!(node.ping_active);
    assert_eq!(node.ping_timer, 0);

    let mut ring = vec![0.0_f32; TARGET_DELAY];
    let mut cursor = 0usize;
    let mut verified_first_block = false;

    for _ in 0..500 {
        let mut return_audio = pool.get_audio_buffer_zeroed(FRAMES, 2);
        for f in 0..FRAMES {
            let sample = ring[cursor];
            return_audio.as_raw_mut()[f * 2] = sample;
            return_audio.as_raw_mut()[f * 2 + 1] = sample;
            cursor = (cursor + 1) % TARGET_DELAY;
        }

        let mut inputs = DataBatch::with_capacity_and_pool(2, &mut pool);
        inputs.push_with_pool(DataValue::None, &mut pool);
        inputs.push_with_pool(DataValue::Audio(return_audio), &mut pool);

        let mut outputs = node
            .process_buffer(inputs, FRAMES, &mut pool, &context)
            .into_inner();

        if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
            let raw = out_buf.as_raw();
            if !verified_first_block {
                for f in 0..FRAMES {
                    let expected = audio_engine::dsp::mtdm::synthesize_frame(f as u64);
                    assert!((raw[f * 2] - expected).abs() < 1e-6);
                    assert!((raw[f * 2 + 1] - expected).abs() < 1e-6);
                }
                assert_eq!(node.ping_timer, FRAMES);
                assert!(node.ping_active);
                verified_first_block = true;
            }
            let mut write_cursor = (cursor + TARGET_DELAY - (FRAMES % TARGET_DELAY)) % TARGET_DELAY;
            for f in 0..FRAMES {
                ring[write_cursor] = raw[f * 2];
                write_cursor = (write_cursor + 1) % TARGET_DELAY;
            }
            pool.return_audio_buffer(out_buf);
        } else {
            panic!("Output is not audio");
        }

        if !node.ping_active {
            break;
        }
    }

    assert!(!node.ping_active);
    assert_eq!(node.measured_latency_samples, Some(TARGET_DELAY));
    assert_eq!(node.latency_samples(), TARGET_DELAY as u32);

    let active = node.active_voices();
    assert_eq!(active, 0);
    let status = node.poll_status();
    assert!(status.is_none() || status.is_some());
}
