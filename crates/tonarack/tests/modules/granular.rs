use std::vec;

use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::granular::GranularNode,
};

#[test]
fn test_granular_definition() {
    let node = GranularNode::default();
    let def = node.definition();
    assert_eq!(def.name, "GranularSampler");

    // Position, Spray, Size, Density, Pitch, PitchSpray, PanSpray, Gate, X, Y, Z, Mode, MIDI, Envelope, ReverseProb
    assert_eq!(def.inputs.len(), 15);
    assert_eq!(def.outputs.len(), 1);
    assert_eq!(def.outputs[0].name, "out");
}

#[test]
fn test_granular_audio_production() {
    let mut node = GranularNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);

    // 1. Load a simple constant sample (to make it easy to hear/see)
    let sample_data = vec![0.5; 44100]; // 1 second of 0.5 DC
    node.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44100.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });

    // 2. Set parameters for high density to ensure grains spawn
    node.set_parameter("density", DataValue::Control(100.0)); // 100 grains per second
    node.set_parameter("size", DataValue::Control(50.0)); // 50ms grains
    node.set_parameter("position", DataValue::Control(0.5));
    node.set_parameter("spray", DataValue::Control(0.0));

    // 3. Process buffer
    let mut inputs = DataBatch::new(Vec::default());
    // Inputs: position, spray, size, density, pitch, pitch_spray, pan_spray, gate
    inputs.push(DataValue::Control(0.5)); // position
    inputs.push(DataValue::Control(0.0)); // spray
    inputs.push(DataValue::Control(50.0)); // size
    inputs.push(DataValue::Control(100.0)); // density
    inputs.push(DataValue::Control(0.0)); // pitch
    inputs.push(DataValue::Control(0.0)); // pitch_spray
    inputs.push(DataValue::Control(0.0)); // pan_spray
    inputs.push(DataValue::Control(1.0)); // gate (active)

    let mut outputs = node.process_buffer(inputs, 512, &mut pool, &context);

    // 4. Verify output
    assert_ne!(outputs.len(), 0);
    if let DataValue::Audio(buf) = outputs.remove(0) {
        let raw = buf.as_raw();
        let mut has_sound = false;
        for &sample in raw {
            if sample.abs() > 0.001 {
                has_sound = true;
                break;
            }
        }
        assert!(
            has_sound,
            "GranularNode should produce audio when gate is on"
        );
    } else {
        panic!("Expected Audio output from GranularNode");
    }
}

#[test]
fn test_granular_gate_behavior() {
    let mut node = GranularNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);

    let sample_data = vec![1.0; 44100];
    node.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44100.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });

    // Process with gate = 0
    let mut inputs = DataBatch::new(Vec::default());
    for _ in 0..7 {
        inputs.push(DataValue::Control(0.0));
    } // other params
    inputs.push(DataValue::Control(0.0)); // gate off

    let mut outputs = node.process_buffer(inputs, 512, &mut pool, &context);
    if let DataValue::Audio(buf) = outputs.remove(0) {
        for &sample in buf.as_raw() {
            assert_eq!(
                sample, 0.0,
                "GranularNode should be silent when gate is off"
            );
        }
    }
}

#[test]
fn test_granular_parameter_impact() {
    let mut node = GranularNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);

    // Load a sample that varies over time (a linear ramp from 0.0 to 1.0)
    let mut sample_data = Vec::with_capacity(44100);
    for i in 0..44100 {
        sample_data.push(i as f32 / 44100.0);
    }
    node.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44100.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });

    // 1. Process at position 0.1
    let mut inputs_low = DataBatch::new(Vec::default());
    inputs_low.push(DataValue::Control(0.1)); // position low
    for _ in 0..6 {
        inputs_low.push(DataValue::Control(0.0));
    }
    inputs_low[3] = DataValue::Control(200.0); // high density to be sure
    inputs_low[2] = DataValue::Control(10.0); // small grains
    inputs_low.push(DataValue::Control(1.0)); // gate on

    let mut out_low = node.process_buffer(inputs_low, 512, &mut pool, &context);
    let DataValue::Audio(buf_low) = out_low.remove(0) else {
        panic!()
    };
    let rms_low = (buf_low.as_raw().iter().map(|&x| x * x).sum::<f32>()
        / buf_low.as_raw().len() as f32)
        .sqrt();

    // 2. Process at position 0.9
    let mut inputs_high = DataBatch::new(Vec::default());
    inputs_high.push(DataValue::Control(0.9)); // position high
    for _ in 0..6 {
        inputs_high.push(DataValue::Control(0.0));
    }
    inputs_high[3] = DataValue::Control(200.0); // high density
    inputs_high[2] = DataValue::Control(10.0); // small grains
    inputs_high.push(DataValue::Control(1.0)); // gate on

    let mut out_high = node.process_buffer(inputs_high, 512, &mut pool, &context);
    let DataValue::Audio(buf_high) = out_high.remove(0) else {
        panic!()
    };
    let rms_high = (buf_high.as_raw().iter().map(|&x| x * x).sum::<f32>()
        / buf_high.as_raw().len() as f32)
        .sqrt();

    // Since sample is 0.0 -> 1.0 ramp, rms_high should be significantly > rms_low
    println!("RMS Low (pos 0.1): {rms_low}, RMS High (pos 0.9): {rms_high}");
    assert!(
        rms_high > rms_low * 2.0,
        "RMS should be higher at the end of the ramp sample"
    );
}
