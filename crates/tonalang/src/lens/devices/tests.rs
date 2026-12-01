use super::*;

#[test]
fn test_classify_module_category_separates_drums_dynamics_and_effects_from_synths() {
    assert_eq!(classify_module_category("NoiseGate"), "Dynamics");
    assert_eq!(classify_module_category("OscOut"), "Effect");
    assert_eq!(classify_module_category("Mixer"), "Effect");
    assert_eq!(classify_module_category("SnareSynth"), "Drum");
    assert_eq!(classify_module_category("HiHatSynth"), "Drum");
    assert_eq!(classify_module_category("ClapSynth"), "Drum");
    assert_eq!(classify_module_category("KickSynth"), "Drum");
    assert_eq!(classify_module_category("Noise"), "Synth");
    assert_eq!(classify_module_category("PolySynth"), "Synth");
    assert_eq!(classify_module_category("Comping"), "Utility");
    assert_eq!(classify_module_category("CvGate"), "Utility");
    assert_eq!(classify_module_category("Arranger"), "Utility");
    assert_eq!(classify_module_category("AudioClip"), "Utility");
    assert_eq!(classify_module_category("DjDeck"), "Utility");
    assert_eq!(classify_module_category("CueMix"), "Utility");

    let catalog = get_module_library_catalog();
    let find_cat = |name: &str| {
        catalog
            .iter()
            .find(|entry| entry.canonical_name == name)
            .map(|entry| entry.category.as_str())
    };
    assert_eq!(find_cat("NoiseGate"), Some("Dynamics"));
    assert_eq!(find_cat("OscOut"), Some("Effect"));
    assert_eq!(find_cat("Mixer"), Some("Effect"));
    assert_eq!(find_cat("SnareSynth"), Some("Drum"));
    assert_eq!(find_cat("HiHatSynth"), Some("Drum"));
    assert_eq!(find_cat("ClapSynth"), Some("Drum"));
    assert_eq!(find_cat("Comping"), Some("Utility"));
    assert_eq!(find_cat("CvGate"), Some("Utility"));
    assert_eq!(find_cat("Arranger"), Some("Utility"));

    for entry in &catalog {
        assert!(
            !entry.description.starts_with('#'),
            "Module {} description still starts with '#': {}",
            entry.canonical_name,
            entry.description
        );
        assert!(
            !entry
                .parameters
                .iter()
                .any(|p| p.name == "in_signal" || p.name == "signal_in"),
            "Module {} parameters still contain audio routing port in_signal/signal_in",
            entry.canonical_name
        );
    }
}

#[test]
fn test_clean_catalog_description_strips_leading_markdown_heading_and_preserves_summary() {
    let raw = "# Amplifier Module\n\nThe Amplifier module provides gain and pan.";
    assert_eq!(
        clean_catalog_description(raw),
        "The Amplifier module provides gain and pan."
    );
    assert_eq!(clean_catalog_description("# Heading Only"), "Heading Only");
}

#[test]
fn test_is_pure_signal_or_bus_port_excludes_in_signal_and_signal_in() {
    let catalog = get_module_library_catalog();
    let amp = catalog
        .iter()
        .find(|e| e.canonical_name == "Amplifier")
        .expect("Amplifier entry");
    assert!(
        !amp.parameters
            .iter()
            .any(|p| p.name == "in_signal" || p.name == "signal_in")
    );
}
