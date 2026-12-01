use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::performance_fx::PerformanceFxNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_performance_fx_parameters() {
    let mut node = PerformanceFxNode::default();

    let params = [
        ("stutter", 1.0),
        ("tape_stop", 1.0),
        ("bitcrush", 1.0),
        ("filter_sweep", 1.0),
        ("avalanche", 0.5),
        ("reverse", 1.0),
        ("stutter_div", 2.0),
    ];

    for (name, val) in params {
        node.set_parameter(name, DataValue::Control(val));
        if let Some(DataValue::Control(v)) = node.get_parameter(name) {
            assert_eq!(v, val, "Parameter {name} mismatch");
        } else {
            panic!("Failed to get parameter {name}");
        }
    }
}

#[test]
fn test_performance_fx_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = PerformanceFxNode::default();

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    for _ in 0..5 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5), // in
            create_control_input(0.0),                 // stutter
            create_control_input(0.0),                 // tape_stop
            create_control_input(0.0),                 // bitcrush
            create_control_input(0.0),                 // filter_sweep
            create_control_input(0.0),                 // avalanche
            create_control_input(0.0),                 // reverse
            create_control_input(2.0),                 // stutter_div
        ];
        let batch = DataBatch::new(inputs);
        let outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
        let out_buf = expect_audio_output(&outputs, 0, frames, channels);
        assert_eq!(out_buf.len(), frames * channels);
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_performance_fx_mock_methods() {
    let mut node = PerformanceFxNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
