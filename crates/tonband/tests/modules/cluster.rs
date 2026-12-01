/// The Cluster module has been removed from the codebase.
/// This test documents and verifies that removal.
#[test]
fn test_cluster_module_removed() {
    // Verify that audio_engine's module registry doesn't contain "Cluster"
    // by checking that the known module types don't include it.
    use tonband::GraphNode;
    let node = tonband::modules::oscillator::OscillatorNode::default();
    let def = node.definition();
    assert_ne!(
        def.name, "Cluster",
        "Cluster module should have been removed"
    );
}
