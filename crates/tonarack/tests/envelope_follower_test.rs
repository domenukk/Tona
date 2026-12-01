use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::envelope_follower::EnvelopeFollowerNode,
};

#[test]
fn test_envelope_follower_logic() {
    let mut node = EnvelopeFollowerNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        channels: 1,
        transport: &Transport::default(),
        delta_time: 1.0 / 44100.0,
        budget_start_time: None,
        budget_micros: 1000,
        parameters: &[],
        ..Default::default()
    };

    let frames = 100;
    let mut input_buf = pool.get_audio_buffer(frames, 1);
    input_buf.fill(1.0);

    let inputs = vec![
        DataValue::Audio(input_buf),
        DataValue::Control(0.1), // Attack
        DataValue::Control(0.1), // Release
    ];

    let inputs = DataBatch::new(inputs);
    let mut output = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_buf = output.remove(0).into_audio().unwrap();
    let out_raw = out_buf.as_raw();

    // Check if it's rising
    assert!(out_raw[99] > out_raw[0], "Output should rise during attack");
    assert!(
        out_raw[0] > 0.0,
        "Output should start rising immediately (or be > 0)"
    );

    // Check that we don't overshoot 1.0 immediately
    assert!(
        out_raw[99] < 1.0,
        "Output should not reach 1.0 instantly with 0.1s attack"
    );

    // 2. Test Release
    // Input: 0.0 (Drop from ~current)
    let mut input_buf = pool.get_audio_buffer(frames, 1);
    input_buf.fill(0.0);

    node.follower.set_level(1.0); // Force full level

    let inputs = vec![
        DataValue::Audio(input_buf),
        DataValue::Control(0.1), // Attack
        DataValue::Control(0.1), // Release
    ];

    let inputs = DataBatch::new(inputs);
    let mut output = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_buf = output.remove(0).into_audio().unwrap();
    let out_raw = out_buf.as_raw();

    assert!(
        out_raw[99] < out_raw[0],
        "Output should fall during release"
    );
    assert!(out_raw[0] < 1.0, "Output should start falling immediately");
}
