use bevy::prelude::LinearRgba;
use tonarack::{
    core::state::{TonaRackState, WireData},
    ui::library::{Preset, sanitize_connections},
};
use uuid::Uuid;

#[test]
fn test_sanitize_duplicate_connections() {
    let mut state = TonaRackState::new_default();
    let src1 = Uuid::new_v4();
    let src2 = Uuid::new_v4();
    let dest = Uuid::new_v4();

    // Wire 1: Src1 -> Dest:In
    state.wires.push(WireData {
        source_node: src1,
        source_port: "out".to_string(),
        dest_node: dest,
        dest_port: "in".to_string(),
        color: LinearRgba::WHITE,
    });

    // Wire 2: Src2 -> Dest:In (DUPLICATE DESTINATION)
    state.wires.push(WireData {
        source_node: src2,
        source_port: "out".to_string(),
        dest_node: dest,
        dest_port: "in".to_string(), // Same port!
        color: LinearRgba::RED,
    });

    // Wire 3: Src1:mod_out -> Dest:Mod (Unique Source Port & Unique Dest Port)
    state.wires.push(WireData {
        source_node: src1,
        source_port: "mod_out".to_string(),
        dest_node: dest,
        dest_port: "mod".to_string(),
        color: LinearRgba::BLUE,
    });

    // Wire 4: Src1:out -> Dest:Aux (DUPLICATE SOURCE PORT Src1:out)
    state.wires.push(WireData {
        source_node: src1,
        source_port: "out".to_string(),
        dest_node: dest,
        dest_port: "aux".to_string(),
        color: LinearRgba::GREEN,
    });

    assert_eq!(state.wires.len(), 4, "Initial state should have 4 wires");

    sanitize_connections(&mut state);

    assert_eq!(state.wires.len(), 2, "Sanitized state should have 2 wires");

    // Verify we kept the unique ones (1 wire to 'in', 1 wire to 'mod', 0 wires to 'aux')
    let wires_to_in = state
        .wires
        .iter()
        .filter(|w| w.dest_port == "in" && w.dest_node == dest)
        .count();
    let wires_to_mod = state
        .wires
        .iter()
        .filter(|w| w.dest_port == "mod" && w.dest_node == dest)
        .count();
    let wires_to_aux = state
        .wires
        .iter()
        .filter(|w| w.dest_port == "aux" && w.dest_node == dest)
        .count();

    assert_eq!(wires_to_in, 1, "Should have exactly 1 wire to 'in'");
    assert_eq!(wires_to_mod, 1, "Should have exactly 1 wire to 'mod'");
    assert_eq!(
        wires_to_aux, 0,
        "Duplicate source port wire to 'aux' should be removed"
    );
}

#[test]
fn test_existing_presets_are_clean() {
    let presets = vec![
        Preset::BassFace,
        Preset::GenerativeDream,
        Preset::DuophonicLead,
        Preset::DroneScape,
        Preset::TechnoRumble,
        Preset::GlitchGarden,
        Preset::EtherealPad,
        Preset::LeadScreamer,
        Preset::NoiseIndustrial,
        Preset::CyberpunkBass,
        Preset::HeavenlyChords,
    ];

    let mut registry = tonarack::core::module::ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    // SAFETY: Registering safe metadata types for preset deserialization.
    unsafe {
        use serde_anymap::serdeany::RegistryBuilder;
        RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
        RegistryBuilder::register::<tonarack::core::metadata::FilePath>();
        RegistryBuilder::register::<tonarack::core::metadata::PluginState>();
        RegistryBuilder::register::<tonarack::core::metadata::IsCollapsed>();
        RegistryBuilder::register::<tonarack::core::metadata::IsBypassed>();
    }
    for module in registry.modules.values() {
        module.register_metadata();
    }

    for preset in presets {
        let mut state = preset.build_state(&registry);
        assert!(
            !state.nodes.is_empty(),
            "Preset '{}' must deserialize a non-empty graph",
            preset.name()
        );
        let initial_count = state.wires.len();

        sanitize_connections(&mut state);

        let final_count = state.wires.len();
        assert_eq!(
            initial_count,
            final_count,
            "Preset '{}' contained duplicate connections! (Removed {})",
            preset.name(),
            initial_count - final_count
        );
    }
}
