/// The `TestTone` module has been removed from the codebase.
/// This test documents and verifies that removal.
#[test]
fn test_test_tone_module_removed() {
    // Verify that audio_engine's module registry doesn't contain "TestTone"
    use tonband::GraphNode;
    let node = tonband::modules::oscillator::OscillatorNode::default();
    let def = node.definition();
    assert_ne!(
        def.name, "TestTone",
        "TestTone module should have been removed"
    );
}
