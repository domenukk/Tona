#![cfg(feature = "all_modules")]

use tonband::{graph::DataValue, modules::AudioInNode};

mod harness;
use harness::TestHarness;

#[test]
fn test_audio_in_fidelity() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AudioInNode::default();

    // Create some dummy data.
    let data = vec![0.1, 0.2, -0.1, -0.2];

    // Set the hardware input
    harness.hardware_input = Some(tonband::graph::AudioBuffer::from_pooled(
        tonband::buffer_pool::PooledBuffer::new(data.clone()),
        2,
    ));

    // Process 2 frames (4 samples total for stereo)
    let outputs = harness.process(&mut node, vec![], 2);

    // Verify the output
    assert_eq!(outputs.len(), 1);

    let output_data = match &outputs[0] {
        DataValue::Audio(buf) => buf.as_raw().to_vec(),
        _ => panic!("Expected audio output"),
    };

    // It should exactly match the input hardware buffer
    assert_eq!(
        output_data, data,
        "Output must match hardware input exactly"
    );

    // Test with no hardware input (disconnected / unavailable)
    harness.hardware_input = None;
    let outputs_no_hw = harness.process(&mut node, vec![], 2);
    assert_eq!(outputs_no_hw.len(), 1);

    match &outputs_no_hw[0] {
        DataValue::Audio(buf) => {
            assert!(
                buf.is_silent(),
                "Expected silent buffer when hardware input is missing"
            );
        }
        _ => panic!("Expected DataValue::Audio when hardware input is missing"),
    }
}
