#[cfg(test)]
mod tests {
    use std::{
        fs::{self, File},
        io::Write,
    };

    use tonarack::{
        core::{module::ModuleRegistry, state::TonaRackState},
        ui::library::Preset,
    };

    fn create_registry() -> ModuleRegistry {
        let mut registry = ModuleRegistry::default();
        tonarack::register_default_modules(&mut registry);
        // SAFETY: Registering safe metadata types for preset serialization/deserialization.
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
        registry
    }

    #[test]
    fn export_presets_to_json() {
        let registry = create_registry();
        let temp_dir = tempfile::tempdir().expect("create temp dir for export_presets_to_json");
        let presets_dir = temp_dir.path();

        let presets = vec![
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
            Preset::KitchenSink,
            Preset::ModuleShowcaseNew,
            Preset::PolysynthShowcase,
            Preset::CaveSoundscape,
            Preset::AdditiveShowcase,
            Preset::AuditShowcase,
            Preset::TonbandTapeSaturated,
        ];

        for preset in presets {
            let name = preset.name().to_lowercase().replace(' ', "_");
            let path = presets_dir.join(format!("{name}.json"));

            let state = preset.build_state(&registry);
            assert!(
                !state.nodes.is_empty(),
                "Preset {name} must build a non-empty state"
            );

            let json = serde_json::to_string_pretty(&state).unwrap();
            let mut file = File::create(&path).unwrap();
            file.write_all(json.as_bytes()).unwrap();

            let roundtrip_str = fs::read_to_string(&path).unwrap();
            let roundtrip = TonaRackState::from_json_with_registry(&roundtrip_str, &registry)
                .unwrap_or_else(|e| panic!("Roundtrip deserialization failed for {name}: {e}"));
            assert_eq!(roundtrip.nodes.len(), state.nodes.len());
        }

        assert!(
            fs::metadata(presets_dir.join("kitchen_sink.json"))
                .unwrap()
                .len()
                > 0,
            "KitchenSink preset export must produce a non-empty file"
        );
    }
}
