use audio_engine::{
    fast_math,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::transient_shaper::TransientShaperNode,
};

#[test]
fn test_transient_shaper_processing() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);

    let mut shaper = TransientShaperNode::default();
    let frames = 512;

    // Create a mock transient: a fast burst of sound
    let mut input_buffer = pool.get_audio_buffer(frames, 1);
    for i in 0..frames {
        // Simple decay transient
        let env = fast_math::fast_exp(-((i as f32) / 50.0));
        input_buffer.as_raw_mut()[i] = env * ((i as f32) * 0.1).sin();
    }

    let inputs = DataBatch::new(vec![DataValue::Audio(input_buffer)]);

    // Process without modification (0dB attack, 0dB sustain)
    let inputs_for_clean = inputs.clone_with_pool(&mut pool);
    let processed_clean = shaper.process_buffer(inputs_for_clean, frames, &mut pool, &context);
    let out_clean = processed_clean[0]
        .as_audio()
        .unwrap()
        .clone_with_pool(&mut pool);

    // Now apply attack
    let mut shaper_attack = TransientShaperNode {
        attack: 12.0,
        ..Default::default()
    };

    let inputs_for_attack = inputs.clone_with_pool(&mut pool);
    let processed_attack =
        shaper_attack.process_buffer(inputs_for_attack, frames, &mut pool, &context);
    let out_attack = processed_attack[0]
        .as_audio()
        .unwrap()
        .clone_with_pool(&mut pool);

    // The attack output should have a higher peak than the clean output
    let mut peak_clean = 0.0f32;
    for i in 0..frames {
        let v = out_clean.get(i, 0).unwrap_or(0.0).abs();
        if v > peak_clean {
            peak_clean = v;
        }
    }

    let mut peak_attack = 0.0f32;
    for i in 0..frames {
        let v = out_attack.get(i, 0).unwrap_or(0.0).abs();
        if v > peak_attack {
            peak_attack = v;
        }
    }

    assert!(
        peak_attack > peak_clean,
        "Attack should increase the transient peak"
    );
}
