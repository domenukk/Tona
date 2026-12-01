use alloc::{boxed::Box, vec, vec::Vec};

use crate::{
    commands::AudioCommand,
    engine::{
        state::AudioThreadState,
        types::{BufferRef, CommandReceiver, NodeAllocation},
    },
    graph::{
        AudioBufferPool, DataBatch, DataValue, DenseNodeId, GraphNode, NodeId, ProcessContext,
        RenderExecutionUnit,
    },
};

// -----------------------------------------------------------------------
// Shared test helpers / mock nodes
// -----------------------------------------------------------------------

/// A node that outputs a constant DC value on a single audio port.
#[derive(Debug)]
struct DCNode(f32);

impl GraphNode for DCNode {
    crate::impl_graph_node_as_any!();
    fn definition(&self) -> crate::graph::NodeDefinition {
        crate::graph::NodeDefinition {
            name: alloc::string::String::from("DCNode"),
            inputs: Vec::new(),
            outputs: Vec::new(),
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

/// A simple `CommandReceiver` backed by a `Vec`.
pub(super) struct VecReceiver {
    commands: core::cell::RefCell<Vec<AudioCommand>>,
}

impl VecReceiver {
    pub(super) fn new(commands: Vec<AudioCommand>) -> Self {
        Self {
            commands: core::cell::RefCell::new(commands),
        }
    }
    fn empty() -> Self {
        Self::new(Vec::new())
    }
}

impl CommandReceiver for VecReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        let mut cmds = self.commands.borrow_mut();
        if cmds.is_empty() {
            None
        } else {
            Some(cmds.remove(0))
        }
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

/// Helper: insert a track-bus routing entry for cycle-detection tests.
fn insert_track_bus_routing(state: &mut AudioThreadState, track_id: usize, source_track_id: usize) {
    state.track_input_routings.insert(
        track_id,
        crate::track::TrackInputRouting::TrackBus(source_track_id),
    );
}

// =======================================================================
// 1. AudioThreadState::new — basic invariants
// =======================================================================

#[test]
fn test_audio_thread_state_initialization() {
    let state = AudioThreadState::new(2, 44100.0);
    assert_eq!(state.sample_rate, 44100.0);
    assert_eq!(state.hardware_channels, 2);
}

#[test]
fn test_new_state_starts_with_pending_rebuild() {
    let state = AudioThreadState::new(2, 44100.0);
    assert!(
        state.pending_rebuild,
        "New state should start with pending_rebuild=true"
    );
}

#[test]
fn test_new_state_has_empty_node_collections() {
    let state = AudioThreadState::new(2, 44100.0);
    assert_eq!(state.nodes.len(), 0);
    assert_eq!(state.node_id_to_dense.len(), 0);
    assert_eq!(state.dense_to_id.len(), 0);
    assert_eq!(state.topology_execution_order.len(), 0);
}

#[test]
fn test_new_state_transport_defaults() {
    let state = AudioThreadState::new(2, 48000.0);
    assert!(!state.transport.playing);
    assert!(!state.transport.recording);
    assert_eq!(state.master_output_node, None);
}

// =======================================================================
// 2. resolve_dense_id / get_node_output
// =======================================================================

#[test]
fn test_resolve_dense_id_returns_none_for_unknown_node() {
    let state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    assert_eq!(state.resolve_dense_id(id), None);
}

#[test]
fn test_resolve_dense_id_returns_correct_mapping() {
    let mut state = fresh_state(2, 44100.0);
    let (node_id, dense_id) = spawn_node(&mut state, Box::new(PassthroughNode));
    assert_eq!(state.resolve_dense_id(node_id), Some(dense_id));
}

#[test]
fn test_get_node_output_returns_none_for_unknown_node() {
    let state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    assert!(state.get_node_output(id, "output").is_none());
}

// =======================================================================
// 3. Command handling — SpawnNode / DespawnNode
// =======================================================================

#[test]
fn test_spawn_node_via_command() {
    let mut state = fresh_state(2, 44100.0);
    let node_id = NodeId::new();
    let rebuild = state.handle_command(AudioCommand::SpawnNode(node_id, Box::new(PassthroughNode)));
    assert!(rebuild, "SpawnNode should trigger rebuild");
    assert_eq!(state.resolve_dense_id(node_id), Some(0));
    assert!(state.nodes[0].is_some());
}

#[test]
fn test_despawn_node_removes_mapping() {
    let mut state = fresh_state(2, 44100.0);
    let node_id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(node_id, Box::new(PassthroughNode)));
    assert!(state.resolve_dense_id(node_id).is_some());

    let rebuild = state.handle_command(AudioCommand::DespawnNode(node_id));
    assert!(rebuild, "DespawnNode should trigger rebuild");
    assert!(state.nodes[0].is_none(), "Node slot should be vacated");
}

#[test]
fn test_despawn_nonexistent_node_does_not_panic() {
    let mut state = fresh_state(2, 44100.0);
    let unknown_id = NodeId::new();
    // Should not panic
    let rebuild = state.handle_command(AudioCommand::DespawnNode(unknown_id));
    assert!(rebuild);
}

// =======================================================================
// 4. Command handling — transport commands
// =======================================================================

#[test]
fn test_set_transport_playing() {
    let mut state = fresh_state(2, 44100.0);
    assert!(!state.transport.playing);
    state.handle_command(AudioCommand::SetTransportPlaying(true));
    assert!(state.transport.playing);
}

#[test]
fn test_set_transport_tempo() {
    let mut state = fresh_state(2, 44100.0);
    state.handle_command(AudioCommand::SetTransportTempo(140.0));
    assert_eq!(state.transport.bpm, 140.0);
}

#[test]
fn test_set_transport_recording() {
    let mut state = fresh_state(2, 44100.0);
    state.handle_command(AudioCommand::SetTransportRecording(true));
    assert!(state.transport.recording);
}

// =======================================================================
// 5. Command handling — parameter updates
// =======================================================================

#[test]
fn test_update_param_on_existing_node() {
    let mut state = fresh_state(2, 44100.0);
    let node_id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(
        node_id,
        Box::new(crate::modules::transient_shaper::TransientShaperNode::default()),
    ));
    // Should not panic
    state.handle_command(AudioCommand::UpdateParam(node_id, "attack".into(), 0.75));
}

#[test]
fn test_update_param_on_missing_node_does_not_panic() {
    let mut state = fresh_state(2, 44100.0);
    let unknown = NodeId::new();
    // Should not panic, just log a warning
    state.handle_command(AudioCommand::UpdateParam(unknown, "gain".into(), 0.5));
}

// =======================================================================
// 6. process_incoming_commands — batching
// =======================================================================

#[test]
fn test_process_incoming_commands_drains_receiver() {
    let mut state = fresh_state(2, 44100.0);
    let rx = VecReceiver::new(vec![
        AudioCommand::SetTransportPlaying(true),
        AudioCommand::SetTransportTempo(120.0),
    ]);
    let rebuild = state.process_incoming_commands(&rx);
    assert!(!rebuild, "These commands do not trigger rebuild");
    assert!(state.transport.playing);
    assert_eq!(state.transport.bpm, 120.0);
}

#[test]
fn test_process_incoming_commands_returns_rebuild_true_on_spawn() {
    let mut state = fresh_state(2, 44100.0);
    let rx = VecReceiver::new(vec![AudioCommand::SpawnNode(
        NodeId::new(),
        Box::new(PassthroughNode),
    )]);
    let rebuild = state.process_incoming_commands(&rx);
    assert!(rebuild);
}

#[test]
fn test_process_incoming_commands_empty_receiver() {
    let mut state = fresh_state(2, 44100.0);
    let rx = VecReceiver::empty();
    let rebuild = state.process_incoming_commands(&rx);
    assert!(!rebuild);
}

// =======================================================================
// 7. Node execution — single node
// =======================================================================

#[test]
fn test_execute_single_node_produces_output() {
    let mut state = fresh_state(1, 44100.0);
    let (_node_id, dense_id) = spawn_node(&mut state, Box::new(DCNode(0.42)));

    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![],
        outputs: vec![BufferRef::Audio(0)],
        first_fx_track_id: None,
        output_track_id: None,
    }));
    state.buffers.push(None);

    state.topology_execution_order = vec![vec![RenderExecutionUnit::Node(dense_id)]];
    state.node_bypass_fades.resize(state.nodes.len(), 0.0);
    state.execute_node_processing(64, 0);

    let buf = state.buffers[0]
        .as_ref()
        .expect("Buffer 0 should have output");
    if let DataValue::Audio(buf) = buf {
        assert_eq!(buf.as_raw()[0], 0.42);
        assert_eq!(buf.as_raw().len(), 64);
    } else {
        panic!("Expected Audio buffer");
    }
}

// =======================================================================
// 8. Chain execution — sequential nodes
// =======================================================================

#[test]
fn test_chain_execution_processes_multiple_nodes() {
    let mut state = fresh_state(1, 44100.0);

    let (_, d0) = spawn_node(&mut state, Box::new(DCNode(1.0)));
    let (_, d1) = spawn_node(&mut state, Box::new(PassthroughNode));
    let (_, d2) = spawn_node(&mut state, Box::new(PassthroughNode));

    // Each node needs an allocation
    for i in 0..3 {
        state.node_allocations.push(Some(NodeAllocation {
            inputs: vec![],
            outputs: vec![BufferRef::Audio(i)],
            first_fx_track_id: None,
            output_track_id: None,
        }));
        state.buffers.push(None);
    }

    state.topology_execution_order = vec![vec![RenderExecutionUnit::Chain(vec![d0, d1, d2])]];
    state.node_bypass_fades.resize(state.nodes.len(), 0.0);
    state.node_silent_samples.resize(state.nodes.len(), 0);
    state.execute_node_processing(64, 0);

    // The chain processes all three nodes
    // DC node output should be in buffer 0
    let buf = state.buffers[0]
        .as_ref()
        .expect("Buffer 0 should have output");
    if let DataValue::Audio(buf) = buf {
        assert_eq!(buf.as_raw()[0], 1.0, "DCNode should produce constant 1.0");
    } else {
        panic!("Expected Audio buffer");
    }
}

// =======================================================================
// 9. Buffer management — process_prepare_buffers
// =======================================================================

#[test]
fn test_prepare_buffers_clears_existing_buffers() {
    let mut state = fresh_state(2, 44100.0);

    // Put some audio data into buffers
    let buf = state.pool.get_audio_buffer(64, 1);
    state.buffers.push(Some(DataValue::Audio(buf)));

    state.process_prepare_buffers(None);

    assert!(
        state.buffers[0].is_none(),
        "Buffer should be recycled after prepare"
    );
}

#[test]
fn test_prepare_buffers_with_hardware_input() {
    let mut state = fresh_state(2, 44100.0);
    let input_data = vec![0.5f32; 128]; // 64 frames × 2 channels

    state.process_prepare_buffers(Some(&input_data));

    assert!(
        state.hardware_input.is_some(),
        "Hardware input should be set"
    );
    let hw = state.hardware_input.as_ref().unwrap();
    assert_eq!(hw.as_raw()[0], 0.5);
}

#[test]
fn test_prepare_buffers_without_hardware_input() {
    let mut state = fresh_state(2, 44100.0);
    state.process_prepare_buffers(None);
    assert!(state.hardware_input.is_none());
}

#[test]
fn test_prepare_buffers_resets_control_vars() {
    let mut state = fresh_state(2, 44100.0);
    state.control_vars.push(Some(DataValue::Control(42.0)));
    state.process_prepare_buffers(None);
    // DataValue doesn't implement PartialEq, so check via matching
    match &state.control_vars[0] {
        Some(DataValue::Control(v)) => {
            assert_eq!(*v, 0.0, "Control vars should be reset to 0.0");
        }
        other => panic!("Expected Some(DataValue::Control(0.0)), got {other:?}"),
    }
}

// =======================================================================
// 10. Routing — collect_node_inputs
// =======================================================================

#[test]
fn test_collect_node_inputs_empty_allocation() {
    let mut state = fresh_state(1, 44100.0);
    let (_, dense_id) = spawn_node(&mut state, Box::new(PassthroughNode));
    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![],
        outputs: vec![],
        first_fx_track_id: None,
        output_track_id: None,
    }));
    let batch = state.collect_node_inputs(dense_id);
    assert_eq!(batch.len(), 0, "No inputs should yield empty batch");
    batch.return_to_pool(&mut state.pool);
}

#[test]
fn test_collect_node_inputs_with_audio_ref() {
    let mut state = fresh_state(1, 44100.0);
    let (_, dense_id) = spawn_node(&mut state, Box::new(PassthroughNode));

    // Create an audio buffer in slot 0
    let mut buf = state.pool.get_audio_buffer(64, 1);
    buf.as_raw_mut().fill(0.99);
    state.buffers.push(Some(DataValue::Audio(buf)));
    state.buffer_ref_counts.push(2); // ref count > 1 so it won't be taken

    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![BufferRef::Audio(0)],
        outputs: vec![],
        first_fx_track_id: None,
        output_track_id: None,
    }));

    let batch = state.collect_node_inputs(dense_id);
    assert_eq!(batch.len(), 1);
    if let Some(DataValue::Audio(b)) = batch.get(0) {
        assert_eq!(b.as_raw()[0], 0.99);
    } else {
        panic!("Expected Audio input");
    }
    batch.return_to_pool(&mut state.pool);
}

#[test]
fn test_collect_node_inputs_empty_ref_gives_none() {
    let mut state = fresh_state(1, 44100.0);
    let (_, dense_id) = spawn_node(&mut state, Box::new(PassthroughNode));

    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![BufferRef::Empty],
        outputs: vec![],
        first_fx_track_id: None,
        output_track_id: None,
    }));

    let batch = state.collect_node_inputs(dense_id);
    assert_eq!(batch.len(), 1);
    assert!(
        matches!(batch.get(0), Some(DataValue::None)),
        "Empty ref should produce DataValue::None"
    );
    batch.return_to_pool(&mut state.pool);
}

// =======================================================================
// 11. Routing — restore_ref_counts
// =======================================================================

#[test]
fn test_restore_ref_counts_counts_input_refs() {
    let mut state = fresh_state(1, 44100.0);

    let (_, _d0) = spawn_node(&mut state, Box::new(PassthroughNode));
    let (_, _d1) = spawn_node(&mut state, Box::new(PassthroughNode));

    // Node 0 outputs to buffer 0; Node 1 reads from buffer 0
    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![],
        outputs: vec![BufferRef::Audio(0)],
        first_fx_track_id: None,
        output_track_id: None,
    }));
    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![BufferRef::Audio(0)],
        outputs: vec![BufferRef::Audio(1)],
        first_fx_track_id: None,
        output_track_id: None,
    }));

    state.buffer_ref_counts.resize(2, 0);
    state.restore_ref_counts();
    assert_eq!(
        state.buffer_ref_counts[0], 1,
        "Buffer 0 is referenced by one input"
    );
    assert_eq!(
        state.buffer_ref_counts[1], 0,
        "Buffer 1 is not referenced as input"
    );
}

// =======================================================================
// 12. Routing — cycle detection (back edges)
// =======================================================================

#[test]
fn test_get_routing_back_edges_no_cycle() {
    let state = fresh_state(2, 44100.0);
    let back_edges = state.get_routing_back_edges();
    assert!(back_edges.is_empty(), "No routing = no cycles");
}

#[test]
fn test_get_routing_back_edges_with_cycle() {
    let mut state = fresh_state(2, 44100.0);
    // Track 0 → Track 1, Track 1 → Track 0  (cycle)
    insert_track_bus_routing(&mut state, 0, 1);
    insert_track_bus_routing(&mut state, 1, 0);
    let back_edges = state.get_routing_back_edges();
    assert!(!back_edges.is_empty(), "Cycle should produce back edges");
}

#[test]
fn test_get_routing_back_edges_linear_chain_no_cycle() {
    let mut state = fresh_state(2, 44100.0);
    // Track 0 → Track 1 → Track 2  (no cycle)
    insert_track_bus_routing(&mut state, 1, 0);
    insert_track_bus_routing(&mut state, 2, 1);
    let back_edges = state.get_routing_back_edges();
    assert!(back_edges.is_empty(), "Linear chain has no cycles");
}

// =======================================================================
// 13. MIDI command injection
// =======================================================================

#[test]
fn test_inject_midi_adds_to_scratch() {
    let mut state = fresh_state(2, 44100.0);
    let node_id = NodeId::new();
    let events = vec![crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::events::MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    }];
    state.handle_command(AudioCommand::InjectMidi(node_id, events));
    assert_eq!(state.command_scratch.len(), 1);
    assert_eq!(state.command_scratch[0].0, node_id);
}

// =======================================================================
// 14. MIDI mapping commands
// =======================================================================

#[test]
fn test_add_and_remove_midi_mapping() {
    let mut state = fresh_state(2, 44100.0);
    let binding = crate::events::MidiBinding::CC(crate::events::midi::CC {
        channel: 0,
        controller: 7,
    });
    let mapping = crate::commands::MidiParameterMapping {
        target_node: NodeId::new(),
        target_param: crate::data_model::arranger::ParameterId::Custom("volume".into()),
        min_val: 0.0,
        max_val: 1.0,
    };
    state.handle_command(AudioCommand::AddMidiMapping { binding, mapping });
    assert!(state.midi_mappings.contains_key(&binding));

    state.handle_command(AudioCommand::RemoveMidiMapping { binding });
    assert!(!state.midi_mappings.contains_key(&binding));
}

// =======================================================================
// 15. Force rebuild
// =======================================================================

#[test]
fn test_force_rebuild_sets_pending() {
    let mut state = fresh_state(2, 44100.0);
    state.pending_rebuild = false;
    let rebuild = state.handle_command(AudioCommand::ForceRebuild);
    assert!(rebuild);
    assert!(state.pending_rebuild);
}

// =======================================================================
// 16. SetMasterOutput
// =======================================================================

#[test]
fn test_set_master_output_resolves_dense_id() {
    let mut state = fresh_state(2, 44100.0);
    let (node_id, _dense_id) = spawn_node(&mut state, Box::new(PassthroughNode));
    state.handle_command(AudioCommand::SetMasterOutput(Some(node_id)));
    assert_eq!(state.master_output_node, Some(0));
}

#[test]
fn test_set_master_output_none_clears() {
    let mut state = fresh_state(2, 44100.0);
    state.master_output_node = Some(0);
    state.handle_command(AudioCommand::SetMasterOutput(None));
    assert_eq!(state.master_output_node, None);
}

#[test]
fn test_set_master_output_unknown_node_goes_pending() {
    let mut state = fresh_state(2, 44100.0);
    let unknown = NodeId::new();
    state.handle_command(AudioCommand::SetMasterOutput(Some(unknown)));
    assert_eq!(state.master_output_node, None);
    assert_eq!(state.pending_master_output_node, Some(unknown));
}

// =======================================================================
// 17. SetMaxGlobalVoices / SetRealtimeSafetyChecks
// =======================================================================

#[test]
fn test_set_max_global_voices() {
    let mut state = fresh_state(2, 44100.0);
    state.handle_command(AudioCommand::SetMaxGlobalVoices(32));
    assert_eq!(state.max_global_voices, 32);
}

#[test]
fn test_set_realtime_safety_checks() {
    let mut state = fresh_state(2, 44100.0);
    assert!(state.realtime_safety_checks);
    state.handle_command(AudioCommand::SetRealtimeSafetyChecks(false));
    assert!(!state.realtime_safety_checks);
}

// =======================================================================
// 18. VCA groups
// =======================================================================

#[test]
fn test_update_vca_group_creates_new_group() {
    let mut state = fresh_state(2, 44100.0);
    state.handle_command(AudioCommand::UpdateVcaGroup {
        vca_group_id: 1,
        volume: 0.8,
        mute: false,
    });
    let group = state.vca_groups.get(&1).expect("Group should exist");
    assert_eq!(group.volume, 0.8);
    assert!(!group.mute);
}

#[test]
fn test_update_vca_group_updates_existing() {
    let mut state = fresh_state(2, 44100.0);
    state.handle_command(AudioCommand::UpdateVcaGroup {
        vca_group_id: 1,
        volume: 0.5,
        mute: false,
    });
    state.handle_command(AudioCommand::UpdateVcaGroup {
        vca_group_id: 1,
        volume: 0.3,
        mute: true,
    });
    let group = state.vca_groups.get(&1).unwrap();
    assert_eq!(group.volume, 0.3);
    assert!(group.mute);
}

#[test]
fn test_assign_track_to_vca_group() {
    let mut state = fresh_state(2, 44100.0);
    state.handle_command(AudioCommand::AssignTrackToVcaGroup {
        track_id: 0,
        vca_group_id: Some(1),
    });
    assert_eq!(state.track_vca_groups.get(&0), Some(&1));

    // Remove assignment
    state.handle_command(AudioCommand::AssignTrackToVcaGroup {
        track_id: 0,
        vca_group_id: None,
    });
    assert_eq!(state.track_vca_groups.get(&0), None);
}

// =======================================================================
// 19. Track frozen state
// =======================================================================

#[test]
fn test_set_track_frozen() {
    let mut state = fresh_state(2, 44100.0);
    state.handle_command(AudioCommand::SetTrackFrozen {
        track_id: 0,
        is_frozen: true,
    });
    assert_eq!(state.track_frozen_states.get(&0), Some(&true));
}

#[test]
fn test_select_comping_take() {
    let mut state = fresh_state(2, 44100.0);
    state.handle_command(AudioCommand::SelectCompingTake {
        track_id: 0,
        take_id: Some(42),
    });
    assert_eq!(state.track_active_takes.get(&0), Some(&42));

    state.handle_command(AudioCommand::SelectCompingTake {
        track_id: 0,
        take_id: None,
    });
    assert_eq!(state.track_active_takes.get(&0), None);
}

// =======================================================================
// 20. IPC command handling
// =======================================================================

#[test]
fn test_ipc_begin_end_gesture() {
    let mut state = fresh_state(2, 44100.0);
    state
        .parameter_overrides
        .resize(1, [false; crate::graph::context::MAX_NODE_PARAMS]);

    let queue =
        alloc::sync::Arc::new(crossbeam_queue::ArrayQueue::<crate::commands::IpcCommand>::new(64));
    state.ipc_command_queue = Some(alloc::sync::Arc::clone(&queue));

    queue
        .push(crate::commands::IpcCommand::BeginGesture {
            node_id: 0,
            param_idx: 3,
        })
        .unwrap();
    state.process_incoming_ipc_commands();
    assert!(state.parameter_overrides[0][3]);

    queue
        .push(crate::commands::IpcCommand::EndGesture {
            node_id: 0,
            param_idx: 3,
        })
        .unwrap();
    state.process_incoming_ipc_commands();
    assert!(!state.parameter_overrides[0][3]);
}

// =======================================================================
// 21. Full process cycle — smoke test
// =======================================================================

#[test]
fn test_full_process_cycle_with_empty_graph() {
    let mut state = fresh_state(2, 44100.0);
    let mut output = vec![0.0f32; 128]; // 64 frames × 2 channels
    let rx = VecReceiver::empty();
    // Should not panic
    state.process(&mut output, None, &rx);
}

#[test]
fn test_full_process_cycle_with_one_node() {
    let mut state = fresh_state(2, 44100.0);
    let rx = VecReceiver::new(vec![AudioCommand::SpawnNode(
        NodeId::new(),
        Box::new(PassthroughNode),
    )]);
    let mut output = vec![0.0f32; 128];
    state.process(&mut output, None, &rx);
    // Should not panic and output should remain valid
    for s in &output {
        assert!(s.is_finite(), "Output should be finite");
    }
}

#[derive(Debug)]
struct CountingResetNode {
    process_calls: alloc::sync::Arc<core::sync::atomic::AtomicUsize>,
    reset_calls: alloc::sync::Arc<core::sync::atomic::AtomicUsize>,
    saw_playing: alloc::sync::Arc<core::sync::atomic::AtomicBool>,
}

impl crate::graph::GraphNode for CountingResetNode {
    crate::impl_graph_node_as_any!();

    fn definition(&self) -> crate::graph::NodeDefinition {
        crate::graph::NodeDefinition {
            name: alloc::string::String::from("CountingResetNode"),
            inputs: vec![],
            outputs: vec![crate::graph::PortDefinition::new(
                "out",
                vec![crate::graph::DataType::Audio],
                crate::graph::PortType::Optional,
                "",
            )],
        }
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn process_buffer(
        &mut self,
        inputs: crate::graph::DataBatch,
        frames: usize,
        pool: &mut crate::graph::AudioBufferPool,
        ctx: &crate::graph::ProcessContext<'_>,
    ) -> crate::graph::DataBatch {
        self.process_calls
            .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        if ctx.transport.playing {
            self.saw_playing
                .store(true, core::sync::atomic::Ordering::Relaxed);
        }
        let mut buf = pool.get_audio_buffer(frames, 2);
        buf.as_raw_mut().fill(0.25);
        let mut out = DataBatch::with_capacity_and_pool(1, pool);
        out.push_with_pool(DataValue::Audio(buf), pool);
        inputs.return_to_pool(pool);
        out
    }

    fn reset(&mut self) {
        self.reset_calls
            .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    }
}

#[test]
fn test_warmup_topology_for_jit_executes_nodes_resets_state_and_preserves_transport() {
    use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let mut state = fresh_state(2, 48_000.0);
    let node_id = NodeId::new();
    let process_calls = alloc::sync::Arc::new(AtomicUsize::new(0));
    let reset_calls = alloc::sync::Arc::new(AtomicUsize::new(0));
    let saw_playing = alloc::sync::Arc::new(AtomicBool::new(false));
    let rx = VecReceiver::new(vec![
        AudioCommand::SpawnNode(
            node_id,
            Box::new(CountingResetNode {
                process_calls: alloc::sync::Arc::clone(&process_calls),
                reset_calls: alloc::sync::Arc::clone(&reset_calls),
                saw_playing: alloc::sync::Arc::clone(&saw_playing),
            }),
        ),
        AudioCommand::SetMasterOutput(Some(node_id)),
    ]);

    assert!(state.drain_commands_and_allocate(256, &rx));
    assert_eq!(state.active_node_count(), 1);
    state.transport.playing = false;
    state.transport.position = 3.5;
    state.sync_transport_position_and_samples();
    let expected_samples = state.transport.position_samples;

    let mut scratch = vec![0.0f32; 512];
    let executed = state.warmup_topology_for_jit(&mut scratch, 4, 12, |idx| idx >= 5);
    assert_eq!(executed, 6);
    assert!(process_calls.load(Ordering::Relaxed) >= 6);
    assert!(saw_playing.load(Ordering::Relaxed));
    assert_eq!(reset_calls.load(Ordering::Relaxed), 1);
    assert!(!state.transport.playing);
    assert!((state.transport.position - 3.5).abs() < 1.0e-9);
    assert_eq!(state.transport.position_samples, expected_samples);
    assert!(!state.has_rendered_audio);
}
