#![cfg(feature = "all_modules")]

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::spectral::SpectralNode,
};

#[test]
fn test_spectral_processing() {
    let mut node = SpectralNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);
    let frames = 1024;

    let mut audio_in = pool.get_audio_buffer(frames, 2);
    // Fill with a simple sine wave or impulse
    let raw = audio_in.as_raw_mut();
    for i in 0..frames {
        raw[i * 2] = (i as f32 * 0.1).sin();
        raw[i * 2 + 1] = (i as f32 * 0.1).sin();
    }

    let inputs_vec = vec![
        DataValue::Audio(audio_in),
        DataValue::Control(0.5), // mix
        DataValue::Control(0.0), // freeze
        DataValue::Control(0.1), // blur
        DataValue::Control(0.1), // gate_threshold
        DataValue::Control(0.0), // delay_mix
        DataValue::Control(0.0), // delay_feedback
    ];
    let inputs = DataBatch::new(inputs_vec);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let audio_out = out_value.as_audio().unwrap();

    let raw_out = audio_out.as_raw();
    let mut has_signal = false;
    for &s in raw_out {
        if s.abs() > 0.0 {
            has_signal = true;
            break;
        }
    }
    assert!(has_signal, "Spectral node should produce signal output");
    pool.return_data_batch(outputs);
}
