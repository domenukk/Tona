use std::time::Instant;

use audio_engine::graph::NodeId;
use bevy::prelude::*;
use tonarack::audio::{
    backend::{AudioThreadState, RenderWire},
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition,
        ProcessContext,
    },
};

#[derive(Debug, Clone)]
struct SineNode {
    phase: f32,
    freq: f32,
}

impl GraphNode for SineNode {
    audio_engine::impl_graph_node_as_any!();
    fn is_generator(&self) -> bool {
        true
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "BenchAudio".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                tonarack::audio::graph::PortType::Optional,
                "Output",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext,
    ) -> DataBatch {
        let mut output = pool.get_audio_buffer(frames, context.channels);
        let raw = output.as_raw_mut();
        let phase_inc = self.freq / context.sample_rate as f32;
        for i in 0..frames {
            let sample = (self.phase * 2.0 * std::f32::consts::PI).sin();
            self.phase += phase_inc;
            if self.phase > 1.0 {
                self.phase -= 1.0;
            }
            for ch in 0..context.channels {
                if let Some(v) = raw.get_mut(i * context.channels + ch) {
                    *v = sample;
                }
            }
        }
        // SAFETY: We must consume via into_inner to avoid panic on drop.
        pool.return_data_value_vec(inputs.into_inner());
        DataBatch::new(vec![DataValue::Audio(output)])
    }
}

#[derive(Debug, Clone)]
struct AmplifierNode {
    gain: f32,
}

impl GraphNode for AmplifierNode {
    audio_engine::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "BenchAudio".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                tonarack::audio::graph::PortType::Optional,
                "Input",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                tonarack::audio::graph::PortType::Optional,
                "Output",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        let mut inputs_vec = inputs.into_inner();
        let result = if let Some(DataValue::Audio(mut buf)) = inputs_vec.pop() {
            buf.apply_gain(self.gain);
            DataBatch::new(vec![DataValue::Audio(buf)])
        } else {
            DataBatch::new(vec![])
        };
        pool.return_data_value_vec(inputs_vec);
        result
    }
}

#[test]
fn bench_audio_graph_performance() {
    let (monitor_tx, _) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

    // Pre-warm pool additional times for large graph
    state.pool.prewarm();
    state.pool.prewarm();

    // Create a graph with fan-out
    // 1 Sine -> 10 Gain nodes -> 1 Mixer (chaining/fan-in/fan-out)

    let source_id = NodeId::new();
    let dense_id = state.nodes.len();
    let node = SineNode {
        phase: 0.0,
        freq: 440.0,
    };
    let def = node.definition();
    state.nodes.push(Some(Box::new(node)));
    state.node_definitions.push(Some(def));
    state.node_id_to_dense.insert(source_id, dense_id);
    state.dense_to_id.push(source_id);
    state
        .topology_execution_order
        .push(vec![audio_engine::graph::RenderExecutionUnit::Node(
            dense_id,
        )]);

    let mut last_node_id = NodeId::default();

    // Create 100 parallel chains of 5 nodes deep
    for _ in 0..100 {
        let id = NodeId::new();
        let dense_id = state.nodes.len();
        let node = AmplifierNode { gain: 0.9 };
        let def = node.definition();
        state.nodes.push(Some(Box::new(node)));
        state.node_definitions.push(Some(def));
        state.node_id_to_dense.insert(id, dense_id);
        state.dense_to_id.push(id);
        state
            .topology_execution_order
            .push(vec![audio_engine::graph::RenderExecutionUnit::Node(
                dense_id,
            )]);

        // Connect to source (fan-out from source)
        state.topology_wires.push(RenderWire {
            source: source_id,
            source_port: 0,
            target: id,
            target_port: 0,
            feedback: false,
        });

        let mut prev = id;
        for _ in 0..5 {
            let next = NodeId::new();
            let dense_id = state.nodes.len();
            let node = AmplifierNode { gain: 0.9 };
            let def = node.definition();
            state.nodes.push(Some(Box::new(node)));
            state.node_definitions.push(Some(def));
            state.node_id_to_dense.insert(next, dense_id);
            state.dense_to_id.push(next);
            state.topology_execution_order.push(vec![
                audio_engine::graph::RenderExecutionUnit::Node(dense_id),
            ]);

            state.topology_wires.push(RenderWire {
                source: prev,
                source_port: 0,
                target: next,
                target_port: 0,
                feedback: false,
            });
            prev = next;
        }
        last_node_id = prev;
    }

    let last_dense = state.node_id_to_dense.get(&last_node_id).copied();
    state.master_output_node = last_dense;

    let mut output = vec![0.0; 512 * 2];
    let (_tx, rx) = crossbeam_channel::unbounded();

    println!("Starting benchmark with {} nodes...", state.nodes.len());

    let start = Instant::now();
    let iters = 100;
    for _ in 0..iters {
        state.process(&mut output, None, &rx);
    }
    let duration = start.elapsed();
    println!("{iters} iterations took {duration:?}");
    println!("Avg time per block: {:?}", duration / iters);

    // Verify benchmark completed in reasonable time (30s timeout catches hangs)
    assert!(
        duration.as_secs() < 30,
        "Benchmark took too long: {duration:?} (possible hang or regression)"
    );

    println!("last_node_id: {last_node_id:?}");
    println!("last_dense: {last_dense:?}");
    println!("master_output_node: {:?}", state.master_output_node);
    println!("nodes count: {}", state.nodes.len());
    println!("wires count: {}", state.topology_wires.len());
    println!("execution order: {:?}", state.topology_execution_order);
    println!(
        "first 20 output samples: {:?}",
        &output[..20.min(output.len())]
    );

    // Verify output buffer is not all zeros (audio was actually processed)
    let has_nonzero = output.iter().any(|&s| s != 0.0);
    assert!(
        has_nonzero,
        "Audio graph benchmark produced all-zero output"
    );
}

#[test]
fn bench_oscillator_performance() {
    let (monitor_tx, _) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

    // Create 100 OscillatorNodes in parallel
    for _ in 0..100 {
        let id = NodeId::new();
        let dense_id = state.nodes.len();
        state.nodes.push(Some(Box::new(
            tonarack::modules::oscillator::OscillatorNode::default(),
        )));
        state.node_id_to_dense.insert(id, dense_id);
        state.dense_to_id.push(id);
        state
            .topology_execution_order
            .push(vec![audio_engine::graph::RenderExecutionUnit::Node(
                dense_id,
            )]);
    }

    let mut output = vec![0.0; 512 * 2];
    let (_tx, rx) = crossbeam_channel::unbounded();

    println!(
        "Starting Oscillator benchmark with {} nodes...",
        state.nodes.len()
    );

    let start = Instant::now();
    let iters = 500;
    for _ in 0..iters {
        state.process(&mut output, None, &rx);
    }
    let duration = start.elapsed();
    println!("{iters} iterations took {duration:?}");
    println!("Oscillator Avg time per block: {:?}", duration / iters);

    // Verify benchmark completed in reasonable time
    assert!(
        duration.as_secs() < 30,
        "Oscillator benchmark took too long: {duration:?}"
    );
}
