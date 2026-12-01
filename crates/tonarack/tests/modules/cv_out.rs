use audio_engine::{
    graph::{DataBatch, DataValue, GraphNode},
    modules::cv_out::ControlVoltageOutNode,
};

use crate::common::*;

#[test]
fn test_cv_out_parameters() {
    let mut node = ControlVoltageOutNode::default();

    node.set_parameter("min_voltage", DataValue::Control(1.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("min_voltage") {
        assert_eq!(v, 1.0);
    }

    node.set_parameter("max_voltage", DataValue::Control(6.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("max_voltage") {
        assert_eq!(v, 6.0);
    }

    node.set_parameter("interface_max_voltage", DataValue::Control(15.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("interface_max_voltage") {
        assert_eq!(v, 15.0);
    }

    node.set_parameter("base_frequency", DataValue::Control(880.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("base_frequency") {
        assert_eq!(v, 880.0);
    }

    node.set_parameter("mode", DataValue::Control(1.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("mode") {
        assert_eq!(v, 1.0);
    }
}

#[test]
fn test_cv_out_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = ControlVoltageOutNode::default();
    let frames = 64;

    node.mode = 0.0;
    node.min_voltage = 0.0;
    node.max_voltage = 5.0;
    node.interface_max_voltage = 10.0;

    let inputs = vec![create_control_input(1.0)];
    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, context.channels);

    assert!(
        (out_buf[0] - 0.5).abs() < 1e-4,
        "Expected 0.5 but got {}",
        out_buf[0]
    );

    let inputs = vec![create_control_input(0.0)];
    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, context.channels);

    assert!(
        (out_buf[0] - 0.0).abs() < 1e-4,
        "Expected 0.0 but got {}",
        out_buf[0]
    );
}

#[test]
fn test_cv_out_mocks() {
    let node = ControlVoltageOutNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);
}
