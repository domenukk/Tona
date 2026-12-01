use alloc::{boxed::Box, vec};

use crate::{
    commands::AudioCommand,
    engine::{AudioThreadState, NodeAllocation, types::BufferRef},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, NodeId, ProcessContext},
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

// ── AudioThreadState::new ──

#[test]
fn test_new_state_defaults() {
    let state = AudioThreadState::new(2, 44100.0);
    assert_eq!(state.hardware_channels, 2);
    assert_eq!(state.sample_rate, 44100.0);
    assert_eq!(state.nodes.len(), 0);
    assert_eq!(state.topology_wires.len(), 0);
    assert_eq!(state.topology_execution_order.len(), 0);
    assert!(!state.transport.playing);
    assert!(
        state.pending_rebuild,
        "New state starts with pending_rebuild=true"
    );
}

#[test]
fn test_new_state_mono() {
    let state = AudioThreadState::new(1, 48000.0);
    assert_eq!(state.hardware_channels, 1);
    assert_eq!(state.sample_rate, 48000.0);
}

// ── resolve_dense_id ──

#[test]
fn test_resolve_dense_id_known() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));
    assert_eq!(state.resolve_dense_id(id), Some(0));
}

#[test]
fn test_resolve_dense_id_unknown() {
    let state = AudioThreadState::new(2, 44100.0);
    let unknown_id = NodeId::new();
    assert_eq!(state.resolve_dense_id(unknown_id), None);
}

// ── get_node_output ──

#[test]
fn test_get_node_output_no_node() {
    let state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    assert!(state.get_node_output(id, "output").is_none());
}

#[test]
fn test_get_node_output_no_allocation() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));
    // Node exists but no allocation yet
    assert!(state.get_node_output(id, "output").is_none());
}

#[test]
fn test_get_node_output_with_audio_buffer() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    let mut state = AudioThreadState::new(2, 44100.0);
    state.pool = AudioBufferPool::new();
    crate::buffer_pool::clear_global_pool();

    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));

    // Set up audio buffer at slot 0
    let mut buf = state.pool.get_audio_buffer(64, 1);
    buf.as_raw_mut().fill(0.75);
    state.buffers.push(Some(DataValue::Audio(buf)));

    // Node 0 outputs to buffer 0
    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![],
        outputs: vec![BufferRef::Audio(0)],
        first_fx_track_id: None,
        output_track_id: None,
    }));

    let output = state.get_node_output(id, "output");
    assert!(output.is_some());
    assert_eq!(output.unwrap()[0], 0.75);
}

#[test]
fn test_get_node_output_empty_buffer_slot() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));

    // Buffer slot exists but is None
    state.buffers.push(None);

    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![],
        outputs: vec![BufferRef::Audio(0)],
        first_fx_track_id: None,
        output_track_id: None,
    }));

    assert!(state.get_node_output(id, "output").is_none());
}

// ── resolve_dense_id after despawn ──

#[test]
fn test_resolve_dense_id_after_despawn() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));
    assert_eq!(state.resolve_dense_id(id), Some(0));

    state.handle_command(AudioCommand::DespawnNode(id));
    // Dense ID mapping is removed on despawn
    assert_eq!(state.resolve_dense_id(id), None);
}

// ── Sequential dense IDs ──

#[test]
fn test_dense_ids_are_sequential() {
    let mut state = AudioThreadState::new(2, 44100.0);
    let ids: alloc::vec::Vec<NodeId> = (0..5)
        .map(|_| {
            let id = NodeId::new();
            state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));
            id
        })
        .collect();

    for (expected_dense, id) in ids.iter().enumerate() {
        assert_eq!(
            state.resolve_dense_id(*id),
            Some(expected_dense),
            "Node {expected_dense} should have dense_id {expected_dense}"
        );
    }
}

// ── get_node_output with port index beyond definition ──

#[test]
fn test_get_node_output_wrong_port_name() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    let mut state = AudioThreadState::new(2, 44100.0);
    state.pool = AudioBufferPool::new();
    crate::buffer_pool::clear_global_pool();

    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));

    let buf = state.pool.get_audio_buffer(64, 1);
    state.buffers.push(Some(DataValue::Audio(buf)));
    state.node_allocations.push(Some(NodeAllocation {
        inputs: vec![],
        outputs: vec![BufferRef::Audio(0)],
        first_fx_track_id: None,
        output_track_id: None,
    }));

    // get_node_output ignores the port name (_pin is unused); it returns
    // the first Audio output buffer found. Verify it still works:
    assert!(
        state.get_node_output(id, "nonexistent").is_some(),
        "get_node_output should return the first audio buffer regardless of pin name"
    );
}

// ── hardware_channels and sample_rate preserved after operations ──

#[test]
fn test_state_preserves_config_after_spawn_despawn() {
    let mut state = AudioThreadState::new(8, 96000.0);
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));
    state.handle_command(AudioCommand::DespawnNode(id));
    assert_eq!(state.hardware_channels, 8);
    assert_eq!(state.sample_rate, 96000.0);
}

#[derive(Debug)]
struct TrackedDropPayload(alloc::sync::Arc<core::sync::atomic::AtomicUsize>);

impl Drop for TrackedDropPayload {
    fn drop(&mut self) {
        self.0.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn test_unclaimed_deferred_drop_200_commands_zero_leak_zero_overflow() {
    use core::sync::atomic::{AtomicUsize, Ordering};

    // 1. Non-RT unclaimed state drops all 200 retired command payloads immediately.
    {
        let drops = alloc::sync::Arc::new(AtomicUsize::new(0));
        let mut state = AudioThreadState::new(2, 44_100.0);
        let id = NodeId::new();
        state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));
        for _ in 0..200 {
            let msg: alloc::sync::Arc<dyn crate::graph::CustomGraphMessage> =
                alloc::sync::Arc::new(TrackedDropPayload(alloc::sync::Arc::clone(&drops)));
            state.handle_command(AudioCommand::SendNodeMessage(
                id,
                crate::graph::GraphMessage::Custom(msg),
            ));
        }
        assert_eq!(
            state.deferred_drop_producer.overflow_count(),
            0,
            "Unclaimed non-RT state must never overflow DeferredDropRing"
        );
        assert_eq!(
            drops.load(Ordering::SeqCst),
            200,
            "All 200 non-RT payloads must be dropped with zero leaks"
        );
    }

    // 2. RT / no_std unclaimed path (`deferred_drop_consumer.is_some()` while `in_rt`):
    //    evicts oldest item cleanly past 128 slots with zero `overflow_count` / `error!` spam
    //    and zero leaked refcounts on drain or `AudioThreadState` drop.
    {
        let drops = alloc::sync::Arc::new(AtomicUsize::new(0));
        let mut state = AudioThreadState::new(2, 44_100.0);
        state.custom_msg_gc_queue = None;
        let id = NodeId::new();
        state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));

        let anchors: alloc::vec::Vec<alloc::sync::Arc<dyn crate::graph::CustomGraphMessage>> = (0
            ..200)
            .map(|_| {
                let msg: alloc::sync::Arc<dyn crate::graph::CustomGraphMessage> =
                    alloc::sync::Arc::new(TrackedDropPayload(alloc::sync::Arc::clone(&drops)));
                msg
            })
            .collect();
        {
            #[cfg(feature = "std")]
            let _rt_guard = crate::safety::RealTimeGuard::new();
            for msg in &anchors {
                state.handle_command(AudioCommand::SendNodeMessage(
                    id,
                    crate::graph::GraphMessage::Custom(alloc::sync::Arc::clone(msg)),
                ));
            }
        }

        assert_eq!(
            state.deferred_drop_producer.overflow_count(),
            0,
            "Unclaimed DeferredDropRing must recycle oldest slots instead of overflowing with error! spam"
        );
        drop(state);
        drop(anchors);
        assert_eq!(
            drops.load(Ordering::SeqCst),
            200,
            "Dropping unclaimed AudioThreadState must free all 200 retired payloads (zero leaks)"
        );
    }
}

#[test]
fn test_claimed_deferred_drop_overflow_never_leaks_via_mem_forget() {
    use core::sync::atomic::{AtomicUsize, Ordering};

    let drops = alloc::sync::Arc::new(AtomicUsize::new(0));
    let mut state = AudioThreadState::new(2, 44_100.0);
    state.custom_msg_gc_queue = None;
    let mut collector = state
        .take_deferred_drop_consumer()
        .expect("consumer must be present on fresh state");
    let id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(id, Box::new(PassthroughNode)));

    let anchors: alloc::vec::Vec<alloc::sync::Arc<dyn crate::graph::CustomGraphMessage>> = (0..200)
        .map(|_| {
            let msg: alloc::sync::Arc<dyn crate::graph::CustomGraphMessage> =
                alloc::sync::Arc::new(TrackedDropPayload(alloc::sync::Arc::clone(&drops)));
            msg
        })
        .collect();
    {
        #[cfg(feature = "std")]
        let _rt_guard = crate::safety::RealTimeGuard::new();
        for msg in &anchors {
            state.handle_command(AudioCommand::SendNodeMessage(
                id,
                crate::graph::GraphMessage::Custom(alloc::sync::Arc::clone(msg)),
            ));
        }
    }

    assert_eq!(
        state.deferred_drop_producer.overflow_count(),
        200 - crate::deferred_drop::DEFAULT_DEFERRED_DROP_CAPACITY as u64,
        "Claimed ring should count overflows beyond 128 capacity"
    );
    let drained = collector.drain();
    assert_eq!(
        drained,
        crate::deferred_drop::DEFAULT_DEFERRED_DROP_CAPACITY
    );
    drop(anchors);
    assert_eq!(
        drops.load(Ordering::SeqCst),
        200,
        "Overflowed items on claimed ring must be dropped cleanly, never leaked with core::mem::forget"
    );
}
