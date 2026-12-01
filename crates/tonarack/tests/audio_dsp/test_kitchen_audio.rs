/// Verify that the `KitchenSink` preset can be built without panicking.
#[test]
fn test_kitchen_sink_audio() {
    use tonarack::{core::module::ModuleRegistry, ui::library::Preset};

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let state = Preset::KitchenSink.build_state(&registry);
    assert!(
        !state.nodes.is_empty(),
        "KitchenSink preset should produce a non-empty node graph"
    );
    assert!(
        !state.wires.is_empty(),
        "KitchenSink preset should have connections between nodes"
    );
}
