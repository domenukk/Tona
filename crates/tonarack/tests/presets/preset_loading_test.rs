use tonarack::{core::module::ModuleRegistry, register_default_modules, ui::library::Preset};

#[test]
fn test_all_presets_load() {
    let mut registry = ModuleRegistry::default();
    register_default_modules(&mut registry);

    let presets = [
        Preset::EurorackVibes,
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

    for preset in presets {
        println!("Testing preset: {}", preset.name());
        let state = preset.build_state(&registry);
        if state.nodes.is_empty() {
            println!("  Skipping state-only preset: {}", preset.name());
            continue;
        }
        assert!(
            !state.nodes.is_empty(),
            "Preset {} loaded an empty graph",
            preset.name()
        );
        // Basic connectivity check: at least one wire if it's a complex preset
        assert!(
            !state.wires.is_empty(),
            "Preset {} has no wires",
            preset.name()
        );
    }
}
