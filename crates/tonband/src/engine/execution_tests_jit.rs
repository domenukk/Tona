#[cfg(test)]
mod tests {

    #[test]
    #[cfg(all(feature = "jit", feature = "all_modules"))]
    fn test_jit_fidelity_vs_interpreter() {
        use crate::{
            graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
            jit::{FatPtr, jit_compiler::compile_chain},
            modules::{amplifier::AmplifierNode, oscillator::OscillatorNode},
        };

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        let mut pool = AudioBufferPool::new();
        // Clear global pool so we don't pick up dirty buffers
        crate::buffer_pool::clear_global_pool();

        let mut osc1 = OscillatorNode {
            freq: 440.0,
            ..Default::default()
        };

        let mut amp1 = AmplifierNode::default();
        amp1.set_parameter("gain", DataValue::Control(0.5));

        let mut osc2 = OscillatorNode {
            freq: 440.0,
            ..Default::default()
        };

        let mut amp2 = AmplifierNode::default();
        amp2.set_parameter("gain", DataValue::Control(0.5));

        let ctx = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        // Force prewarm so they don't allocate during jit / interpreter blocks
        let dummy = DataBatch::new(vec![
            DataValue::None,
            DataValue::None,
            DataValue::None,
            DataValue::None,
        ]);
        osc1.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);
        osc2.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);

        // 1) Evaluate via interpreter
        let out_interpreted = {
            let osc_batch =
                osc1.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);
            // Amplifier takes single input port
            let amp_in = DataBatch::new(vec![osc_batch[0].clone_with_pool(&mut pool)]);
            let mut amp_out = amp1.process_buffer(amp_in, 128, &mut pool, &ctx);

            if let Some(DataValue::Audio(buf)) = amp_out.pop() {
                buf.as_raw().to_vec()
            } else {
                panic!("No audio produced");
            }
        };

        // 2) Evaluate JIT chain
        let out_jit = {
            let nodes: Vec<&dyn GraphNode> = vec![&osc2, &amp2];
            let wrappers: Vec<Option<usize>> = nodes
                .iter()
                .map(|&n| crate::jit::get_wrapper_for_node(n).map(|w| w as *const () as usize))
                .collect();
            let jit_chain = compile_chain(&wrappers).expect("JIT Compilation failed");

            // Generate raw data array containing the trait object pointer pairs
            let fat_ptrs: Vec<FatPtr> = nodes
                .iter()
                .map(|&n| {
                    // SAFETY: Transmuting trait object to/from fat pointer components.
                    // This is the standard way to decompose a trait object for JIT dispatch.
                    // `transmute_undefined_repr` is intentional: the JIT ABI marshals trait
                    // objects via their (data, vtable) fat-pointer layout.
                    #[expect(clippy::transmute_undefined_repr, reason = "JIT ABI marshals trait objects via their (data, vtable) fat-pointer layout; matches the Rust ABI")]
                    let (data, vtable) =
                        unsafe { core::mem::transmute::<&dyn GraphNode, (*mut (), *mut ())>(n) };
                    FatPtr { data, vtable }
                })
                .collect();

            let mut input_batch = dummy.clone_with_pool(&mut pool);
            let mut output_batch = DataBatch::new(vec![]);

            jit_chain.call(
                fat_ptrs.as_ptr(),
                &raw mut input_batch,
                128,
                &raw mut pool,
                &raw const ctx,
                &raw mut output_batch,
            );

            std::mem::forget(input_batch);

            if let Some(DataValue::Audio(buf)) = output_batch.pop() {
                buf.as_raw().to_vec()
            } else {
                panic!("No audio produced by JIT chain");
            }
        };

        assert_eq!(out_interpreted.len(), 128);
        assert_eq!(out_jit.len(), 128);

        let mut max_diff = 0.0_f32;
        for (a, b) in out_interpreted.iter().zip(out_jit.iter()) {
            let diff = (a - b).abs();
            if diff > max_diff {
                max_diff = diff;
            }
        }

        assert!(
            max_diff < 1e-6,
            "JIT output diverges from interpreted block execution! Max diff: {max_diff}"
        );
    }

    #[test]
    #[cfg(all(feature = "jit", feature = "all_modules"))]
    fn test_jit_heavy_chain_fidelity() {
        use crate::{
            graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
            jit::{FatPtr, jit_compiler::compile_chain},
            modules::{
                amplifier::AmplifierNode, delay::DelayNode, filter_selection::FilterSelectionNode,
                oscillator::OscillatorNode, transient_shaper::TransientShaperNode,
            },
        };

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        let mut pool = AudioBufferPool::new();
        crate::buffer_pool::clear_global_pool();

        let mut osc = OscillatorNode {
            freq: 220.0,
            ..Default::default()
        };

        let mut filter = FilterSelectionNode::default();
        filter.set_parameter("cutoff", DataValue::Control(1000.0));
        let mut trans = TransientShaperNode::default();
        trans.set_parameter("attack", DataValue::Control(0.5));
        let mut amp = AmplifierNode::default();
        amp.set_parameter("gain", DataValue::Control(0.8));
        let mut delay = DelayNode::default();
        delay.set_parameter("time", DataValue::Control(0.1));

        let mut osc2 = OscillatorNode {
            freq: 440.0,
            ..Default::default()
        };
        osc2.freq = 220.0;
        let mut filter2 = FilterSelectionNode::default();
        filter2.set_parameter("cutoff", DataValue::Control(1000.0));
        let mut trans2 = TransientShaperNode::default();
        trans2.set_parameter("attack", DataValue::Control(0.5));
        let mut amp2 = AmplifierNode::default();
        amp2.set_parameter("gain", DataValue::Control(0.8));
        let mut delay2 = DelayNode::default();
        delay2.set_parameter("time", DataValue::Control(0.1));

        let ctx = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };
        let dummy = DataBatch::new(vec![
            DataValue::None,
            DataValue::None,
            DataValue::None,
            DataValue::None,
        ]);

        // Force prewarm so they don't allocate during hot path testing
        osc.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);
        filter.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);
        trans.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);
        amp.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);
        delay.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);

        osc2.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);
        filter2.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);
        trans2.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);
        amp2.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);
        delay2.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);

        // 1) Execute Interpreted run
        let start_interpreted = std::time::Instant::now();
        let mut out_interpreted = Vec::new();
        for _ in 0..10_000 {
            let b1 = osc.process_buffer(dummy.clone_with_pool(&mut pool), 128, &mut pool, &ctx);
            let b2 = filter.process_buffer(
                DataBatch::new(vec![b1[0].clone_with_pool(&mut pool)]),
                128,
                &mut pool,
                &ctx,
            );
            let b3 = trans.process_buffer(
                DataBatch::new(vec![b2[0].clone_with_pool(&mut pool)]),
                128,
                &mut pool,
                &ctx,
            );
            let b4 = amp.process_buffer(
                DataBatch::new(vec![b3[0].clone_with_pool(&mut pool)]),
                128,
                &mut pool,
                &ctx,
            );
            let mut b5 = delay.process_buffer(
                DataBatch::new(vec![b4[0].clone_with_pool(&mut pool)]),
                128,
                &mut pool,
                &ctx,
            );

            if let Some(DataValue::Audio(buf)) = b5.pop() {
                out_interpreted = buf.as_raw().to_vec();
            }
        }
        let interpreted_duration = start_interpreted.elapsed();

        // 2) Execute JIT run
        let nodes: Vec<&dyn GraphNode> = vec![&osc2, &filter2, &trans2, &amp2, &delay2];
        let wrappers: Vec<Option<usize>> = nodes
            .iter()
            .map(|&n| crate::jit::get_wrapper_for_node(n).map(|w| w as *const () as usize))
            .collect();
        let jit_chain = compile_chain(&wrappers).expect("JIT compilation failed");

        // Build dynamic dispatch pointer layouts
        let fat_ptrs: Vec<FatPtr> = nodes
            .iter()
            .map(|&n| {
                // SAFETY: Transmuting trait object to/from fat pointer components.
                // This is the standard way to decompose a trait object for JIT dispatch.
                // `transmute_undefined_repr` is intentional: the JIT ABI marshals trait
                // objects via their (data, vtable) fat-pointer layout.
                #[expect(clippy::transmute_undefined_repr, reason = "JIT ABI marshals trait objects via their (data, vtable) fat-pointer layout; matches the Rust ABI")]
                let (data, vtable) =
                    unsafe { core::mem::transmute::<&dyn GraphNode, (*mut (), *mut ())>(n) };
                FatPtr { data, vtable }
            })
            .collect();

        let start_jit = std::time::Instant::now();
        let mut out_jit = Vec::new();
        for _ in 0..10_000 {
            let mut input_batch = dummy.clone_with_pool(&mut pool);
            let mut output_batch = DataBatch::new(vec![]);

            jit_chain.call(
                fat_ptrs.as_ptr(),
                &raw mut input_batch,
                128,
                &raw mut pool,
                &raw const ctx,
                &raw mut output_batch,
            );

            // JIT wrappers ptr::read the input array, taking ownership. Ignore rust drop.
            std::mem::forget(input_batch);

            if let Some(DataValue::Audio(buf)) = output_batch.pop() {
                out_jit = buf.as_raw().to_vec();
            }
        }
        let jit_duration = start_jit.elapsed();
        println!("====== JIT PERFORMANCE PROFILE ======");
        println!("Interpreted Execution (Virtual Dispatch): {interpreted_duration:?}");
        println!("JIT Execution (Flattened Assembly): {jit_duration:?}");
        println!("=====================================");

        println!("ITERATIONS: 10,000 blocks of 128 frames");
        println!("INTERPRETED TIME: {interpreted_duration:?}");
        println!("JIT COMPILED TIME: {jit_duration:?}");
        if jit_duration < interpreted_duration {
            println!(
                "JIT is {:.2}x FASTER!",
                interpreted_duration.as_secs_f64() / jit_duration.as_secs_f64()
            );
        } else {
            println!(
                "JIT is {:.2}x SLOWER!",
                jit_duration.as_secs_f64() / interpreted_duration.as_secs_f64()
            );
        }

        assert_eq!(out_interpreted.len(), 128);
        assert_eq!(out_jit.len(), 128);

        let mut max_diff = 0.0_f32;
        for (a, b) in out_interpreted.iter().zip(out_jit.iter()) {
            let diff = (a - b).abs();
            if diff > max_diff {
                max_diff = diff;
            }
        }

        assert!(
            max_diff < 1e-5, // Allow slight float variance over massive chains
            "Heavy JIT chain output diverges! Max diff: {max_diff}"
        );
    }
    #[cfg(all(feature = "jit", feature = "all_modules"))]
    #[test]
    fn test_jit_topology_invalidates_cache_on_change() {
        use crate::{
            commands::AudioCommand,
            engine::AudioThreadState,
            graph::{ExecutionUnit, GraphNode, NodeId},
        };

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        let mut state = AudioThreadState::new(2, 44100.0);

        let id1 = NodeId::new();
        let id2 = NodeId::new();
        let id3 = NodeId::new();

        let osc: Box<dyn GraphNode> =
            Box::new(crate::modules::oscillator::OscillatorNode::new(None));
        state.handle_command(AudioCommand::SpawnNode(id1, osc));
        let filter: Box<dyn GraphNode> =
            Box::new(crate::modules::filter_selection::FilterSelectionNode::default());
        state.handle_command(AudioCommand::SpawnNode(id2, filter));
        let lfo: Box<dyn GraphNode> = Box::new(crate::modules::lfo::LfoNode::new(None));
        state.handle_command(AudioCommand::SpawnNode(id3, lfo));

        state.handle_command(AudioCommand::UpdateTopology {
            wires: Vec::new(),
            execution_order: vec![vec![ExecutionUnit::Chain(vec![id1, id2])]],
            definitions: Vec::new(),
            modulations: Vec::new(),
        });

        let d1 = *state.node_id_to_dense.get(&id1).unwrap();
        let d2 = *state.node_id_to_dense.get(&id2).unwrap();
        // Poll until the first JIT chain is compiled (max 10s)
        for _ in 0..1000 {
            state.ensure_allocations(128, true);
            if state.jit_chains.contains_key(&vec![d1, d2]) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            state.jit_chains.contains_key(&vec![d1, d2]),
            "First JIT chain should be registered"
        );

        state.handle_command(AudioCommand::UpdateTopology {
            wires: Vec::new(),
            execution_order: vec![vec![ExecutionUnit::Chain(vec![id1, id3])]],
            definitions: Vec::new(),
            modulations: Vec::new(),
        });

        let d3 = *state.node_id_to_dense.get(&id3).unwrap();
        // Poll until the new JIT chain is compiled (max 10s)
        for _ in 0..1000 {
            state.ensure_allocations(128, true);
            if state.jit_chains.contains_key(&vec![d1, d3]) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            !state.jit_chains.contains_key(&vec![d1, d2]),
            "The old JIT chain must be eagerly cleared natively to prevent memory/reference crashes from dangling buffers!"
        );
        assert!(
            state.jit_chains.contains_key(&vec![d1, d3]),
            "The new JIT chain should immediately take over execution cache."
        );

        // The user says "don't statically check, really check" Let's really execute the JIT graph natively to ensure the new assembly payload functions without causing segfaults or pointer crashes

        state.ensure_allocations(128, true);
        state.execute_node_processing(128, 0);

        // If it reaches here without panicking inside the JIT wrapper, we successfully compiled, linked, and executed!
    }

    #[cfg(all(feature = "jit", feature = "all_modules"))]
    #[test]
    fn test_jit_heavy_topology_recompilation_memory_leak_stress() {
        use crate::{
            commands::AudioCommand,
            engine::AudioThreadState,
            graph::{ExecutionUnit, GraphNode, NodeId},
        };

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();

        // Note: The loop count needs to be large enough to trigger an OS mmap exhaustion or OOM if Cranelift modules are being leaked, but small enough to not timeout standard CI. 500 iterations of full module compilation is roughly ~2-4 seconds natively.
        let mut state = AudioThreadState::new(2, 44100.0);

        let id1 = NodeId::new();
        let id2 = NodeId::new();

        let osc: Box<dyn GraphNode> =
            Box::new(crate::modules::oscillator::OscillatorNode::new(None));
        state.handle_command(AudioCommand::SpawnNode(id1, osc));
        let filter: Box<dyn GraphNode> =
            Box::new(crate::modules::filter_selection::FilterSelectionNode::default());
        state.handle_command(AudioCommand::SpawnNode(id2, filter));

        state.buffers.resize_with(state.nodes.len(), || None);
        state
            .node_allocations
            .resize_with(state.nodes.len(), || None);

        // PREWARM to avoid RT Mock panicking on lazy allocations!

        for i in 0..500 {
            // Flip flop execution orders to force invalidation and recompilation heavily
            let chain = if i % 2 == 0 {
                vec![id1, id2]
            } else {
                vec![id2, id1]
            };

            state.handle_command(AudioCommand::UpdateTopology {
                wires: Vec::new(),
                execution_order: vec![vec![ExecutionUnit::Chain(chain)]],
                definitions: Vec::new(),
                modulations: Vec::new(),
            });

            // Sleep to let the async JIT compilation thread finish before executing.
            std::thread::sleep(std::time::Duration::from_millis(50));
            state.ensure_allocations(128, true);
            state.execute_node_processing(128, 0);
        }

        // If the execution didn't crash from OOM (mmap exhaustion) or segfault from dangling pointers, the test passes!
    }

    #[cfg(all(feature = "jit", feature = "all_modules"))]
    #[test]
    fn test_jit_chain_auto_suspends_silent_downstream_stage() {
        use alloc::{boxed::Box, vec};

        use crate::{
            DataValue,
            commands::AudioCommand,
            engine::state::AudioThreadState,
            graph::{ExecutionUnit, GraphNode, NodeId},
            modules::{amplifier::AmplifierNode, lofi_deck::LoFiDeckNode},
        };

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        let mut state = AudioThreadState::new(2, 48_000.0);
        let id_amp = NodeId::new();
        let id_lofi = NodeId::new();

        let mut amp = AmplifierNode::default();
        amp.set_parameter("gain", DataValue::Control(0.0));
        let mut lofi = LoFiDeckNode::default();
        lofi.set_parameter("crackle", DataValue::Control(0.5));
        lofi.set_parameter("dropouts", DataValue::Control(0.5));
        let initial_rng = lofi.rng_state;

        let def_amp = amp.definition();
        let def_lofi = lofi.definition();
        state.handle_command(AudioCommand::SpawnNode(id_amp, Box::new(amp)));
        state.handle_command(AudioCommand::SpawnNode(id_lofi, Box::new(lofi)));
        state.handle_command(AudioCommand::UpdateTopology {
            wires: vec![crate::commands::RenderWire {
                source: id_amp,
                source_port: 0,
                target: id_lofi,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![vec![ExecutionUnit::Chain(vec![id_amp, id_lofi])]],
            definitions: vec![(id_amp, def_amp), (id_lofi, def_lofi)],
            modulations: vec![],
        });

        let d_amp = *state.node_id_to_dense.get(&id_amp).expect("amp dense id");
        let d_lofi = *state.node_id_to_dense.get(&id_lofi).expect("lofi dense id");
        for _ in 0..1000 {
            state.ensure_allocations(128, true);
            if state.jit_chains.contains_key(&vec![d_amp, d_lofi]) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            state.jit_chains.contains_key(&vec![d_amp, d_lofi]),
            "JIT chain should be compiled and registered"
        );

        state.ensure_allocations(128, true);
        state.execute_node_processing(128, 0);
        assert_eq!(
            state.node_silent_samples[d_lofi], 128,
            "JIT chain must update node_silent_samples when auto-suspending a silent stage"
        );
        let lofi_after = state.nodes[d_lofi]
            .as_ref()
            .expect("lofi node present")
            .as_any()
            .downcast_ref::<LoFiDeckNode>()
            .expect("lofi downcast");
        assert_eq!(
            lofi_after.rng_state, initial_rng,
            "Auto-suspended LoFiDeck stage must not advance its PRNG on a silent block"
        );
    }
}
