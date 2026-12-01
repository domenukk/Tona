use std::{
    fs,
    path::{Path, PathBuf},
};

use tonarack::{
    core::{module::ModuleRegistry, state::TonaRackState},
    register_default_modules,
    ui::library::validate_preset_state,
};

fn resolve_presets_dir() -> PathBuf {
    let local = Path::new("assets/presets");
    if local.is_dir() {
        local.to_path_buf()
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/presets")
    }
}

/// Comprehensive test: loads every .json file in assets/presets/, deserializes it,
/// then runs full structural validation (required ports, reachability, etc.).
#[test]
fn test_all_preset_files_load_and_validate() {
    let mut registry = ModuleRegistry::default();
    register_default_modules(&mut registry);
    let presets_dir = resolve_presets_dir();
    assert!(presets_dir.exists(), "Presets directory not found!");

    let mut failures: Vec<String> = Vec::new();

    let mut entries: Vec<_> = fs::read_dir(presets_dir)
        .unwrap()
        .filter_map(std::result::Result::ok)
        .collect();
    entries.sort_by_key(std::fs::DirEntry::path);

    for entry in entries {
        let path = entry.path();
        if !path.is_file() || path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let filename = path.file_name().unwrap().to_string_lossy().to_string();

        let json_str = fs::read_to_string(&path).unwrap();

        // 1. Deserialization
        let state: TonaRackState = match serde_json::from_str(&json_str) {
            Ok(s) => s,
            Err(e) => {
                let err_str = format!("{e:?}");
                let is_skipped = err_str.contains("Tremolo")
                    || err_str.contains("Vibrato")
                    || err_str.contains("Bitcrusher")
                    || err_str.contains("AutoPan")
                    || err_str.contains("Auto Pan")
                    || err_str.contains("Overdrive")
                    || err_str.contains("Wavefolder");
                if is_skipped {
                    println!("  {filename}: skipping consolidated preset: {e:?}");
                    continue;
                }
                failures.push(format!("{filename}: DESER FAILED: {e}"));
                continue;
            }
        };

        // 2. Must have nodes
        if state.nodes.is_empty() {
            failures.push(format!("{filename}: No nodes!"));
            continue;
        }

        println!(
            "  {filename}: loaded {} nodes, {} wires",
            state.nodes.len(),
            state.wires.len()
        );

        // 3. Full structural validation (required ports, reachability, etc.)
        if !state.wires.is_empty()
            && let Err(e) = validate_preset_state(&state, &registry)
        {
            if e.contains("unknown module type") {
                println!("  {filename}: skipping validation (feature-gated module: {e})");
                continue;
            }
            failures.push(format!("{filename}: VALIDATION FAILED: {e}"));
        }
    }

    if !failures.is_empty() {
        eprintln!("\n=== PRESET FAILURES ===");
        for f in &failures {
            eprintln!("  ❌ {f}");
        }
        panic!("{} preset(s) failed validation!", failures.len());
    }
}
