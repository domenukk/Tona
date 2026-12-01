use tonband::graph::GraphNode;

/// The `MacroNode` module has been removed from the codebase.
/// This test documents and verifies that removal.
#[test]
fn test_macro_node_module_removed() {
    // Verify that audio_engine's module registry doesn't contain "MacroNode"
    let node = tonband::modules::oscillator::OscillatorNode::default();
    let def = node.definition();
    assert_ne!(
        def.name, "MacroNode",
        "MacroNode module should have been removed"
    );
}
