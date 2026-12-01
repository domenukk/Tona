#![cfg(feature = "std")]
#![cfg(all(feature = "jit", any(feature = "all_modules", feature = "aot-exports")))]
use std::time::Instant;

use tonband::{
    GraphNode,
    buffer_pool::AudioBufferPool,
    graph::context::ProcessContext,
    jit::{FatPtr, jit_compiler},
    modules::{amplifier::AmplifierNode, lfo::LfoNode, oscillator::OscillatorNode},
};

#[test]
fn test_jit_vs_virtual() {
    let mut amp = AmplifierNode::default();
    let mut osc = OscillatorNode::default();

    let raw_amp_ptr = &raw const amp as *mut ();
    let raw_osc_ptr = &raw const osc as *mut ();

    let mut chain: Vec<&mut dyn GraphNode> = vec![&mut amp, &mut osc];

    let wrappers: Vec<Option<usize>> = chain
        .iter()
        .map(|n| tonband::jit::get_wrapper_for_node(&**n).map(|w| w as *const () as usize))
        .collect();
    let jit_chain = jit_compiler::compile_chain(&wrappers).unwrap();

    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::default();
    let inputs = pool.get_data_batch(1);
    let mut output = pool.get_data_batch(1);
    let ctx = ProcessContext::default();

    let fat_nodes = [
        FatPtr {
            data: raw_amp_ptr,
            vtable: std::ptr::null_mut(),
        },
        FatPtr {
            data: raw_osc_ptr,
            vtable: std::ptr::null_mut(),
        },
    ];

    let iterations = 100_000;

    let start = Instant::now();
    for _ in 0..iterations {
        let mut in_batch = inputs.clone_with_pool(&mut pool);
        // SAFETY: The type is a C FFI struct where all-zeros is a valid representation.
        let mut new_output = unsafe { std::mem::zeroed() };
        jit_chain.call(
            fat_nodes.as_ptr(),
            &raw mut in_batch,
            64,
            &raw mut pool,
            &raw const ctx,
            &raw mut new_output,
        );
        std::mem::forget(in_batch);
        let old_output = std::mem::replace(&mut output, new_output);
        pool.return_data_batch(old_output);
    }
    let jit_duration = start.elapsed();

    let start = Instant::now();
    for _ in 0..iterations {
        let mut current_inputs = inputs.clone_with_pool(&mut pool);
        for node in &mut chain {
            let next_inputs = node.process_buffer(current_inputs, 64, &mut pool, &ctx);
            current_inputs = next_inputs;
        }
        let old_output = std::mem::replace(&mut output, current_inputs);
        pool.return_data_batch(old_output);
    }
    let virtual_duration = start.elapsed();

    println!("JIT Duration: {jit_duration:?}");
    println!("Virtual Duration: {virtual_duration:?}");
    assert!(!output.is_empty(), "Final output len should be > 0");
}

#[test]
fn test_jit_with_lfo() {
    let mut lfo = LfoNode::default();
    let mut amp = AmplifierNode::default();

    let raw_lfo_ptr = &raw const lfo as *mut ();
    let raw_amp_ptr = &raw const amp as *mut ();

    let chain: Vec<&mut dyn GraphNode> = vec![&mut lfo, &mut amp];
    let wrappers: Vec<Option<usize>> = chain
        .iter()
        .map(|n| tonband::jit::get_wrapper_for_node(&**n).map(|w| w as *const () as usize))
        .collect();
    let jit_chain = jit_compiler::compile_chain(&wrappers).unwrap();

    let mut pool = AudioBufferPool::default();
    let inputs = pool.get_data_batch(1);
    let ctx = ProcessContext::default();

    let fat_nodes = [
        FatPtr {
            data: raw_lfo_ptr,
            vtable: std::ptr::null_mut(),
        },
        FatPtr {
            data: raw_amp_ptr,
            vtable: std::ptr::null_mut(),
        },
    ];

    let mut in_batch = inputs.clone_with_pool(&mut pool);
    // Safety: Zeroing memory for test output batch initialization.
    // SAFETY: The type is a C FFI struct where all-zeros is a valid representation.
    let mut new_output = unsafe { std::mem::zeroed() };
    jit_chain.call(
        fat_nodes.as_ptr(),
        &raw mut in_batch,
        64,
        &raw mut pool,
        &raw const ctx,
        &raw mut new_output,
    );
    std::mem::forget(in_batch);
    pool.return_data_batch(new_output);
}

#[test]
fn test_jit_graph_merge() {
    use tonband::jit::jit_compiler::{JitGraphDesc, compile_graph};

    let osc = OscillatorNode::default();
    let lfo = LfoNode::default();
    let amp = AmplifierNode::default();

    let raw_osc_ptr = &raw const osc as *mut ();
    let raw_lfo_ptr = &raw const lfo as *mut ();
    let raw_amp_ptr = &raw const amp as *mut ();

    let nodes: Vec<&dyn GraphNode> = vec![&osc, &lfo, &amp];

    let desc = JitGraphDesc {
        total_nodes: nodes.len(),
        nodes_wrappers: nodes
            .iter()
            .map(|&n| tonband::jit::get_wrapper_for_node(n).map(|w| w as *const () as usize))
            .collect(),
        execution_order: vec![0, 1, 2],
        node_inputs: vec![
            vec![],     // Osc takes initial input
            vec![],     // LFO takes initial input
            vec![0, 1], // Amp takes inputs from Osc and LFO
        ],
    };

    let jit_graph = compile_graph(desc).unwrap();

    let mut pool = AudioBufferPool::default();
    let inputs = pool.get_data_batch(1);
    let ctx = ProcessContext::default();

    let fat_nodes = [
        FatPtr {
            data: raw_osc_ptr,
            vtable: std::ptr::null_mut(),
        },
        FatPtr {
            data: raw_lfo_ptr,
            vtable: std::ptr::null_mut(),
        },
        FatPtr {
            data: raw_amp_ptr,
            vtable: std::ptr::null_mut(),
        },
    ];

    let mut in_batch = inputs.clone_with_pool(&mut pool);
    // Safety: Zeroing memory for test output batch initialization.
    // SAFETY: The type is a C FFI struct where all-zeros is a valid representation.
    let mut new_output = unsafe { std::mem::zeroed() };
    jit_graph.call(
        fat_nodes.as_ptr(),
        &raw mut in_batch,
        64,
        &raw mut pool,
        &raw const ctx,
        &raw mut new_output,
    );
    std::mem::forget(in_batch);
    pool.return_data_batch(new_output);
}

#[test]
fn test_jit_synth_mixer() {
    use tonband::{
        jit::jit_compiler::{JitGraphDesc, compile_graph},
        modules::{mixer::MixerNode, synth::SynthNode},
    };

    let synth = SynthNode::new(16);
    let mixer = MixerNode::default();

    let raw_synth_ptr = &raw const synth as *mut ();
    let raw_mixer_ptr = &raw const mixer as *mut ();

    let nodes: Vec<&dyn GraphNode> = vec![&synth, &mixer];

    let desc = JitGraphDesc {
        total_nodes: nodes.len(),
        nodes_wrappers: nodes
            .iter()
            .map(|&n| tonband::jit::get_wrapper_for_node(n).map(|w| w as *const () as usize))
            .collect(),
        execution_order: vec![0, 1],
        node_inputs: vec![
            vec![],  // Synth takes no input (or implicit midi)
            vec![0], // Mixer takes synth input
        ],
    };

    assert!(
        desc.nodes_wrappers[0].is_some(),
        "SynthNode wrapper not found"
    );
    assert!(
        desc.nodes_wrappers[1].is_some(),
        "MixerNode wrapper not found"
    );

    let jit_graph = compile_graph(desc).unwrap();

    let mut pool = AudioBufferPool::default();
    let inputs = pool.get_data_batch(1);
    let ctx = ProcessContext::default();

    let fat_nodes = [
        FatPtr {
            data: raw_synth_ptr,
            vtable: std::ptr::null_mut(),
        },
        FatPtr {
            data: raw_mixer_ptr,
            vtable: std::ptr::null_mut(),
        },
    ];

    let mut in_batch = inputs.clone_with_pool(&mut pool);
    // Safety: Zeroing memory for test output batch initialization.
    // SAFETY: The type is a C FFI struct where all-zeros is a valid representation.
    let mut new_output = unsafe { std::mem::zeroed() };
    jit_graph.call(
        fat_nodes.as_ptr(),
        &raw mut in_batch,
        64,
        &raw mut pool,
        &raw const ctx,
        &raw mut new_output,
    );
    std::mem::forget(in_batch);
    pool.return_data_batch(new_output);
}

#[test]
fn test_jit_graph_merge_multi() {
    use tonband::jit::jit_compiler::{JitGraphDesc, compile_graph};

    let osc1 = OscillatorNode::default();
    let osc2 = OscillatorNode::default();
    let osc3 = OscillatorNode::default();
    let mixer = tonband::modules::mixer::MixerNode::default();

    let raw_osc1_ptr = &raw const osc1 as *mut ();
    let raw_osc2_ptr = &raw const osc2 as *mut ();
    let raw_osc3_ptr = &raw const osc3 as *mut ();
    let raw_mixer_ptr = &raw const mixer as *mut ();

    let nodes: Vec<&dyn GraphNode> = vec![&osc1, &osc2, &osc3, &mixer];

    let desc = JitGraphDesc {
        total_nodes: nodes.len(),
        nodes_wrappers: nodes
            .iter()
            .map(|&n| tonband::jit::get_wrapper_for_node(n).map(|w| w as *const () as usize))
            .collect(),
        execution_order: vec![0, 1, 2, 3],
        node_inputs: vec![
            vec![],        // Osc1 takes initial input
            vec![],        // Osc2 takes initial input
            vec![],        // Osc3 takes initial input
            vec![0, 1, 2], // Mixer takes inputs from 3 oscillators (> 2 inputs)
        ],
    };

    let jit_graph = compile_graph(desc).unwrap();

    let mut pool = AudioBufferPool::default();
    let inputs = pool.get_data_batch(1);
    let ctx = ProcessContext::default();

    let fat_nodes = [
        FatPtr {
            data: raw_osc1_ptr,
            vtable: std::ptr::null_mut(),
        },
        FatPtr {
            data: raw_osc2_ptr,
            vtable: std::ptr::null_mut(),
        },
        FatPtr {
            data: raw_osc3_ptr,
            vtable: std::ptr::null_mut(),
        },
        FatPtr {
            data: raw_mixer_ptr,
            vtable: std::ptr::null_mut(),
        },
    ];

    let mut in_batch = inputs.clone_with_pool(&mut pool);
    // Safety: Zeroing memory for test output batch initialization.
    // SAFETY: The type is a C FFI struct where all-zeros is a valid representation.
    let mut new_output = unsafe { std::mem::zeroed() };
    jit_graph.call(
        fat_nodes.as_ptr(),
        &raw mut in_batch,
        64,
        &raw mut pool,
        &raw const ctx,
        &raw mut new_output,
    );
    std::mem::forget(in_batch);
    pool.return_data_batch(new_output);
}
