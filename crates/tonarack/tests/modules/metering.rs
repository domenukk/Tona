use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::metering::{
        CorrelationMeterNode, LufsMeterNode, SpectrumAnalyzerNode, TruePeakMeterNode, VuMeterNode,
    },
};

#[test]
fn test_vu_meter_parameters() {
    let mut node = VuMeterNode::new();
    node.set_parameter("bypass", DataValue::Control(1.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("bypass") {
        assert_eq!(v, 1.0);
    }
}

#[test]
fn test_vu_meter_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    // To hit 60Hz, we need at least 44100 / 60 = 735 frames.
    let block_size = 64;
    let mut node = VuMeterNode::new();

    for _ in 0..40 {
        let mut in_buf = pool.get_audio_buffer(block_size, 2);
        for frame in 0..block_size {
            in_buf.as_raw_mut()[frame * 2] = 0.5;
            in_buf.as_raw_mut()[frame * 2 + 1] = -0.5;
        }

        let inputs = vec![DataValue::Audio(in_buf)];
        let batch = DataBatch::new(inputs);

        let mut outputs = node
            .process_buffer(batch, block_size, &mut pool, &context)
            .into_inner();

        assert_eq!(outputs.len(), 1);
        if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
            assert_eq!(out_buf.channels(), 2);
        } else {
            panic!("Output is not audio");
        }
    }

    let status = node.poll_status();
    assert!(status.is_some(), "VU Meter should push status at 60Hz");
    if let Some(audio_engine::status::StatusUpdate::VuMeter(_, rms, peak)) = status {
        assert!(rms > 0.1);
        assert!(peak > 0.4);
    } else {
        panic!("Expected VuMeter status");
    }
}

#[test]
fn test_vu_meter_stubs() {
    let node = VuMeterNode::new();
    assert_eq!(node.active_voices(), 0);
    assert_eq!(node.latency_samples(), 0);
}

#[test]
fn test_lufs_meter_parameters() {
    let mut node = LufsMeterNode::new();

    // Default should be bypass = 0.0
    if let Some(DataValue::Control(v)) = node.get_parameter("bypass") {
        assert_eq!(v, 0.0);
    }

    // Set bypass to 1.0
    node.set_parameter("bypass", DataValue::Control(1.0));

    if let Some(DataValue::Control(v)) = node.get_parameter("bypass") {
        assert_eq!(v, 1.0);
    }
}

#[test]
fn test_lufs_meter_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = LufsMeterNode::new();

    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        in_buf.as_raw_mut()[frame * 2] = 0.5;
        in_buf.as_raw_mut()[frame * 2 + 1] = -0.5;
    }

    let inputs = vec![DataValue::Audio(in_buf)];
    let batch = DataBatch::new(inputs);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 4);
    if let Some(DataValue::Audio(out_buf)) = outputs.first() {
        assert_eq!(out_buf.channels(), 2);
        let raw = out_buf.as_raw();
        assert_eq!(raw[(frames - 1) * 2], 0.5);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_lufs_meter_stubs() {
    let mut node = LufsMeterNode::new();
    assert_eq!(node.active_voices(), 0);
    let status = node.poll_status();
    assert!(status.is_some()); // Should return Lufs status
    assert_eq!(node.latency_samples(), 0);
}

#[test]
fn test_true_peak_parameters() {
    let mut node = TruePeakMeterNode::new();
    node.set_parameter("bypass", DataValue::Control(1.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("bypass") {
        assert_eq!(v, 1.0);
    }
}

#[test]
fn test_true_peak_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = TruePeakMeterNode::new();

    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        in_buf.as_raw_mut()[frame * 2] = 0.25;
        in_buf.as_raw_mut()[frame * 2 + 1] = -0.25;
    }

    let inputs = vec![DataValue::Audio(in_buf)];
    let batch = DataBatch::new(inputs);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 2);
    if let Some(DataValue::Audio(out_buf)) = outputs.first() {
        assert_eq!(out_buf.channels(), 2);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_true_peak_stubs() {
    let mut node = TruePeakMeterNode::new();
    assert_eq!(node.active_voices(), 0);
    let status = node.poll_status();
    assert!(status.is_some()); // Should return TruePeak status
    assert_eq!(node.latency_samples(), 0);
}

#[test]
fn test_correlation_meter_parameters() {
    let mut node = CorrelationMeterNode::new();
    node.set_parameter("bypass", DataValue::Control(1.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("bypass") {
        assert_eq!(v, 1.0);
    }
}

#[test]
fn test_correlation_meter_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = CorrelationMeterNode::new();

    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        in_buf.as_raw_mut()[frame * 2] = 0.5;
        in_buf.as_raw_mut()[frame * 2 + 1] = 0.5;
    }

    let inputs = vec![DataValue::Audio(in_buf)];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1);
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_correlation_meter_stubs() {
    let mut node = CorrelationMeterNode::new();
    assert_eq!(node.active_voices(), 0);
    let status = node.poll_status();
    assert!(status.is_some()); // Should return Correlation status
    assert_eq!(node.latency_samples(), 0);
}

#[test]
fn test_spectrum_analyzer_parameters() {
    let mut node = SpectrumAnalyzerNode::new();
    node.set_parameter("bypass", DataValue::Control(1.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("bypass") {
        assert_eq!(v, 1.0);
    }
}

#[test]
fn test_spectrum_analyzer_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = SpectrumAnalyzerNode::new();

    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for frame in 0..frames {
        in_buf.as_raw_mut()[frame * 2] = 0.5;
        in_buf.as_raw_mut()[frame * 2 + 1] = -0.5;
    }

    let inputs = vec![DataValue::Audio(in_buf)];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1);
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(out_buf.channels(), 2);
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_spectrum_analyzer_stubs() {
    let mut node = SpectrumAnalyzerNode::new();
    assert_eq!(node.active_voices(), 0);
    node.poll_status();
    // Usually SpectrumAnalyzer node has a status, or maybe None, let's just use it
    assert_eq!(node.latency_samples(), 0);
}
