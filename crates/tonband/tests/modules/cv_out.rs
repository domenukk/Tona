use tonband::{graph::GraphNode, modules::cv_out::ControlVoltageOutNode};

use crate::harness::TestHarness;

#[test]
fn test_cv_out_linear() {
    let mut harness = TestHarness::new();
    let mut cv_out = ControlVoltageOutNode::default();

    cv_out.set_parameter("min_voltage", harness.create_control(0.0));
    cv_out.set_parameter("max_voltage", harness.create_control(5.0));
    cv_out.set_parameter("interface_max_voltage", harness.create_control(10.0));
    cv_out.set_parameter("mode", harness.create_control(0.0)); // Linear

    let frames = 100;
    let input_data: Vec<f32> = (0..frames).map(|i| i as f32 / frames as f32).collect();
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut cv_out, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let last_sample = data[data.len() - 1];
    assert!(
        (last_sample - 0.5).abs() < 0.01,
        "Expected ~0.5, got {last_sample}"
    );

    let first_sample = data[0];
    assert!(
        (first_sample - 0.0).abs() < 0.01,
        "Expected ~0.0, got {first_sample}"
    );
}

#[test]
fn test_cv_out_pitch_to_hz_volt() {
    let mut harness = TestHarness::new();
    let mut cv_out = ControlVoltageOutNode::default();

    cv_out.set_parameter("min_voltage", harness.create_control(0.0));
    cv_out.set_parameter("max_voltage", harness.create_control(5.0));
    cv_out.set_parameter("interface_max_voltage", harness.create_control(10.0));
    cv_out.set_parameter("mode", harness.create_control(1.0)); // PitchToHzVolt

    let frames = 100;
    let input_data = vec![0.5; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut cv_out, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let sample = data[0];
    // Expected: ~0.015_15
    assert!(
        (sample - 0.015_15).abs() < 0.001,
        "Expected ~0.015_15, got {sample}"
    );
}

#[test]
fn test_cv_out_frequency_to_volt_oct() {
    let mut harness = TestHarness::new();
    let mut cv_out = ControlVoltageOutNode::default();

    cv_out.set_parameter("min_voltage", harness.create_control(-10.0));
    cv_out.set_parameter("max_voltage", harness.create_control(10.0));
    cv_out.set_parameter("interface_max_voltage", harness.create_control(10.0));
    cv_out.set_parameter("base_frequency", harness.create_control(440.0));
    cv_out.set_parameter("mode", harness.create_control(2.0)); // FrequencyToVoltOct

    let frames = 100;
    // Test 440Hz -> 0V -> 0.0 digital
    let input_data = vec![0.021_021; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut cv_out, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let sample = data[0];
    assert!((sample - 0.0).abs() < 0.01, "Expected ~0.0, got {sample}");

    // Test 880Hz -> 1V -> 0.1 digital
    let input_data2 = vec![0.043_043; frames];
    let input_buf2 = harness.create_audio(&input_data2, 1);

    let outputs2 = harness.process(&mut cv_out, vec![input_buf2], frames);
    let data2 = TestHarness::get_audio_data(&outputs2[0]);

    let sample2 = data2[0];
    assert!((sample2 - 0.1).abs() < 0.01, "Expected ~0.1, got {sample2}");
}
