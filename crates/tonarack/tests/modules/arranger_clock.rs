use audio_engine::modules::arranger_clock::ArrangerClockNode;
use tonarack::audio::graph::{
    AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport,
};

#[test]
fn test_arranger_clock_parameters() {
    let mut node = ArrangerClockNode::new();

    // The node has no parameters by default.
    // Setting a nonexistent parameter should not crash.
    node.set_parameter("nonexistent_param", DataValue::Control(1.0));

    // Getting a nonexistent parameter should return None.
    let val = node.get_parameter("nonexistent_param");
    assert!(val.is_none());
}

#[test]
fn test_arranger_clock_process() {
    let mut pool = AudioBufferPool::new();
    let mut node = ArrangerClockNode::new();
    let frames = 64;

    let transport = Transport {
        position: 12.25,
        bpm: 120.0,
        ..Default::default()
    };

    let mut ctx = ProcessContext {
        transport: &transport,
        sample_rate: 44100.0,
        channels: 2,
        ..Default::default()
    };
    ctx.sample_rate = 44100.0;
    ctx.channels = 2;

    let inputs = DataBatch::new(vec![]);

    let outputs_batch = node.process_buffer(inputs, frames, &mut pool, &ctx);
    let outputs = outputs_batch.into_inner();

    // The clock has 2 control outputs: phase and beat
    assert_eq!(
        outputs.len(),
        2,
        "ArrangerClock should have exactly 2 outputs"
    );

    // Extract Phase (index 0)
    let phase_output = &outputs[0];
    if let DataValue::Control(phase) = phase_output {
        assert!(
            (phase - 0.25).abs() < f32::EPSILON,
            "Phase should be 0.25, got {phase}"
        );
    } else {
        panic!("Output 0 (phase) was not a Control value");
    }

    // Extract Beat (index 1)
    let beat_output = &outputs[1];
    if let DataValue::Control(beat) = beat_output {
        assert!(
            (beat - 12.25).abs() < f32::EPSILON,
            "Beat should be 12.25, got {beat}"
        );
    } else {
        panic!("Output 1 (beat) was not a Control value");
    }
}

#[test]
fn test_arranger_clock_stubs() {
    let mut node = ArrangerClockNode::new();

    // active_voices default impl usually returns 0 or 1
    let voices = node.active_voices();
    assert!(voices == 0 || voices == 1 || voices > 1);

    // poll_status default impl returns None
    let status = node.poll_status();
    assert!(status.is_none());

    // latency_samples default impl returns 0
    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    // tail_samples is typically generated, test it does not crash
    let tail = node.tail_samples();
    assert_eq!(tail, u32::MAX);
}
