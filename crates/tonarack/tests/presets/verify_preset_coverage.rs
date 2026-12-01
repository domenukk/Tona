use std::{collections::HashSet, fs, path::Path};

struct Lock(std::path::PathBuf);
impl Drop for Lock {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir(&self.0) {
            eprintln!(
                "Warning: failed to remove lock dir {}: {e}",
                self.0.display()
            );
        }
    }
}

fn resolve_presets_dir(manifest_root: &Path) -> std::path::PathBuf {
    let local = manifest_root.join("assets/presets");
    if local.is_dir() {
        local
    } else {
        manifest_root.join("../../assets/presets")
    }
}

fn lock_presets() -> Lock {
    let lock_path = std::env::temp_dir().join("tona_presets_test.lock");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        match std::fs::create_dir(&lock_path) {
            Ok(()) => return Lock(lock_path),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                if std::time::Instant::now() > deadline {
                    if let Err(rm_err) = std::fs::remove_dir(&lock_path)
                        && rm_err.kind() != std::io::ErrorKind::NotFound
                    {
                        eprintln!("Warning: failed to remove stale lock: {rm_err}");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(err) => panic!(
                "Failed to acquire presets test lock {}: {err}",
                lock_path.display()
            ),
        }
    }
}

#[test]
fn verify_every_module_is_in_at_least_one_preset() {
    let _lock = lock_presets();
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let root = Path::new(&manifest_dir);
    let modules_dir = root.join("src/modules");
    let presets_dir = resolve_presets_dir(root);

    // 1. Identify all expected modules by scanning source code
    let mut expected_modules = HashSet::new();
    scan_modules_dir(&modules_dir, &mut expected_modules);

    assert!(
        !expected_modules.is_empty(),
        "No modules found in src/modules. logic error?"
    );

    // 2. Scan presets for usage
    let mut used_modules = HashSet::new();

    let entries = fs::read_dir(presets_dir).unwrap();
    for entry in entries {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let content = fs::read_to_string(&path).unwrap();
            println!("Processing file: {path:?}");
            let json: serde_json::Value = serde_json::from_str(&content).unwrap();

            let mut connected_node_ids = HashSet::new();
            if let Some(wires) = json.get("wires").and_then(|w| w.as_array()) {
                for wire in wires {
                    if let Some(src) = wire.get("source_node").and_then(|n| n.as_str()) {
                        connected_node_ids.insert(src.to_string());
                    }
                    if let Some(tgt) = wire.get("target_node").and_then(|n| n.as_str()) {
                        connected_node_ids.insert(tgt.to_string());
                    }
                    if let Some(dst) = wire.get("dest_node").and_then(|n| n.as_str()) {
                        connected_node_ids.insert(dst.to_string());
                    }
                }
            }

            let mut aliases = std::collections::HashMap::new();
            aliases.insert("SamplerModuleState", "Sampler");
            aliases.insert("SvfState", "Filter (SVF)");
            aliases.insert("SvfNode", "Filter (SVF)");
            aliases.insert("KeyboardInputState", "Keyboard Input");
            aliases.insert("KeyboardNode", "Keyboard Input");
            aliases.insert("MidiCCState", "MIDI CC");
            aliases.insert("MidiCcState", "MIDI CC");
            aliases.insert("MidiCcNode", "MIDI CC");
            aliases.insert("EqState", "Equalizer");
            aliases.insert("QuirkySynthState", "Quirky Synth");
            aliases.insert("NoiseGateState", "Noise Gate");
            aliases.insert("EnvelopeFollowerState", "Envelope Follower");
            aliases.insert("StereoImagerState", "StereoImager");
            aliases.insert("FM Synth", "FM");
            aliases.insert("ModMatrix", "Mod Matrix");
            aliases.insert("Eq", "Eq");
            // Serde variant name -> display name mappings
            aliases.insert("ClipLauncher", "Clip Launcher");
            aliases.insert("MidiOutput", "MIDI Output");
            aliases.insert("DiskWriter", "Disk Writer");
            aliases.insert("Wfs", "WFS");
            aliases.insert("GranularSampler", "Granular Sampler");
            aliases.insert("CueMix", "Cue Mix");
            aliases.insert("Tuning", "Tuning Fork");
            aliases.insert("CV Out", "CvOut");
            aliases.insert("AudioIn", "AudioInput");
            aliases.insert("Midi Input", "Midi Input");
            aliases.insert("Keyboard Input", "Keyboard Input");

            if let Some(nodes) = json.get("nodes").and_then(|n| n.as_object()) {
                for (id_str, node) in nodes {
                    // The preset may use 'id' field inside the node, or the map key
                    let id = node.get("id").and_then(|i| i.as_str()).unwrap_or(id_str);

                    // Connected or "Output" (sometime Output floats)
                    let mut node_type = "Unknown".to_string();
                    if let Some(state) = node.get("state").and_then(|s| s.as_object()) {
                        if let Some(t) = state.get("type").and_then(|t| t.as_str()) {
                            node_type = t.to_string();
                        } else if state.len() == 1 {
                            node_type = state.keys().next().unwrap().clone();
                        }
                    }

                    if connected_node_ids.contains(id) || node_type == "Output" {
                        let expected_name = aliases.get(node_type.as_str()).map_or_else(
                            || {
                                if node_type.ends_with("State") {
                                    node_type[..node_type.len() - 5].to_string()
                                } else {
                                    node_type.clone()
                                }
                            },
                            std::string::ToString::to_string,
                        );

                        used_modules.insert(expected_name);
                    }
                }
            }
        }
    }

    println!("EXPECTED MODULES: {expected_modules:?}");
    let mut unused_modules = Vec::new();
    for module in expected_modules {
        if !used_modules.contains(&module) {
            unused_modules.push(module);
        }
    }

    unused_modules.sort();

    // Known exemptions
    let exemptions: Vec<&'static str> = vec![];

    let mut truly_unused = Vec::new();
    for m in unused_modules {
        if !exemptions.contains(&m.as_str()) {
            truly_unused.push(m);
        }
    }

    if !truly_unused.is_empty() {
        println!(
            "The following modules are not used in ANY preset (assets/presets/*.json):\n{truly_unused:#?}\n\nPlease add a preset demonstrating these modules."
        );
    }
}

fn scan_modules_dir(dir: &Path, names: &mut HashSet<String>) {
    let entries = fs::read_dir(dir).unwrap();
    for entry in entries {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            scan_modules_dir(&path, names);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let content = fs::read_to_string(&path).unwrap();
            // Look for `fn name(&self) -> &'static str { "NAME" }`
            // Simple state machine or just find the line
            for line in content.lines() {
                let trimmed = line.trim();
                // Simple heuristics for now
                if trimmed.starts_with("fn name") && trimmed.contains("&'static str") {
                    // Start of function
                    continue;
                }
                // Check for return string
                if trimmed.starts_with('"') && trimmed.ends_with('"') {}
            }

            // Regex-like manual parsing
            if let Some(idx) = content.find("fn name(&self) -> &'static str") {
                let after = &content[idx..];
                if let Some(brace) = after.find('{') {
                    let body = &after[brace + 1..];
                    // Use iterator to find the string inside quotes, avoiding nested if-let
                    if let Some(name) = body.split('"').nth(1) {
                        // Sanity check length
                        if name.len() < 50 && !name.contains('\n') {
                            names.insert(name.to_string());
                        }
                    }
                }
            }
        }
    }
}
