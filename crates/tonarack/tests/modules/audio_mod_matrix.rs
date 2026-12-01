use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::audio_mod_matrix::AudioModMatrixNode,
};

const MATRIX_CHANNELS: usize = 16;
const SAMPLE_RATE_HZ: f32 = 44_100.0;
const STEREO_CHANNELS: usize = 2;
const TEST_FRAMES: usize = 64;
const GAIN_M0_0: f32 = 2.0;
const GAIN_M15_15: f32 = 0.5;
const GAIN_UNITY: f32 = 1.0;
const TEST_SIGNAL_L: f32 = 0.5;
const TEST_SIGNAL_R: f32 = -0.5;

#[test]
fn test_audio_mod_matrix_parameters() {
    let mut node = AudioModMatrixNode::default();

    node.set_parameter("m0_0", DataValue::Control(GAIN_M0_0));
    if let Some(DataValue::Control(v)) = node.get_parameter("m0_0") {
        assert_eq!(v, GAIN_M0_0);
    } else {
        panic!("Failed to get m0_0 parameter");
    }

    node.set_parameter("m15_15", DataValue::Control(GAIN_M15_15));
    if let Some(DataValue::Control(v)) = node.get_parameter("m15_15") {
        assert_eq!(v, GAIN_M15_15);
    } else {
        panic!("Failed to get m15_15 parameter");
    }
}

#[test]
fn test_audio_mod_matrix_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(SAMPLE_RATE_HZ, STEREO_CHANNELS, 0);
    context.transport = &transport;

    let mut node = AudioModMatrixNode::default();

    // Route input 1 to output 2 (m1_0 means input 1 -> output 2)
    node.set_parameter("m1_0", DataValue::Control(GAIN_UNITY));

    let mut audio_in1 = pool.get_audio_buffer(TEST_FRAMES, STEREO_CHANNELS);
    for frame in 0..TEST_FRAMES {
        audio_in1.as_raw_mut()[frame * STEREO_CHANNELS] = TEST_SIGNAL_L;
        audio_in1.as_raw_mut()[frame * STEREO_CHANNELS + 1] = TEST_SIGNAL_R;
    }

    let mut inputs: Vec<DataValue> = (0..MATRIX_CHANNELS).map(|_| DataValue::None).collect();
    inputs[0] = DataValue::Audio(audio_in1);

    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, TEST_FRAMES, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), MATRIX_CHANNELS, "Expected 16 outputs");

    // Output 2 should have audio matching routed input 1
    let out2 = outputs.remove(1);
    if let DataValue::Audio(out_buf) = out2 {
        assert_eq!(
            out_buf.channels(),
            STEREO_CHANNELS,
            "Expected 2 output channels"
        );
        let raw = out_buf.as_raw();
        assert!(raw.len() >= TEST_FRAMES * STEREO_CHANNELS);
        assert!((raw[0] - TEST_SIGNAL_L).abs() < 1e-5);
        assert!((raw[1] - TEST_SIGNAL_R).abs() < 1e-5);
    } else {
        panic!("Output 2 is not audio");
    }
}

#[test]
fn test_audio_mod_matrix_metadata_and_reset() {
    let mut node = AudioModMatrixNode::default();
    node.set_parameter("m0_0", DataValue::Control(GAIN_M0_0));
    let active_voices = node.active_voices();
    let latency_samples = node.latency_samples();
    assert_eq!(active_voices, 0);
    assert_eq!(latency_samples, 0);
    node.reset();
    assert_eq!(
        node.get_parameter("m0_0"),
        Some(DataValue::Control(GAIN_M0_0))
    );
}
