#[cfg(feature = "std")]
use tonband::{graph::GraphNode, modules::spectral::SpectralNode};

#[cfg(feature = "std")]
use crate::harness::TestHarness;

#[cfg(feature = "std")]
#[test]
fn test_spectral_node() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = SpectralNode::default();

    node.set_parameter("mix", harness.create_control(1.0));

    // Constant signal
    let input_data = vec![0.5; 2048];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut node, vec![input_buf], 2048);
    // Since FFT/IFFT has latency/windowing, it might take a while to produce output.
    // We just check it's not crashing and produces *something*.
    assert_ne!(outputs.len(), 0);
}

#[cfg(feature = "std")]
#[test]
fn test_spectral_freeze() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = SpectralNode::default();

    node.set_parameter("mix", harness.create_control(1.0));
    node.set_parameter("freeze", harness.create_control(0.0));

    // Feed a constant signal to fill buffer
    let input_data = vec![0.5; 2048];
    let input_buf = harness.create_audio(&input_data, 1);

    harness.process(&mut node, vec![input_buf], 2048);

    // Now freeze
    node.set_parameter("freeze", harness.create_control(1.0));

    // Feed silence
    let silent_data = vec![0.0; 2048];
    let silent_buf = harness.create_audio(&silent_data, 1);

    let outputs_frozen = harness.process(&mut node, vec![silent_buf], 2048);

    // Output should NOT be silent because it's frozen
    assert!(!TestHarness::is_silent(&outputs_frozen[0]));
}

#[cfg(feature = "std")]
#[test]
fn test_spectral_delay() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = SpectralNode::default();

    node.set_parameter("mix", harness.create_control(1.0));
    node.set_parameter("delay_mix", harness.create_control(1.0));
    node.set_parameter("delay_feedback", harness.create_control(0.5));

    // Feed a burst
    let mut input_data = vec![0.0; 2048];
    for item in input_data.iter_mut().take(100) {
        *item = 1.0;
    }
    let input_buf = harness.create_audio(&input_data, 1);

    harness.process(&mut node, vec![input_buf], 2048);

    // Feed silence and check for repetitions
    let silent_data = vec![0.0; 2048];
    let silent_buf = harness.create_audio(&silent_data, 1);

    let outputs2 = harness.process(&mut node, vec![silent_buf], 2048);

    // Output 2 should have some signal due to delay
    assert!(!TestHarness::is_silent(&outputs2[0]));
}

#[cfg(feature = "std")]
#[test]
fn test_spectral_gating() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = SpectralNode::default();

    node.set_parameter("mix", harness.create_control(1.0));
    node.set_parameter("gate_threshold", harness.create_control(0.9)); // High threshold

    // Feed a low amplitude signal (below threshold)
    let input_data = vec![0.1; 256];

    // Process multiple blocks to let smoother settle
    let mut outputs = Vec::new();
    for _ in 0..100 {
        let input_buf = harness.create_audio(&input_data, 1);
        outputs = harness.process(&mut node, vec![input_buf], 256);
    }

    // Output should be silent or at least very low compared to input if gated
    let output_data = TestHarness::get_audio_data(&outputs[0]);
    let max_amp = output_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max_amp < 0.01, "Signal not gated: max amp {max_amp}");
}
