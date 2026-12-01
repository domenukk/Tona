use tonband::{
    graph::GraphNode,
    modules::random::{RandomMode, RandomNode},
};

use crate::harness::TestHarness;

#[test]
fn test_random_node_modes() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = RandomNode::default();

    // S&H Test
    node.set_parameter(
        "mode",
        harness.create_control(RandomMode::SampleAndHold as i32 as f32),
    );
    let sh_trig = harness.create_audio(&[0.0, 1.0, 0.0, 0.0, 1.0, 0.0], 1);
    let sh_in = harness.create_audio(&[0.1, 0.2, 0.3, 0.4, 0.5, 0.6], 1);
    let outputs = harness.process(&mut node, vec![sh_in, sh_trig], 6);
    let data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(data[1], 0.2, "Sample & Hold missing trigger at frame 1");
    assert_eq!(data[4], 0.5, "Sample & Hold missing trigger at frame 4");

    // Perlin Noise Test
    node.set_parameter(
        "mode",
        harness.create_control(RandomMode::PerlinNoise as i32 as f32),
    );
    node.set_parameter("rate", harness.create_control(100.0));
    let outputs = harness.process(&mut node, vec![], 1000);
    assert!(!TestHarness::is_silent(&outputs[0]), "Perlin Noise silent");

    // Turing Machine Test
    node.set_parameter(
        "mode",
        harness.create_control(RandomMode::TuringMachine as i32 as f32),
    );
    node.set_parameter("prob", harness.create_control(0.0));
    node.set_parameter("length", harness.create_control(2.0));
    let tm_trig = harness.create_audio(&[1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0], 1);
    let outputs = harness.process(&mut node, vec![harness.create_control(0.0), tm_trig], 8);
    TestHarness::get_audio_data(&outputs[0]);
    assert!(
        !TestHarness::is_silent(&outputs[0]),
        "Turing Machine silent"
    );
}
