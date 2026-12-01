//! Benchmark tool to profile audio engine performance.

use std::time::Instant;

use audio_engine::{
    AudioCommand, AudioThreadState,
    graph::{DataValue, ExecutionUnit, NodeId as EngineNodeId},
};
use crossbeam_channel::unbounded;
use tonarack::{core::module::ModuleRegistry, ui::library::Preset};

#[cfg(feature = "dhat-heap")]
#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

struct NoOpCmdReceiver;
impl audio_engine::engine::CommandReceiver for NoOpCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

fn create_registry() -> ModuleRegistry {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    // SAFETY: Type registration occurs sequentially on startup before multithreaded evaluation.
    unsafe {
        serde_anymap::serdeany::RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
    }
    for module in registry.modules.values() {
        module.register_metadata();
    }
    registry
}

fn spawn_nodes(
    registry: &ModuleRegistry,
    state: &tonarack::core::state::TonaRackState,
    tx: &crossbeam_channel::Sender<AudioCommand>,
) -> Vec<(EngineNodeId, audio_engine::graph::NodeDefinition)> {
    let mut node_defs = Vec::new();
    for (id, node_data) in &state.nodes {
        let module_name = node_data.state.module_name();
        let module = registry.get(module_name).unwrap();
        let dsp_node = module.spawn_audio_node_with_state(Some(node_data));
        let def = dsp_node.definition();
        node_defs.push((EngineNodeId(*id), def));

        tx.send(AudioCommand::SpawnNode(EngineNodeId(*id), dsp_node))
            .unwrap();

        // NOLINT: node states always serialize to a JSON object; the non-object/Err arm has no parameter keys to enumerate, so skipping it is the correct no-op.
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
    node_defs
}

fn create_wires(
    state: &mut tonarack::core::state::TonaRackState,
    node_defs: &[(EngineNodeId, audio_engine::graph::NodeDefinition)],
) -> Vec<audio_engine::graph::Wire> {
    let mut engine_wires = Vec::new();
    for wire in &mut state.wires {
        let tgt_def = node_defs
            .iter()
            .find(|(id, _)| id.0 == wire.dest_node)
            .unwrap()
            .1
            .clone();
        if wire.dest_port == "in" && !tgt_def.inputs.iter().any(|p| p.name == "in") {
            if tgt_def.inputs.iter().any(|p| p.name == "events") {
                wire.dest_port = "events".to_string();
            } else if tgt_def.inputs.iter().any(|p| p.name == "midi") {
                wire.dest_port = "midi".to_string();
            }
        }
    }

    for wire in &state.wires {
        let src_def = node_defs
            .iter()
            .find(|(id, _)| id.0 == wire.source_node)
            .unwrap()
            .1
            .clone();
        let tgt_def = node_defs
            .iter()
            .find(|(id, _)| id.0 == wire.dest_node)
            .unwrap()
            .1
            .clone();

        let output_port = src_def
            .outputs
            .iter()
            .position(|p| p.name == wire.source_port)
            .unwrap();
        let input_port = tgt_def
            .inputs
            .iter()
            .position(|p| p.name == wire.dest_port)
            .unwrap();

        engine_wires.push(audio_engine::graph::Wire {
            output_node: EngineNodeId(wire.source_node),
            output_port,
            input_node: EngineNodeId(wire.dest_node),
            input_port,
        });
    }
    engine_wires
}

fn create_render_wires(
    engine_wires: &[audio_engine::graph::Wire],
    execution_order: &[Vec<ExecutionUnit>],
) -> Vec<audio_engine::commands::RenderWire> {
    let node_location =
        audio_engine::scheduler::GraphScheduler::build_node_location_map(execution_order);

    engine_wires
        .iter()
        .filter_map(|w| {
            if node_location.contains_key(&w.output_node)
                && node_location.contains_key(&w.input_node)
            {
                Some(audio_engine::commands::RenderWire {
                    source: w.output_node,
                    source_port: w.output_port,
                    target: w.input_node,
                    target_port: w.input_port,
                    feedback: audio_engine::scheduler::GraphScheduler::is_feedback_wire_with_map(
                        &node_location,
                        &w.output_node,
                        &w.input_node,
                    ),
                })
            } else {
                None
            }
        })
        .collect()
}

fn run_benchmark(audio_state: &mut AudioThreadState, iterations: usize) {
    let noop_rx = NoOpCmdReceiver;
    let mut output_buf = vec![0.0; 512];

    println!("Benchmarking {iterations} blocks...");
    let start = Instant::now();
    let mut black_box_sum = 0.0;
    for _ in 0..iterations {
        audio_state.process(&mut output_buf, None, &noop_rx);

        // CRITICAL: Advance transport position so sequencer generates notes!
        audio_state.transport.position_samples += 512;

        for &v in &output_buf {
            black_box_sum += v;
        }
    }
    let duration = start.elapsed();
    println!("Processed {iterations} blocks in {duration:?}");
    println!("Time per block: {:?}", duration / (iterations as u32));
    println!("(Checksum to prevent optimization: {black_box_sum})");
}

fn run_per_node_ablation(audio_state: &mut AudioThreadState, iterations: usize) {
    let noop_rx = NoOpCmdReceiver;
    let mut output_buf = vec![0.0; 512];
    let mut measure = |st: &mut AudioThreadState| -> f64 {
        for _ in 0..20 {
            st.process(&mut output_buf, None, &noop_rx);
        }
        let t0 = Instant::now();
        for _ in 0..iterations {
            st.process(&mut output_buf, None, &noop_rx);
        }
        t0.elapsed().as_secs_f64() * 1_000_000.0 / (iterations as f64)
    };

    for &par in &[true, false] {
        audio_state.parallel_enabled = par;
        let base_us = measure(audio_state);
        println!("=== EurorackVibes 256-frame block (parallel={par}): {base_us:.1} us/block ===");
    }
    audio_state.parallel_enabled = false;
    let full_us = measure(audio_state);
    let mut rows: Vec<(f64, usize, String)> = Vec::new();
    for idx in 0..audio_state.nodes.len() {
        let Some(name) = audio_state.nodes[idx].as_ref().map(|n| n.definition().name) else {
            continue;
        };
        if let Some(entry) = audio_state.node_bypass_entries.get_mut(idx) {
            entry.bypassed = true;
        }
        if let Some(node) = audio_state.nodes[idx].as_mut() {
            node.set_bypass(true);
        }
        let without_us = measure(audio_state);
        if let Some(entry) = audio_state.node_bypass_entries.get_mut(idx) {
            entry.bypassed = false;
        }
        if let Some(node) = audio_state.nodes[idx].as_mut() {
            node.set_bypass(false);
        }
        rows.push((full_us - without_us, idx, name));
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("Per-node marginal cost (single-threaded, 256 frames, full={full_us:.1} us):");
    for (delta, idx, name) in rows {
        println!("  [{idx:2}] {name:24} : {delta:7.1} us");
    }
}

fn main() {
    #[cfg(feature = "dhat-heap")]
    dhat::Profiler::new_heap();

    let registry = create_registry();
    let preset = Preset::EurorackVibes;
    let mut state = preset.build_state(&registry);

    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _) = unbounded();
    let mut audio_state = AudioThreadState::new(2, 48_000.0).with_monitor(monitor_tx);

    let node_defs = spawn_nodes(&registry, &state, &tx);
    let engine_wires = create_wires(&mut state, &node_defs);

    let mut scheduler = audio_engine::scheduler::GraphScheduler::default();
    let engine_node_ids: Vec<EngineNodeId> =
        state.nodes.keys().map(|&id| EngineNodeId(id)).collect();
    scheduler.analyze_graph(&engine_node_ids, &engine_wires);

    let render_wires = create_render_wires(&engine_wires, &scheduler.execution_order);

    // Process nodes
    while let Ok(cmd) = rx.try_recv() {
        audio_state.handle_command(cmd);
    }

    let master_id = state
        .nodes
        .iter()
        .find(|(_, nd)| nd.state.module_name() == "Output")
        .map(|(id, _)| EngineNodeId(*id));
    audio_state.handle_command(AudioCommand::SetMasterOutput(master_id));

    let execution_order = scheduler.execution_order;

    audio_state.handle_command(AudioCommand::UpdateTopology {
        wires: render_wires,
        execution_order,
        definitions: node_defs,
        modulations: std::vec::Vec::new(),
    });
    audio_state.handle_command(AudioCommand::SetTransportPlaying(true));

    if std::env::var_os("TONARACK_PROFILE_NODES").is_some() {
        run_per_node_ablation(&mut audio_state, 200);
    } else {
        run_benchmark(&mut audio_state, 10000);
    }
}

#[cfg(test)]
mod tests {
    use tonarack::ui::library::Preset;

    use super::*;

    #[test]
    fn test_create_registry() {
        let registry = create_registry();
        assert_ne!(registry.modules.len(), 0);
    }

    #[test]
    fn test_spawn_nodes_and_wires() {
        let registry = create_registry();
        let preset = Preset::EurorackVibes;
        let mut state = preset.build_state(&registry);
        let (tx, rx) = crossbeam_channel::unbounded();

        let node_defs = spawn_nodes(&registry, &state, &tx);
        assert_eq!(node_defs.len(), state.nodes.len());
        assert!(!rx.is_empty());

        let engine_wires = create_wires(&mut state, &node_defs);
        assert_ne!(engine_wires.len(), 0);
    }

    #[test]
    fn test_create_render_wires() {
        let execution_order = vec![vec![ExecutionUnit::Node(EngineNodeId(uuid::Uuid::nil()))]];
        let engine_wires = vec![audio_engine::graph::Wire {
            output_node: EngineNodeId(uuid::Uuid::nil()),
            output_port: 0,
            input_node: EngineNodeId(uuid::Uuid::nil()),
            input_port: 0,
        }];

        let render_wires = create_render_wires(&engine_wires, &execution_order);
        assert_eq!(render_wires.len(), 1);
    }
}
