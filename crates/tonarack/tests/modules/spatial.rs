use audio_engine::modules::spatial::{AmbisonicsEncodeNode, AtmosNode};
use tonarack::audio::graph::{DataBatch, DataValue, GraphNode};

use crate::common::{TestContextBuilder, create_audio_input, create_control_input};

#[test]
fn test_ambisonics_encode_parameters() {
    let mut node = AmbisonicsEncodeNode::default();

    node.set_parameter("azimuth", DataValue::Control(1.57));
    node.set_parameter("elevation", DataValue::Control(0.5));

    if let Some(DataValue::Control(v)) = node.get_parameter("azimuth") {
        assert!((v - 1.57).abs() < 0.01);
    } else {
        panic!("azimuth parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("elevation") {
        assert!((v - 0.5).abs() < 0.01);
    } else {
        panic!("elevation parameter not found");
    }
}

#[test]
fn test_ambisonics_encode_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = AmbisonicsEncodeNode::default();

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 1;

    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(0.0), // azimuth = front
        create_control_input(0.0), // elevation = level
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    // Output should be 4-channel Ambisonics B-format
    if let Some(DataValue::Audio(buf)) = outputs.first() {
        assert_eq!(buf.channels(), 4, "Ambisonics output should be 4 channels");
        let raw = buf.as_raw();
        let has_nonzero = raw.iter().any(|&s| s != 0.0);
        assert!(
            has_nonzero,
            "Ambisonics should produce non-silent output for non-silent input"
        );

        // All samples should be finite
        for &s in raw {
            assert!(s.is_finite(), "Ambisonics output should be finite");
        }
    } else {
        panic!("Expected audio output from Ambisonics encoder");
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_ambisonics_encode_azimuth_changes_xy() {
    let (mut pool, context) = TestContextBuilder::default().build();

    let frames = 64;

    // Front (azimuth = 0): X should be positive, Y should be near zero
    let mut node = AmbisonicsEncodeNode::default();
    node.activate(44100.0, frames);
    let inputs = vec![
        create_audio_input(frames, 1, 1.0),
        create_control_input(0.0), // azimuth = 0 (front)
        create_control_input(0.0),
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    if let Some(DataValue::Audio(buf)) = outputs.first() {
        let raw = buf.as_raw();
        // X channel (index 1 in each frame of 4)
        let x_val = raw[1]; // First frame, X channel
        let y_val = raw[2]; // First frame, Y channel
        assert!(
            x_val > 0.5,
            "Front azimuth X should be positive, got {x_val}"
        );
        assert!(
            y_val.abs() < 0.01,
            "Front azimuth Y should be ~0, got {y_val}"
        );
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_atmos_parameters() {
    let mut node = AtmosNode::default();

    node.set_parameter("x", DataValue::Control(1.0));
    node.set_parameter("y", DataValue::Control(2.0));
    node.set_parameter("z", DataValue::Control(3.0));

    if let Some(DataValue::Control(v)) = node.get_parameter("x") {
        assert_eq!(v, 1.0);
    } else {
        panic!("x parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("y") {
        assert_eq!(v, 2.0);
    } else {
        panic!("y parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("z") {
        assert_eq!(v, 3.0);
    } else {
        panic!("z parameter not found");
    }
}

#[test]
fn test_atmos_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = AtmosNode::default();

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 1;

    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(1.0), // x = front
        create_control_input(0.0), // y = center
        create_control_input(0.0), // z = level
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    if let Some(DataValue::Audio(buf)) = outputs.first() {
        assert_eq!(buf.channels(), 4, "Atmos output should be 4 channels");
        let raw = buf.as_raw();
        let has_nonzero = raw.iter().any(|&s| s != 0.0);
        assert!(has_nonzero, "Atmos should produce non-silent output");

        for &s in raw {
            assert!(s.is_finite(), "Atmos output should be finite");
        }
    } else {
        panic!("Expected audio output from Atmos");
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_atmos_origin_default_direction() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = AtmosNode::default();

    node.activate(44100.0, 64);

    let frames = 64;

    // At origin (0,0,0), should default to front direction
    let inputs = vec![
        create_audio_input(frames, 1, 1.0),
        create_control_input(0.0), // x = 0
        create_control_input(0.0), // y = 0
        create_control_input(0.0), // z = 0
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    if let Some(DataValue::Audio(buf)) = outputs.first() {
        let raw = buf.as_raw();
        // At origin, default direction is (1,0,0) = front
        let x_val = raw[1]; // X channel
        let y_val = raw[2]; // Y channel
        let z_val = raw[3]; // Z channel
        assert!(x_val > 0.5, "Origin default X should be positive");
        assert!(y_val.abs() < 0.01, "Origin default Y should be ~0");
        assert!(z_val.abs() < 0.01, "Origin default Z should be ~0");
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_spatial_mock_methods() {
    let mut node = AmbisonicsEncodeNode::default();

    node.activate(44100.0, 64);

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    node.reset();
    node.deactivate();
}
