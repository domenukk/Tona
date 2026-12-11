use std::{collections::BTreeSet, path::Path};

/// Modules in `crates/tonband/src/modules/` that do not have a direct 1:1 file in `crates/tonarack/src/modules/`.
const AUDIO_ENGINE_UI_EXEMPTIONS: &[&str] = &[
    "ara",                  // CXX bridge, not a standalone UI panel
    "ara_plugin",           // Work in progress, no UI yet
    "comping",              // Missing UI counterpart
    "cv_gate",              // Hardware CV/Gate node, no dedicated UI panel
    "dmx_out",              // Hardware DMX lighting output node, no dedicated UI panel
    "drum_circuits", // Directory containing individual circuit modules (kick_synth, snare_synth, hihat_synth, clap_synth)
    "drum_rack",     // Rack container module, managed via studio rack UI
    "exciter",       // DSP mastering module, no dedicated UI panel
    "expression_map_node", // Internal engine mapping, no UI counterpart
    "external_midi_source", // Missing UI counterpart
    "external_source", // Temporarily exempt until UI module is created
    "high_pass",     // DSP processing module, integrated into filter selection UI
    "live_looper_mix", // Sub-component of live_looper, not a standalone UI module
    "loudness_finalizer", // DSP mastering finalizer node, no dedicated UI panel
    "lv2",           // Missing UI counterpart
    "macro_rack",    // Rack macro container node, managed via studio rack UI
    "metronome",     // Global transport metronome node, no dedicated UI panel
    "net_dsp",       // Missing UI counterpart or internal
    "osc_out",       // Network OSC output node, no dedicated UI panel
    "plugin_host_common", // Shared infrastructure for plugin hosts, not a node
    "registry",      // Internal engine registry helper, not a node
    "sallen_key",    // DSP filter topology node, integrated into filter selection
    "shm",           // Shared-memory transport helper
    "shm_sink",      // Internal shared-memory sink node, no dedicated UI panel
    "spatial",       // Temporarily exempt until UI module is created
    "spatial_3d",    // Spatial 3D binaural emitter DSP node, no dedicated UI panel yet
    "spectral_balancer", // DSP mastering module, no dedicated UI panel
    "tuning_helpers", // Shared tuning utilities, not a node
    "video_out",     // Video output node, no dedicated UI panel
    "voice_manager", // Shared voice allocation, not a node
    "wasm_dsp_state", // Serialization-only state, always compiled for preset deserialization
];

fn map_audio_to_ui_module_name(module: &str) -> &str {
    match module {
        "sequencer" => "universal_sequencer",
        "effects_processor" => "effects",
        "multiband_comp" => "multiband_compressor",
        _ => module,
    }
}

fn assert_exemption_hygiene(audio_modules: &[String], ui_modules: &[String]) {
    let mut seen_exemptions = BTreeSet::new();
    for &exemption in AUDIO_ENGINE_UI_EXEMPTIONS {
        assert!(
            seen_exemptions.insert(exemption),
            "Duplicate entry `{exemption}` in `AUDIO_ENGINE_UI_EXEMPTIONS`"
        );
    }

    let stale_exemptions: Vec<&str> = AUDIO_ENGINE_UI_EXEMPTIONS
        .iter()
        .copied()
        .filter(|exemption| ui_modules.iter().any(|ui| ui == exemption))
        .collect();
    assert!(
        stale_exemptions.is_empty(),
        "The following exemptions already exist in `crates/tonarack/src/modules/` and must be removed from `AUDIO_ENGINE_UI_EXEMPTIONS`:\n{stale_exemptions:#?}"
    );

    let nonexistent_exemptions: Vec<&str> = AUDIO_ENGINE_UI_EXEMPTIONS
        .iter()
        .copied()
        .filter(|exemption| !audio_modules.iter().any(|audio| audio == exemption))
        .collect();
    assert!(
        nonexistent_exemptions.is_empty(),
        "The following exemptions do not exist in `crates/tonband/src/modules/` and must be removed from `AUDIO_ENGINE_UI_EXEMPTIONS`:\n{nonexistent_exemptions:#?}"
    );
}

#[test]
fn verify_all_audio_engine_modules_have_ui_counterparts() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
        .unwrap_or_else(|_var_err| env!("CARGO_MANIFEST_DIR").to_string());
    let root = Path::new(&manifest_dir);
    let audio_modules_dir = root.parent().unwrap().join("tonband/src/modules");
    let ui_modules_dir = root.join("src/modules");

    assert!(
        audio_modules_dir.exists(),
        "Audio engine modules directory not found at {audio_modules_dir:?}"
    );
    assert!(
        ui_modules_dir.exists(),
        "UI modules directory not found at {ui_modules_dir:?}"
    );

    let audio_modules = get_module_names(&audio_modules_dir);
    let ui_modules = get_module_names(&ui_modules_dir);
    assert_exemption_hygiene(&audio_modules, &ui_modules);

    let mut missing_modules = Vec::new();
    for module in &audio_modules {
        if AUDIO_ENGINE_UI_EXEMPTIONS.contains(&module.as_str())
            || module.ends_with("_tests")
            || module.ends_with("_test")
            || Path::new(module)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("inc"))
        {
            continue;
        }

        if !ui_modules.contains(module) {
            let mapped_name = map_audio_to_ui_module_name(module.as_str());
            if !ui_modules.iter().any(|ui| ui == mapped_name) {
                missing_modules.push(module.clone());
            }
        }
    }

    assert!(
        missing_modules.is_empty(),
        "The following audio_engine modules are missing a UI counterpart in `src/modules`:\n{missing_modules:#?}\n\nExisting UI modules:\n{ui_modules:#?}"
    );
}

#[test]
fn verify_all_tona_module_tests_are_wired_without_path_overrides() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
        .unwrap_or_else(|_var_err| env!("CARGO_MANIFEST_DIR").to_string());
    let root = Path::new(&manifest_dir);
    let modules_rs_path = root.join("tests/module_suite.rs");
    let modules_mod_path = root.join("tests/modules/mod.rs");
    let modules_test_dir = root.join("tests/modules");

    let modules_rs = std::fs::read_to_string(&modules_rs_path).unwrap();
    let path_attr_count = modules_rs
        .lines()
        .filter(|line| line.trim().starts_with("#[path"))
        .count();
    assert_eq!(
        path_attr_count, 0,
        "`tests/module_suite.rs` must not contain `#[path = ...]` overrides (found {path_attr_count})"
    );

    let modules_mod = std::fs::read_to_string(&modules_mod_path).unwrap();
    assert!(
        !modules_mod.contains("#[path"),
        "`tests/modules/mod.rs` must not contain `#[path = ...]` overrides"
    );

    let test_files = get_module_names(&modules_test_dir);
    let mut unwired = Vec::new();
    for stem in &test_files {
        let pub_decl = format!("pub mod {stem};");
        let priv_decl = format!("mod {stem};");
        let is_declared = modules_mod.lines().any(|line| {
            let trimmed = line.trim();
            !trimmed.starts_with("//") && (trimmed == pub_decl || trimmed == priv_decl)
        });
        if !is_declared {
            unwired.push(stem.clone());
        }
    }
    assert!(
        unwired.is_empty(),
        "The following test files in `crates/tonarack/tests/modules/` are not wired in `tests/modules/mod.rs`:\n{unwired:#?}"
    );
}

fn get_module_names(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let entries = std::fs::read_dir(dir).unwrap();

    for entry in entries {
        let entry = entry.unwrap();
        let path = entry.path();

        if path.is_file() || path.is_dir() {
            if path.is_file() && path.extension().and_then(|s| s.to_str()) != Some("rs") {
                continue;
            }
            if let Some(stem) = path.file_stem() {
                let stem_str = stem.to_string_lossy();
                if stem_str == "mod" {
                    continue;
                }
                names.push(stem_str.into_owned());
            }
        }
    }
    names.sort();
    names.dedup();
    names
}
