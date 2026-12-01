use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::synth::SynthNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_synth_parameters() {
    let mut node = SynthNode::new(12);

    // Set parameter
    node.set_parameter("cutoff", DataValue::Control(2000.0));
    node.set_parameter("resonance", DataValue::Control(0.5));
    node.set_parameter("detune", DataValue::Control(0.01));
    node.set_parameter("env_mod", DataValue::Control(2000.0));
    node.set_parameter("attack", DataValue::Control(0.05));
    node.set_parameter("decay", DataValue::Control(0.3));
    node.set_parameter("sustain", DataValue::Control(0.7));
    node.set_parameter("release", DataValue::Control(0.4));
    node.set_parameter("spread", DataValue::Control(0.5));
    node.set_parameter("drive", DataValue::Control(0.2));
    node.set_parameter("noise", DataValue::Control(0.1));
    node.set_parameter("lfo_rate", DataValue::Control(4.0));
    node.set_parameter("lfo_depth", DataValue::Control(0.2));
    node.set_parameter("pwm", DataValue::Control(0.6));
    node.set_parameter("osc1_waveform", DataValue::Control(1.0));
    node.set_parameter("osc2_waveform", DataValue::Control(1.0));
    node.set_parameter("osc3_waveform", DataValue::Control(2.0));

    // Get parameter
    if let Some(DataValue::Control(v)) = node.get_parameter("cutoff") {
        assert_eq!(v, 2000.0);
    } else {
        panic!("cutoff parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("resonance") {
        assert_eq!(v, 0.5);
    } else {
        panic!("resonance parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("detune") {
        assert_eq!(v, 0.01);
    } else {
        panic!("detune parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("env_mod") {
        assert_eq!(v, 2000.0);
    } else {
        panic!("env_mod parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("attack") {
        assert_eq!(v, 0.05);
    } else {
        panic!("attack parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("decay") {
        assert_eq!(v, 0.3);
    } else {
        panic!("decay parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("sustain") {
        assert_eq!(v, 0.7);
    } else {
        panic!("sustain parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("release") {
        assert_eq!(v, 0.4);
    } else {
        panic!("release parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("spread") {
        assert_eq!(v, 0.5);
    } else {
        panic!("spread parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("drive") {
        assert_eq!(v, 0.2);
    } else {
        panic!("drive parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("noise") {
        assert_eq!(v, 0.1);
    } else {
        panic!("noise parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("lfo_rate") {
        assert_eq!(v, 4.0);
    } else {
        panic!("lfo_rate parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("lfo_depth") {
        assert_eq!(v, 0.2);
    } else {
        panic!("lfo_depth parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("pwm") {
        assert_eq!(v, 0.6);
    } else {
        panic!("pwm parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("osc1_waveform") {
        assert_eq!(v, 1.0);
    } else {
        panic!("osc1_waveform parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("osc2_waveform") {
        assert_eq!(v, 1.0);
    } else {
        panic!("osc2_waveform parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("osc3_waveform") {
        assert_eq!(v, 2.0);
    } else {
        panic!("osc3_waveform parameter not found");
    }
}

#[test]
fn test_synth_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = SynthNode::new(12);

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    for _ in 0..5 {
        let inputs = vec![
            DataValue::Midi(pool.get_midi_buffer()),      // midi
            create_audio_input(frames, channels, 1000.0), // cutoff (Audio)
            create_audio_input(frames, channels, 0.707),  // resonance (Audio)
            create_control_input(0.005),                  // detune
            create_control_input(4000.0),                 // env_mod
            create_control_input(0.01),                   // attack
            create_control_input(0.2),                    // decay
            create_control_input(0.5),                    // sustain
            create_control_input(0.3),                    // release
            create_control_input(0.4),                    // spread
            create_control_input(0.0),                    // drive
            create_control_input(0.05),                   // noise
            create_control_input(3.0),                    // lfo_rate
            create_control_input(0.0),                    // lfo_depth
            create_control_input(0.5),                    // pwm
            create_control_input(0.0),                    // osc1_waveform
            create_control_input(0.0),                    // osc2_waveform
            create_control_input(1.0),                    // osc3_waveform
        ];
        let batch = DataBatch::new(inputs);
        let outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
        let out_buf = expect_audio_output(&outputs, 0, frames, channels);
        assert_eq!(out_buf.len(), frames * channels);
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_synth_mock_methods() {
    let mut node = SynthNode::new(12);

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
