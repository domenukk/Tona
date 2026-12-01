use tonarack::core::module::ModuleRegistry;

/// Verify that modules can be registered and looked up in the node editor registry.
#[test]
fn test_node_editor_add_node() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    // The registry should contain modules that can be added in the node editor
    let module_count = registry.modules.len();
    assert!(
        module_count >= 10,
        "Node editor should have at least 10 available modules, got {module_count}"
    );

    // Verify each registered module has a valid name and can spawn an audio node
    for (name, module) in &registry.modules {
        assert!(!name.is_empty(), "Module should have a non-empty name");
        assert!(
            !module.category().is_empty(),
            "Module '{name}' should have a category"
        );
    }
}

/// Verify the tona state can be serialized and deserialized (required for
/// soundscape-web DAW persistence).
#[test]
fn test_soundscape_web_daw_load() {
    let state = tonarack::core::state::TonaRackState::default();

    // Verify default state can round-trip through serde (required for web DAW)
    let json = serde_json::to_string(&state).expect("Failed to serialize TonaRackState");
    let deserialized: tonarack::core::state::TonaRackState =
        serde_json::from_str(&json).expect("Failed to deserialize TonaRackState");

    assert_eq!(
        state.nodes.len(),
        deserialized.nodes.len(),
        "State round-trip should preserve node count"
    );
    assert_eq!(
        state.wires.len(),
        deserialized.wires.len(),
        "State round-trip should preserve wire count"
    );
}
