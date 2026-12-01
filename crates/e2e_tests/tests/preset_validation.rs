//! Preset validation and audio correctness tests.
//!
//! R1: Validates all 43 presets from `assets/presets/*.json`:
//!   - Deserialization into `TonaRackState`
//!   - Structural validation via `validate_preset_state`
//!   - Audio graph construction and rendering (0.5s at 44100 Hz)
//!   - No NaN/Inf samples; non-silent output where expected
//!
//! R2: Audio correctness tests:
//!   - Signal chain: oscillator → output produces non-silent output
//!   - Filter effect: oscillator → filter → output differs from oscillator → output
//!   - Parameter effect: changing filter cutoff changes the output
//!   - No NaN/Inf in any test output

use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId},
    modules::{filter_selection::FilterSelectionNode, sequencer::SequencerNode, synth::SynthNode},
    offline_renderer::OfflineRenderContext,
};
use e2e_tests::{PipelineBuilder, assert_all_finite, assert_non_silent};
use tonarack::{
    core::{module::ModuleRegistry, state::TonaRackState},
    ui::library::{Preset, validate_preset_state},
};

// ── Constants ───────────────────────────────────────────────────────────────

const SAMPLE_RATE: f64 = 44100.0;
const RENDER_DURATION: f64 = 0.5;

/// All non-Empty presets in the library.
const ALL_PRESETS: [Preset; 43] = [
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
    Preset::LightRain,
    Preset::Thunderstorm,
    Preset::ChordCathedral,
    Preset::DeepCavern,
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

// ── R1: Preset Deserialization & Validation ─────────────────────────────────

/// Verify every preset JSON can be deserialized into `TonaRackState` without
/// panics or errors.
#[test]
fn test_all_presets_deserialize_from_json() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    for preset in ALL_PRESETS {
        let json = preset.get_json();
        let result = TonaRackState::from_json_with_registry(json, &registry);
        assert!(
            result.is_ok(),
            "Preset {:?} failed to deserialize: {}",
            preset,
            result.unwrap_err()
        );
    }
}

/// Verify every preset passes structural validation (port connectivity,
/// output reachability, module registry lookup).
#[test]
fn test_all_presets_pass_validation() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    for preset in ALL_PRESETS {
        let state = preset.build_state(&registry);

        if state.nodes.is_empty() || state.wires.is_empty() {
            println!("Skipping state-only preset: {preset:?}");
            continue;
        }

        // Allow presets that reference feature-gated modules we don't have
        match validate_preset_state(&state, &registry) {
            Ok(()) => {}
            Err(e) if e.contains("unknown module type") => {
                println!("Skipping preset {preset:?}: {e} (requires feature-gated module)");
            }
            Err(e) => panic!("Preset {preset:?} failed validation: {e}"),
        }
    }
}

/// Every non-empty preset must contain at least one Output node.
#[test]
fn test_all_presets_have_output_node() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    for preset in ALL_PRESETS {
        let state = preset.build_state(&registry);
        if state.nodes.is_empty() {
            continue;
        }
        let has_output = state
            .nodes
            .values()
            .any(|n| n.state.module_name() == "Output");
        assert!(has_output, "Preset {preset:?} is missing an 'Output' node");
    }
}

// ── R1: Audio Graph Rendering for All Presets ──────────────────────────────

/// Renders each preset's audio graph for 0.5 s using the full
/// `AudioThreadState` pipeline, injecting MIDI to trigger sound generators.
///
/// Asserts: no NaN, no Inf.
/// For presets expected to produce audio, also asserts non-silence.
#[test]
fn test_all_presets_render_without_nan_or_inf() {
    use std::collections::HashMap;

    use audio_engine::{AudioThreadState, graph::DataValue};
    use crossbeam_channel::unbounded;

    // Presets that are not expected to produce audio without external plugins
    // or specific hardware (plugin hosts, IO showcases, utility).
    const SILENT_ALLOWED: &[Preset] = &[
        Preset::PluginHostsShowcase,
        Preset::IoMidiShowcase,
        Preset::UtilityShowcase,
    ];
    const MAX_BLOCKS: usize = 500;

    // SAFETY: Setting env var at test start before parallel threads.
    unsafe {
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }
    audio_engine::buffer_pool::clear_global_pool();

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    // SAFETY: Registering a known, safe type for metadata deserialization.
    unsafe {
        serde_anymap::serdeany::RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
    }
    for module in registry.modules.values() {
        module.register_metadata();
    }

    for preset in ALL_PRESETS {
        audio_engine::buffer_pool::clear_global_pool();
        println!("=== Testing preset: {preset:?} ===");

        let mut state = preset.build_state(&registry);
        if state.nodes.is_empty() {
            println!("  Skipping empty preset: {preset:?}");
            continue;
        }

        // Skip presets with unavailable modules
        let has_unavailable = state
            .nodes
            .values()
            .any(|n| registry.get(n.state.module_name()).is_none());
        if has_unavailable {
            println!("  Skipping {preset:?}: contains feature-gated modules");
            continue;
        }

        let (tx, rx) = unbounded::<AudioCommand>();
        let (monitor_tx, _monitor_rx) = unbounded();
        let mut audio_state = AudioThreadState::new(2, SAMPLE_RATE).with_monitor(monitor_tx);
        audio_state.realtime_safety_checks = false;

        // Spawn all nodes and collect definitions
        let mut node_defs = HashMap::new();
        for (id, node_data) in &state.nodes {
            let module_name = node_data.state.module_name();
            let module = registry
                .get(module_name)
                .unwrap_or_else(|| panic!("Unknown module: {module_name}"));
            let dsp_node = module.spawn_audio_node_with_state(Some(node_data));
            let def = dsp_node.definition();
            node_defs.insert(*id, def);

            tx.send(AudioCommand::SpawnNode(
                audio_engine::graph::NodeId(*id),
                dsp_node,
            ))
            .unwrap();

            // Set parameters
            // NOLINT: best-effort param extraction; to_value of a well-formed node state yields an Object, and non-object shapes carry no parameters to set
            if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(&node_data.state) {
                for (key, _) in map {
                    if let Some(DataValue::Control(f)) = node_data.state.get_parameter(&key) {
                        tx.send(AudioCommand::UpdateParam(
                            audio_engine::graph::NodeId(*id),
                            key.clone().into(),
                            f,
                        ))
                        .unwrap();
                    }
                }
            }
        }

        // Propagate complex state (sequencer, synth, poly synth)
        propagate_complex_state(&state, &tx);

        // Set master output
        let master_node = state
            .nodes
            .iter()
            .find(|(_, n)| n.state.module_name() == "Output")
            .map(|(id, _)| *id);

        if let Some(master_id) = master_node {
            tx.send(AudioCommand::SetMasterOutput(Some(
                audio_engine::graph::NodeId(master_id),
            )))
            .unwrap();
        }

        // Fix wire port names and build topology
        fix_wire_ports(&mut state, &node_defs);
        let (render_wires, execution_order) = build_topology(&state, &node_defs);

        tx.send(AudioCommand::UpdateTopology {
            wires: render_wires,
            execution_order,
            definitions: node_defs
                .iter()
                .map(|(id, def)| (audio_engine::graph::NodeId(*id), def.clone()))
                .collect(),
            modulations: Vec::new(),
        })
        .unwrap();

        tx.send(AudioCommand::UpdateTransport(
            audio_engine::graph::Transport {
                playing: true,
                bpm: 120.0,
                time_sig_map: std::sync::Arc::from(vec![(0.0, 4, 4)]),
                ..Default::default()
            },
        ))
        .unwrap();

        // Warm up
        let mut output = vec![0.0; 1024]; // 512 frames * 2 channels
        for _ in 0..10 {
            audio_state.process(&mut output, None, &rx);
        }

        // Inject MIDI notes into all relevant nodes
        inject_midi_notes(&state, &node_defs, &tx);

        // Render ~5 seconds of audio
        let mut max_abs = 0.0f32;
        let mut nan_count = 0usize;
        let mut inf_count = 0usize;

        for _ in 0..MAX_BLOCKS {
            audio_state.process(&mut output, None, &rx);
            for &s in &output {
                if s.is_nan() {
                    nan_count += 1;
                } else if s.is_infinite() {
                    inf_count += 1;
                } else {
                    max_abs = max_abs.max(s.abs());
                }
            }
        }

        drop(audio_state);

        assert_eq!(
            nan_count, 0,
            "Preset {preset:?} produced {nan_count} NaN samples"
        );
        assert_eq!(
            inf_count, 0,
            "Preset {preset:?} produced {inf_count} infinite samples"
        );

        let silence_ok = SILENT_ALLOWED.contains(&preset);
        assert!(
            silence_ok || max_abs > 0.0,
            "Preset {preset:?} produced no audio (max amplitude: {max_abs}). \
             If this preset legitimately produces silence, add it to SILENT_ALLOWED."
        );

        println!("  OK — max amplitude: {max_abs}");
    }
}

// ── R2: Audio Correctness ──────────────────────────────────────────────────

/// Signal chain test: a Synth driven by a Sequencer must produce non-silent,
/// finite output.
#[test]
fn test_signal_chain_synth_produces_audio() {
    let synth_id = NodeId::new();
    let samples = PipelineBuilder::new(SAMPLE_RATE, 1)
        .with_node(synth_id, SynthNode::new(8))
        .with_notes(&[(0.0, 60, 4.0, 1.0)])
        .render(RENDER_DURATION);

    assert_all_finite(&samples, "signal chain: synth output");
    assert_non_silent(&samples, 0.01, "signal chain: synth output");
}

/// Filter test: the output of Synth → Filter must differ from Synth alone,
/// proving the filter actually processes audio.
#[test]
fn test_filter_changes_synth_output() {
    // Render synth alone
    let synth_id = NodeId::new();
    let synth_only = PipelineBuilder::new(SAMPLE_RATE, 1)
        .with_node(synth_id, SynthNode::new(8))
        .with_notes(&[(0.0, 60, 4.0, 1.0)])
        .render(RENDER_DURATION);

    // Render synth → filter chain
    let synth_filter = render_synth_through_filter(FilterSelectionNode {
        filter_type: 0.0, // Ladder LP
        cutoff: 400.0,
        res: 2.0,
        ..Default::default()
    });

    assert_all_finite(&synth_only, "synth only");
    assert_all_finite(&synth_filter, "synth + filter");
    assert_non_silent(&synth_only, 0.01, "synth only");
    assert_non_silent(&synth_filter, 0.005, "synth + filter");

    // The two buffers must differ — the filter must have an audible effect.
    let max_diff = synth_only
        .iter()
        .zip(synth_filter.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff > 1e-4,
        "Filter had no effect on synth output (max diff: {max_diff})"
    );
}

/// Parameter effect test: changing filter cutoff must change the output.
#[test]
fn test_filter_cutoff_changes_output() {
    let output_low_cutoff = render_synth_through_filter(FilterSelectionNode {
        filter_type: 0.0,
        cutoff: 200.0,
        res: 1.0,
        ..Default::default()
    });

    let output_high_cutoff = render_synth_through_filter(FilterSelectionNode {
        filter_type: 0.0,
        cutoff: 8000.0,
        res: 1.0,
        ..Default::default()
    });

    assert_all_finite(&output_low_cutoff, "low cutoff");
    assert_all_finite(&output_high_cutoff, "high cutoff");
    assert_non_silent(&output_low_cutoff, 0.001, "low cutoff");
    assert_non_silent(&output_high_cutoff, 0.01, "high cutoff");

    let max_diff = output_low_cutoff
        .iter()
        .zip(output_high_cutoff.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff > 1e-4,
        "Changing filter cutoff from 200 to 8000 Hz had no effect (max diff: {max_diff})"
    );
}

/// Verify that changing filter resonance also produces a different output.
#[test]
fn test_filter_resonance_changes_output() {
    let output_low_res = render_synth_through_filter(FilterSelectionNode {
        filter_type: 0.0,
        cutoff: 1000.0,
        res: 0.1,
        ..Default::default()
    });

    let output_high_res = render_synth_through_filter(FilterSelectionNode {
        filter_type: 0.0,
        cutoff: 1000.0,
        res: 4.0,
        ..Default::default()
    });

    assert_all_finite(&output_low_res, "low resonance");
    assert_all_finite(&output_high_res, "high resonance");

    let max_diff = output_low_res
        .iter()
        .zip(output_high_res.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff > 1e-4,
        "Changing filter resonance had no effect (max diff: {max_diff})"
    );
}

// ── Helpers ─────────────────────────────────────────────────────────────────

/// Renders a Synth → Filter chain using the `OfflineRenderContext` (not
/// `PipelineBuilder`) because we need a two-node chain with explicit
/// wiring.
fn render_synth_through_filter(filter: FilterSelectionNode) -> Vec<f32> {
    let mut context = OfflineRenderContext::new(SAMPLE_RATE, 1);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let filter_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(SynthNode::new(8)),
        ))
        .expect("spawn synth");

    let filter_def = filter.definition();
    sender
        .send(AudioCommand::SpawnNode(filter_id, Box::new(filter)))
        .expect("spawn filter");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: synth_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: synth_id,
                    source_port: 0,
                    target: filter_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(synth_id)],
                vec![ExecutionUnit::Node(filter_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (synth_id, SynthNode::new(8).definition()),
                (filter_id, filter_def),
            ],
        })
        .expect("topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(filter_id)))
        .expect("set master");

    sender
        .send(AudioCommand::UpdateTransport(
            audio_engine::graph::Transport {
                playing: true,
                bpm: 120.0,
                position: 0.0,
                position_samples: 0,
                ..Default::default()
            },
        ))
        .expect("transport");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 4.0,
        velocity: 1.0,
        probability: 1.0,
        ..Default::default()
    });
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("sequencer data");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    context.render(RENDER_DURATION, |_| {})
}

/// Propagates complex state (sequencer data, synth state, poly synth state)
/// from the preset's `TonaRackState` into the audio engine via commands.
fn propagate_complex_state(state: &TonaRackState, tx: &crossbeam_channel::Sender<AudioCommand>) {
    for (id, node_data) in &state.nodes {
        if let Some(seq_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::core::data_model::SequencerState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                audio_engine::graph::NodeId(*id),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(seq_state.clone())),
            ))
            .unwrap();
        }
        if let Some(synth_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::synth::SynthState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                audio_engine::graph::NodeId(*id),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(synth_state.clone())),
            ))
            .unwrap();
        }
        if let Some(ps_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::poly_synth::PolySynthState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                audio_engine::graph::NodeId(*id),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(ps_state.clone())),
            ))
            .unwrap();
        }
    }
}

/// Fixes wire port names to match actual node definitions (handles renames
/// like `in` → `events`, `midi_out` → `midi_out_0`).
fn fix_wire_ports(
    state: &mut TonaRackState,
    node_defs: &std::collections::HashMap<uuid::Uuid, audio_engine::graph::NodeDefinition>,
) {
    for wire in &mut state.wires {
        if let Some(tgt_def) = node_defs.get(&wire.dest_node)
            && wire.dest_port == "in"
            && !tgt_def.inputs.iter().any(|p| p.name == "in")
        {
            if tgt_def.inputs.iter().any(|p| p.name == "events") {
                wire.dest_port = "events".to_string();
            } else if tgt_def.inputs.iter().any(|p| p.name == "midi") {
                wire.dest_port = "midi".to_string();
            }
        }
        if let Some(src_def) = node_defs.get(&wire.source_node)
            && wire.source_port == "midi_out"
            && !src_def.outputs.iter().any(|p| p.name == "midi_out")
        {
            if src_def.outputs.iter().any(|p| p.name == "midi_out_0") {
                wire.source_port = "midi_out_0".to_string();
            } else if src_def.outputs.iter().any(|p| p.name == "events") {
                wire.source_port = "events".to_string();
            }
        }
    }
}

/// Builds the render topology (render wires + execution order) using the
/// audio engine's `GraphScheduler`.
fn build_topology(
    state: &TonaRackState,
    node_defs: &std::collections::HashMap<uuid::Uuid, audio_engine::graph::NodeDefinition>,
) -> (
    Vec<audio_engine::commands::RenderWire>,
    Vec<Vec<ExecutionUnit>>,
) {
    // Build engine-level wires for the scheduler
    let mut engine_wires = Vec::new();
    for wire in &state.wires {
        let Some(src_def) = node_defs.get(&wire.source_node) else {
            continue;
        };
        let Some(tgt_def) = node_defs.get(&wire.dest_node) else {
            continue;
        };
        let Some(output_port) = src_def
            .outputs
            .iter()
            .position(|p| p.name == wire.source_port)
        else {
            continue;
        };
        let Some(input_port) = tgt_def.inputs.iter().position(|p| p.name == wire.dest_port) else {
            continue;
        };

        engine_wires.push(audio_engine::graph::Wire {
            output_node: audio_engine::graph::NodeId(wire.source_node),
            output_port,
            input_node: audio_engine::graph::NodeId(wire.dest_node),
            input_port,
        });
    }

    let mut scheduler = audio_engine::scheduler::GraphScheduler::default();
    let engine_node_ids: Vec<audio_engine::graph::NodeId> = state
        .nodes
        .keys()
        .map(|&id| audio_engine::graph::NodeId(id))
        .collect();
    scheduler.analyze_graph(&engine_node_ids, &engine_wires);

    let node_location = audio_engine::scheduler::GraphScheduler::build_node_location_map(
        &scheduler.execution_order,
    );

    let render_wires: Vec<_> = state
        .wires
        .iter()
        .filter_map(|w| {
            let src_id = audio_engine::graph::NodeId(w.source_node);
            let tgt_id = audio_engine::graph::NodeId(w.dest_node);
            let src_def = node_defs.get(&w.source_node)?;
            let tgt_def = node_defs.get(&w.dest_node)?;
            let output_port = src_def
                .outputs
                .iter()
                .position(|p| p.name == w.source_port)?;
            let input_port = tgt_def.inputs.iter().position(|p| p.name == w.dest_port)?;

            if !node_location.contains_key(&src_id) || !node_location.contains_key(&tgt_id) {
                return None;
            }

            Some(audio_engine::commands::RenderWire {
                source: src_id,
                source_port: output_port,
                target: tgt_id,
                target_port: input_port,
                feedback: audio_engine::scheduler::GraphScheduler::is_feedback_wire_with_map(
                    &node_location,
                    &src_id,
                    &tgt_id,
                ),
            })
        })
        .collect();

    (render_wires, scheduler.execution_order.clone())
}

/// Injects MIDI note-on events into all nodes that accept MIDI input
/// (synths, sequencers, MIDI input nodes, etc.).
fn inject_midi_notes(
    state: &TonaRackState,
    node_defs: &std::collections::HashMap<uuid::Uuid, audio_engine::graph::NodeDefinition>,
    tx: &crossbeam_channel::Sender<AudioCommand>,
) {
    for (id, node_data) in &state.nodes {
        let module_name = node_data.state.module_name();
        let Some(def) = node_defs.get(id) else {
            continue;
        };
        let is_midi_input = matches!(
            module_name,
            "Midi Input" | "Keyboard Input" | "Universal Sequencer" | "Arpeggiator"
        );
        let has_midi_port = def
            .inputs
            .iter()
            .any(|p| p.name == "midi" || p.name == "events" || p.name == "in");
        let is_synth = matches!(
            module_name,
            "Poly Synth" | "Drum Machine" | "Synth" | "CLAP Host"
        );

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
                audio_engine::graph::NodeId(*id),
                audio_engine::graph::GraphMessage::MidiEvent(vec![note_on]),
            ))
            .unwrap();
        }
    }
}
