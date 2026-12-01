#[cfg(not(target_arch = "wasm32"))]
use tonband::modules::au::AuNode;

use crate::harness::TestHarness;

#[test]
fn test_au_node_instantiation() {
    let mut harness = TestHarness::new();
    let mut node = AuNode::default();

    let frames = 100;
    let input_data: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.1).sin()).collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), frames);
}
