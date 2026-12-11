use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

use tonarack::core::module::ModuleRegistry;

/// Modules whose spawned audio node cannot be port-checked against its doc page.
///
/// `CLAP Host` spawns an unloaded `ClapNode` whose audio ports come from the loaded
/// plugin; `docs/modules/clap_host.md` documents the engine `ClapHostNode` ports, which
/// `scripts/check_modules.py` verifies instead.
const PORT_CHECK_SKIPPED_MODULES: [&str; 3] = ["Oversample", "Mult", "CLAP Host"];

fn name_to_key(name: &str) -> String {
    if name == "AudioInput" || name == "Audio Input" {
        return "audio_in".to_string();
    }
    if name == "SandboxedVst3" {
        return "vst3".to_string();
    }
    if name == "Tape Vibe" {
        return "tape_effect".to_string();
    }
    if name == "AudioUnit" {
        return "au".to_string();
    }
    if name == "Note to Freq" {
        return "midi_utilities".to_string();
    }
    if name == "Tuning Fork" {
        return "tuning_node".to_string();
    }
    if name == "Granular Sampler" {
        return "granular".to_string();
    }
    if name == "Multi-Tap Delay" {
        return "multitap_delay".to_string();
    }
    if name == "Lo-Fi Deck" {
        return "lofi_deck".to_string();
    }
    if name == "Hi-Hat Synth" {
        return "hihat_synth".to_string();
    }
    if name == "DJ Isolator EQ" {
        return "dj_eq".to_string();
    }
    if name == "DJ Stems Auto Duck" {
        return "dj_stems_auto".to_string();
    }
    if name == "DJ Timecode Decoder" {
        return "dj_timecode".to_string();
    }
    if name == "Mid/Side" {
        return "mid_side".to_string();
    }
    if name == "Tona" {
        return "tonalang".to_string();
    }
    let mut result = String::new();
    let mut prev_is_upper_or_sep = true;
    for c in name.chars() {
        if c.is_uppercase() {
            if !prev_is_upper_or_sep {
                result.push('_');
            }
            result.push(c.to_ascii_lowercase());
            prev_is_upper_or_sep = true;
        } else if c == ' ' || c == '-' || c == '_' {
            result.push('_');
            prev_is_upper_or_sep = true;
        } else {
            result.push(c);
            prev_is_upper_or_sep = false;
        }
    }
    result
}

#[test]
fn test_documentation_integrity() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest_docs = manifest_dir.join("../../docs/modules");
    let docs_dir = if manifest_docs.is_dir() {
        manifest_docs
    } else {
        Path::new("docs/modules").to_path_buf()
    };
    let mut doc_files = HashSet::new();

    for entry in fs::read_dir(&docs_dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "md") {
            let file_stem = path.file_stem().unwrap().to_str().unwrap().to_string();
            if file_stem != "README"
                && file_stem != "architecture"
                && file_stem != "external_source"
                && file_stem != "euclidean"
                && file_stem != "core"
                && file_stem != "effects"
                && file_stem != "external_midi_source"
                && file_stem != "expression_map"
                && file_stem != "vibrato"
                && file_stem != "filter_selection"
                && file_stem != "wfs"
                && file_stem != "true_peak_meter"
                && file_stem != "dmx_out"
                && file_stem != "osc_out"
                && file_stem != "shm_out"
                && file_stem != "video_out"
                && file_stem != "net_dsp"
                && file_stem != "drum_rack"
                && file_stem != "note_to_frequency"
                && file_stem != "dj_stem_mixer"
                && file_stem != "sequencer"
                && file_stem != "spatial_3d"
            {
                doc_files.insert(file_stem);
            }
        }
    }

    let mut modules: Vec<_> = registry.modules.values().collect();
    modules.sort_by_key(|m| m.name());
    let mut errors = Vec::new();

    for module in modules {
        let name = module.name();
        let key = name_to_key(name);

        if !doc_files.contains(&key) {
            errors.push(format!(
                "Module '{name}' missing doc file docs/modules/{key}.md"
            ));
            continue;
        }
        doc_files.remove(&key);

        if PORT_CHECK_SKIPPED_MODULES.contains(&name) {
            continue;
        }

        let node = module.spawn_audio_node();
        let def = node.definition();

        let doc_path = docs_dir.join(format!("{key}.md"));
        let content = fs::read_to_string(&doc_path).unwrap();

        let mut doc_inputs = HashMap::new();
        let mut doc_outputs = HashMap::new();

        let mut current_section = None;
        for line in content.lines() {
            let line = line.trim();
            if line.starts_with("## Inputs") {
                current_section = Some("inputs");
            } else if line.starts_with("## Outputs") {
                current_section = Some("outputs");
            } else if line.starts_with("## ") {
                current_section = None;
            } else if let Some(section) = current_section
                && let Some(stripped) = line.strip_prefix("- **`")
                && let Some(end_quote) = stripped.find("`**:")
            {
                let port_name = &stripped[..end_quote];
                let desc = stripped[end_quote + 4..].trim();
                if section == "inputs" {
                    doc_inputs.insert(port_name.to_string(), desc.to_string());
                } else {
                    doc_outputs.insert(port_name.to_string(), desc.to_string());
                }
            }
        }

        for port in &def.inputs {
            let first_trailing_digit = port
                .name
                .chars()
                .rev()
                .take_while(char::is_ascii_digit)
                .count();
            let doc_key = if first_trailing_digit > 0 {
                let split_idx = port.name.len() - first_trailing_digit;
                let base = &port.name[..split_idx];
                let base = base.strip_suffix('_').unwrap_or(base);
                format!("{base}_")
            } else {
                port.name.clone()
            };

            if doc_inputs.contains_key(&port.name) {
                let doc_desc = doc_inputs.remove(&port.name).unwrap();
                if !port.documentation.starts_with(&doc_desc) {
                    errors.push(format!(
                        "Module '{}' input port '{}' doc description mismatch: doc='{}', port_doc='{}'",
                        name, port.name, doc_desc, port.documentation
                    ));
                }
            } else if doc_inputs.contains_key(&doc_key) {
                let doc_desc = doc_inputs.remove(&doc_key).unwrap();
                if !port.documentation.starts_with(&doc_desc) {
                    errors.push(format!(
                        "Module '{}' input port '{}' doc description mismatch: doc='{}', port_doc='{}'",
                        name, port.name, doc_desc, port.documentation
                    ));
                }
            } else if !doc_key.ends_with('_') {
                errors.push(format!(
                    "Module '{}' missing doc for input port '{}'",
                    name, port.name
                ));
            }
        }
        if !doc_inputs.is_empty() {
            errors.push(format!(
                "Module '{}' doc has extra input ports: {:?}",
                name,
                doc_inputs.keys()
            ));
        }

        for port in &def.outputs {
            if port.name.starts_with("node_") {
                continue; // Dynamic automation port e.g. for Arranger
            }
            let first_trailing_digit = port
                .name
                .chars()
                .rev()
                .take_while(char::is_ascii_digit)
                .count();
            let doc_key = if first_trailing_digit > 0 {
                let split_idx = port.name.len() - first_trailing_digit;
                let base = &port.name[..split_idx];
                let base = base.strip_suffix('_').unwrap_or(base);
                format!("{base}_")
            } else {
                port.name.clone()
            };

            if doc_outputs.contains_key(&port.name) {
                let doc_desc = doc_outputs.remove(&port.name).unwrap();
                if !port.documentation.starts_with(&doc_desc) {
                    errors.push(format!(
                        "Module '{}' output port '{}' doc description mismatch: doc='{}', port_doc='{}'",
                        name, port.name, doc_desc, port.documentation
                    ));
                }
            } else if doc_outputs.contains_key(&doc_key) {
                let doc_desc = doc_outputs.get(&doc_key).unwrap();
                if !port.documentation.starts_with(doc_desc) {
                    errors.push(format!(
                        "Module '{}' output port '{}' doc description mismatch: doc='{}', port_doc='{}'",
                        name, port.name, doc_desc, port.documentation
                    ));
                }
            } else if !doc_key.ends_with('_') {
                errors.push(format!(
                    "Module '{}' missing doc for output port '{}'",
                    name, port.name
                ));
            }
        }
        if !doc_outputs.is_empty() {
            errors.push(format!(
                "Module '{}' doc has extra output ports: {:?}",
                name,
                doc_outputs.keys()
            ));
        }
    }

    if !doc_files.is_empty() {
        errors.push(format!(
            "Stale doc files found in docs/modules/: {doc_files:?}"
        ));
    }
    assert!(
        errors.is_empty(),
        "Documentation integrity errors:\n{}",
        errors.join("\n")
    );

    for module in registry.modules.values() {
        let name = module.name();
        let doc = module.documentation();
        assert!(
            !doc.trim().is_empty(),
            "Module '{name}' has empty documentation()"
        );
        assert!(
            !doc.trim().starts_with("docs/modules/"),
            "Module '{name}' documentation() returned a raw file path instead of markdown content: '{doc}'"
        );
        let short = tonarack::ui::context_menu::extract_short_description(doc);
        assert_ne!(
            short, "No description available.",
            "Module '{name}' produced 'No description available.' in +Module menu"
        );
        assert!(
            !short.starts_with("docs/modules/")
                && !Path::new(&short)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md")),
            "Module '{name}' short description in +Module menu is a raw file path: '{short}'"
        );
    }
}
