use tonband::{
    buffer_pool::AudioBufferPool,
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::wfs::WavefieldSynthesisNode,
};

#[test]
fn test_wfs_node_delays() {
    let mut pool = AudioBufferPool::new();
    let mut node = WavefieldSynthesisNode::new();

    // Configure 8-channel array, 48kHz
    let context = ProcessContext::new(48_000.0, 8, 100_000);

    // Set virtual source at x=0.0, y=1.0. Spacing is 0.2
    node.x = 0.0;
    node.y = 1.0;
    node.spacing = 0.2;

    // Create an input step function (1.0 starting at frame 0)
    let frames = 2048;
    let mut input_buf = pool.get_audio_buffer(frames, 1);
    input_buf.fill(1.0); // Step function

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Audio(input_buf));

    // Process
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    assert_eq!(outputs.len(), 1);
    if let DataValue::Audio(out_buf) = &outputs[0] {
        assert_eq!(out_buf.channels(), 8);
        let raw = out_buf.as_raw();

        // Check arrival times (first sample > 0.0) and final amplitudes (at end of buffer)
        let mut start_frames = [frames; 8];
        let mut end_amps = [0.0f32; 8];

        for c in 0..8 {
            end_amps[c] = raw[(frames - 1) * 8 + c];
            for i in 0..frames {
                if raw[i * 8 + c] > 0.001 {
                    start_frames[c] = i;
                    break;
                }
            }
        }

        // Validate relative distances
        assert!(
            start_frames[0] > start_frames[4],
            "Outer speaker must receive sound later than inner speaker"
        );
        assert!(
            start_frames[4] > 130 && start_frames[4] < 150,
            "Inner speaker delay is wrong: expected ~140, got {}",
            start_frames[4]
        );
        assert!(
            start_frames[0] > 160 && start_frames[0] < 180,
            "Outer speaker delay is wrong: expected ~170, got {}",
            start_frames[0]
        );

        // Output amplitudes should decrease correctly based on the step steady state
        assert!(
            end_amps[4] > end_amps[0],
            "Inner speaker should be louder. Ch4 amp={} Ch0 amp={}",
            end_amps[4],
            end_amps[0]
        );
        assert!(
            end_amps[4] > 0.9 && end_amps[4] < 1.0,
            "Inner speaker amplitude should be roughly 1 / 1.0, got {}",
            end_amps[4]
        );
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_wfs_stereo_downmix() {
    let mut pool = AudioBufferPool::new();
    let mut node = WavefieldSynthesisNode::new();

    let context = ProcessContext::new(48_000.0, 8, 100_000);

    // Stereo input: Ch 0 has 1.0, Ch 1 has -1.0. Downmix should be (1.0 + -1.0) * 0.5 = 0.0
    let frames = 64;
    let mut input_buf = pool.get_audio_buffer(frames, 2);
    for i in 0..frames {
        input_buf.as_raw_mut()[i * 2] = 1.0;
        input_buf.as_raw_mut()[i * 2 + 1] = -1.0;
    }

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Audio(input_buf));

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    if let DataValue::Audio(out_buf) = &outputs[0] {
        let raw = out_buf.as_raw();
        // Since input cancels out, output should be entirely 0.0
        for sample in raw {
            assert!(
                sample.abs() < 1e-6,
                "Expected silence due to downmix cancellation, got {sample}"
            );
        }
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_wfs_edge_case_zero_distance() {
    let mut pool = AudioBufferPool::new();
    let mut node = WavefieldSynthesisNode::new();

    let context = ProcessContext::new(48_000.0, 5, 100_000); // 5 channels

    node.spacing = 1.0;
    node.x = 0.0;
    node.y = 0.0; // exactly on top of center speaker

    let frames = 64;
    let mut input_buf = pool.get_audio_buffer(frames, 1);
    input_buf.fill(1.0);

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Audio(input_buf));

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    if let DataValue::Audio(out_buf) = &outputs[0] {
        let raw = out_buf.as_raw();
        let center_amp_at_end = raw[(frames - 1) * 5 + 2];
        assert!(
            (center_amp_at_end - 10.0).abs() < 0.001,
            "Center speaker amplitude should be clamped to 10.0"
        );
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_wfs_parameter_modulation() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut node = WavefieldSynthesisNode::new();

    let context = ProcessContext::new(48_000.0, 8, 100_000);

    node.x = 0.0;
    node.y = 1.0;
    node.spacing = 0.2;

    let frames = 4096;
    let mut input_buf = pool.get_audio_buffer(frames, 1);
    input_buf.fill(1.0);

    // Audio rate modulation for X
    let mut mod_buf_x = pool.get_audio_buffer(frames, 1);
    mod_buf_x.fill(10.0); // Offset X by +10.0

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Audio(input_buf));
    inputs.push(DataValue::Audio(mod_buf_x));

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    if let DataValue::Audio(out_buf) = &outputs[0] {
        let raw = out_buf.as_raw();
        let amp_ch0 = raw[(frames - 1) * 8];
        let amp_ch7 = raw[(frames - 1) * 8 + 7];

        let mut non_zero_count = 0;
        for sample in raw {
            if sample.abs() > 1e-6 {
                non_zero_count += 1;
            }
        }
        println!("Non-zero samples count: {}/{}", non_zero_count, raw.len());
        println!("Last frame: Ch0={amp_ch0}, Ch7={amp_ch7}");

        assert!(
            amp_ch7 > amp_ch0,
            "With X=10 shifted, Ch7 should be louder than Ch0. Ch7: {amp_ch7}, Ch0: {amp_ch0}"
        );
    } else {
        panic!("Expected Audio output");
    }
}
