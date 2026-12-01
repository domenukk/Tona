use tonband::{graph::GraphNode, modules::sampling_recorder::SamplingRecorderNode};

use crate::harness::TestHarness;

#[test]
fn test_sampling_recorder_default_and_definition() {
    let (producer, _consumer) = rtrb::RingBuffer::new(1024);
    let node = SamplingRecorderNode::new(producer);
    let def = node.definition();
    assert!(
        !def.name.is_empty(),
        "SamplingRecorderNode should have a non-empty name"
    );
    assert!(
        !def.inputs.is_empty(),
        "SamplingRecorderNode should have inputs"
    );
    assert!(
        !def.outputs.is_empty(),
        "SamplingRecorderNode should have outputs"
    );

    // Verify default field values
    assert!(
        (node.threshold - 0.01).abs() < f32::EPSILON,
        "Default threshold should be 0.01"
    );
    assert!(
        (node.max_samples - 0.0).abs() < f32::EPSILON,
        "Default max_samples should be 0.0 (unlimited)"
    );
}

#[test]
fn test_sampling_recorder_idle_does_not_record() {
    let mut harness = TestHarness::new();
    let (producer, consumer) = rtrb::RingBuffer::new(4096);
    let mut node = SamplingRecorderNode::new(producer);

    // In idle state, audio should pass through but not be recorded
    let frames = 128;
    let channels = 2;
    let input_data = vec![0.5f32; frames * channels];

    let input_buf = harness.create_audio(&input_data, channels);
    let outputs = harness.process(&mut node, vec![input_buf], frames);

    assert!(!outputs.is_empty(), "Should produce output");
    assert_eq!(
        consumer.slots(),
        0,
        "Should not record anything in idle state"
    );

    // Output should contain audio (passthrough)
    let data = TestHarness::get_audio_data(&outputs[0]);
    assert!(!data.is_empty(), "Output should contain audio data");
}

#[test]
fn test_sampling_recorder_force_start_records() {
    let mut harness = TestHarness::new();
    let (producer, mut consumer) = rtrb::RingBuffer::new(4096);
    let mut node = SamplingRecorderNode::new(producer);

    // Force start recording
    node.force_start();

    let frames = 64;
    let channels = 2;
    let total_samples = frames * channels;
    let input_data = vec![0.42f32; total_samples];

    let input_buf = harness.create_audio(&input_data, channels);
    let outputs = harness.process(&mut node, vec![input_buf], frames);

    assert!(!outputs.is_empty(), "Should produce output");
    assert_eq!(
        consumer.slots(),
        total_samples,
        "Should record all samples after force_start"
    );

    // Verify recorded data matches input
    for i in 0..total_samples {
        let recorded = consumer.peek().unwrap();
        assert!(
            (recorded - 0.42).abs() < f32::EPSILON,
            "Recorded sample {i} should match input"
        );
        consumer.pop().unwrap();
    }
}

#[test]
fn test_sampling_recorder_arm_and_threshold() {
    let mut harness = TestHarness::new();
    let (producer, consumer) = rtrb::RingBuffer::new(4096);
    let mut node = SamplingRecorderNode::new(producer);

    // Arm the recorder
    node.arm();

    // Send audio below threshold — should not start recording
    let frames = 64;
    let channels = 2;
    let quiet_data = vec![0.005f32; frames * channels]; // below default 0.01

    let input_buf = harness.create_audio(&quiet_data, channels);
    let quiet_outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_ne!(quiet_outputs.len(), 0);
    assert_eq!(consumer.slots(), 0, "Should not record below threshold");

    // Send audio above threshold — should start recording
    let loud_data = vec![0.5f32; frames * channels];
    let input_buf = harness.create_audio(&loud_data, channels);
    let loud_outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_ne!(loud_outputs.len(), 0);
    assert_eq!(
        consumer.slots(),
        frames * channels,
        "Should record after exceeding threshold"
    );
}

#[test]
fn test_sampling_recorder_stop() {
    let (producer, _consumer) = rtrb::RingBuffer::new(1024);
    let mut node = SamplingRecorderNode::new(producer);

    node.force_start();
    node.stop();

    // Check that state transitions work
    // After stop, the metrics should reflect not recording
    assert!(
        !node
            .metrics
            .is_recording
            .load(core::sync::atomic::Ordering::Relaxed),
        "After stop, is_recording should be false"
    );
}
