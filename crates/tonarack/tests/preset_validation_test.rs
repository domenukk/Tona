use std::{
    fs,
    path::{Path, PathBuf},
};

fn resolve_presets_dir() -> PathBuf {
    let local = Path::new("assets/presets");
    if local.is_dir() {
        local.to_path_buf()
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/presets")
    }
}

#[test]
fn test_presets_mandatory_ports() {
    let presets_dir = resolve_presets_dir();
    assert!(presets_dir.exists(), "Presets directory not found!");

    let mut failures = Vec::new();

    for entry in fs::read_dir(presets_dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_file() && path.extension().is_some_and(|e| e == "json") {
            let filename = path.file_name().unwrap().to_string_lossy().into_owned();
            if filename == "benchmarking.json"
                || filename == "physical_resonance.json"
                || filename == "spectral_shimmer.json"
                || filename == "euclidean_polyrhythm.json"
            {
                continue;
            }

            let json_str = fs::read_to_string(&path).unwrap();
            let v: serde_json::Value = match serde_json::from_str(&json_str) {
                Ok(val) => val,
                Err(e) => {
                    failures.push(format!("{filename}: Invalid JSON ({e})"));
                    continue;
                }
            };

            let Some(nodes) = v.get("nodes").and_then(|n| n.as_object()) else {
                continue;
            };

            let mut mixer_ids = Vec::new();
            for (id, node_data) in nodes {
                let is_mixer = node_data
                    .get("state")
                    .and_then(|s| s.get("type"))
                    .and_then(|t| t.as_str())
                    == Some("Mixer");
                if is_mixer {
                    mixer_ids.push(id.clone());
                }
            }

            if mixer_ids.is_empty() {
                continue;
            }

            let Some(wires) = v.get("wires").and_then(|w| w.as_array()) else {
                failures.push(format!("{filename}: Has Mixers but NO wires!"));
                continue;
            };

            for mixer_id in &mixer_ids {
                let has_in0 = wires.iter().any(|wire| {
                    let dest_node = wire.get("dest_node").and_then(|n| n.as_str());
                    let dest_port = wire.get("dest_port").and_then(|p| p.as_str());
                    dest_node == Some(mixer_id) && dest_port == Some("in0")
                });

                if !has_in0 {
                    failures.push(format!(
                        "{filename}: Mixer {mixer_id} is missing mandatory port 'in0'"
                    ));
                }
            }
        }
    }

    if !failures.is_empty() {
        println!("Preset Validation Failed:");
        for f in &failures {
            println!("  - {f}");
        }
        panic!("Mandatory ports missing in presets!");
    }
}

#[test]
fn test_eurorack_vibes_no_unconnected_nodes_no_multi_cable_ports_contiguous_mixer_ins() {
    let path = resolve_presets_dir().join("eurorack_vibes.json");
    let json_str = fs::read_to_string(&path).expect("eurorack_vibes.json must exist");
    let v: serde_json::Value = serde_json::from_str(&json_str).expect("valid JSON");

    let nodes = v
        .get("nodes")
        .and_then(|n| n.as_object())
        .expect("nodes object");
    let wires = v
        .get("wires")
        .and_then(|w| w.as_array())
        .expect("wires array");

    // 1. Every node must be connected to at least one wire
    for (node_id, node_data) in nodes {
        let is_connected = wires.iter().any(|w| {
            w.get("source_node").and_then(|n| n.as_str()) == Some(node_id)
                || w.get("dest_node").and_then(|n| n.as_str()) == Some(node_id)
        });
        let node_type = node_data
            .get("state")
            .and_then(|s| s.get("type"))
            .and_then(|t| t.as_str())
            .unwrap_or("Unknown");
        assert!(
            is_connected,
            "Node {node_id} ({node_type}) in eurorack_vibes.json is unconnected!"
        );
    }

    // 2. Strictly 1 cable per port on both source outputs and target inputs
    let mut source_ports = std::collections::HashSet::new();
    let mut dest_ports = std::collections::HashSet::new();
    for wire in wires {
        let src = (
            wire.get("source_node")
                .and_then(|n| n.as_str())
                .unwrap()
                .to_string(),
            wire.get("source_port")
                .and_then(|p| p.as_str())
                .unwrap()
                .to_string(),
        );
        let dst = (
            wire.get("dest_node")
                .and_then(|n| n.as_str())
                .unwrap()
                .to_string(),
            wire.get("dest_port")
                .and_then(|p| p.as_str())
                .unwrap()
                .to_string(),
        );
        assert!(
            source_ports.insert(src.clone()),
            "Multiple cables connected to source output port {:?} in eurorack_vibes.json",
            src
        );
        assert!(
            dest_ports.insert(dst.clone()),
            "Multiple cables connected to target input port {:?} in eurorack_vibes.json",
            dst
        );
    }

    // 3. Mixer audio inputs must be contiguously wired from in0..in{k-1}
    for (node_id, node_data) in nodes {
        let is_mixer = node_data
            .get("state")
            .and_then(|s| s.get("type"))
            .and_then(|t| t.as_str())
            == Some("Mixer");
        if is_mixer {
            let mut connected_lanes: Vec<usize> = wires
                .iter()
                .filter(|w| w.get("dest_node").and_then(|n| n.as_str()) == Some(node_id))
                .filter_map(|w| w.get("dest_port").and_then(|p| p.as_str()))
                .filter_map(|p| {
                    let digits = p.strip_prefix("in")?;
                    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    Some(digits.parse::<usize>().expect("valid mixer lane index"))
                })
                .collect();
            connected_lanes.sort_unstable();
            let expected: Vec<usize> = (0..connected_lanes.len()).collect();
            assert_eq!(
                connected_lanes, expected,
                "Mixer {node_id} inputs must be contiguously wired from in0, got {connected_lanes:?}"
            );
        }
    }
}

#[test]
fn test_m16_5_all_presets_known_in_range_parameters_and_physical_resonance_wiring() {
    let presets_dir = resolve_presets_dir();
    for entry in fs::read_dir(&presets_dir).unwrap() {
        let path = entry.unwrap().path();
        if !path.is_file() || path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let filename = path.file_name().unwrap().to_string_lossy().into_owned();
        let v: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let Some(nodes) = v.get("nodes").and_then(|n| n.as_object()) else {
            continue;
        };
        for (id, node_data) in nodes {
            let Some(state) = node_data.get("state").and_then(|s| s.as_object()) else {
                continue;
            };
            let node_type = state.get("type").and_then(|t| t.as_str()).unwrap_or("");
            assert_ne!(
                node_type, "All-Pass",
                "{filename}: node {id} must use canonical 'AllPass' state type"
            );
            if node_type == "Poly Synth" {
                for legacy_key in ["detune", "mix", "res"] {
                    assert!(
                        !state.contains_key(legacy_key),
                        "{filename}: Poly Synth {id} contains legacy key '{legacy_key}'"
                    );
                }
            }
            if node_type == "Resonator"
                && let Some(b) = state.get("brightness").and_then(serde_json::Value::as_f64)
            {
                assert!(
                    (0.0..=1.0).contains(&b),
                    "{filename}: Resonator {id} brightness {b} out of [0.0, 1.0]"
                );
            }
        }
    }

    let pr: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(presets_dir.join("physical_resonance.json")).unwrap(),
    )
    .unwrap();
    let seq_tracks = pr["nodes"]["a9bada41-04a8-4190-8bf5-1e0d0b1096ab"]["state"]["sequencer_data"]
        ["patterns"]
        .as_array()
        .expect("Universal Sequencer patterns tracks array");
    for track_idx in [0usize, 1usize] {
        let notes = seq_tracks[track_idx][0]["notes"]
            .as_array()
            .expect("pattern notes");
        assert!(
            !notes.is_empty(),
            "physical_resonance.json track {track_idx} must have notes"
        );
    }
    let wires = pr["wires"].as_array().expect("wires array");
    assert!(
        !wires.iter().any(|w| {
            w.get("source_node").and_then(|s| s.as_str())
                == Some("8364d966-46c5-4378-beb8-3ab3a86acc52")
                && w.get("dest_node").and_then(|s| s.as_str())
                    == Some("8d407e28-f1dc-46d2-b1b7-436102ca9b18")
                && w.get("dest_port").and_then(|s| s.as_str()) == Some("freq")
        }),
        "physical_resonance.json must not wire Delay out to Resonator freq"
    );
}

#[test]
fn test_m16_5_modules_have_typed_state_and_restore_knob_preserves_default() {
    use audio_engine::graph::DataValue;
    use bevy::prelude::*;
    use tonarack::{
        audio::graph::NodeId,
        core::{
            module::ModuleRegistry,
            state::{NodeData, NodeMetadata, TonaRackState},
        },
        ui::widgets::knob::{Knob, restore_knob_values},
    };
    use uuid::Uuid;

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let typed_modules = [
        "Chord Resonator",
        "Clap Synth",
        "Codec Loss",
        "Hi-Hat Synth",
        "Kick Synth",
        "Lo-Fi Deck",
        "Logic Gate",
        "Markov Sequencer",
        "Multiband Transient",
        "Multi-Tap Delay",
        "Phase Distortion",
        "Snare Synth",
        "Soft Clipper",
        "Subharmonic",
        "Turing Machine",
        "Upward Compressor",
        "Vector Synth",
    ];
    for name in typed_modules {
        let module = registry
            .get(name)
            .unwrap_or_else(|| panic!("Missing {name}"));
        let state = module.default_state();
        assert_ne!(
            state.module_name(),
            "Empty",
            "Module '{name}' must not use () EmptyState"
        );
    }

    let mut app = App::new();
    let mut tonarack_state = TonaRackState::default();
    let node_uuid = Uuid::new_v4();
    let mut state = registry.get("Chord Resonator").unwrap().default_state();
    state.set_parameter("decay", DataValue::Control(6.5));
    tonarack_state.nodes.insert(
        node_uuid,
        NodeData {
            state,
            name: None,
            position: Vec2::ZERO,
            metadata: NodeMetadata::new(),
            group_id: None,
        },
    );
    app.insert_resource(tonarack_state);
    app.add_systems(Update, restore_knob_values);

    let node_entity = app.world_mut().spawn(NodeId(node_uuid)).id();
    let knob_entity = app
        .world_mut()
        .spawn((
            Knob {
                param_name: "decay".to_string(),
                label: "Decay".to_string(),
                min: 0.05,
                max: 10.0,
                value: 2.0,
                effective_value: 2.0,
                default_value: 2.0,
            },
            vut::widgets::encoder::EncoderState {
                min: 0.05,
                max: 10.0,
                current: 2.0,
                state_key: None,
            },
            ChildOf(node_entity),
        ))
        .id();

    app.update();
    let knob = app.world().get::<Knob>(knob_entity).unwrap();
    assert!((knob.value - 6.5).abs() < 1e-5);
    assert!(
        (knob.default_value - 2.0).abs() < 1e-5,
        "restore_knob_values must preserve factory default_value (2.0), got {}",
        knob.default_value
    );
}
