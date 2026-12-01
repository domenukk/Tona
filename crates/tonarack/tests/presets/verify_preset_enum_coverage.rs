use std::{collections::HashSet, fs, path::Path};

#[test]
fn verify_all_json_presets_are_in_enum() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let root = Path::new(&manifest_dir);
    // Presets are located in the assets directory at the workspace root.
    // In tests, CARGO_MANIFEST_DIR is crates/tonarack, so we need to go up to the workspace root.
    let workspace_root = root.parent().unwrap().parent().unwrap();
    let presets_dir = workspace_root.join("assets/presets");

    println!("Checking presets in: {presets_dir:?}");

    let entries = fs::read_dir(presets_dir).unwrap();
    let mut json_files = HashSet::new();
    for entry in entries {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let file_name = path.file_name().unwrap().to_str().unwrap().to_string();
            json_files.insert(file_name);
        }
    }

    // List of files we expect to be handled by the enum
    // This list should match the variants in Preset enum
    let expected_files = [
        "bundled_instruments.json",
        "premium_instruments.json",
        "eurorack_vibes.json",
        "bass_face.json",
        "generative_dream.json",
        "duophonic_lead.json",
        "drone_scape.json",
        "techno_rumble.json",
        "glitch_garden.json",
        "ethereal_pad.json",
        "lead_screamer.json",
        "noise_industrial.json",
        "cyberpunk_bass.json",
        "heavenly_chords.json",
        "kitchen_sink.json",
        "module_showcase_new.json",
        "polysynth_showcase.json",
        "cave_soundscape.json",
        "additive_showcase.json",
        "audit_showcase.json",
        "tonband_tape_saturated.json",
        "benchmarking.json",
        "benchmarking_parallel.json",
        "synthesis_showcase.json",
        "all_modules_showcase.json",
        "deep_cavern.json",
        "light_rain.json",
        "thunderstorm.json",
        "chord_cathedral.json",
        "euclidean_polyrhythm.json",
        "howling_winds.json",
        "live_performance.json",
        "physical_resonance.json",
        "ring_mod_mayhem.json",
        "robot_voice.json",
        "spectral_shimmer.json",
        "effects_extended.json",
        "utility_showcase.json",
        "io_midi_showcase.json",
        "sequencer_clip_showcase.json",
        "experimental_showcase.json",
        "plugin_hosts_showcase.json",
        "fm_cue_showcase.json",
    ];

    let mut missing_files = Vec::new();
    for file in &json_files {
        if !expected_files.contains(&file.as_str()) {
            missing_files.push(file.clone());
        }
    }

    let mut extra_expected = Vec::new();
    for file in &expected_files {
        if !json_files.contains(*file) {
            extra_expected.push(file.to_string());
        }
    }

    assert!(
        !(!missing_files.is_empty() || !extra_expected.is_empty()),
        "Preset enum coverage mismatch!\nFiles in assets/presets/ but not in expected list (and likely missing from Preset enum):\n{missing_files:#?}\n\nFiles in expected list but not in assets/presets/:\n{extra_expected:#?}"
    );
}
