use super::*;
use crate::{DataValue, graph::node::GraphNode};

/// Total number of output ports: 1 main + 4 auxiliary.
const EXPECTED_OUTPUT_COUNT: usize = 5;

#[test]
fn test_vst3_node_process_isolation_handles_missing_daemon() {
    let mut node = SandboxedVst3Node::new(String::new());
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let mut batch = pool.get_data_batch(1);
    batch.push(DataValue::Audio(pool.get_audio_buffer(512, 1)));

    let outputs = node.process_buffer(batch, 512, &mut pool, &context);

    assert_ne!(outputs.len(), 0);
    assert!(outputs[0].as_audio().is_some());
}

#[test]
fn test_vst3_node_repeated_blocks_preserve_stability() {
    let mut node = SandboxedVst3Node::new(String::new());
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let frames = 1024;
    let iterations = 64;

    for _ in 0..iterations {
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(pool.get_audio_buffer(frames, 1)));
        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        assert!(outputs[0].as_audio().is_some());
    }
}

#[test]
fn test_vst3_node_ipc_modulation_serialization() {
    let mut node = SandboxedVst3Node::new(String::new());
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let frames = 512;
    let mut audio_in = pool.get_audio_buffer(frames, 2);
    let mut mod_in = pool.get_audio_buffer(frames, 1);
    for i in 0..frames {
        audio_in.as_raw_mut()[i] = 0.5;
        mod_in.as_raw_mut()[i] = i as f32 / frames as f32;
    }

    let mut batch = pool.get_data_batch(3);
    batch.push(DataValue::Audio(audio_in));
    batch.push(DataValue::Audio(mod_in));
    batch.push(DataValue::Control(42.0));

    let outputs = node.process_buffer(batch, frames, &mut pool, &context);

    assert_ne!(outputs.len(), 0);
    assert!(outputs[0].as_audio().is_some());
}

#[test]
fn test_vst3_node_bypasses_without_audio() {
    let mut node = SandboxedVst3Node::new(String::new());
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let batch = pool.get_data_batch(0);
    let outputs = node.process_buffer(batch, 512, &mut pool, &context);

    assert_ne!(outputs.len(), 0);
    let audio_out = outputs[0].as_audio().expect("expected audio output");
    assert_eq!(audio_out.frames(), 512);
}

#[test]
fn test_vst3_node_has_multi_outputs() {
    let node = SandboxedVst3Node::default();
    let def = node.definition();
    assert_eq!(def.outputs.len(), EXPECTED_OUTPUT_COUNT);
    assert_eq!(def.outputs[0].name, "audio_out");
    assert_eq!(def.outputs[1].name, "aux_out_1");
    assert_eq!(def.outputs[2].name, "aux_out_2");
    assert_eq!(def.outputs[3].name, "aux_out_3");
    assert_eq!(def.outputs[4].name, "aux_out_4");
}

#[test]
fn test_vst3_node_set_aux_outputs_capped() {
    let mut node = SandboxedVst3Node::default();
    node.set_num_aux_outputs(100);
    assert_eq!(node.num_aux_outputs, MAX_AUX_OUTPUTS);
    node.set_num_aux_outputs(2);
    assert_eq!(node.num_aux_outputs, 2);
}

#[test]
fn test_vst3_param_automation_add_remove() {
    let mut node = SandboxedVst3Node::default();

    node.add_param_automation(10, 0);
    node.add_param_automation(20, 1);
    assert_eq!(node.param_automation_map.len(), 2);

    node.add_param_automation(10, 5);
    assert_eq!(node.param_automation_map.len(), 2);

    node.remove_param_automation(10);
    assert_eq!(node.param_automation_map.len(), 1);
    assert_eq!(node.param_automation_map[0].0, 20);

    node.clear_param_automation();
    assert_eq!(node.param_automation_map.len(), 0);
}

#[test]
fn test_vst3_multi_param_automation_in_process_context() {
    let mut node = SandboxedVst3Node::new(String::new());
    node.add_param_automation(1, 0);
    node.add_param_automation(2, 1);
    node.add_param_automation(3, 2);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let frames = 256;

    let mut batch = pool.get_data_batch(3);
    batch.push(DataValue::Audio(pool.get_audio_buffer(frames, 1)));
    batch.push(DataValue::Audio(pool.get_audio_buffer(frames, 1)));
    batch.push(DataValue::Control(1.0));

    let outputs = node.process_buffer(batch, frames, &mut pool, &context);
    assert_ne!(outputs.len(), 0);
}

#[test]
fn test_vst3_node_aux_outputs_with_daemon_absent() {
    let mut node = SandboxedVst3Node::new(String::new());
    node.set_num_aux_outputs(4);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let frames = 128;

    let mut batch = pool.get_data_batch(1);
    batch.push(DataValue::Audio(pool.get_audio_buffer(frames, 2)));

    let outputs = node.process_buffer(batch, frames, &mut pool, &context);
    assert_ne!(outputs.len(), 0);
    assert!(outputs[0].as_audio().is_some());
}

#[test]
fn test_vst3_node_latency_tail_and_state_without_host() {
    let mut node = SandboxedVst3Node::default();
    assert_eq!(node.latency_samples_impl(), 0);
    assert_eq!(node.tail_samples_impl(), 0);
    node.cached_latency = 128;
    node.cached_tail = 512;
    assert_eq!(node.latency_samples_impl(), 128);
    assert_eq!(node.tail_samples_impl(), 512);
    assert!(node.save_state().is_err());
    assert!(node.load_state(b"state").is_err());
    assert!(node.poll_status().is_none());
    assert!(node.get_midi_output().is_none());
}
