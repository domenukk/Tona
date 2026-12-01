use alloc::vec;

use crate::{
    engine::AudioThreadState,
    graph::{AudioBufferPool, DataValue},
};

/// Insert a track-bus routing entry for cycle-detection tests.
fn insert_track_bus_routing(state: &mut AudioThreadState, track_id: usize, source_track_id: usize) {
    state.track_input_routings.insert(
        track_id,
        crate::track::TrackInputRouting::TrackBus(source_track_id),
    );
}

#[test]
fn test_no_cycles_returns_empty_back_edges() {
    let state = AudioThreadState::new(2, 44100.0);
    let edges = state.get_routing_back_edges();
    assert!(edges.is_empty(), "No routing → no cycles");
}

#[test]
fn test_linear_routing_no_cycle() {
    let mut state = AudioThreadState::new(2, 44100.0);
    insert_track_bus_routing(&mut state, 1, 0);
    insert_track_bus_routing(&mut state, 2, 1);
    let edges = state.get_routing_back_edges();
    assert!(edges.is_empty(), "Linear chain should not be a cycle");
}

#[test]
fn test_simple_cycle_detected() {
    let mut state = AudioThreadState::new(2, 44100.0);
    insert_track_bus_routing(&mut state, 1, 0);
    insert_track_bus_routing(&mut state, 0, 1);
    let edges = state.get_routing_back_edges();
    assert!(
        !edges.is_empty(),
        "Two-node cycle should produce back edges"
    );
}

#[test]
fn test_diamond_graph_no_cycle() {
    let mut state = AudioThreadState::new(2, 44100.0);
    insert_track_bus_routing(&mut state, 1, 0);
    insert_track_bus_routing(&mut state, 2, 0);
    insert_track_bus_routing(&mut state, 3, 1);
    let edges = state.get_routing_back_edges();
    assert!(edges.is_empty(), "Diamond without back-edge is acyclic");
}

#[test]
fn test_three_node_cycle() {
    let mut state = AudioThreadState::new(2, 44100.0);
    insert_track_bus_routing(&mut state, 1, 0);
    insert_track_bus_routing(&mut state, 2, 1);
    insert_track_bus_routing(&mut state, 0, 2);
    let edges = state.get_routing_back_edges();
    assert!(
        !edges.is_empty(),
        "Three-node cycle should produce back edges"
    );
}

#[test]
fn test_restore_ref_counts_empty() {
    let mut state = AudioThreadState::new(2, 44100.0);
    state.buffer_ref_counts.resize(4, 0);
    state.buffer_ref_counts[0] = 99;
    state.restore_ref_counts();
    assert_eq!(
        state.buffer_ref_counts[0], 0,
        "No allocations → all counts zero"
    );
}

#[test]
fn test_restore_ref_counts_with_input_allocations() {
    use crate::engine::types::{BufferRef, NodeAllocation};

    let mut state = AudioThreadState::new(2, 44100.0);
    state.buffer_ref_counts.resize(4, 0);

    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![BufferRef::Audio(0), BufferRef::Audio(1)],
        outputs: vec![BufferRef::Audio(2)],
        first_fx_track_id: None,
        output_track_id: None,
    }));
    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![BufferRef::Audio(1)],
        outputs: vec![BufferRef::Audio(3)],
        first_fx_track_id: None,
        output_track_id: None,
    }));

    state.restore_ref_counts();
    assert_eq!(state.buffer_ref_counts[0], 1, "Buffer 0: read by 1 node");
    assert_eq!(state.buffer_ref_counts[1], 2, "Buffer 1: read by 2 nodes");
    assert_eq!(state.buffer_ref_counts[2], 0, "Buffer 2: not an input");
    assert_eq!(state.buffer_ref_counts[3], 0, "Buffer 3: not an input");
}

#[test]
fn test_restore_ref_counts_master_output() {
    use crate::engine::types::{BufferRef, NodeAllocation};

    let mut state = AudioThreadState::new(2, 44100.0);
    state.buffer_ref_counts.resize(4, 0);

    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![],
        outputs: vec![BufferRef::Audio(2)],
        first_fx_track_id: None,
        output_track_id: None,
    }));
    state.master_output_node = Some(0);

    state.restore_ref_counts();
    assert_eq!(
        state.buffer_ref_counts[2], 1,
        "Master output buffer gets extra ref"
    );
}

#[test]
fn test_collect_node_inputs_no_allocation() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    let mut state = AudioThreadState::new(2, 44100.0);
    state.pool = AudioBufferPool::new();
    crate::buffer_pool::clear_global_pool();

    let batch = state.collect_node_inputs(0);
    assert_eq!(batch.len(), 0, "No allocations → empty batch");
    batch.return_to_pool(&mut state.pool);
}

#[test]
fn test_collect_node_inputs_with_audio_buffer() {
    use crate::engine::types::{BufferRef, NodeAllocation};

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    let mut state = AudioThreadState::new(2, 44100.0);
    state.pool = AudioBufferPool::new();
    crate::buffer_pool::clear_global_pool();

    let mut buf = state.pool.get_audio_buffer(64, 1);
    buf.as_raw_mut().fill(1.5);
    state.buffers.push(Some(DataValue::Audio(buf)));
    state.buffer_ref_counts.push(1);

    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![BufferRef::Audio(0)],
        outputs: vec![],
        first_fx_track_id: None,
        output_track_id: None,
    }));
    state
        .node_definitions
        .push(Some(crate::graph::NodeDefinition::default()));

    let batch = state.collect_node_inputs(0);
    assert_eq!(batch.len(), 1, "One input → one entry");
    match batch.get(0) {
        Some(DataValue::Audio(b)) => {
            assert_eq!(b.as_raw()[0], 1.5, "Should read back the stored value");
        }
        other => panic!("Expected Audio, got {other:?}"),
    }
    batch.return_to_pool(&mut state.pool);
}

#[test]
fn test_collect_node_inputs_empty_ref() {
    use crate::engine::types::{BufferRef, NodeAllocation};

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    let mut state = AudioThreadState::new(2, 44100.0);
    state.pool = AudioBufferPool::new();
    crate::buffer_pool::clear_global_pool();

    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![BufferRef::Empty],
        outputs: vec![],
        first_fx_track_id: None,
        output_track_id: None,
    }));
    state
        .node_definitions
        .push(Some(crate::graph::NodeDefinition::default()));

    let batch = state.collect_node_inputs(0);
    assert_eq!(batch.len(), 1);
    assert!(
        matches!(batch.get(0), Some(DataValue::None)),
        "Empty ref → DataValue::None"
    );
    batch.return_to_pool(&mut state.pool);
}

#[test]
fn test_collect_node_inputs_control_ref() {
    use crate::engine::types::{BufferRef, NodeAllocation};

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    let mut state = AudioThreadState::new(2, 44100.0);
    state.pool = AudioBufferPool::new();
    crate::buffer_pool::clear_global_pool();

    state.control_vars.push(Some(DataValue::Control(42.0)));

    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![BufferRef::Control(0)],
        outputs: vec![],
        first_fx_track_id: None,
        output_track_id: None,
    }));
    state
        .node_definitions
        .push(Some(crate::graph::NodeDefinition::default()));

    let batch = state.collect_node_inputs(0);
    assert_eq!(batch.len(), 1);
    match batch.get(0) {
        Some(DataValue::Control(v)) => {
            assert_eq!(*v, 42.0, "Should read control value");
        }
        other => panic!("Expected Control, got {other:?}"),
    }
    batch.return_to_pool(&mut state.pool);
}

#[test]
fn test_implicit_wires_master_bus_routing() {
    use crate::graph::NodeId;

    let mut state = AudioThreadState::new(2, 44100.0);
    let track0_out = NodeId::new();
    let track1_out = NodeId::new();
    let master_node = NodeId::new();

    state.node_id_to_dense.insert(track0_out, 0);
    state.node_id_to_dense.insert(track1_out, 1);
    state.node_id_to_dense.insert(master_node, 2);
    state.dense_to_id = vec![track0_out, track1_out, master_node];
    state.node_definitions = vec![
        Some(crate::graph::NodeDefinition::default()),
        Some(crate::graph::NodeDefinition::default()),
        Some(crate::graph::NodeDefinition::default()),
    ];
    state.master_output_node = Some(2);

    state.track_output_nodes.insert(0, track0_out);
    state
        .track_output_routings
        .insert(0, crate::track::TrackOutputRouting::MasterBus);
    state.track_output_nodes.insert(1, track1_out);

    let wires = state.get_implicit_wires();
    assert_eq!(wires.len(), 2);
    assert!(
        wires
            .iter()
            .any(|w| w.output_node == track0_out && w.input_node == master_node)
    );
    assert!(
        wires
            .iter()
            .any(|w| w.output_node == track1_out && w.input_node == master_node)
    );
}

#[test]
fn test_restore_ref_counts_modulators_and_track_outputs() {
    use crate::{
        engine::types::{BufferRef, NodeAllocation},
        graph::NodeId,
    };

    let mut state = AudioThreadState::new(2, 44100.0);
    state.buffer_ref_counts.resize(4, 0);

    let mod_node = NodeId::new();
    let track_node = NodeId::new();
    let hw_node = NodeId::new();
    state.node_id_to_dense.insert(mod_node, 0);
    state.node_id_to_dense.insert(track_node, 1);
    state.node_id_to_dense.insert(hw_node, 2);
    state.dense_to_id = vec![mod_node, track_node, hw_node];

    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![],
        outputs: vec![BufferRef::Audio(0)],
        first_fx_track_id: None,
        output_track_id: None,
    }));
    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![],
        outputs: vec![BufferRef::Audio(1)],
        first_fx_track_id: None,
        output_track_id: Some(0),
    }));
    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![],
        outputs: vec![BufferRef::Audio(2)],
        first_fx_track_id: None,
        output_track_id: None,
    }));

    state
        .topology_modulations
        .push(crate::graph::patch::ModulationBinding {
            source_node: mod_node,
            source_port: 0,
            target_node: track_node,
            target_port: 0,
            target_parameter: "gain".into(),
            amount: 0.5,
            curve: crate::graph::ScalingCurve::Linear,
            polarity: crate::graph::PolarityMode::Bipolar,
        });
    state.track_output_nodes.insert(0, track_node);
    state
        .track_output_routings
        .insert(0, crate::track::TrackOutputRouting::MasterBus);
    state.hardware_routing.routes.insert(
        hw_node,
        crate::engine::jack_pipewire::HardwareChannelDest::Channels1_2,
    );

    state.restore_ref_counts();
    assert!(
        state.buffer_ref_counts[0] >= 1,
        "Modulator source buffer must have refcount >= 1"
    );
    assert_eq!(
        state.buffer_ref_counts[1], 1,
        "Non-master track output buffer must have refcount 1"
    );
    assert_eq!(
        state.buffer_ref_counts[2], 1,
        "Hardware output route buffer must have refcount 1"
    );
}
