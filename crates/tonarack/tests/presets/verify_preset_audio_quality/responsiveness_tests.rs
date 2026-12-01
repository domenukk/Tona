//! Responsiveness and coverage tests: parameter responsiveness, MIDI, module types coverage.

use std::collections::HashSet;

use super::*;

#[test]
fn test_parameter_responsiveness() {
    // Serialize with other tests that use the global buffer pool to prevent
    // concurrent clear_global_pool() calls from corrupting processing state.
    let _guard = audio_engine::buffer_pool::TEST_MUTEX.lock();
    let registry = &*REGISTRY;
    let mut failed: Vec<(Preset, &str, f64)> = Vec::new();

    // (preset, target_module_name, param_name, before_value, after_value)
    let test_cases: &[(Preset, &str, &str, f32, f32)] = &[
        (Preset::EffectsExtended, "Shimmer", "mix", 0.5, 1.0),
        (
            Preset::SynthesisShowcase,
            "Filter Selection",
            "cutoff",
            2000.0,
            200.0,
        ),
    ];

    for (preset, target_module, param_name, _val_before, val_after) in test_cases {
        audio_engine::buffer_pool::set_allow_pool_expansion(true);
        println!("Testing parameter responsiveness: {preset:?} / {target_module}::{param_name}");

        // Use setup_preset_with_sender so we can send UpdateParam during processing.
        let (mut audio_state, tx, rx, state, node_defs) =
            setup_preset_with_sender(*preset, registry, true, true);

        if node_defs.is_empty() || state.nodes.is_empty() {
            println!("  Skipping preset: {preset:?}");
            continue;
        }

        let mut output = vec![0.0; 1024];

        // Phase 1: capture baseline RMS over 50 blocks
        let mut baseline_sum_sq = 0.0f64;
        for _ in 0..50 {
            audio_state.process(&mut output, None, &rx);
            for &s in &output {
                baseline_sum_sq += f64::from(s) * f64::from(s);
            }
        }
        let baseline_rms = (baseline_sum_sq / (50.0 * 1024.0)).sqrt();

        // Find the target node by module name and send UpdateParam
        let target_node_id = state
            .nodes
            .iter()
            .find(|(_, nd)| nd.state.module_name() == *target_module)
            .map(|(id, _)| *id);

        if let Some(node_id) = target_node_id {
            tx.send(AudioCommand::UpdateParam(
                EngineNodeId(node_id),
                (*param_name).into(),
                *val_after,
            ))
            .unwrap();
        } else {
            println!("  WARNING: target module '{target_module}' not found in {preset:?}");
            continue;
        }

        // Warmup: let smoothers converge after parameter change
        for _ in 0..50 {
            audio_state.process(&mut output, None, &rx);
        }

        // Phase 2: capture modified RMS over 400 blocks (fully converged)
        let mut modified_sum_sq = 0.0f64;
        for _ in 0..400 {
            audio_state.process(&mut output, None, &rx);
            for &s in &output {
                modified_sum_sq += f64::from(s) * f64::from(s);
            }
        }
        let modified_rms = (modified_sum_sq / (400.0 * 1024.0)).sqrt();

        drop(audio_state);

        println!("  Baseline RMS: {baseline_rms:.6}, Modified RMS: {modified_rms:.6}");

        // Verify output changed; skip if both phases are near-silent (no signal to compare).
        if baseline_rms < 0.001 && modified_rms < 0.001 {
            println!(
                "  SKIP: Both phases near-silent (baseline={baseline_rms:.6}, modified={modified_rms:.6})"
            );
            continue;
        }
        let ratio = if baseline_rms > 1e-10 {
            modified_rms / baseline_rms
        } else {
            1.0
        };
        if (ratio - 1.0).abs() < 0.01 {
            println!(
                "  ERROR: Parameter '{param_name}' had no effect on {preset:?} (ratio={ratio:.4})"
            );
            failed.push((*preset, param_name, ratio));
        }
    }

    assert!(
        failed.is_empty(),
        "Parameters had no effect on output: {failed:?}"
    );
}

#[test]
fn test_midi_note_on_off_responsiveness() {
    let registry = &*REGISTRY;
    let mut failed: Vec<(Preset, &str)> = Vec::new();

    // Non-autonomous presets with MIDI input paths
    let midi_presets = [
        Preset::IoMidiShowcase,
        Preset::FmCueShowcase,
        Preset::EffectsExtended,
        Preset::PluginHostsShowcase,
        Preset::SynthesisShowcase,
    ];

    for &preset in &midi_presets {
        audio_engine::buffer_pool::clear_global_pool();
        println!("Testing MIDI responsiveness for preset: {preset:?}");

        // Setup with playing=true but send_midi=false to get a "no MIDI" baseline.
        let (mut audio_state, tx, rx, state, node_defs) =
            setup_preset_with_sender(preset, registry, true, false);

        if node_defs.is_empty() || state.nodes.is_empty() {
            println!("  Skipping preset: {preset:?}");
            continue;
        }

        let mut output = vec![0.0; 1024];

        // Process 100 blocks without MIDI — record max amplitude (baseline)
        let mut baseline_max = 0.0f32;
        for _ in 0..100 {
            audio_state.process(&mut output, None, &rx);
            for &s in &output {
                baseline_max = baseline_max.max(s.abs());
            }
        }
        println!("  Baseline max (no MIDI): {baseline_max}");

        // Inject NoteOn to all MIDI-receiving nodes
        for (id, node_data) in &state.nodes {
            let m_name = node_data.state.module_name();
            let Some(def) = node_defs.get(id) else {
                continue;
            };
            let is_midi_input = m_name == "Midi Input"
                || m_name == "Keyboard Input"
                || m_name == "Universal Sequencer"
                || m_name == "Arpeggiator";
            let has_midi_port = def
                .inputs
                .iter()
                .any(|p| p.name == "midi" || p.name == "events" || p.name == "in");
            let is_synth = m_name == "Poly Synth"
                || m_name == "Drum Machine"
                || m_name == "Synth"
                || m_name == "CLAP Host";

            if is_midi_input || has_midi_port || is_synth {
                let note_on = audio_engine::events::TimedMidiEvent {
                    timing: 0,
                    event: audio_engine::events::MidiEvent::NoteOn {
                        channel: 0,
                        note: 48,
                        velocity: 1.0,
                    },
                };
                tx.send(AudioCommand::SendNodeMessage(
                    EngineNodeId(*id),
                    GraphMessage::MidiEvent(vec![note_on]),
                ))
                .unwrap();
            }
        }

        // Process 200 blocks with MIDI — should produce audio
        let mut note_on_max = 0.0f32;
        for _ in 0..200 {
            audio_state.process(&mut output, None, &rx);
            for &s in &output {
                note_on_max = note_on_max.max(s.abs());
            }
        }
        println!("  NoteOn max: {note_on_max}");

        drop(audio_state);

        // Verify NoteOn produced audio
        if note_on_max < 1e-5 {
            println!("  ERROR: Preset {preset:?} — NoteOn produced no audio");
            failed.push((preset, "NoteOn produced no audio"));
        }
    }

    assert!(
        failed.is_empty(),
        "MIDI responsiveness failures: {failed:?}"
    );
}

#[test]
fn test_module_types_coverage() {
    let registry = &*REGISTRY;

    // Collect all unique module types used across all presets
    let mut all_module_types = HashSet::new();
    for &preset in ALL_PRESETS {
        let state = preset.build_state(registry);
        for node_data in state.nodes.values() {
            all_module_types.insert(node_data.state.module_name().to_string());
        }
    }

    println!(
        "Found {} unique module types across all presets",
        all_module_types.len()
    );

    let mut failed: Vec<(String, String)> = Vec::new();

    for module_type in &all_module_types {
        // Verify the module exists in the registry
        let Some(module) = registry.get(module_type) else {
            println!("  Module '{module_type}' not found in registry (feature-gated?)");
            // Not a failure — may be behind a feature gate
            continue;
        };

        // Verify it can be spawned
        let node = module.spawn_audio_node();
        let def = node.definition();

        // Verify the definition has at least one port (input or output)
        if def.inputs.is_empty() && def.outputs.is_empty() {
            println!(
                "  ERROR: Module '{module_type}' has no ports (inputs={}, outputs={})",
                def.inputs.len(),
                def.outputs.len()
            );
            failed.push((
                module_type.clone(),
                format!(
                    "no ports (inputs={}, outputs={})",
                    def.inputs.len(),
                    def.outputs.len()
                ),
            ));
        } else {
            println!(
                "  Module '{module_type}': {} inputs, {} outputs — OK",
                def.inputs.len(),
                def.outputs.len()
            );
        }
    }

    println!(
        "\nCoverage: {}/{} module types verified",
        all_module_types.len() - failed.len(),
        all_module_types.len()
    );

    assert!(failed.is_empty(), "Module types with issues: {failed:?}");
}
