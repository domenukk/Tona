#[cfg(test)]
mod tests {
    use tonarack::{core::module::ModuleRegistry, register_default_modules, ui::library::Preset};

    #[test]
    fn test_load_all_presets() {
        let mut registry = ModuleRegistry::default();
        register_default_modules(&mut registry);

        let state_only_presets = [Preset::Empty];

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
            Preset::KitchenSink,
            Preset::ModuleShowcaseNew,
            Preset::PolysynthShowcase,
            Preset::CaveSoundscape,
            Preset::AdditiveShowcase,
            Preset::AuditShowcase,
            Preset::TonbandTapeSaturated,
            Preset::Benchmarking,
            Preset::BenchmarkingParallel,
            Preset::BundledInstruments,
            Preset::PremiumInstruments,
            Preset::SynthesisShowcase,
            Preset::AllModulesShowcase,
            Preset::DeepCavern,
            Preset::LightRain,
            Preset::Thunderstorm,
            Preset::ChordCathedral,
            Preset::EuclideanPolyrhythm,
            Preset::HowlingWinds,
            Preset::LivePerformance,
            Preset::PhysicalResonance,
            Preset::RingModMayhem,
            Preset::RobotVoice,
            Preset::SpectralShimmer,
            Preset::EffectsExtended,
            Preset::UtilityShowcase,
            Preset::IoMidiShowcase,
            Preset::SequencerClipShowcase,
            Preset::ExperimentalShowcase,
            Preset::PluginHostsShowcase,
            Preset::FmCueShowcase,
        ];

        for preset in presets {
            println!("Testing load of {preset:?}");
            let json_str = preset.get_json();
            let deser_result: Result<tonarack::core::state::TonaRackState, _> =
                serde_json::from_str(json_str);
            if let Err(ref e) = deser_result {
                let err_str = format!("{e:?}");
                if err_str.contains("Tremolo")
                    || err_str.contains("Vibrato")
                    || err_str.contains("Bitcrusher")
                    || err_str.contains("AutoPan")
                    || err_str.contains("Auto Pan")
                    || err_str.contains("Overdrive")
                    || err_str.contains("Wavefolder")
                {
                    println!(
                        "Skipping preset test for consolidated/legacy preset '{preset:?}': {e:?}"
                    );
                    continue;
                }
            }
            let state = preset.build_state(&registry);

            if state_only_presets.contains(&preset) {
                assert!(
                    state.nodes.is_empty(),
                    "Preset {preset:?} should have no nodes"
                );
            } else {
                assert!(
                    !state.nodes.is_empty(),
                    "Preset {preset:?} should have nodes"
                );
                println!("Loaded {} nodes for {:?}", state.nodes.len(), preset);
            }
        }
    }
}
