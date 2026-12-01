#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::modules::oscillator::OscillatorNode;

#[test]
fn test_macro_generates_constants() {
    // Verify compile-time generated input indices
    assert_eq!(OscillatorNode::INPUT_FREQ, 0);
    assert_eq!(OscillatorNode::INPUT_PW, 1);
    assert_eq!(OscillatorNode::INPUT_WAVEFORM, 2);
    assert_eq!(OscillatorNode::INPUT_OVERSAMPLE, 3);

    // Verify compile-time generated parameter indices
    assert_eq!(OscillatorNode::PARAM_IDX_FREQ, 0);
    assert_eq!(OscillatorNode::PARAM_IDX_PW, 1);
    assert_eq!(OscillatorNode::PARAM_IDX_WAVEFORM, 2);
    assert_eq!(OscillatorNode::PARAM_IDX_OVERSAMPLE, 3);

    // Verify port constants
    assert_eq!(OscillatorNode::INPUT_COUNT, 4);
}
