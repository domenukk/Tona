use alloc::{boxed::Box, vec};

use crate::{
    commands::AudioCommand,
    engine::AudioThreadState,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, NodeId, ProcessContext, Transport},
};

// ── Minimal test node ──

#[derive(Debug)]
struct PassthroughNode;
impl GraphNode for PassthroughNode {
    crate::impl_graph_node_as_any!();
    fn definition(&self) -> crate::graph::NodeDefinition {
        crate::graph::NodeDefinition::default()
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _ctx: &ProcessContext,
    ) -> DataBatch {
        inputs
    }
}

// ── SpawnNode ──

#[test]
fn test_spawn_node_returns_rebuild() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    let node = Box::new(PassthroughNode);
    let rebuild = state.handle_command(AudioCommand::SpawnNode(id, node));
    assert!(rebuild, "SpawnNode should trigger rebuild");
}

#[test]
fn test_spawn_node_registers_dense_id() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    let node = Box::new(PassthroughNode);
    state.handle_command(AudioCommand::SpawnNode(id, node));
    assert_eq!(
        state.resolve_dense_id(id),
        Some(0),
        "First spawned node should be dense_id 0"
    );
    assert_eq!(state.nodes.len(), 1);
}

#[test]
fn test_spawn_multiple_nodes() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id0 = NodeId::new();
    let id1 = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id0, Box::new(PassthroughNode)));
    state.handle_command(AudioCommand::SpawnNode(id1, Box::new(PassthroughNode)));
    assert_eq!(state.resolve_dense_id(id0), Some(0));
    assert_eq!(state.resolve_dense_id(id1), Some(1));
    assert_eq!(state.nodes.len(), 2);
}

// ── DespawnNode ──

#[test]
fn test_despawn_node_returns_rebuild() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));
    let rebuild = state.handle_command(AudioCommand::DespawnNode(id));
    assert!(rebuild, "DespawnNode should trigger rebuild");
}

#[test]
fn test_despawn_node_removes_from_slot() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));
    state.handle_command(AudioCommand::DespawnNode(id));
    // The slot should now be None (tombstoned)
    assert!(
        state.nodes[0].is_none(),
        "Node slot should be None after despawn"
    );

    // Spawning another node should reuse the tombstoned slot 0
    let id2 = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id2, Box::new(PassthroughNode)));
    assert_eq!(state.resolve_dense_id(id2), Some(0));
    assert_eq!(state.nodes.len(), 1);
}

#[test]
fn test_despawn_nonexistent_node_still_rebuilds() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    let rebuild = state.handle_command(AudioCommand::DespawnNode(id));
    assert!(rebuild, "DespawnNode of unknown ID still returns rebuild");
}

// ── ForceRebuild ──

#[test]
fn test_force_rebuild() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let rebuild = state.handle_command(AudioCommand::ForceRebuild);
    assert!(rebuild, "ForceRebuild should return true");
    assert!(state.pending_rebuild, "pending_rebuild flag should be set");
}

// ── Transport Commands ──

#[test]
fn test_set_transport_playing() {
    let mut state = AudioThreadState::new(2, 44100.0);
    assert!(!state.transport.playing);
    let rebuild = state.handle_command(AudioCommand::SetTransportPlaying(true));
    assert!(!rebuild, "SetTransportPlaying should not trigger rebuild");
    assert!(state.transport.playing);
}

#[test]
fn test_set_transport_tempo() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.handle_command(AudioCommand::SetTransportTempo(140.0));
    assert_eq!(state.transport.bpm, 140.0);
}

#[test]
fn test_set_transport_recording() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.handle_command(AudioCommand::SetTransportRecording(true));
    assert!(state.transport.recording);
}

#[test]
fn test_update_transport() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let t = Transport {
        playing: true,
        bpm: 160.0,
        recording: true,
        ..Transport::default()
    };
    let rebuild = state.handle_command(AudioCommand::UpdateTransport(t));
    assert!(!rebuild, "UpdateTransport should not trigger rebuild");
    assert!(state.transport.playing);
    assert_eq!(state.transport.bpm, 160.0);
    assert!(state.transport.recording);
}

// ── InjectMidi ──

#[test]
fn test_inject_midi() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    let rebuild = state.handle_command(AudioCommand::InjectMidi(id, vec![]));
    assert!(!rebuild, "InjectMidi should not trigger rebuild");
    assert_eq!(state.command_scratch.len(), 1);
}

// ── SetMasterOutput ──

#[test]
fn test_set_master_output_some() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));
    let rebuild = state.handle_command(AudioCommand::SetMasterOutput(Some(id)));
    assert!(rebuild, "SetMasterOutput should trigger rebuild");
    assert_eq!(state.master_output_node, Some(0));
}

#[test]
fn test_set_master_output_none() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.master_output_node = Some(99);
    state.handle_command(AudioCommand::SetMasterOutput(None));
    assert!(state.master_output_node.is_none());
}

#[test]
fn test_set_master_output_pending_when_node_missing() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    // Don't spawn the node — it should go to pending
    state.handle_command(AudioCommand::SetMasterOutput(Some(id)));
    assert!(state.master_output_node.is_none());
    assert_eq!(state.pending_master_output_node, Some(id));
}

// ── VCA Groups ──

#[test]
fn test_update_vca_group_new() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.handle_command(AudioCommand::UpdateVcaGroup {
        vca_group_id: 0,
        volume: 0.8,
        mute: false,
    });
    let group = state.vca_groups.get(&0).expect("VCA group should exist");
    assert_eq!(group.volume, 0.8);
    assert!(!group.mute);
}

#[test]
fn test_update_vca_group_existing() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.handle_command(AudioCommand::UpdateVcaGroup {
        vca_group_id: 0,
        volume: 0.5,
        mute: false,
    });
    state.handle_command(AudioCommand::UpdateVcaGroup {
        vca_group_id: 0,
        volume: 0.3,
        mute: true,
    });
    let group = state.vca_groups.get(&0).unwrap();
    assert_eq!(group.volume, 0.3);
    assert!(group.mute);
}

#[test]
fn test_assign_track_to_vca_group() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.handle_command(AudioCommand::AssignTrackToVcaGroup {
        track_id: 5,
        vca_group_id: Some(2),
    });
    assert_eq!(state.track_vca_groups.get(&5), Some(&2));
}

#[test]
fn test_unassign_track_from_vca_group() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.track_vca_groups.insert(5, 2);
    state.handle_command(AudioCommand::AssignTrackToVcaGroup {
        track_id: 5,
        vca_group_id: None,
    });
    assert!(state.track_vca_groups.get(&5).is_none());
}

// ── Track Frozen ──

#[test]
fn test_set_track_frozen() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.handle_command(AudioCommand::SetTrackFrozen {
        track_id: 3,
        is_frozen: true,
    });
    assert_eq!(state.track_frozen_states.get(&3), Some(&true));
}

// ── Max Global Voices ──

#[test]
fn test_set_max_global_voices() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.handle_command(AudioCommand::SetMaxGlobalVoices(32));
    assert_eq!(state.max_global_voices, 32);
}

// ── SetRealtimeSafetyChecks ──

#[test]
fn test_set_realtime_safety_checks() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.handle_command(AudioCommand::SetRealtimeSafetyChecks(false));
    assert!(!state.realtime_safety_checks);
}

// ── Choke/Pad Groups ──

#[test]
fn test_set_choke_group_does_not_panic() {
    let mut state = AudioThreadState::new(2, 44100.0);
    // SetChokeGroup is handled by the catch-all; just verify no panic.
    state.handle_command(AudioCommand::SetChokeGroup(5, Some(2)));
    state.handle_command(AudioCommand::SetChokeGroup(5, None));
}

#[test]
fn test_set_pad_link_does_not_panic() {
    let mut state = AudioThreadState::new(2, 44100.0);
    // SetPadLink is handled by the catch-all; just verify no panic.
    state.handle_command(AudioCommand::SetPadLink(3, Some(7)));
    state.handle_command(AudioCommand::SetPadLink(3, None));
}

// ── process_incoming_commands ──

#[test]
fn test_process_incoming_commands_empty() {
    struct EmptyReceiver;
    impl crate::engine::CommandReceiver for EmptyReceiver {
        fn try_receive(&self) -> Option<AudioCommand> {
            None
        }
    }
    let mut state = AudioThreadState::new(2, 44100.0);
    let rx = EmptyReceiver;
    let rebuild = state.process_incoming_commands(&rx);
    assert!(!rebuild, "No commands → no rebuild");
}

#[test]
fn test_process_incoming_commands_batch_limit() {
    use core::sync::atomic::{AtomicU32, Ordering};

    struct CountingReceiver {
        count: AtomicU32,
    }
    impl crate::engine::CommandReceiver for CountingReceiver {
        fn try_receive(&self) -> Option<AudioCommand> {
            let c = self.count.fetch_add(1, Ordering::Relaxed);
            if c < 400 {
                Some(AudioCommand::ForceRebuild)
            } else {
                None
            }
        }
    }
    let mut state = AudioThreadState::new(2, 44100.0);
    let rx = CountingReceiver {
        count: AtomicU32::new(0),
    };
    let rebuild = state.process_incoming_commands(&rx);
    assert!(rebuild, "ForceRebuild commands should set rebuild");
    // The batch limit is MAX_COMMANDS_PER_BLOCK; short-circuit means try_receive is called exactly that many times
    let received = rx.count.load(Ordering::Relaxed);
    assert_eq!(
        received,
        super::MAX_COMMANDS_PER_BLOCK as u32,
        "Should stop after processing MAX_COMMANDS_PER_BLOCK commands"
    );
}

// ── IPC Commands ──

#[test]
fn test_handle_ipc_begin_end_gesture() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state
        .parameter_overrides
        .resize(2, [false; crate::graph::context::MAX_NODE_PARAMS]);

    state.handle_ipc_command(crate::commands::IpcCommand::BeginGesture {
        node_id: 0,
        param_idx: 5,
    });
    assert!(state.parameter_overrides[0][5]);

    state.handle_ipc_command(crate::commands::IpcCommand::EndGesture {
        node_id: 0,
        param_idx: 5,
    });
    assert!(!state.parameter_overrides[0][5]);
}

#[test]
fn test_handle_ipc_flush() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));
    // Flush should not panic even with nodes present
    let rebuild = state.handle_ipc_command(crate::commands::IpcCommand::Flush);
    assert!(!rebuild, "Flush should not trigger rebuild");
}

// ── SelectCompingTake ──

#[test]
fn test_select_comping_take() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.handle_command(AudioCommand::SelectCompingTake {
        track_id: 0,
        take_id: Some(3),
    });
    assert_eq!(state.track_active_takes.get(&0), Some(&3));

    state.handle_command(AudioCommand::SelectCompingTake {
        track_id: 0,
        take_id: None,
    });
    assert!(state.track_active_takes.get(&0).is_none());
}

// ── Param-aware test node ──

#[derive(Debug)]
struct ParamNode {
    params: hashbrown::HashMap<alloc::string::String, f32>,
    fast_params: [f32; 4],
    bypassed: bool,
}
impl ParamNode {
    fn new() -> Self {
        Self {
            params: hashbrown::HashMap::new(),
            fast_params: [0.0; 4],
            bypassed: false,
        }
    }
}
impl GraphNode for ParamNode {
    crate::impl_graph_node_as_any!();
    fn definition(&self) -> crate::graph::NodeDefinition {
        crate::graph::NodeDefinition::default()
    }
    fn set_bypass(&mut self, bypass: bool) {
        self.bypassed = bypass;
    }
    fn is_bypassed(&self) -> bool {
        self.bypassed
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let DataValue::Control(v) = value {
            self.params.insert(name.into(), v);
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        self.params.get(name).map(|v| DataValue::Control(*v))
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        if (idx as usize) < self.fast_params.len() {
            self.fast_params[idx as usize] = value;
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        self.fast_params.get(idx as usize).copied()
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _ctx: &ProcessContext,
    ) -> DataBatch {
        inputs
    }
}

// ── UpdateParam ──

#[test]
fn test_update_param_sets_value() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(ParamNode::new())));
    let rebuild = state.handle_command(AudioCommand::UpdateParam(id, "volume".into(), 0.75));
    assert!(!rebuild, "UpdateParam should not trigger rebuild");

    let node = state.nodes[0].as_ref().unwrap();
    match node.get_parameter("volume") {
        Some(DataValue::Control(v)) => assert_eq!(v, 0.75),
        other => panic!("Expected Control(0.75), got {other:?}"),
    }
}

#[test]
fn test_update_param_unknown_node_no_panic() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let unknown = NodeId::new();
    // Should not panic even though node doesn't exist
    let rebuild = state.handle_command(AudioCommand::UpdateParam(unknown, "volume".into(), 1.0));
    assert!(!rebuild);
}

#[test]
fn gate_r_set_node_parameter_direct_updates_param_and_bypass_without_queue() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(ParamNode::new())));
    let dense_id = *state.node_id_to_dense.get(&id).expect("dense slot");

    assert!(state.set_node_parameter_direct(dense_id, id, "volume", 0.625));
    match state.nodes[dense_id]
        .as_ref()
        .expect("spawned node")
        .get_parameter("volume")
    {
        Some(DataValue::Control(v)) => assert_eq!(v, 0.625),
        other => panic!("Expected Control(0.625), got {other:?}"),
    }

    assert!(state.set_node_parameter_direct(dense_id, id, "bypass", 1.0));
    assert!(state.nodes[dense_id].as_ref().expect("node").is_bypassed());
    assert!(state.set_node_parameter_direct(dense_id, id, "bypass", 0.0));
    assert!(!state.nodes[dense_id].as_ref().expect("node").is_bypassed());

    // Out-of-bounds dense index must return false cleanly without panicking.
    assert!(!state.set_node_parameter_direct(999, id, "volume", 0.5));
}

// ── UpdateParamIndexed ──

#[test]
fn test_update_param_indexed_sets_value() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(ParamNode::new())));
    state.handle_command(AudioCommand::UpdateParamIndexed(id, 2, 0.42));

    let node = state.nodes[0].as_ref().unwrap();
    assert_eq!(node.get_parameter_fast(2), Some(0.42));
}

// ── SetGain ──

#[test]
fn test_set_gain_updates_node() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(ParamNode::new())));
    let rebuild = state.handle_command(AudioCommand::SetGain(id, 0.5));
    assert!(!rebuild, "SetGain should not trigger rebuild");

    let node = state.nodes[0].as_ref().unwrap();
    match node.get_parameter("gain") {
        Some(DataValue::Control(v)) => assert_eq!(v, 0.5),
        other => panic!("Expected Control(0.5), got {other:?}"),
    }
}

#[test]
fn test_set_gain_unknown_node_no_panic() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let unknown = NodeId::new();
    let rebuild = state.handle_command(AudioCommand::SetGain(unknown, 0.5));
    assert!(!rebuild);
}

// ── UpdateNodeParameter ──

#[test]
fn test_update_node_parameter_does_not_panic() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(ParamNode::new())));
    let rebuild = state.handle_command(AudioCommand::UpdateNodeParameter(
        id,
        "mix".into(),
        DataValue::Control(0.33),
    ));
    assert!(!rebuild, "UpdateNodeParameter should not trigger rebuild");
    let node = state.nodes[0].as_ref().unwrap();
    assert_eq!(node.get_parameter("mix"), Some(DataValue::Control(0.33)));
}

// ── SetParameterOverride ──

#[test]
fn test_set_parameter_override() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(ParamNode::new())));

    // Set up node definitions so the param index lookup works
    state.node_definitions.resize(1, None);
    state.node_definitions[0] = Some(crate::graph::NodeDefinition {
        inputs: vec![],
        outputs: vec![],
        name: "test".into(),
    });

    state
        .parameter_overrides
        .resize(1, [false; crate::graph::context::MAX_NODE_PARAMS]);

    state.handle_command(AudioCommand::SetParameterOverride {
        node_id: id,
        param_name: "volume".into(),
        active: true,
    });
    // SetParameterOverride should not panic on unknown param names
}

// ── InjectMidi with events ──

#[test]
fn test_inject_midi_with_multiple_events() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    let events = vec![
        crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::events::MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        },
        crate::events::TimedMidiEvent {
            timing: 32,
            event: crate::events::MidiEvent::NoteOff {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        },
    ];
    state.handle_command(AudioCommand::InjectMidi(id, events));
    assert_eq!(
        state.command_scratch.len(),
        1,
        "Should batch events for one node"
    );
}

#[test]
fn test_update_transport_config_preserves_playhead_and_compares_time_sig_soft_free() {
    let mut state = AudioThreadState::new(2, 48_000.0);
    state.handle_command(AudioCommand::UpdateTransport(Transport {
        playing: true,
        bpm: 120.0,
        position: 4.0,
        ..Transport::default()
    }));
    let initial_samples = state.transport.position_samples;
    let initial_arc_ptr = alloc::sync::Arc::as_ptr(&state.transport.time_sig_map);

    // Signed-zero (-0.0 vs +0.0) identical `(beat, num, den)` map keeps existing `Arc` pointer
    // and preserves sample-accurate playhead.
    let same_map = alloc::sync::Arc::new(vec![(-0.0, 4, 4)]);
    let rebuild = state.handle_command(AudioCommand::UpdateTransportConfig {
        playback_speed: 1.25,
        time_sig_map: same_map,
        loop_enabled: true,
        loop_start: 0.0,
        loop_end: 16.0,
        smpte_frame_rate: 30.0,
        smpte_offset_seconds: 1.5,
    });
    assert!(!rebuild);
    assert_eq!(state.transport.position, 4.0);
    assert_eq!(state.transport.position_samples, initial_samples);
    assert_eq!(state.transport.playback_speed, 1.25);
    assert!(state.transport.loop_enabled);
    assert_eq!(
        alloc::sync::Arc::as_ptr(&state.transport.time_sig_map),
        initial_arc_ptr
    );

    // Distinct time-signature map swaps in the new `Arc`.
    let updated_map = alloc::sync::Arc::new(vec![(0.0, 4, 4), (8.0, 7, 8)]);
    let updated_ptr = alloc::sync::Arc::as_ptr(&updated_map);
    state.handle_command(AudioCommand::UpdateTransportConfig {
        playback_speed: 1.0,
        time_sig_map: updated_map,
        loop_enabled: false,
        loop_start: 0.0,
        loop_end: 8.0,
        smpte_frame_rate: 25.0,
        smpte_offset_seconds: 0.0,
    });
    assert_eq!(
        alloc::sync::Arc::as_ptr(&state.transport.time_sig_map),
        updated_ptr
    );
    assert_eq!(
        state.transport.time_sig_map.as_slice(),
        &[(0.0, 4, 4), (8.0, 7, 8)]
    );
}
