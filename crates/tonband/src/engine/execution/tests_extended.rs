#![cfg(test)]

use alloc::{boxed::Box, vec, vec::Vec};

use crate::{
    commands::AudioCommand,
    engine::state::AudioThreadState,
    graph::{
        AudioBufferPool, DataBatch, DataValue, DenseNodeId, GraphNode, NodeId, ProcessContext,
        RenderExecutionUnit,
    },
};

// -----------------------------------------------------------------------
// Shared test helpers (re-used from tests.rs definitions)
// -----------------------------------------------------------------------

/// A pass-through node (returns inputs unchanged).
#[derive(Debug)]
struct PassthroughNode;

impl GraphNode for PassthroughNode {
    crate::impl_graph_node_as_any!();
    fn definition(&self) -> crate::graph::NodeDefinition {
        crate::graph::NodeDefinition {
            name: alloc::string::String::from("PassthroughNode"),
            inputs: Vec::new(),
            outputs: Vec::new(),
        }
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        inputs
    }
}

/// A node that reports non-zero `latency_samples`.
#[derive(Debug)]
struct LatencyNode {
    latency: u32,
}

impl GraphNode for LatencyNode {
    crate::impl_graph_node_as_any!();
    fn definition(&self) -> crate::graph::NodeDefinition {
        crate::graph::NodeDefinition {
            name: alloc::string::String::from("LatencyNode"),
            inputs: Vec::new(),
            outputs: Vec::new(),
        }
    }
    fn latency_samples(&self) -> u32 {
        self.latency
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        inputs
    }
}

/// Helper: creates a fresh `AudioThreadState` with clean buffer pools.
fn fresh_state(channels: usize, sample_rate: f64) -> AudioThreadState {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::clear_global_pool();
    let mut state = AudioThreadState::new(channels, sample_rate);
    state.pool = AudioBufferPool::new();
    state
}

/// Helper: spawns a node into the state, returning its dense ID.
fn spawn_node(state: &mut AudioThreadState, node: Box<dyn GraphNode>) -> (NodeId, DenseNodeId) {
    let node_id = NodeId::new();
    let dense_id = state.nodes.len();
    let def = node.definition();
    state.nodes.push(Some(node));
    state.node_id_to_dense.insert(node_id, dense_id);
    state.dense_to_id.push(node_id);
    if dense_id >= state.node_definitions.len() {
        state.node_definitions.resize(dense_id + 1, None);
    }
    state.node_definitions[dense_id] = Some(def);
    (node_id, dense_id)
}

// =======================================================================
// 22. Latency compensation — propagate_latency_for_node
// =======================================================================

#[test]
fn test_latency_propagation_single_node() {
    let mut state = fresh_state(1, 44100.0);
    let (node_id, dense_id) = spawn_node(&mut state, Box::new(LatencyNode { latency: 256 }));

    state.topology_execution_order = vec![vec![RenderExecutionUnit::Node(dense_id)]];
    state.path_latency_scratch.resize(dense_id + 1, None);

    let mut node_latencies = hashbrown::HashMap::new();
    node_latencies.insert(node_id, 256);

    state.propagate_latency_for_node(dense_id, &node_latencies);

    assert_eq!(
        state.path_latency_scratch[dense_id],
        Some(256),
        "Single node should have path latency = own latency"
    );
}

#[test]
fn test_latency_propagation_chain_accumulates() {
    let mut state = fresh_state(1, 44100.0);

    let (id0, d0) = spawn_node(&mut state, Box::new(LatencyNode { latency: 100 }));
    let (id1, d1) = spawn_node(&mut state, Box::new(LatencyNode { latency: 200 }));

    // Wire d0 → d1
    state.topology_wires.push(crate::commands::RenderWire {
        source: id0,
        source_port: 0,
        target: id1,
        target_port: 0,
        feedback: false,
    });

    state.topology_execution_order = vec![vec![
        RenderExecutionUnit::Node(d0),
        RenderExecutionUnit::Node(d1),
    ]];

    state.path_latency_scratch.resize(2, None);
    state.incoming_wires_scratch.resize(2, None);
    state.incoming_wires_scratch[d1] = Some(vec![state.topology_wires[0].clone()]);

    let mut node_latencies = hashbrown::HashMap::new();
    node_latencies.insert(id0, 100);
    node_latencies.insert(id1, 200);

    state.propagate_latency_for_node(d0, &node_latencies);
    state.propagate_latency_for_node(d1, &node_latencies);

    assert_eq!(state.path_latency_scratch[d0], Some(100));
    assert_eq!(
        state.path_latency_scratch[d1],
        Some(300),
        "Path latency should be 100 (from d0) + 200 (own) = 300"
    );
}

// =======================================================================
// 23. UpdateTopology command
// =======================================================================

#[test]
fn test_update_topology_sets_execution_order() {
    let mut state = fresh_state(2, 44100.0);

    let id0 = NodeId::new();
    let id1 = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id0, Box::new(PassthroughNode)));
    state.handle_command(AudioCommand::SpawnNode(id1, Box::new(PassthroughNode)));

    let rebuild = state.handle_command(AudioCommand::UpdateTopology {
        wires: Vec::new(),
        execution_order: vec![vec![
            crate::graph::ExecutionUnit::Node(id0),
            crate::graph::ExecutionUnit::Node(id1),
        ]],
        definitions: Vec::new(),
        modulations: Vec::new(),
    });
    assert!(rebuild);
    assert_eq!(state.topology_execution_order.len(), 1);
    assert_eq!(state.topology_execution_order[0].len(), 2);
}

#[test]
fn test_update_topology_skips_unknown_nodes() {
    let mut state = fresh_state(2, 44100.0);

    let id0 = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id0, Box::new(PassthroughNode)));

    let unknown = NodeId::new();
    state.handle_command(AudioCommand::UpdateTopology {
        wires: Vec::new(),
        execution_order: vec![vec![
            crate::graph::ExecutionUnit::Node(id0),
            crate::graph::ExecutionUnit::Node(unknown), // This should be skipped
        ]],
        definitions: Vec::new(),
        modulations: Vec::new(),
    });
    // Only the known node should be in the execution order
    assert_eq!(state.topology_execution_order[0].len(), 1);
}

// =======================================================================
// 24. Tracking taps
// =======================================================================

#[test]
fn test_add_and_remove_tracking_tap() {
    let mut state = fresh_state(2, 44100.0);
    let (node_id, dense_id) = spawn_node(&mut state, Box::new(PassthroughNode));

    let (producer, _consumer) = rtrb::RingBuffer::<f32>::new(4096);
    let send_producer = crate::graph::SendProducer(producer);

    state.handle_command(AudioCommand::AddTrackingTap {
        node_id,
        port_name: "output".into(),
        producer: send_producer,
        target_rate: None,
    });

    assert!(state.tracking_taps.len() > dense_id);
    assert_eq!(
        state.tracking_taps[dense_id].as_deref().map(<[_]>::len),
        Some(1)
    );

    state.handle_command(AudioCommand::RemoveTrackingTap {
        node_id,
        port_name: "output".into(),
    });
    assert_eq!(
        state.tracking_taps[dense_id].as_deref().map(<[_]>::len),
        Some(0)
    );
}

// =======================================================================
// 25. Drop implementation — buffer recycling
// =======================================================================

#[test]
fn test_drop_recycles_all_buffers() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::clear_global_pool();

    {
        let mut state = AudioThreadState::new(2, 44100.0);
        state.pool = AudioBufferPool::new();

        // Add various buffers
        let buf = state.pool.get_audio_buffer(64, 1);
        state.buffers.push(Some(DataValue::Audio(buf)));
        let midi_buf = state.pool.get_midi_buffer();
        state.midi_buffers.push(Some(DataValue::Midi(midi_buf)));
    } // Drop should recycle all without panicking
}

// =======================================================================
// 26. Feedback storage across topology rebuilds
// =======================================================================

// Both levels stay below the 0.001 per-node peak trace in `run_node_processing`, whose
// `eprintln!` would otherwise trip the real-time allocation audit under test capture.
/// Output value of the generator that feeds the feedback wire before the rebuild.
const STALE_FEEDBACK_VALUE: f32 = 0.0002;
/// Output value of the generator that owns the same buffer index after the rebuild.
const LIVE_SOURCE_VALUE: f32 = 0.0008;
/// Blocks rendered per topology, enough to fill the feedback storage.
const BLOCKS_PER_TOPOLOGY: usize = 3;
/// Interleaved samples per rendered block (64 mono frames).
const BLOCK_SAMPLES: usize = 64;

fn mono_audio_port(name: &str) -> crate::graph::PortDefinition {
    crate::graph::PortDefinition::new(
        name,
        vec![crate::graph::DataType::Audio],
        crate::graph::PortType::Mandatory,
        "",
    )
}

/// A generator with one declared audio output that emits a constant.
#[derive(Debug)]
struct PortedDcNode(f32);

impl GraphNode for PortedDcNode {
    crate::impl_graph_node_as_any!();
    fn definition(&self) -> crate::graph::NodeDefinition {
        crate::graph::NodeDefinition {
            name: alloc::string::String::from("PortedDcNode"),
            inputs: Vec::new(),
            outputs: vec![mono_audio_port("out")],
        }
    }
    fn is_generator(&self) -> bool {
        true
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        let mut buf = pool.get_audio_buffer(frames, 1);
        buf.as_raw_mut().fill(self.0);
        let mut out = DataBatch::with_capacity_and_pool(1, pool);
        out.push_with_pool(DataValue::Audio(buf), pool);
        inputs.return_to_pool(pool);
        out
    }
}

/// A sink with one declared audio input that records the first input sample.
#[derive(Debug)]
struct ProbeSinkNode(alloc::sync::Arc<core::sync::atomic::AtomicU32>);

impl GraphNode for ProbeSinkNode {
    crate::impl_graph_node_as_any!();
    fn definition(&self) -> crate::graph::NodeDefinition {
        crate::graph::NodeDefinition {
            name: alloc::string::String::from("ProbeSinkNode"),
            inputs: vec![mono_audio_port("in")],
            outputs: Vec::new(),
        }
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        if let Some(DataValue::Audio(buf)) = inputs.get(0)
            && let Some(&first) = buf.as_raw().first()
        {
            self.0
                .store(first.to_bits(), core::sync::atomic::Ordering::Relaxed);
        }
        inputs.return_to_pool(pool);
        DataBatch::with_capacity_and_pool(0, pool)
    }
}

fn wire(source: NodeId, target: NodeId, feedback: bool) -> crate::commands::RenderWire {
    crate::commands::RenderWire {
        source,
        source_port: 0,
        target,
        target_port: 0,
        feedback,
    }
}

fn render_blocks(state: &mut AudioThreadState, commands: Vec<AudioCommand>) {
    let mut queue = commands;
    let mut output = vec![0.0f32; BLOCK_SAMPLES];
    for _ in 0..BLOCKS_PER_TOPOLOGY {
        let rx = crate::engine::execution::tests::VecReceiver::new(core::mem::take(&mut queue));
        state.process(&mut output, None, &rx);
    }
}

/// Regression: buffer indices are renumbered on every rebuild, but the feedback
/// index list used to survive it. A plain wire that later owned a former feedback
/// index then read the frozen feedback copy instead of the live buffer (heard as a
/// replayed tail after a mute on the groovebox master chain).
#[test]
fn test_rebuild_drops_stale_feedback_indices() {
    let mut state = fresh_state(1, 44100.0);
    let observed = alloc::sync::Arc::new(core::sync::atomic::AtomicU32::new(0));
    let old_feedback_source = NodeId::new();
    let live_source = NodeId::new();
    let probe = NodeId::new();
    let second_reader = NodeId::new();

    let feedback_topology = AudioCommand::UpdateTopology {
        wires: vec![wire(old_feedback_source, probe, true)],
        execution_order: vec![
            vec![crate::graph::ExecutionUnit::Node(old_feedback_source)],
            vec![crate::graph::ExecutionUnit::Node(probe)],
        ],
        definitions: Vec::new(),
        modulations: Vec::new(),
    };
    render_blocks(
        &mut state,
        vec![
            AudioCommand::SpawnNode(
                old_feedback_source,
                Box::new(PortedDcNode(STALE_FEEDBACK_VALUE)),
            ),
            AudioCommand::SpawnNode(live_source, Box::new(PortedDcNode(LIVE_SOURCE_VALUE))),
            AudioCommand::SpawnNode(probe, Box::new(ProbeSinkNode(observed.clone()))),
            AudioCommand::SpawnNode(
                second_reader,
                Box::new(ProbeSinkNode(alloc::sync::Arc::new(
                    core::sync::atomic::AtomicU32::new(0),
                ))),
            ),
            feedback_topology,
        ],
    );
    assert_eq!(
        f32::from_bits(observed.load(core::sync::atomic::Ordering::Relaxed)),
        STALE_FEEDBACK_VALUE,
        "the feedback wire must deliver the feedback source"
    );

    // Same buffer index, now a plain fan-out wire with two readers.
    let plain_topology = AudioCommand::UpdateTopology {
        wires: vec![
            wire(live_source, probe, false),
            wire(live_source, second_reader, false),
        ],
        execution_order: vec![
            vec![crate::graph::ExecutionUnit::Node(live_source)],
            vec![crate::graph::ExecutionUnit::Node(probe)],
            vec![crate::graph::ExecutionUnit::Node(second_reader)],
        ],
        definitions: Vec::new(),
        modulations: Vec::new(),
    };
    render_blocks(&mut state, vec![plain_topology]);

    assert!(
        state.feedback_buffer_indices.is_empty(),
        "a topology without feedback wires must not keep feedback indices: {:?}",
        state.feedback_buffer_indices
    );
    assert!(state.feedback_storage.is_empty());
    assert_eq!(
        f32::from_bits(observed.load(core::sync::atomic::Ordering::Relaxed)),
        LIVE_SOURCE_VALUE,
        "a plain wire must read the live buffer, not a stale feedback copy"
    );
}

#[cfg(feature = "super-nodes")]
#[test]
fn test_slices_updated_rewrites_node_id() {
    let mut state = fresh_state(2, 44100.0);
    let status_queue = alloc::sync::Arc::new(crate::queues::StatusQueue::new());
    state.status_queue = Some(status_queue.clone());

    let sampler_id = NodeId::new();
    let sampler = crate::modules::sampler::SamplerNode::new(4);
    let sample_data = alloc::sync::Arc::new(vec![0.5f32; 4096]);

    let cmds = vec![
        AudioCommand::SpawnNode(sampler_id, Box::new(sampler)),
        AudioCommand::UpdateTopology {
            wires: Vec::new(),
            execution_order: vec![vec![crate::graph::ExecutionUnit::Node(sampler_id)]],
            definitions: Vec::new(),
            modulations: Vec::new(),
        },
        AudioCommand::SendNodeMessage(
            sampler_id,
            crate::graph::GraphMessage::LoadSample {
                note: 36,
                data: sample_data,
                sample_rate: Some(44100.0),
                channels: Some(1),
                note_range: None,
                velocity_range: None,
                base_bpm: None,
                layer: 0,
            },
        ),
        AudioCommand::SendNodeMessage(
            sampler_id,
            crate::graph::GraphMessage::TriggerNote {
                note: 36,
                velocity: 1.0,
            },
        ),
    ];

    let mut output = vec![0.0f32; BLOCK_SAMPLES * 2];
    let rx1 = crate::engine::execution::tests::VecReceiver::new(cmds);
    state.process(&mut output, None, &rx1);

    let rx2 =
        crate::engine::execution::tests::VecReceiver::new(vec![AudioCommand::SendNodeMessage(
            sampler_id,
            crate::graph::GraphMessage::DropMarker,
        )]);
    state.process(&mut output, None, &rx2);

    let mut slice_updates = Vec::new();
    while let Some(u) = status_queue.try_receive() {
        if let crate::status::StatusUpdate::SlicesUpdated {
            node_id,
            slice_idx,
            bounds,
        } = u
        {
            slice_updates.push((node_id, slice_idx, bounds));
        }
    }

    assert!(
        slice_updates.len() >= 2,
        "Expected SlicesUpdated statuses after DropMarker, got {slice_updates:?}"
    );
    for (node_id, _, _) in &slice_updates {
        assert_eq!(
            *node_id, sampler_id,
            "SlicesUpdated node_id must be rewritten from nil to sampler_id"
        );
    }
    assert!(slice_updates[0].2.is_some());
    assert!(slice_updates[1].2.is_some());
}

#[test]
fn test_auto_bypass_transition_crossfades_wet_to_dry_without_step_click() {
    const SR: f64 = 44_100.0;
    const FRAMES: usize = 256;
    const DC_INPUT: f32 = 0.85;
    const MAX_ALLOWED_STEP_DELTA: f32 = 0.02;

    let mut state = fresh_state(1, SR);
    state.realtime_safety_checks = true;
    state.last_process_duration_us = 100;

    let source_id = NodeId::new();
    let delay_id = NodeId::new();
    let mut delay = crate::modules::delay::DelayNode::default();
    delay.mix = 1.0;
    delay.mix_smoother.set_immediate(1.0);
    delay.time = 0.20;
    delay.time_smoother.set_immediate(0.20);
    delay.feedback = 0.0;

    let cmds = vec![
        AudioCommand::SpawnNode(source_id, Box::new(PortedDcNode(DC_INPUT))),
        AudioCommand::SpawnNode(delay_id, Box::new(delay)),
        AudioCommand::SetMasterOutput(Some(delay_id)),
        AudioCommand::UpdateTopology {
            wires: vec![wire(source_id, delay_id, false)],
            execution_order: vec![
                vec![crate::graph::ExecutionUnit::Node(source_id)],
                vec![crate::graph::ExecutionUnit::Node(delay_id)],
            ],
            definitions: Vec::new(),
            modulations: Vec::new(),
        },
    ];
    let mut output = vec![0.0f32; FRAMES];
    let empty_rx = crate::engine::execution::tests::VecReceiver::new(Vec::new());
    let init_rx = crate::engine::execution::tests::VecReceiver::new(cmds);
    state.process(&mut output, None, &init_rx);
    for _ in 0..3 {
        state.last_process_duration_us = 100;
        state.process(&mut output, None, &empty_rx);
    }
    let prev_last = output[FRAMES - 1];
    assert!(
        prev_last.abs() < 1e-4,
        "Wet 200 ms delay line must still be at 0.0 after 1024 frames, got {prev_last}"
    );

    // Simulate DSP overload so the next block enters auto-bypass via crossfade_bypass_processing.
    state.last_process_duration_us = 100_000;
    state.process(&mut output, None, &empty_rx);
    assert!(
        state.auto_bypass_active,
        "Expected auto_bypass_active on overload block"
    );

    let mut max_delta = (output[0] - prev_last).abs();
    for pair in output.windows(2) {
        let d = (pair[1] - pair[0]).abs();
        if d > max_delta {
            max_delta = d;
        }
    }
    assert!(
        max_delta < MAX_ALLOWED_STEP_DELTA,
        "Auto-bypass wet->dry crossfade jumped instantaneously: max_delta={max_delta:.4} >= {MAX_ALLOWED_STEP_DELTA}"
    );
}

#[test]
fn test_synth_and_bypassable_fx_dynamic_auto_bypass_drops_zero_notes() {
    const SR: f64 = 44_100.0;
    const CHANNELS: usize = 2;
    const FRAMES: usize = 32;
    const OVERLOAD_US: u32 = 100_000;
    const NORMAL_US: u32 = 50;
    const NOTE_MIDI: u8 = 60;
    const NOTE_VELOCITY: f32 = 1.0;
    const AUDIT_BLOCKS_PER_NOTE: usize = 40;
    const SILENCE_GAP_BLOCKS: usize = 120;
    const AUDIBLE_PEAK_MIN: f32 = 0.05;

    let mut state = fresh_state(CHANNELS, SR);
    state.realtime_safety_checks = true;

    let synth_id = NodeId::new();
    let filter_id = NodeId::new();
    let delay_id = NodeId::new();

    let mut synth = crate::modules::synth::SynthNode::new(1);
    synth.set_parameter_impl("attack", DataValue::Control(0.0));
    synth.set_parameter_impl("decay", DataValue::Control(0.05));
    synth.set_parameter_impl("sustain", DataValue::Control(0.0));
    synth.set_parameter_impl("release", DataValue::Control(0.01));

    let filter = crate::modules::filter_selection::FilterSelectionNode::default();
    let delay = crate::modules::delay::DelayNode::dry();

    let init_cmds = vec![
        AudioCommand::SpawnNode(synth_id, Box::new(synth)),
        AudioCommand::SpawnNode(filter_id, Box::new(filter)),
        AudioCommand::SpawnNode(delay_id, Box::new(delay)),
        AudioCommand::SetMasterOutput(Some(delay_id)),
        AudioCommand::UpdateTopology {
            wires: vec![
                wire(synth_id, filter_id, false),
                wire(filter_id, delay_id, false),
            ],
            execution_order: vec![
                vec![crate::graph::ExecutionUnit::Node(synth_id)],
                vec![crate::graph::ExecutionUnit::Node(filter_id)],
                vec![crate::graph::ExecutionUnit::Node(delay_id)],
            ],
            definitions: Vec::new(),
            modulations: Vec::new(),
        },
    ];

    let mut output = vec![0.0f32; FRAMES * CHANNELS];
    let empty_rx = crate::engine::execution::tests::VecReceiver::new(Vec::new());
    let init_rx = crate::engine::execution::tests::VecReceiver::new(init_cmds);
    state.last_process_duration_us = NORMAL_US;
    state.last_process_frames = FRAMES;
    state.process(&mut output, None, &init_rx);

    // Phase sequence testing NoteOn under: (0) normal, (1) false->true transition,
    // (2) steady overload, (3) true->false transition.
    let phases: [(&str, u32, u32); 4] = [
        ("steady_normal", NORMAL_US, NORMAL_US),
        ("normal_to_overload", NORMAL_US, OVERLOAD_US),
        ("steady_overload", OVERLOAD_US, OVERLOAD_US),
        ("overload_to_normal", OVERLOAD_US, NORMAL_US),
    ];

    for (label, pre_us, trigger_us) in phases {
        for _ in 0..SILENCE_GAP_BLOCKS {
            state.last_process_duration_us = pre_us;
            state.last_process_frames = FRAMES;
            state.process(&mut output, None, &empty_rx);
        }

        let trigger_rx =
            crate::engine::execution::tests::VecReceiver::new(vec![AudioCommand::SendNodeMessage(
                synth_id,
                crate::graph::GraphMessage::TriggerNote {
                    note: NOTE_MIDI,
                    velocity: NOTE_VELOCITY,
                },
            )]);
        state.last_process_duration_us = trigger_us;
        state.last_process_frames = FRAMES;
        state.process(&mut output, None, &trigger_rx);

        let mut peak = output.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
        for block in 1..AUDIT_BLOCKS_PER_NOTE {
            state.last_process_duration_us = if block % 2 == 0 {
                OVERLOAD_US
            } else {
                NORMAL_US
            };
            state.last_process_frames = FRAMES;
            state.process(&mut output, None, &empty_rx);
            for &s in &output {
                peak = peak.max(s.abs());
            }
        }
        assert!(
            peak >= AUDIBLE_PEAK_MIN,
            "SynthNode note dropped during auto_bypass phase '{label}': peak={peak:.6} < {AUDIBLE_PEAK_MIN}"
        );
    }
}

#[cfg(any(feature = "super-nodes", feature = "all_modules"))]
#[test]
fn test_sampler_single_voice_during_auto_bypass_overload_is_not_dropped() {
    const SR: f64 = 44_100.0;
    const CHANNELS: usize = 2;
    const FRAMES: usize = 32;
    const OVERLOAD_US: u32 = 100_000;
    const NOTE_MIDI: u8 = 36;
    const NOTE_VELOCITY: f32 = 1.0;
    const SAMPLE_LEVEL: f32 = 0.5;
    const SAMPLE_LEN: usize = 4096;
    const AUDIT_BLOCKS: usize = 20;
    const AUDIBLE_PEAK_MIN: f32 = 0.05;

    let mut state = fresh_state(CHANNELS, SR);
    state.realtime_safety_checks = true;

    let sampler_id = NodeId::new();
    let sampler = crate::modules::sampler::SamplerNode::new(4);
    let sample_data = alloc::sync::Arc::new(vec![SAMPLE_LEVEL; SAMPLE_LEN]);

    let init_cmds = vec![
        AudioCommand::SpawnNode(sampler_id, Box::new(sampler)),
        AudioCommand::SetMasterOutput(Some(sampler_id)),
        AudioCommand::UpdateTopology {
            wires: Vec::new(),
            execution_order: vec![vec![crate::graph::ExecutionUnit::Node(sampler_id)]],
            definitions: Vec::new(),
            modulations: Vec::new(),
        },
        AudioCommand::SendNodeMessage(
            sampler_id,
            crate::graph::GraphMessage::LoadSample {
                note: NOTE_MIDI,
                data: sample_data,
                sample_rate: Some(SR as f32),
                channels: Some(1),
                note_range: None,
                velocity_range: None,
                base_bpm: None,
                layer: 0,
            },
        ),
    ];

    let mut output = vec![0.0f32; FRAMES * CHANNELS];
    let empty_rx = crate::engine::execution::tests::VecReceiver::new(Vec::new());
    let init_rx = crate::engine::execution::tests::VecReceiver::new(init_cmds);
    state.last_process_duration_us = OVERLOAD_US;
    state.last_process_frames = FRAMES;
    state.process(&mut output, None, &init_rx);
    assert!(
        state.auto_bypass_active,
        "Expected auto_bypass_active to be latched on overload"
    );

    let trigger_rx =
        crate::engine::execution::tests::VecReceiver::new(vec![AudioCommand::SendNodeMessage(
            sampler_id,
            crate::graph::GraphMessage::TriggerNote {
                note: NOTE_MIDI,
                velocity: NOTE_VELOCITY,
            },
        )]);
    state.last_process_duration_us = OVERLOAD_US;
    state.last_process_frames = FRAMES;
    state.process(&mut output, None, &trigger_rx);

    let mut peak = output.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
    for _ in 1..AUDIT_BLOCKS {
        state.last_process_duration_us = OVERLOAD_US;
        state.last_process_frames = FRAMES;
        state.process(&mut output, None, &empty_rx);
        for &s in &output {
            peak = peak.max(s.abs());
        }
    }
    assert!(
        peak >= AUDIBLE_PEAK_MIN,
        "SamplerNode single voice dropped under auto_bypass overload: peak={peak:.6} < {AUDIBLE_PEAK_MIN}"
    );
}

#[test]
fn test_bypassable_fx_chain_dynamic_auto_bypass_preserves_audio() {
    const SR: f64 = 44_100.0;
    const CHANNELS: usize = 2;
    const FRAMES: usize = 32;
    const OVERLOAD_US: u32 = 100_000;
    const NORMAL_US: u32 = 50;
    const DC_LEVEL: f32 = 0.5;
    const BLOCKS: usize = 24;
    const MIN_BLOCK_PEAK: f32 = 0.25;

    for use_chain in [false, true] {
        let mut state = fresh_state(CHANNELS, SR);
        state.realtime_safety_checks = true;

        let src_id = NodeId::new();
        let filter_id = NodeId::new();
        let delay_id = NodeId::new();

        let execution_order = if use_chain {
            vec![
                vec![crate::graph::ExecutionUnit::Node(src_id)],
                vec![crate::graph::ExecutionUnit::Chain(vec![
                    filter_id, delay_id,
                ])],
            ]
        } else {
            vec![
                vec![crate::graph::ExecutionUnit::Node(src_id)],
                vec![crate::graph::ExecutionUnit::Node(filter_id)],
                vec![crate::graph::ExecutionUnit::Node(delay_id)],
            ]
        };

        let init_cmds = vec![
            AudioCommand::SpawnNode(src_id, Box::new(PortedDcNode(DC_LEVEL))),
            AudioCommand::SpawnNode(
                filter_id,
                Box::new(crate::modules::filter_selection::FilterSelectionNode::default()),
            ),
            AudioCommand::SpawnNode(delay_id, Box::new(crate::modules::delay::DelayNode::dry())),
            AudioCommand::SetMasterOutput(Some(delay_id)),
            AudioCommand::UpdateTopology {
                wires: vec![
                    wire(src_id, filter_id, false),
                    wire(filter_id, delay_id, false),
                ],
                execution_order,
                definitions: Vec::new(),
                modulations: Vec::new(),
            },
        ];

        let mut output = vec![0.0f32; FRAMES * CHANNELS];
        let empty_rx = crate::engine::execution::tests::VecReceiver::new(Vec::new());
        let init_rx = crate::engine::execution::tests::VecReceiver::new(init_cmds);
        state.last_process_duration_us = NORMAL_US;
        state.last_process_frames = FRAMES;
        state.process(&mut output, None, &init_rx);

        for block in 0..BLOCKS {
            state.last_process_duration_us = if block % 2 == 0 {
                OVERLOAD_US
            } else {
                NORMAL_US
            };
            state.last_process_frames = FRAMES;
            state.process(&mut output, None, &empty_rx);
            let peak = output.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
            assert!(
                peak >= MIN_BLOCK_PEAK,
                "Bypassable FX chain (use_chain={use_chain}) dropped audio at block {block}: peak={peak:.6}"
            );
        }
    }
}

#[test]
fn test_granular_overload_preserves_emergency_grain_floor() {
    const SR: f64 = 44_100.0;
    const CHANNELS: usize = 2;
    const FRAMES: usize = 64;
    const OVERLOAD_US: u32 = 100_000;
    const NOTE_MIDI: u8 = 60;
    const NOTE_VELOCITY: f32 = 1.0;
    const SAMPLE_LEVEL: f32 = 0.6;
    const SAMPLE_LEN: usize = 4096;
    const AUDIT_BLOCKS: usize = 16;
    const AUDIBLE_PEAK_MIN: f32 = 0.05;

    let mut state = fresh_state(CHANNELS, SR);
    state.realtime_safety_checks = true;

    let granular_id = NodeId::new();
    let granular = crate::modules::granular::GranularNode::default();
    let sample_data = alloc::sync::Arc::new(vec![SAMPLE_LEVEL; SAMPLE_LEN]);

    let init_cmds = vec![
        AudioCommand::SpawnNode(granular_id, Box::new(granular)),
        AudioCommand::SetMasterOutput(Some(granular_id)),
        AudioCommand::UpdateTopology {
            wires: Vec::new(),
            execution_order: vec![vec![crate::graph::ExecutionUnit::Node(granular_id)]],
            definitions: Vec::new(),
            modulations: Vec::new(),
        },
        AudioCommand::SendNodeMessage(
            granular_id,
            crate::graph::GraphMessage::LoadSample {
                note: NOTE_MIDI,
                data: sample_data,
                sample_rate: Some(SR as f32),
                channels: Some(1),
                note_range: None,
                velocity_range: None,
                base_bpm: None,
                layer: 0,
            },
        ),
        AudioCommand::SendNodeMessage(
            granular_id,
            crate::graph::GraphMessage::TriggerNote {
                note: NOTE_MIDI,
                velocity: NOTE_VELOCITY,
            },
        ),
    ];

    let mut output = vec![0.0f32; FRAMES * CHANNELS];
    let empty_rx = crate::engine::execution::tests::VecReceiver::new(Vec::new());
    let init_rx = crate::engine::execution::tests::VecReceiver::new(init_cmds);
    state.last_process_duration_us = OVERLOAD_US;
    state.last_process_frames = FRAMES;
    state.process(&mut output, None, &init_rx);
    assert!(state.auto_bypass_active);

    let mut peak = output.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
    for _ in 1..AUDIT_BLOCKS {
        state.last_process_duration_us = OVERLOAD_US;
        state.last_process_frames = FRAMES;
        state.process(&mut output, None, &empty_rx);
        for &s in &output {
            peak = peak.max(s.abs());
        }
    }
    assert!(
        peak >= AUDIBLE_PEAK_MIN,
        "GranularNode dropped all audio under auto_bypass overload: peak={peak:.6} < {AUDIBLE_PEAK_MIN}"
    );
}

#[test]
fn test_polyphonic_synth_overload_sheds_excess_voices_down_to_floor() {
    const SR: f64 = 44_100.0;
    const CHANNELS: usize = 2;
    const FRAMES: usize = 256;
    const OVERLOAD_US: u32 = 100_000;
    const NORMAL_US: u32 = 50;
    const MAX_VOICES: usize = 12;
    const TRIGGERED_NOTES: [u8; 8] = [48, 52, 55, 60, 64, 67, 72, 76];
    const EXPECTED_EMERGENCY_FLOOR: u32 = 3;
    const FADE_BLOCKS: usize = 4;
    const AUDIBLE_PEAK_MIN: f32 = 0.05;

    let mut state = fresh_state(CHANNELS, SR);
    state.realtime_safety_checks = true;

    let synth_id = NodeId::new();
    let mut synth = crate::modules::synth::SynthNode::new(MAX_VOICES);
    synth.set_parameter_impl("attack", DataValue::Control(0.0));
    synth.set_parameter_impl("sustain", DataValue::Control(1.0));

    let mut init_cmds = vec![
        AudioCommand::SpawnNode(synth_id, Box::new(synth)),
        AudioCommand::SetMasterOutput(Some(synth_id)),
        AudioCommand::UpdateTopology {
            wires: Vec::new(),
            execution_order: vec![vec![crate::graph::ExecutionUnit::Node(synth_id)]],
            definitions: Vec::new(),
            modulations: Vec::new(),
        },
    ];
    for &note in &TRIGGERED_NOTES {
        init_cmds.push(AudioCommand::SendNodeMessage(
            synth_id,
            crate::graph::GraphMessage::TriggerNote {
                note,
                velocity: 1.0,
            },
        ));
    }

    let mut output = vec![0.0f32; FRAMES * CHANNELS];
    let empty_rx = crate::engine::execution::tests::VecReceiver::new(Vec::new());
    let init_rx = crate::engine::execution::tests::VecReceiver::new(init_cmds);
    state.last_process_duration_us = NORMAL_US;
    state.last_process_frames = FRAMES;
    state.process(&mut output, None, &init_rx);

    let dense_id = state.node_id_to_dense[&synth_id];
    let voices_before = state.nodes[dense_id]
        .as_ref()
        .map_or(0, |n| n.active_voices());
    assert_eq!(voices_before, TRIGGERED_NOTES.len() as u32);

    let mut peak = 0.0f32;
    for _ in 0..FADE_BLOCKS {
        state.last_process_duration_us = OVERLOAD_US;
        state.last_process_frames = FRAMES;
        state.process(&mut output, None, &empty_rx);
        for &s in &output {
            peak = peak.max(s.abs());
        }
    }
    let voices_after = state.nodes[dense_id]
        .as_ref()
        .map_or(0, |n| n.active_voices());
    assert_eq!(
        voices_after, EXPECTED_EMERGENCY_FLOOR,
        "Polyphonic SynthNode must shed excess voices down to emergency floor ({EXPECTED_EMERGENCY_FLOOR}), got {voices_after}"
    );
    assert!(
        peak >= AUDIBLE_PEAK_MIN,
        "Preserved emergency floor voices must remain audible: peak={peak:.6}"
    );
}

#[test]
fn test_realtime_safety_checks_disabled_clears_latched_auto_bypass() {
    const SR: f64 = 44_100.0;
    const FRAMES: usize = 64;
    const OVERLOAD_US: u32 = 100_000;

    let mut state = fresh_state(1, SR);
    state.realtime_safety_checks = true;
    state.last_process_duration_us = OVERLOAD_US;
    state.last_process_frames = FRAMES;

    let mut output = vec![0.0f32; FRAMES];
    let empty_rx = crate::engine::execution::tests::VecReceiver::new(Vec::new());
    state.process(&mut output, None, &empty_rx);
    assert!(
        state.auto_bypass_active,
        "Expected auto_bypass_active to latch on overload"
    );

    // Disabling realtime_safety_checks must immediately clear auto_bypass_active
    // even while last_process_duration_us remains above hysteresis.
    state.realtime_safety_checks = false;
    state.last_process_duration_us = OVERLOAD_US;
    state.last_process_frames = FRAMES;
    state.process(&mut output, None, &empty_rx);
    assert!(
        !state.auto_bypass_active,
        "Disabling realtime_safety_checks must clear latched auto_bypass_active"
    );
}
