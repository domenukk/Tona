use tonband::{graph::GraphNode, modules::dj_eq::DjEqNode};

use crate::harness::TestHarness;

const FRAMES: usize = 128;

#[test]
fn test_dj_eq_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjEqNode::default();
    node.set_parameter("low", harness.create_control(0.5));
    node.set_parameter("mid", harness.create_control(0.5));
    node.set_parameter("high", harness.create_control(0.5));
    node.set_parameter("low_mid_freq", harness.create_control(250.0));
    node.set_parameter("mid_high_freq", harness.create_control(2500.0));

    // Process silence first to let filters settle
    for _ in 0..10 {
        let in_audio = harness.create_audio(&[0.0; FRAMES * 2], 2);
        let settling_output = harness.process(&mut node, vec![in_audio], FRAMES);
        assert!(
            !settling_output.is_empty(),
            "Process must return output during filter settling"
        );
    }

    let signal: Vec<f32> = (0..FRAMES * 2).map(|i| (i as f32 * 0.1).sin()).collect();
    let in_audio = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);

    // Unity gain (low=0.5, mid=0.5, high=0.5) should eventually pass through the signal
    // It might take some frames to align perfectly due to crossovers, but it shouldn't be silent.
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    println!("{:?}", &out_data[0..10]);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_dj_eq_kill() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjEqNode::default();
    node.set_parameter("low", harness.create_control(0.5));
    node.set_parameter("mid", harness.create_control(0.5));
    node.set_parameter("high", harness.create_control(0.5));
    node.set_parameter("low_mid_freq", harness.create_control(250.0));
    node.set_parameter("mid_high_freq", harness.create_control(2500.0));

    // Create an input signal with DC (low freq)
    let in_audio = harness.create_audio(&[1.0; FRAMES * 2], 2);

    // Kill all bands
    node.set_parameter("low", harness.create_control(0.0));
    node.set_parameter("mid", harness.create_control(0.0));
    node.set_parameter("high", harness.create_control(0.0));
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Output should be heavily attenuated
    let max_abs = out_data.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
    assert!(
        max_abs < 0.1,
        "Expected output to be near silence, max abs: {max_abs}"
    );
}
