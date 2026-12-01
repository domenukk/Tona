use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::stereo_imager::StereoImagerNode,
};

#[test]
fn test_stereo_imager_mono_input() {
    let mut node = StereoImagerNode::default();
    let mut pool = AudioBufferPool::default();
    let context = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        channels: 2,
        transport: &Transport::default(),
        delta_time: 1.0 / 44100.0,
        budget_start_time: None,
        budget_micros: 0,
        parameters: &[],
        parameter_registry: &[],
        ..Default::default()
    };

    let frames = 4;
    let mut in_buf = pool.get_audio_buffer(frames, 1);
    in_buf.fill(1.0); // Constant 1.0 Mono

    // Test Width 2.0 (Wide) on Mono -> Should remain Mono
    node.width = 2.0;

    let inputs = vec![DataValue::Audio(in_buf.clone_with_pool(&mut pool))];
    let inputs = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(out) = &outputs[0] {
        // Mono input -> Mono output (duplicated to stereo usually, but logic says M=L, S=0)
        // L=1, R=1? No, logic: sample, sample.
        let l = out.get(0, 0).unwrap();
        let r = out.get(0, 1).unwrap();
        assert!((l - 1.0).abs() < 1e-4, "Left should be 1.0, got {l}");
        assert!((r - 1.0).abs() < 1e-4, "Right should be 1.0, got {r}");
    } else {
        panic!("Expected Audio output");
    }

    // Return buffers
    for out in outputs {
        if let DataValue::Audio(buf) = out {
            pool.return_audio_buffer(buf);
        }
    }
    pool.return_audio_buffer(in_buf);
}

#[test]
fn test_stereo_imager_stereo_input() {
    let mut node = StereoImagerNode::default();
    let mut pool = AudioBufferPool::default();
    let context = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        channels: 2,
        transport: &Transport::default(),
        delta_time: 1.0 / 44100.0,
        budget_start_time: None,
        budget_micros: 0,
        parameters: &[],
        parameter_registry: &[],
        ..Default::default()
    };

    let frames = 4;
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    // Hard Panned Input: L=1, R=-1 (Perfectly Out of Phase / Side only)
    for i in 0..frames {
        in_buf.set(i, 0, 1.0).unwrap();
        in_buf.set(i, 1, -1.0).unwrap();
    }

    // Mid = (1 + -1)/2 = 0
    // Side = (1 - (-1))/2 = 1

    node.width = 0.0;
    let inputs = vec![DataValue::Audio(in_buf.clone_with_pool(&mut pool))];
    let inputs = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(out) = &outputs[0] {
        assert!(
            out.get(0, 0).unwrap().abs() < 1e-4,
            "Left should be 0 for mono collapse of anti-phase"
        );
        assert!(
            out.get(0, 1).unwrap().abs() < 1e-4,
            "Right should be 0 for mono collapse of anti-phase"
        );
    }
    for out in outputs {
        if let DataValue::Audio(buf) = out {
            pool.return_audio_buffer(buf);
        }
    }

    node.width = 2.0;
    let ramp_inputs = DataBatch::new(vec![DataValue::Audio(in_buf.clone_with_pool(&mut pool))]);
    let ramp_outputs = node
        .process_buffer(ramp_inputs, frames, &mut pool, &context)
        .into_inner();
    if let DataValue::Audio(out) = &ramp_outputs[0] {
        let first_l = out.get(0, 0).unwrap();
        let last_l = out.get(frames - 1, 0).unwrap();
        assert!(
            first_l > 0.0 && first_l < 2.0 && last_l > first_l,
            "Without reset, width smoother must ramp monotonically toward 2.0 (first={first_l}, last={last_l})"
        );
    }
    for out in ramp_outputs {
        if let DataValue::Audio(buf) = out {
            pool.return_audio_buffer(buf);
        }
    }

    node.reset();
    let inputs = vec![DataValue::Audio(in_buf.clone_with_pool(&mut pool))];
    let inputs = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(out) = &outputs[0] {
        let last = frames - 1;
        assert!(
            (out.get(last, 0).unwrap() - 2.0).abs() < 1e-3,
            "Left should settle to 2.0 after 5ms smoother"
        );
        assert!(
            (out.get(last, 1).unwrap() - (-2.0)).abs() < 1e-3,
            "Right should settle to -2.0 after 5ms smoother"
        );
    }
    for out in outputs {
        if let DataValue::Audio(buf) = out {
            pool.return_audio_buffer(buf);
        }
    }

    pool.return_audio_buffer(in_buf);
}
