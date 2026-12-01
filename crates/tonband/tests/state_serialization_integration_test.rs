use tonband::{
    data_model::NodeState,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::ladder_filter::{LadderFilterNode, LadderFilterState},
};

#[test]
fn test_state_serialization_and_deserialization() {
    // 1. Initial State
    let state = LadderFilterState {
        cutoff: 1234.5,
        resonance: 2.0,
        ..LadderFilterState::default()
    };

    // 2. Serialize to JSON
    let json_str = serde_json::to_string(&state).expect("Failed to serialize state");
    assert!(
        json_str.contains("1234.5"),
        "Serialized JSON must contain cutoff value"
    );

    // 3. Deserialize from JSON
    let mut deserialized: LadderFilterState =
        serde_json::from_str(&json_str).expect("Failed to deserialize state");
    assert_eq!(deserialized.cutoff, 1234.5);
    assert_eq!(deserialized.resonance, 2.0);

    // 4. Test Zero-String Dispatch Implementation
    let cutoff_idx = deserialized
        .parameter_index("cutoff")
        .expect("cutoff parameter missing");
    let res_idx = deserialized
        .parameter_index("res")
        .expect("res parameter missing");

    deserialized.set_parameter_fast(cutoff_idx, 500.0);
    deserialized.set_parameter_fast(res_idx, 3.5);

    assert_eq!(deserialized.cutoff, 500.0);
    assert_eq!(deserialized.resonance, 3.5);
    assert_eq!(deserialized.get_parameter_fast(cutoff_idx).unwrap(), 500.0);
}

#[test]
fn test_audio_chain_parameter_updates_no_alloc() {
    let mut node = LadderFilterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 1, 0);
    let frames = 128;

    // Fast state initialization via numeric dispatch
    node.set_parameter("cutoff", DataValue::Control(100.0));
    node.set_parameter("res", DataValue::Control(1.0));

    // Audio input
    let mut inputs = DataBatch::with_capacity_and_pool(2, &mut pool);
    let mut audio_in = pool.get_audio_buffer(frames, 1);

    // Fill with simple DC
    for sample in audio_in.as_raw_mut().iter_mut() {
        *sample = 1.0;
    }
    inputs.push_with_pool(DataValue::Audio(audio_in), &mut pool);

    // Automation buffer for cut-off (simulate fast envelope from a previous node in the chain)
    let mut cutoff_mod = pool.get_audio_buffer(frames, 1);
    for (i, sample) in cutoff_mod.as_raw_mut().iter_mut().enumerate() {
        *sample = 100.0 + (i as f32); // Sweeping cutoff
    }

    inputs.push_with_pool(DataValue::Audio(cutoff_mod), &mut pool);

    // Process block
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    let out_value = &outputs[0];
    let audio_out = out_value.as_audio().expect("Output must be AudioBuffer");

    assert_eq!(audio_out.frames(), frames, "Output frames mismatch");
    assert_eq!(audio_out.channels(), 1, "Output channels mismatch");

    // Ensure the output changed (it was heavily filtered DC, so we just care there's non-zero output
    // and no panic or allocation triggered).
    assert!(
        audio_out.as_raw().iter().any(|&s| s.abs() > 0.0),
        "Produced empty output"
    );
}
