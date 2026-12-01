#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use core::f32::consts::PI;

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::oscillator::OscillatorNode,
};

#[test]
fn test_oscillator_audio_rate_modulation() {
    let mut node = OscillatorNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 1, 0);
    let frames = 512;

    node.freq = 440.0;

    let mut inputs_vec = Vec::new();
    let mut freq_mod = pool.get_audio_buffer(frames, 1);
    let raw = freq_mod.as_raw_mut();

    // Create a perfect 1Hz cosine modulation +440Hz -> peak 880Hz, valley 0Hz
    for (i, item) in raw.iter_mut().enumerate().take(frames) {
        let t = i as f32 / 44_100.0;
        *item = 440.0 * (t * 2.0 * PI * 1.0).cos();
    }
    inputs_vec.push(DataValue::Audio(freq_mod));
    inputs_vec.push(DataValue::None);
    inputs_vec.push(DataValue::None);
    inputs_vec.push(DataValue::None);

    let inputs = DataBatch::new(inputs_vec);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let audio = out_value.as_audio().unwrap();
    let raw_out = audio.as_raw();

    assert_eq!(raw_out.len(), frames);
    let mut has_signal = false;
    for &s in raw_out {
        if s.abs() > 0.0 {
            has_signal = true;
            break;
        }
    }
    assert!(has_signal, "Should produce modulated sound");
}
