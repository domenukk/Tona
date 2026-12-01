//! Audio quality tests for all presets: production, silence, stability,
//! artifacts, NaN, stereo balance, latency, parameter/MIDI responsiveness.

mod basic_quality_tests;
mod responsiveness_tests;
mod stability_tests;

use std::{collections::HashMap, sync::LazyLock};

use audio_engine::{
    AudioCommand, AudioThreadState,
    graph::{DataValue, GraphMessage, NodeId as EngineNodeId},
};
use crossbeam_channel::unbounded;
use tonarack::{core::module::ModuleRegistry, ui::library::Preset};

/// All presets to test (excluding Empty).
const ALL_PRESETS: &[Preset] = &[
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

/// Presets that produce sound autonomously (sequencers, arps, noise, generative, LFO-driven).
/// These should be EXCLUDED from the "silence when not playing" check.
const AUTONOMOUS_PRESETS: &[Preset] = &[
    Preset::GenerativeDream,
    Preset::DuophonicLead,
    Preset::TechnoRumble,
    Preset::GlitchGarden,
    Preset::NoiseIndustrial,
    Preset::KitchenSink,
    Preset::CaveSoundscape,
    Preset::LightRain,
    Preset::Thunderstorm,
    Preset::HowlingWinds,
    Preset::EuclideanPolyrhythm,
    Preset::SequencerClipShowcase,
    Preset::LivePerformance,
];

/// Returns true if the preset has autonomous sound sources (sequencers, arps, noise, LFO->audio).
fn is_autonomous_preset(preset: Preset) -> bool {
    AUTONOMOUS_PRESETS.contains(&preset)
}

/// Checks the preset nodes for autonomous sound modules programmatically.
fn has_autonomous_modules(state: &tonarack::core::state::TonaRackState) -> bool {
    let autonomous_modules = ["Universal Sequencer", "Arpeggiator", "Noise"];
    for node_data in state.nodes.values() {
        let module_name = node_data.state.module_name();
        if autonomous_modules.contains(&module_name) {
            return true;
        }
    }
    false
}

/// Thread-safe, once-initialized global registry shared by all parallel test functions.
static REGISTRY: LazyLock<ModuleRegistry> = LazyLock::new(|| {
    // SAFETY: Setting env vars before any audio threads are running.
    unsafe {
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }
    // SAFETY: Registering known safe types for metadata deserialization.
    // This is guaranteed to be called exactly once by LazyLock.
    unsafe {
        serde_anymap::serdeany::RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
    }
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    for module in registry.modules.values() {
        module.register_metadata();
    }
    registry
});

/// Common setup: build audio state for a preset, spawn nodes, connect wires, update topology.
/// Returns (`AudioThreadState`, rx, state, `node_defs`) ready for processing.
fn setup_preset(
    preset: Preset,
    registry: &ModuleRegistry,
    playing: bool,
    send_midi: bool,
) -> (
    AudioThreadState,
    crossbeam_channel::Receiver<AudioCommand>,
    tonarack::core::state::TonaRackState,
    HashMap<uuid::Uuid, audio_engine::graph::NodeDefinition>,
) {
    let mut state = preset.build_state(registry);

    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _monitor_rx) = unbounded();
    let mut audio_state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);
    audio_state.realtime_safety_checks = false;

    if state.nodes.is_empty() {
        return (audio_state, rx, state, HashMap::new());
    }

    // Skip preset if any module is behind a feature gate (partial nodes break signal chains).
    for node_data in state.nodes.values() {
        let module_name = node_data.state.module_name();
        if registry.get(module_name).is_none() {
            println!(
                "  Skipping preset: module '{module_name}' not available (requires feature gate)"
            );
            return (audio_state, rx, state, HashMap::new());
        }
    }

    // 1. Spawn all nodes
    let mut node_defs = HashMap::new();
    for (id, node_data) in &state.nodes {
        let module_name = node_data.state.module_name();
        let module = registry.get(module_name).expect("already checked above");
        let dsp_node = module.spawn_audio_node_with_state(Some(node_data));
        let def = dsp_node.definition();
        node_defs.insert(*id, def);

        tx.send(AudioCommand::SpawnNode(EngineNodeId(*id), dsp_node))
            .unwrap();

        // Set parameters from preset
        // NOLINT: non-critical state extraction for test assertions
        if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(&node_data.state) {
            for (key, _) in map {
                if let Some(DataValue::Control(f)) = node_data.state.get_parameter(&key) {
                    tx.send(AudioCommand::UpdateParam(
                        EngineNodeId(*id),
                        key.clone().into(),
                        f,
                    ))
                    .unwrap();
                }
            }
        }
    }

    // Propagate complex state
    propagate_complex_state(&tx, &state);

    // 2. Set Master Output
    let master_node = state
        .nodes
        .iter()
        .find(|(_, n)| n.state.module_name() == "Output")
        .map(|(id, _)| *id);

    if let Some(master_id) = master_node {
        tx.send(AudioCommand::SetMasterOutput(Some(EngineNodeId(master_id))))
            .unwrap();
    }

    // 3. Connect wires (fix port name mismatches)
    fix_wire_port_names(&mut state, &node_defs);

    let engine_wires = build_engine_wires(&state, &node_defs);

    // 4. Update Topology
    update_topology(&tx, &state, &node_defs, &engine_wires, playing);

    // Send MIDI notes if requested
    if send_midi {
        send_midi_notes(&tx, &state, &node_defs);
    }

    // Warm up
    let mut output = vec![0.0; 1024];
    for _ in 0..10 {
        audio_state.process(&mut output, None, &rx);
    }

    (audio_state, rx, state, node_defs)
}

/// Like `setup_preset`, but also returns the `Sender` so callers can send
/// additional commands (e.g. `UpdateParam`) during processing.
fn setup_preset_with_sender(
    preset: Preset,
    registry: &ModuleRegistry,
    playing: bool,
    send_midi: bool,
) -> (
    AudioThreadState,
    crossbeam_channel::Sender<AudioCommand>,
    crossbeam_channel::Receiver<AudioCommand>,
    tonarack::core::state::TonaRackState,
    HashMap<uuid::Uuid, audio_engine::graph::NodeDefinition>,
) {
    let mut state = preset.build_state(registry);

    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _monitor_rx) = unbounded();
    let mut audio_state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);
    audio_state.realtime_safety_checks = false;

    if state.nodes.is_empty() {
        return (audio_state, tx, rx, state, HashMap::new());
    }

    // Check that ALL modules are available.
    for node_data in state.nodes.values() {
        let module_name = node_data.state.module_name();
        if registry.get(module_name).is_none() {
            println!(
                "  Skipping preset: module '{module_name}' not available (requires feature gate)"
            );
            return (audio_state, tx, rx, state, HashMap::new());
        }
    }

    // 1. Spawn all nodes
    let mut node_defs = HashMap::new();
    for (id, node_data) in &state.nodes {
        let module_name = node_data.state.module_name();
        let module = registry.get(module_name).expect("already checked above");
        let dsp_node = module.spawn_audio_node_with_state(Some(node_data));
        let def = dsp_node.definition();
        node_defs.insert(*id, def);

        tx.send(AudioCommand::SpawnNode(EngineNodeId(*id), dsp_node))
            .unwrap();
        // NOLINT: non-critical state extraction for test assertions
        if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(&node_data.state) {
            for (key, _) in map {
                if let Some(DataValue::Control(f)) = node_data.state.get_parameter(&key) {
                    tx.send(AudioCommand::UpdateParam(
                        EngineNodeId(*id),
                        key.clone().into(),
                        f,
                    ))
                    .unwrap();
                }
            }
        }
    }

    // Propagate complex state
    propagate_complex_state(&tx, &state);

    // 2. Set Master Output
    let master_node = state
        .nodes
        .iter()
        .find(|(_, n)| n.state.module_name() == "Output")
        .map(|(id, _)| *id);

    if let Some(master_id) = master_node {
        tx.send(AudioCommand::SetMasterOutput(Some(EngineNodeId(master_id))))
            .unwrap();
    }

    // 3. Connect wires (fix port name mismatches)
    fix_wire_port_names(&mut state, &node_defs);

    let engine_wires = build_engine_wires(&state, &node_defs);

    // 4. Update Topology
    update_topology(&tx, &state, &node_defs, &engine_wires, playing);

    // Send MIDI notes if requested
    if send_midi {
        send_midi_notes(&tx, &state, &node_defs);
    }

    // Warm up
    let mut output = vec![0.0; 1024];
    for _ in 0..10 {
        audio_state.process(&mut output, None, &rx);
    }

    (audio_state, tx, rx, state, node_defs)
}

/// Propagate complex state (sequencer, synth, poly synth, sampler) to audio nodes.
fn propagate_complex_state(
    tx: &crossbeam_channel::Sender<AudioCommand>,
    state: &tonarack::core::state::TonaRackState,
) {
    for (id, node_data) in &state.nodes {
        if let Some(seq_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::core::data_model::SequencerState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::Custom(std::sync::Arc::new(seq_state.clone())),
            ))
            .unwrap();
        }
        if let Some(synth_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::synth::SynthState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::Custom(std::sync::Arc::new(synth_state.clone())),
            ))
            .unwrap();
        }
        if let Some(synth_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::poly_synth::PolySynthState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::Custom(std::sync::Arc::new(synth_state.clone())),
            ))
            .unwrap();
        }

        let module_name = node_data.state.module_name();
        if module_name == "Sampler"
            && let Some(path) = node_data.state.get_string_parameter("sample_path")
        {
            // NOLINT: decode failure is logged and test continues
            if let Ok(decoded) =
                tonarack::audio::decoder::decode_audio_file(std::path::Path::new(&path))
            {
                tx.send(AudioCommand::LoadSample {
                    node_id: EngineNodeId(*id),
                    note: 60,
                    data: std::sync::Arc::new(decoded.samples),
                    sample_rate: Some(decoded.sample_rate as f32),
                    channels: Some(decoded.channels as usize),
                    base_bpm: None,
                    layer: 0,
                })
                .unwrap();
            }
        } else if module_name == "Synth" {
            if let Some(synth_state) = node_data
                .state
                .as_any()
                .downcast_ref::<tonarack::modules::synth::SynthState>()
            {
                tx.send(AudioCommand::SendNodeMessage(
                    EngineNodeId(*id),
                    GraphMessage::Custom(std::sync::Arc::new(synth_state.clone())),
                ))
                .unwrap();
            }
        } else if module_name == "Poly Synth"
            && let Some(ps_state) = node_data
                .state
                .as_any()
                .downcast_ref::<tonarack::modules::poly_synth::PolySynthState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::Custom(std::sync::Arc::new(ps_state.clone())),
            ))
            .unwrap();
        }
    }
}

/// Fix wire port name mismatches between preset definitions and actual node definitions.
fn fix_wire_port_names(
    state: &mut tonarack::core::state::TonaRackState,
    node_defs: &HashMap<uuid::Uuid, audio_engine::graph::NodeDefinition>,
) {
    for wire in &mut state.wires {
        let tgt_def = node_defs.get(&wire.dest_node).unwrap();
        let src_def = node_defs.get(&wire.source_node).unwrap();
        if wire.dest_port == "in" && !tgt_def.inputs.iter().any(|p| p.name == "in") {
            if tgt_def.inputs.iter().any(|p| p.name == "input") {
                wire.dest_port = "input".to_string();
            } else if tgt_def.inputs.iter().any(|p| p.name == "events") {
                wire.dest_port = "events".to_string();
            } else if tgt_def.inputs.iter().any(|p| p.name == "midi") {
                wire.dest_port = "midi".to_string();
            }
        } else if wire.dest_port == "input"
            && !tgt_def.inputs.iter().any(|p| p.name == "input")
            && tgt_def.inputs.iter().any(|p| p.name == "in")
        {
            wire.dest_port = "in".to_string();
        }
        if wire.source_port == "midi_out" && !src_def.outputs.iter().any(|p| p.name == "midi_out") {
            if src_def.outputs.iter().any(|p| p.name == "midi_out_0") {
                wire.source_port = "midi_out_0".to_string();
            } else if src_def.outputs.iter().any(|p| p.name == "events") {
                wire.source_port = "events".to_string();
            }
        }
    }
}

/// Build engine wire list from state wires and node definitions.
fn build_engine_wires(
    state: &tonarack::core::state::TonaRackState,
    node_defs: &HashMap<uuid::Uuid, audio_engine::graph::NodeDefinition>,
) -> Vec<audio_engine::graph::Wire> {
    let mut engine_wires = Vec::new();
    for wire in &state.wires {
        let Some(src_def) = node_defs.get(&wire.source_node) else {
            // Node was skipped (feature-gated or missing)
            continue;
        };
        let Some(tgt_def) = node_defs.get(&wire.dest_node) else {
            // Node was skipped (feature-gated or missing)
            continue;
        };

        let Some(output_port) = src_def
            .outputs
            .iter()
            .position(|p| p.name == wire.source_port)
        else {
            // Port not available (e.g. ClapNode stub with no outputs)
            continue;
        };
        let Some(input_port) = tgt_def.inputs.iter().position(|p| p.name == wire.dest_port) else {
            // Skip invalid wires silently
            continue;
        };

        engine_wires.push(audio_engine::graph::Wire {
            output_node: EngineNodeId(wire.source_node),
            output_port,
            input_node: EngineNodeId(wire.dest_node),
            input_port,
        });
    }
    engine_wires
}

/// Update audio engine topology: schedule graph, compute render wires, send commands.
fn update_topology(
    tx: &crossbeam_channel::Sender<AudioCommand>,
    state: &tonarack::core::state::TonaRackState,
    node_defs: &HashMap<uuid::Uuid, audio_engine::graph::NodeDefinition>,
    engine_wires: &[audio_engine::graph::Wire],
    playing: bool,
) {
    let mut scheduler = audio_engine::scheduler::GraphScheduler::default();
    let engine_node_ids: Vec<EngineNodeId> =
        state.nodes.keys().map(|&id| EngineNodeId(id)).collect();
    scheduler.analyze_graph(&engine_node_ids, engine_wires);

    let node_location = audio_engine::scheduler::GraphScheduler::build_node_location_map(
        &scheduler.execution_order,
    );

    let render_wires: Vec<_> = state
        .wires
        .iter()
        .filter_map(|w| {
            let src_id = EngineNodeId(w.source_node);
            let tgt_id = EngineNodeId(w.dest_node);

            if node_location.contains_key(&src_id) && node_location.contains_key(&tgt_id) {
                let src_def = node_defs.get(&w.source_node)?;
                let tgt_def = node_defs.get(&w.dest_node)?;

                let output_port = src_def
                    .outputs
                    .iter()
                    .position(|p| p.name == w.source_port)?;
                let input_port = tgt_def.inputs.iter().position(|p| p.name == w.dest_port)?;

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
            } else {
                None
            }
        })
        .collect();

    tx.send(AudioCommand::UpdateTopology {
        wires: render_wires,
        execution_order: scheduler.execution_order.clone(),
        definitions: node_defs
            .iter()
            .map(|(id, def)| (EngineNodeId(*id), def.clone()))
            .collect(),
        modulations: Vec::new(),
    })
    .unwrap();

    tx.send(AudioCommand::UpdateTransport(
        audio_engine::graph::Transport {
            playing,
            bpm: 120.0,
            time_sig_map: std::sync::Arc::from(vec![(0.0, 4, 4)]),
            ..Default::default()
        },
    ))
    .unwrap();
}

/// Send MIDI `NoteOn` events to all MIDI-receiving nodes.
fn send_midi_notes(
    tx: &crossbeam_channel::Sender<AudioCommand>,
    state: &tonarack::core::state::TonaRackState,
    node_defs: &HashMap<uuid::Uuid, audio_engine::graph::NodeDefinition>,
) {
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
            if m_name == "Midi Input" || m_name == "Keyboard Input" {
                tx.send(AudioCommand::SendNodeMessage(
                    EngineNodeId(*id),
                    GraphMessage::MidiEvent(vec![note_on]),
                ))
                .unwrap();
            }

            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::MidiEvent(vec![note_on]),
            ))
            .unwrap();
        }
    }
}
