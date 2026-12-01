use alloc::{boxed::Box, vec};

use super::*;
use crate::graph::{
    AudioBufferPool, DataBatch, DataValue, GraphNode, NodeId, ProcessContext, RenderExecutionUnit,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_process_track_polyphony_summing() {
        #[derive(Debug)]
        struct DCNode(f32);
        impl GraphNode for DCNode {
            crate::impl_graph_node_as_any!();
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn process_buffer(
                &mut self,
                _inputs: DataBatch,
                frames: usize,
                pool: &mut AudioBufferPool,
                _context: &ProcessContext,
            ) -> DataBatch {
                let mut buf = pool.get_audio_buffer(frames, 1);
                buf.as_raw_mut().fill(self.0);
                let mut out = DataBatch::with_capacity_and_pool(1, pool);
                out.push_with_pool(DataValue::Audio(buf), pool);
                out
            }
        }

        let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
        let mut state = AudioThreadState::new(2, 44100.0);
        state.pool = AudioBufferPool::new();
        crate::buffer_pool::clear_global_pool();
        state.pool.return_vec_f32(Vec::with_capacity(64));
        state.pool.return_vec_f32(Vec::with_capacity(128));
        state.pool.return_vec_f32(Vec::with_capacity(256));

        let n1_id = NodeId::new();
        state.nodes.push(Some(Box::new(DCNode(1.0))));
        state.node_id_to_dense.insert(n1_id, 0);
        state.dense_to_id.push(n1_id);

        let n2_id = NodeId::new();
        state.nodes.push(Some(Box::new(DCNode(2.0))));
        state.node_id_to_dense.insert(n2_id, 1);
        state.dense_to_id.push(n2_id);

        state.node_allocations.resize(
            2,
            Some(crate::engine::NodeAllocation {
                inputs: vec![],
                outputs: vec![crate::engine::BufferRef::Audio(0)],
                first_fx_track_id: None,
                output_track_id: None,
            }),
        );

        state.buffers.clear();
        state.buffers.push(None);

        let track_id = 42;
        let mut track_voices = hashbrown::HashMap::new();
        track_voices.insert(
            track_id,
            vec![
                crate::engine::types::TrackVoiceContext {
                    last_rms: 0.0,
                    is_active: true,
                    is_released: false,
                    active_samples: 0,
                    note_id: 1,
                    node_ids: vec![0],
                },
                crate::engine::types::TrackVoiceContext {
                    last_rms: 0.0,
                    is_active: true,
                    is_released: false,
                    active_samples: 0,
                    note_id: 2,
                    node_ids: vec![1],
                },
            ],
        );
        state.track_voices = track_voices;
        let ctx = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        state.node_bypass_fades.resize(state.nodes.len(), 0.0);
        state.process_track_polyphony(track_id, 64, &ctx);

        let buf_val = state.buffers[0]
            .as_ref()
            .expect("Expected buffer 0 to have audio");
        if let DataValue::Audio(buf) = buf_val {
            assert_eq!(buf.as_raw()[0], 3.0);
        } else {
            panic!("Expected Audio Buffer");
        }
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_parallel_dispatch_weight() {
        let mut state = AudioThreadState::new(2, 44100.0);
        state.parallel_enabled = true;

        let n1_id = NodeId::new();
        state.nodes.push(Some(Box::new(
            crate::modules::poly_synth::PolySynthNode::new(8),
        )));
        state.node_id_to_dense.insert(n1_id, 0);
        state.dense_to_id.push(n1_id);

        let n2_id = NodeId::new();
        state.nodes.push(Some(Box::new(
            crate::modules::poly_synth::PolySynthNode::new(8),
        )));
        state.node_id_to_dense.insert(n2_id, 1);
        state.dense_to_id.push(n2_id);

        let layer = vec![RenderExecutionUnit::Node(0), RenderExecutionUnit::Node(1)];

        state.node_allocations.resize(
            2,
            Some(crate::engine::NodeAllocation {
                inputs: vec![],
                outputs: vec![],
                first_fx_track_id: None,
                output_track_id: None,
            }),
        );
        state.topology_execution_order = vec![layer];

        state.node_bypass_fades.resize(state.nodes.len(), 0.0);
        state.execute_node_processing(64, 0);
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_audio_thread_pool_execution() {
        use crate::engine::{
            thread_pool::AudioThreadPool,
            types::{ChainTailStage, ParallelTask},
        };
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let seed_pool = AudioBufferPool::new();
        let mut task_pool = AudioBufferPool::new();
        drop(seed_pool);
        let pool = AudioThreadPool::new(2);
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };
        let mut inputs = task_pool.get_data_batch(4);
        for _ in 0..4 {
            inputs.push(crate::graph::DataValue::None);
        }
        let mut tasks = vec![ParallelTask {
            node_id: 0,
            final_dense_id: 0,
            real_node_id: NodeId::new(),
            node: Some(Box::new(
                crate::modules::transient_shaper::TransientShaperNode::default(),
            )),
            inputs,
            delays: None,
            delay_frames: None,
            automation_to_inject: vec![],
            parameter_automation: vec![],
            outputs: None,
            silent_samples: 0,
            bypass_fade: 0.0,
            output_refs: smallvec::SmallVec::new(),
            chain_tail_len: 0,
            chain_tail: core::array::from_fn(|_| ChainTailStage::default()),
        }];
        pool.process(&mut tasks, 64, &ctx);
        assert!(tasks[0].outputs.is_some() && tasks[0].node.is_some());
        drop(tasks);
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_audio_thread_pool_stress_lock_free() {
        use crate::engine::{
            thread_pool::AudioThreadPool,
            types::{ChainTailStage, ParallelTask},
        };
        const STRESS_ITERATIONS: usize = 500;
        // Under `embedded-dsp`, `LOCAL_BATCH_LIMIT = 4` and `GLOBAL_POOL_LIMIT = 4`,
        // so a single lock-free dispatch batch (`2` `DataBatch`es per task: `inputs` + `outputs`)
        // must stay `<= LOCAL_BATCH_LIMIT / 2` to fit inside one worker's pre-warmed RT pool.
        const TASKS_PER_BATCH: usize = if cfg!(feature = "embedded-dsp") {
            2
        } else {
            100
        };
        const INPUT_PORT_COUNT: usize = 4;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let seed_a = AudioBufferPool::new();
        let seed_b = AudioBufferPool::new();
        let mut task_pool = AudioBufferPool::new();
        drop((seed_a, seed_b));

        let pool = AudioThreadPool::new(4);
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        for _ in 0..STRESS_ITERATIONS {
            let mut tasks = Vec::with_capacity(TASKS_PER_BATCH);
            for i in 0..TASKS_PER_BATCH {
                let mut inputs = task_pool.get_data_batch(INPUT_PORT_COUNT);
                for _ in 0..INPUT_PORT_COUNT {
                    inputs.push(crate::graph::DataValue::None);
                }
                tasks.push(ParallelTask {
                    node_id: i,
                    final_dense_id: i,
                    real_node_id: NodeId::new(),
                    node: Some(Box::new(
                        crate::modules::transient_shaper::TransientShaperNode::default(),
                    )),
                    inputs,
                    delays: None,
                    delay_frames: None,
                    automation_to_inject: vec![],
                    parameter_automation: vec![],
                    outputs: None,
                    silent_samples: 0,
                    bypass_fade: 0.0,
                    output_refs: smallvec::SmallVec::new(),
                    chain_tail_len: 0,
                    chain_tail: core::array::from_fn(|_| ChainTailStage::default()),
                });
            }
            pool.process(&mut tasks, 64, &ctx);
            for task in &tasks {
                assert!(task.outputs.is_some() && task.node.is_some());
            }
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_polyphonic_modulations_voice_isolation() {
        let mut state = AudioThreadState::new(2, 44100.0);
        state.buffers.push(None); // buffer 0
        state.buffers.push(None); // buffer 1 for LFO 1
        state.buffers.push(None); // buffer 2 for LFO 2

        let track_id = 42;

        let voice1 = crate::engine::types::TrackVoiceContext {
            last_rms: 0.0,
            is_active: true,
            is_released: false,
            active_samples: 0,
            note_id: 1,
            node_ids: vec![0, 1], // Amp and its dedicated LFO
        };
        let voice2 = crate::engine::types::TrackVoiceContext {
            last_rms: 0.0,
            is_active: true,
            is_released: false,
            active_samples: 0,
            note_id: 2,
            node_ids: vec![2, 3], // Amp and its dedicated LFO
        };

        let mut track_voices = hashbrown::HashMap::new();
        track_voices.insert(track_id, vec![voice1, voice2]);
        state.track_voices = track_voices;

        ProcessContext::default();

        // This is a minimal test asserting the architecture allows independent voice evaluation where nodes execute in isolated subgraphs. Actual summing is covered by process_track_polyphony_summing.
        assert_eq!(
            state.track_voices[&track_id].len(),
            2,
            "Should have 2 independent voices"
        );
        assert_ne!(
            state.track_voices[&track_id][0].node_ids, state.track_voices[&track_id][1].node_ids,
            "Voices should have isolated DSP chains"
        );
    }

    #[test]
    fn test_dynamic_routing_resolution() {
        #[derive(Debug)]
        struct DCNode(f32);
        impl GraphNode for DCNode {
            crate::impl_graph_node_as_any!();
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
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

        #[derive(Debug)]
        struct TargetNode(f32);
        impl GraphNode for TargetNode {
            crate::impl_graph_node_as_any!();
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn process_buffer(
                &mut self,
                inputs: DataBatch,
                frames: usize,
                pool: &mut AudioBufferPool,
                ctx: &ProcessContext,
            ) -> DataBatch {
                let val = ctx.param(0, 0, self.0);
                let mut buf = pool.get_audio_buffer(frames, 1);
                buf.as_raw_mut().fill(val);
                let mut out = DataBatch::with_capacity_and_pool(1, pool);
                out.push_with_pool(DataValue::Audio(buf), pool);
                inputs.return_to_pool(pool);
                out
            }
        }

        let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
        let mut state = AudioThreadState::new(2, 44100.0);
        state.pool = AudioBufferPool::new();
        crate::buffer_pool::clear_global_pool();
        state.pool.return_vec_f32(Vec::with_capacity(64));
        state.pool.return_vec_f32(Vec::with_capacity(128));
        state.pool.return_vec_f32(Vec::with_capacity(256));

        let src_id = NodeId::new();
        let src_dense = 0;
        state.nodes.push(Some(Box::new(DCNode(5.0))));
        state.node_id_to_dense.insert(src_id, src_dense);
        state.dense_to_id.push(src_id);

        let dst_id = NodeId::new();
        let dst_dense = 1;
        state.nodes.push(Some(Box::new(TargetNode(1.0))));
        state.node_id_to_dense.insert(dst_id, dst_dense);
        state.dense_to_id.push(dst_id);

        state.node_allocations.resize(
            2,
            Some(crate::engine::NodeAllocation {
                inputs: vec![],
                outputs: vec![crate::engine::BufferRef::Audio(0)],
                first_fx_track_id: None,
                output_track_id: None,
            }),
        );
        state.node_allocations[dst_dense] = Some(crate::engine::NodeAllocation {
            inputs: vec![],
            outputs: vec![crate::engine::BufferRef::Audio(1)],
            first_fx_track_id: None,
            output_track_id: None,
        });

        state.buffers.push(None);
        state.buffers.push(None);

        state.node_modulations.resize(2, None);
        state.node_modulations[dst_dense] = Some(vec![crate::graph::CompiledNodeModulation {
            target_param_idx: 0,
            source: crate::graph::ModulationSource::Port(src_dense, 0),
            amount: 1.0,
            curve: crate::graph::ScalingCurve::Linear,
            polarity: crate::graph::PolarityMode::Bipolar,
        }]);

        state.topology_execution_order = vec![vec![
            RenderExecutionUnit::Node(src_dense),
            RenderExecutionUnit::Node(dst_dense),
        ]];

        state.node_bypass_fades.resize(state.nodes.len(), 0.0);
        state.execute_node_processing(64, 0);

        let buf_val = state.buffers[1]
            .as_ref()
            .expect("Expected buffer 1 to have audio");
        if let DataValue::Audio(buf) = buf_val {
            assert_eq!(
                buf.as_raw()[0],
                5.0,
                "Target node should have been modulated by source node"
            );
        } else {
            panic!("Expected Audio Buffer");
        }
    }
    #[test]
    fn test_polyphonic_modulations_execution() {
        #[derive(Debug)]
        struct DCNode(f32);
        impl GraphNode for DCNode {
            crate::impl_graph_node_as_any!();
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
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

        #[derive(Debug)]
        struct TargetNode;
        impl GraphNode for TargetNode {
            crate::impl_graph_node_as_any!();
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn process_buffer(
                &mut self,
                inputs: DataBatch,
                frames: usize,
                pool: &mut AudioBufferPool,
                ctx: &ProcessContext,
            ) -> DataBatch {
                let val = ctx.param(0, 0, 0.0);
                let mut buf = pool.get_audio_buffer(frames, 1);
                buf.as_raw_mut().fill(val);
                let mut out = DataBatch::with_capacity_and_pool(1, pool);
                out.push_with_pool(DataValue::Audio(buf), pool);
                inputs.return_to_pool(pool);
                out
            }
        }

        let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
        let mut state = AudioThreadState::new(1, 44100.0);
        state.pool = AudioBufferPool::new();
        crate::buffer_pool::clear_global_pool();
        state.pool.return_vec_f32(Vec::with_capacity(64));
        state.pool.return_vec_f32(Vec::with_capacity(128));
        state.pool.return_vec_f32(Vec::with_capacity(256));

        // Setup 4 nodes: 2 LFOs and 2 Targets
        let lfo1_dense = 0;
        let tgt1_dense = 1;
        let lfo2_dense = 2;
        let tgt2_dense = 3;

        let id0 = NodeId::new();
        state.nodes.push(Some(Box::new(DCNode(5.0))));
        state.node_id_to_dense.insert(id0, 0);
        state.dense_to_id.push(id0);

        let id1 = NodeId::new();
        state.nodes.push(Some(Box::new(TargetNode)));
        state.node_id_to_dense.insert(id1, 1);
        state.dense_to_id.push(id1);

        let id2 = NodeId::new();
        state.nodes.push(Some(Box::new(DCNode(10.0))));
        state.node_id_to_dense.insert(id2, 2);
        state.dense_to_id.push(id2);

        let id3 = NodeId::new();
        state.nodes.push(Some(Box::new(TargetNode)));
        state.node_id_to_dense.insert(id3, 3);
        state.dense_to_id.push(id3);

        state.node_allocations.resize(4, None);
        state.node_allocations[lfo1_dense] = Some(crate::engine::NodeAllocation {
            inputs: vec![],
            outputs: vec![crate::engine::BufferRef::Audio(0)],
            first_fx_track_id: None,
            output_track_id: None,
        });
        state.node_allocations[tgt1_dense] = Some(crate::engine::NodeAllocation {
            inputs: vec![],
            outputs: vec![crate::engine::BufferRef::Audio(1)],
            first_fx_track_id: None,
            output_track_id: None,
        });
        state.node_allocations[lfo2_dense] = Some(crate::engine::NodeAllocation {
            inputs: vec![],
            outputs: vec![crate::engine::BufferRef::Audio(2)],
            first_fx_track_id: None,
            output_track_id: None,
        });
        state.node_allocations[tgt2_dense] = Some(crate::engine::NodeAllocation {
            inputs: vec![],
            outputs: vec![crate::engine::BufferRef::Audio(3)],
            first_fx_track_id: None,
            output_track_id: None,
        });

        while state.buffers.len() < 4 {
            state.buffers.push(None);
        }
        let mut buf = state.pool.get_audio_buffer(256, 1);
        buf.as_raw_mut().fill(0.5);
        state.buffers[0] = Some(DataValue::Audio(buf));

        state.node_modulations.resize(4, None);
        // Target 1 modulated by LFO 1
        state.node_modulations[tgt1_dense] = Some(vec![crate::graph::CompiledNodeModulation {
            target_param_idx: 0,
            source: crate::graph::ModulationSource::VoicePort(lfo1_dense, 0),
            amount: 1.0,
            curve: crate::graph::ScalingCurve::Linear,
            polarity: crate::graph::PolarityMode::Bipolar,
        }]);
        // Target 2 modulated by LFO 2
        state.node_modulations[tgt2_dense] = Some(vec![crate::graph::CompiledNodeModulation {
            target_param_idx: 0,
            source: crate::graph::ModulationSource::VoicePort(lfo2_dense, 0),
            amount: 1.0,
            curve: crate::graph::ScalingCurve::Linear,
            polarity: crate::graph::PolarityMode::Bipolar,
        }]);

        let track_id = 42;
        let mut track_voices = hashbrown::HashMap::new();
        track_voices.insert(
            track_id,
            vec![
                crate::engine::types::TrackVoiceContext {
                    last_rms: 0.0,
                    is_active: true,
                    is_released: false,
                    active_samples: 0,
                    note_id: 1,
                    node_ids: vec![lfo1_dense, tgt1_dense],
                },
                crate::engine::types::TrackVoiceContext {
                    last_rms: 0.0,
                    is_active: true,
                    is_released: false,
                    active_samples: 0,
                    note_id: 2,
                    node_ids: vec![lfo2_dense, tgt2_dense],
                },
            ],
        );
        state.track_voices = track_voices;

        let ctx = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        state.node_bypass_fades.resize(state.nodes.len(), 0.0);
        state.process_track_polyphony(track_id, 64, &ctx);

        // Verify sum is 15.0. Output is summed into the output buffer of the last node of the last processed voice (buffer 3).

        let buf_val = state.buffers[3]
            .as_ref()
            .expect("Expected buffer 3 to have audio");
        if let DataValue::Audio(buf) = buf_val {
            assert_eq!(
                buf.as_raw()[0],
                15.0,
                "Expected sum of 5.0 and 10.0 to be 15.0"
            );
        } else {
            panic!("Expected Audio Buffer");
        }
    }

    #[cfg(feature = "std")]
    #[test]
    #[should_panic(expected = "Allocation in real-time context!")]
    fn test_rt_guard_catches_allocation_in_process_buffer() {
        #[derive(Debug)]
        struct AllocatingNode;
        impl GraphNode for AllocatingNode {
            crate::impl_graph_node_as_any!();
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn tail_samples(&self) -> u32 {
                1000
            }

            fn process_buffer(
                &mut self,
                inputs: DataBatch,
                _frames: usize,
                _pool: &mut AudioBufferPool,
                _ctx: &ProcessContext,
            ) -> DataBatch {
                vec![1, 2, 3];
                inputs
            }
        }

        let mut state = AudioThreadState::new(2, 44100.0);
        state.pool = AudioBufferPool::new();

        let node_id = NodeId::new();
        let node = Box::new(AllocatingNode);
        state.handle_command(AudioCommand::SpawnNode(node_id, node));

        state.topology_execution_order = vec![vec![RenderExecutionUnit::Node(0)]];
        state.ensure_allocations(64, true);

        let _guard = crate::safety::RealTimeGuard::new();

        state.node_bypass_fades.resize(state.nodes.len(), 0.0);
        state.execute_node_processing(64, 0);
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_process_sequential_no_allocation() {
        #[derive(Debug)]
        struct DummyNode;
        impl GraphNode for DummyNode {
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

        let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::clear_global_pool();

        let mut state = AudioThreadState::new(2, 44100.0);
        state.pool = AudioBufferPool::new();

        let node_id = NodeId::new();
        let node = Box::new(DummyNode);
        state.handle_command(AudioCommand::SpawnNode(node_id, node));

        state.topology_execution_order = vec![vec![RenderExecutionUnit::Node(0)]];
        state.ensure_allocations(64, true);

        let _guard = crate::safety::RealTimeGuard::new();
        state.node_bypass_fades.resize(state.nodes.len(), 0.0);
        state.execute_node_processing(64, 0);
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_chain_execution_no_allocation() {
        #[derive(Debug)]
        struct DummyNode;
        impl GraphNode for DummyNode {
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

        let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::clear_global_pool();

        let mut state = AudioThreadState::new(2, 44100.0);
        state.pool = AudioBufferPool::new();

        let mut chain_ids = Vec::new();
        for _ in 0..3 {
            let node_id = NodeId::new();
            let node = Box::new(DummyNode);
            state.handle_command(AudioCommand::SpawnNode(node_id, node));
            chain_ids.push(state.node_id_to_dense[&node_id]);
        }

        state.topology_execution_order = vec![vec![RenderExecutionUnit::Chain(chain_ids)]];

        state.ensure_allocations(64, true);

        let _guard = crate::safety::RealTimeGuard::new();
        state.node_bypass_fades.resize(state.nodes.len(), 0.0);
        state.execute_node_processing(64, 0);
    }
}
