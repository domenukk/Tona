use alloc::{boxed::Box, sync::Arc, vec, vec::Vec};

use super::*;
use crate::{
    graph::{
        AudioBufferPool, DataBatch, GraphMessage, GraphNode, NodeId, ProcessContext,
        RenderExecutionUnit,
    },
    modules::transient_shaper::TransientShaperNode,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_custom_message_gc() {
        use std::sync::atomic::{AtomicBool, Ordering};

        #[derive(Debug)]
        struct MyCustomMsg(Arc<AtomicBool>);

        impl Drop for MyCustomMsg {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }

        let mut state = AudioThreadState::new(2, 44100.0);
        let gc_queue = Arc::new(crossbeam_queue::ArrayQueue::new(1024));
        state.custom_msg_gc_queue = Some(gc_queue.clone());

        let node_id = NodeId::new();
        let node = Box::new(TransientShaperNode::default());
        state.nodes.push(Some(node));
        state.node_id_to_dense.insert(node_id, 0);
        state.dense_to_id.push(node_id);

        let dropped = Arc::new(AtomicBool::new(false));
        let msg = MyCustomMsg(dropped.clone());

        let graph_msg = GraphMessage::Custom(Arc::new(msg));
        let cmd = AudioCommand::SendNodeMessage(node_id, graph_msg);

        state.handle_command(cmd);

        // At this point, the message should have been processed and pushed to GC queue. And NOT dropped yet!
        assert!(!dropped.load(Ordering::Relaxed));

        // Now UI thread polls GC
        let mut found = false;
        while let Some(m) = gc_queue.pop() {
            drop(m);
            found = true;
        }
        assert!(found, "Expected to find message in GC queue");

        // Now it should be dropped!
        assert!(dropped.load(Ordering::Relaxed));
    }

    #[test]
    fn test_despawn_node_deferred_deallocation() {
        use std::sync::atomic::{AtomicBool, Ordering};

        use crossbeam_queue::ArrayQueue;

        #[derive(Debug)]
        struct DroppingNode(Arc<AtomicBool>);
        impl GraphNode for DroppingNode {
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
        impl Drop for DroppingNode {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }

        let mut state = AudioThreadState::new(2, 44100.0);
        let gc_queue = Arc::new(ArrayQueue::new(1024));
        state.node_gc_queue = Some(gc_queue.clone());

        let node_id = NodeId::new();

        let dropped = Arc::new(AtomicBool::new(false));
        let node = Box::new(DroppingNode(dropped.clone()));

        state.nodes.push(Some(node));
        state.node_id_to_dense.insert(node_id, 0);
        state.dense_to_id.push(node_id);

        let cmd = AudioCommand::DespawnNode(node_id);
        state.handle_command(cmd);

        assert!(!dropped.load(Ordering::Relaxed));
        assert_eq!(gc_queue.len(), 1);

        if let Some(n) = gc_queue.pop() {
            drop(n);
        }

        assert!(dropped.load(Ordering::Relaxed));
    }

    #[test]
    fn test_despawn_node_without_gc_queue_still_works() {
        use std::sync::atomic::{AtomicBool, Ordering};

        #[derive(Debug)]
        struct DroppingNode(Arc<AtomicBool>);
        impl GraphNode for DroppingNode {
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
        impl Drop for DroppingNode {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }

        let mut state = AudioThreadState::new(2, 44100.0);

        let node_id = NodeId::new();

        let dropped = Arc::new(AtomicBool::new(false));
        let node = Box::new(DroppingNode(dropped.clone()));

        state.nodes.push(Some(node));
        state.node_id_to_dense.insert(node_id, 0);
        state.dense_to_id.push(node_id);

        let cmd = AudioCommand::DespawnNode(node_id);
        state.handle_command(cmd);

        assert!(dropped.load(Ordering::Relaxed));
    }

    #[test]
    fn test_ipc_status_queue_wired() {
        use alloc::sync::Arc;

        use crossbeam_queue::ArrayQueue;

        use crate::commands::{AudioCommand, IpcStatus};

        #[derive(Debug)]
        struct StatusEmitterNode {
            shared_buffer: Arc<Vec<f32>>,
        }
        impl GraphNode for StatusEmitterNode {
            crate::impl_graph_node_as_any!();
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn is_generator(&self) -> bool {
                true
            }
            fn process_buffer(
                &mut self,
                inputs: DataBatch,
                _frames: usize,
                _pool: &mut AudioBufferPool,
                ctx: &ProcessContext,
            ) -> DataBatch {
                if let Some(q) = ctx.ipc_status_queue {
                    q.push(IpcStatus::VisualizerReady {
                        node_id: 0,
                        shared_buffer: Arc::clone(&self.shared_buffer),
                    })
                    .unwrap();
                }
                inputs
            }
        }

        let mut state = AudioThreadState::new(2, 44100.0);
        state.pool = AudioBufferPool::new();
        let queue = Arc::new(ArrayQueue::new(64));
        state.ipc_status_queue = Some(Arc::clone(&queue));

        let node_id = NodeId::new();
        let node = Box::new(StatusEmitterNode {
            shared_buffer: Arc::new(alloc::vec![0.0; 64]),
        });
        state.handle_command(AudioCommand::SpawnNode(node_id, node));
        let dense_id = state.node_id_to_dense[&node_id];

        state.topology_execution_order = vec![vec![RenderExecutionUnit::Node(dense_id)]];
        state.ensure_allocations(64, true);

        state.node_bypass_fades.resize(state.nodes.len(), 0.0);
        state.realtime_safety_checks = false;
        state.execute_node_processing(64, 0);

        assert_eq!(queue.len(), 1);
        if let Some(IpcStatus::VisualizerReady { shared_buffer, .. }) = queue.pop() {
            assert_eq!(shared_buffer.len(), 64);
        } else {
            panic!("Expected VisualizerReady message");
        }
    }

    #[test]
    fn test_ipc_commands_handling() {
        use alloc::sync::Arc;

        use crossbeam_queue::ArrayQueue;

        use crate::commands::IpcCommand;

        #[derive(Debug)]
        struct MockNode {
            flushed: bool,
        }
        impl GraphNode for MockNode {
            crate::impl_graph_node_as_any!();
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn process_buffer(
                &mut self,
                inputs: crate::graph::DataBatch,
                _frames: usize,
                _pool: &mut AudioBufferPool,
                _ctx: &ProcessContext,
            ) -> crate::graph::DataBatch {
                inputs
            }
            fn flush(&mut self) {
                self.flushed = true;
            }
        }

        let mut state = AudioThreadState::new(2, 44100.0);
        state.pool = AudioBufferPool::new();

        let queue = Arc::new(ArrayQueue::new(64));
        state.ipc_command_queue = Some(Arc::clone(&queue));

        let node_id = NodeId::new();
        let node = Box::new(MockNode { flushed: false });
        state.nodes.push(Some(node));
        state.node_id_to_dense.insert(node_id, 0);
        state.dense_to_id.push(node_id);

        state
            .parameter_overrides
            .resize(1, [false; crate::graph::context::MAX_NODE_PARAMS]);

        queue
            .push(IpcCommand::BeginGesture {
                node_id: 0,
                param_idx: 5,
            })
            .unwrap();
        state.process_incoming_ipc_commands();
        assert!(state.parameter_overrides[0][5]);

        queue
            .push(IpcCommand::EndGesture {
                node_id: 0,
                param_idx: 5,
            })
            .unwrap();
        state.process_incoming_ipc_commands();
        assert!(!state.parameter_overrides[0][5]);

        queue.push(IpcCommand::Flush).unwrap();
        state.process_incoming_ipc_commands();

        let node = state.nodes[0]
            .as_ref()
            .unwrap()
            .as_any()
            .downcast_ref::<MockNode>()
            .unwrap();
        assert!(node.flushed);
    }

    #[test]
    fn test_sequential_tail_samples_auto_suspend() {
        use alloc::sync::Arc;
        use core::sync::atomic::AtomicU32;

        #[derive(Debug)]
        struct TailMockNode {
            process_count: Arc<AtomicU32>,
        }

        impl GraphNode for TailMockNode {
            crate::impl_graph_node_as_any!();
            fn is_generator(&self) -> bool {
                false
            }
            fn tail_samples(&self) -> u32 {
                128
            }
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn process_buffer(
                &mut self,
                inputs: crate::graph::DataBatch,
                _frames: usize,
                _pool: &mut crate::graph::AudioBufferPool,
                _ctx: &crate::graph::ProcessContext<'_>,
            ) -> crate::graph::DataBatch {
                self.process_count
                    .fetch_add(1, core::sync::atomic::Ordering::SeqCst);
                inputs
            }
        }

        let process_count = Arc::new(AtomicU32::new(0));

        let mut state = AudioThreadState::new(2, 44100.0);
        state.parallel_enabled = false;

        let node_id = NodeId::new();
        let node = TailMockNode {
            process_count: process_count.clone(),
        };
        let def = node.definition();
        state.nodes.push(Some(Box::new(node)));
        state.node_definitions.push(Some(def));
        state.node_id_to_dense.insert(node_id, 0);
        state.dense_to_id.push(node_id);
        state
            .node_allocations
            .push(Some(crate::engine::types::NodeAllocation {
                inputs: vec![],
                outputs: vec![],
                first_fx_track_id: None,
                output_track_id: None,
            }));
        state.node_silent_samples.push(0);

        state.topology_execution_order = vec![vec![RenderExecutionUnit::Node(0)]];
        state.ensure_allocations(64, true);

        // Block 1: silent_samples = 0, tail_samples = 128
        state.node_bypass_fades.resize(state.nodes.len(), 0.0);
        state.execute_node_processing(64, 0);
        assert_eq!(process_count.load(core::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(state.node_silent_samples[0], 64);

        // Block 2: silent_samples = 64, tail_samples = 128
        state.execute_node_processing(64, 64);
        assert_eq!(process_count.load(core::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(state.node_silent_samples[0], 128);

        // Block 3: silent_samples = 128, tail_samples = 128 => SUSPEND
        state.execute_node_processing(64, 128);
        assert_eq!(process_count.load(core::sync::atomic::Ordering::SeqCst), 2); // Unchanged!
        assert_eq!(state.node_silent_samples[0], 192);
    }

    #[test]
    fn test_max_polyphony_voice_stealing() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        let mut state = AudioThreadState::new(1, 44100.0);
        state.pool = AudioBufferPool::new();
        crate::buffer_pool::clear_global_pool();

        let track_id = 42;
        let mut voices = Vec::new();

        // Create 70 voices (exceeding MAX_ACTIVE_VOICES = 64)
        for i in 0..70 {
            voices.push(crate::engine::types::TrackVoiceContext {
                last_rms: 1.0 - (i as f32 / 100.0), // RMS decreases with index
                is_active: true,
                is_released: false,
                active_samples: i as u64, // Age increases with index
                note_id: i,
                node_ids: vec![], // Empty node ids for simplicity
            });
        }

        let mut track_voices = hashbrown::HashMap::new();
        track_voices.insert(track_id, voices);
        state.track_voices = track_voices;

        let ctx = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        state.process_track_polyphony(track_id, 64, &ctx);

        let updated_voices = state.track_voices.get(&track_id).unwrap();

        // Count active voices
        let active_count = updated_voices.iter().filter(|v| v.is_active).count();
        assert_eq!(active_count, 64, "Should have exactly 64 active voices");

        // Verify that voices 64-69 are deactivated
        for (i, voice) in updated_voices.iter().enumerate().take(70).skip(64) {
            assert!(!voice.is_active, "Voice {i} should have been deactivated");
            assert!(
                voice.is_released,
                "Voice {i} should have been marked as released"
            );
        }

        // And voices 0-63 should be active
        for (i, voice) in updated_voices.iter().enumerate().take(64) {
            assert!(voice.is_active, "Voice {i} should be active");
        }
    }
}
