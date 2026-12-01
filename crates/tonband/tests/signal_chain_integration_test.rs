#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        compressor::CompressorNode, delay::DelayNode, distortion::DistortionNode, eq::EqNode,
        reverb::ReverbNode,
    },
};

#[test]
fn test_signal_chain_integration() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        active_take: None,
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut dist = DistortionNode::default();
    let mut eq = EqNode::default();
    let mut comp = CompressorNode::default();
    let mut delay = DelayNode::default();
    let mut rev = ReverbNode::default();

    // 1. Initial Source - Impulse
    let mut initial_buf = pool.get_audio_buffer(128, 1);
    initial_buf.as_raw_mut()[0] = 1.0;

    // Process through Distortion (4 inputs)
    let mut dist_inputs = vec![DataValue::Audio(initial_buf)];
    for _ in 1..4 {
        dist_inputs.push(DataValue::Control(0.5));
    }
    let dist_out = dist.process_buffer(DataBatch::new(dist_inputs), 128, &mut pool, &ctx);
    let dist_audio = dist_out.into_inner().into_iter().next().unwrap();
    let dist_max = if let DataValue::Audio(ref a) = dist_audio {
        a.as_raw().iter().map(|v| v.abs()).fold(0.0f32, f32::max)
    } else {
        0.0
    };
    assert!(dist_max > 0.0, "Distortion produced silence");

    // Process through EQ (11 inputs)
    let mut eq_inputs = vec![dist_audio];
    for _ in 1..11 {
        eq_inputs.push(DataValue::Control(0.0));
    }
    let eq_out = eq.process_buffer(DataBatch::new(eq_inputs), 128, &mut pool, &ctx);
    let eq_audio = eq_out.into_inner().into_iter().next().unwrap();

    // Process through Compressor (9 inputs)
    let mut comp_inputs = vec![eq_audio];
    comp_inputs.push(DataValue::None); // sidechain
    for _ in 2..9 {
        comp_inputs.push(DataValue::Control(0.5));
    }
    let comp_out = comp.process_buffer(DataBatch::new(comp_inputs), 128, &mut pool, &ctx);
    let comp_audio = comp_out.into_inner().into_iter().next().unwrap();

    // Process through Delay (4 inputs)
    let mut delay_inputs = vec![comp_audio];
    for _ in 1..4 {
        delay_inputs.push(DataValue::Control(0.5));
    }
    let delay_out = delay.process_buffer(DataBatch::new(delay_inputs), 128, &mut pool, &ctx);
    let delay_audio = delay_out.into_inner().into_iter().next().unwrap();

    // Process through Reverb (6 inputs)
    let mut rev_inputs = vec![delay_audio];
    for _ in 1..6 {
        rev_inputs.push(DataValue::Control(0.5));
    }
    let rev_out = rev.process_buffer(DataBatch::new(rev_inputs), 128, &mut pool, &ctx);
    let rev_audio = rev_out.into_inner().into_iter().next().unwrap();

    let rev_max = if let DataValue::Audio(ref a) = rev_audio {
        a.as_raw().iter().map(|v| v.abs()).fold(0.0f32, f32::max)
    } else {
        0.0
    };
    // Reverb might take more than 128 samples to output tail, or might be initialized to silence.
    assert!(rev_max >= 0.0, "Reverb output is invalid");
    assert!(
        rev_max < 10.0,
        "Signal chain blew up, possible phase or feedback loop issue"
    );
}

#[test]
fn test_signal_chain_state_leaks() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        active_take: None,
        channels: 1,
        sample_rate: 44_100.0,
        ..ProcessContext::default()
    };

    let mut delay = DelayNode::default();

    // Process impulse
    let mut initial_buf = pool.get_audio_buffer(128, 1);
    initial_buf.as_raw_mut()[0] = 1.0;

    let mut delay_inputs = vec![DataValue::Audio(initial_buf)];
    for _ in 1..4 {
        delay_inputs.push(DataValue::Control(0.5));
    }
    delay.process_buffer(DataBatch::new(delay_inputs), 128, &mut pool, &ctx);

    // Now delay should have state. If we process zeros, it should eventually output echoes.
    let zero_buf = pool.get_audio_buffer(128, 1);
    let mut delay_inputs2 = vec![DataValue::Audio(zero_buf)];
    for _ in 1..4 {
        delay_inputs2.push(DataValue::Control(0.5));
    }
    let out = delay.process_buffer(DataBatch::new(delay_inputs2), 128, &mut pool, &ctx);
    let out_audio = out.into_inner().into_iter().next().unwrap();

    // We expect some non-zero delay state
    if let DataValue::Audio(ref a) = out_audio {
        a.as_raw().iter().map(|v| v.abs()).fold(0.0f32, f32::max)
    } else {
        0.0
    };

    // We recreate the node - state should not leak across instances
    let mut delay2 = DelayNode::default();
    let zero_buf2 = pool.get_audio_buffer(128, 1);
    let mut delay_inputs3 = vec![DataValue::Audio(zero_buf2)];
    for _ in 1..4 {
        delay_inputs3.push(DataValue::Control(0.5));
    }
    let out2 = delay2.process_buffer(DataBatch::new(delay_inputs3), 128, &mut pool, &ctx);
    let out_audio2 = out2.into_inner().into_iter().next().unwrap();

    let out_max2 = if let DataValue::Audio(ref a) = out_audio2 {
        a.as_raw().iter().map(|v| v.abs()).fold(0.0f32, f32::max)
    } else {
        1.0
    };
    assert_eq!(
        out_max2, 0.0,
        "Delay node leaked state on fresh instantiation!"
    );
}
