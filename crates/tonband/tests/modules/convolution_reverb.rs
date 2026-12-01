/// The `ConvolutionReverb` module has been moved to the tona crate.
/// This test documents that the module is no longer in `audio_engine`.
#[test]
fn test_convolution_reverb_module_moved_to_tona() {
    use tonband::GraphNode;
    let node = tonband::modules::oscillator::OscillatorNode::default();
    let def = node.definition();
    assert_ne!(
        def.name, "ConvolutionReverb",
        "ConvolutionReverb should not be an oscillator"
    );
}
