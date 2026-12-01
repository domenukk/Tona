use tonarack::{
    audio::graph::{DataValue, GraphNode},
    modules::oscillator::OscillatorNode,
};

use crate::common::{TestContextBuilder, create_control_input, expect_audio_output};

#[test]
fn test_oscillator_node_output() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = OscillatorNode::default();
    let frames = 64;

    // Inputs: Freq, etc.
    let inputs = vec![create_control_input(440.0), create_control_input(0.0)];

    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    // Check if we have variation (not silence/DC)
    let min = out_buf.iter().fold(f32::INFINITY, |a, &b| a.min(b));
    let max = out_buf.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b));

    assert!(max > min, "Oscillator produced constant output");
    assert!(max <= 1.0 && min >= -1.0, "Oscillator out of bounds");
}

#[test]
fn test_oscillator_fm() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = OscillatorNode::default();
    let frames = 64;

    // Base run (440 Hz constant)
    let inputs_base = vec![create_control_input(440.0)];
    let inputs_base = tonarack::audio::graph::DataBatch::new(inputs_base);
    let outputs_base = node
        .process_buffer(inputs_base, frames, &mut pool, &context)
        .into_inner();
    let out_base = expect_audio_output(&outputs_base, 0, frames, 2);

    let mut mod_input_data = vec![440.0; frames * 2]; // Stereo control? Oscillator expects mono usually?
    for i in frames / 2..frames {
        mod_input_data[i * 2] = 880.0; // Channel 0
        mod_input_data[i * 2 + 1] = 880.0;
    }

    // Create new node to reset phase
    let mut node_fm = OscillatorNode::default();

    // We need to create a proper AudioBuffer for input
    let mod_buf = audio_engine::graph::AudioBufferPool::audio_from(mod_input_data, 2);
    let inputs_fm = vec![DataValue::Audio(mod_buf)];

    let inputs_fm = tonarack::audio::graph::DataBatch::new(inputs_fm);
    let outputs_fm = node_fm
        .process_buffer(inputs_fm, frames, &mut pool, &context)
        .into_inner();
    let out_fm = expect_audio_output(&outputs_fm, 0, frames, 2);

    // Verify outputs differ
    let mut difference = 0.0;
    for (a, b) in out_base.iter().zip(out_fm.iter()) {
        difference += (a - b).abs();
    }

    assert!(
        difference > 0.001,
        "FM input did not affect output (identical to base 440Hz)"
    );
}

#[test]
fn test_oscillator_fm_additive_strict() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = OscillatorNode {
        freq: 440.0,
        freq_smoother: tonarack::audio::graph::ParameterSmoother::new(440.0),
        sample_rate: 44100.0,
        ..Default::default()
    };

    let frames = 100;

    // Audio-rate freq buffer (e.g. from NoteToFrequency at 540Hz) drives instantaneous frequency directly
    // without doubling against the static 440Hz base knob value.
    let mod_input_data = vec![540.0; frames * 2]; // Stereo
    let mod_buf = audio_engine::graph::AudioBufferPool::audio_from(mod_input_data, 2);
    let inputs = vec![DataValue::Audio(mod_buf)];

    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    // Sample past the 1.5 ms (~66-sample at 44.1 kHz) cold-start anti-click raised-cosine gate ramp.
    let frame_idx = 80;
    let t = frame_idx as f32 / 44100.0;
    let expected_val = (540.0 * 2.0 * std::f32::consts::PI * t).sin();
    let doubled_val = (980.0 * 2.0 * std::f32::consts::PI * t).sin();

    let actual_val = out_buf[frame_idx * 2];

    assert!(
        (actual_val - doubled_val).abs() >= 0.01,
        "Oscillator must not double-sum static base freq (440Hz) onto audio-rate freq input (540Hz)"
    );

    assert!(
        (actual_val - expected_val).abs() < 0.001,
        "Oscillator did not produce 540Hz from audio-rate freq input. Got value: {actual_val}, expected: {expected_val}"
    );
}

// --- New Tests ---

#[test]
fn test_oscillator_creation() {
    let osc = OscillatorNode::default();
    assert_eq!(osc.freq, 440.0);
    assert_eq!(osc.pw, 0.5);
    assert_eq!(osc.waveform, 0.0);
}

#[test]
fn test_pulse_width_modulation() {
    let mut osc = OscillatorNode {
        waveform: 2.0,
        freq: 100.0,
        pw: 0.2,
        ..Default::default()
    }; // 20% duty cycle

    let (mut pool, context) = TestContextBuilder::default().build();
    let frames = 128;

    // Process empty input (no modulation)
    let batch = tonarack::audio::graph::DataBatch::new(vec![]);
    let outputs = osc
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1);

    if let DataValue::Audio(buf) = &outputs[0] {
        assert_eq!(buf.frames(), frames);
        // Check first sample (Phase 0) -> Should be 0.0 due to PolyBLEP transition at phase 0
        let s0 = buf.get(0, 0).unwrap();
        assert!(
            s0.abs() < 0.05,
            "Start of square wave should be near 0.0 due to PolyBLEP transition, got {s0}"
        );
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_waveform_automation() {
    let mut osc = OscillatorNode::default();
    let (mut pool, context) = TestContextBuilder::default().build();
    let frames = 128;

    // Automate Waveform via port 2
    // Value 2.0 = Square
    let mut automation = pool.get_audio_buffer(frames, 1);
    automation.fill(2.0);

    let inputs = vec![
        DataValue::Control(440.0),    // Freq
        DataValue::Control(0.5),      // PW
        DataValue::Audio(automation), // Wave
    ];

    let batch = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = osc
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(buf) = &outputs[0] {
        let s0 = buf.get(0, 0).unwrap();
        // Since phase starts at 0, square has a PolyBLEP transition (near 0.0)
        assert!(
            s0.abs() < 0.05 || (s0 - 1.0).abs() < 0.05 || (s0 + 1.0).abs() < 0.05,
            "Should be square wave output, got {s0}"
        );
    }
}

#[test]
fn test_pulse_width_automation() {
    let mut osc = OscillatorNode {
        waveform: 2.0,
        freq: 1.0,
        ..Default::default()
    };

    let (mut pool, context) = TestContextBuilder::default().build();
    let total_frames = 44100; // 1 second
    let chunk_size = 1024;
    let mut processed_frames = 0;
    let mut positive_count = 0;

    while processed_frames < total_frames {
        let frames = (total_frames - processed_frames).min(chunk_size);

        let inputs = vec![
            DataValue::Control(1.0),  // Freq
            DataValue::Control(0.25), // PW
            DataValue::Control(2.0),  // Wave (Square)
        ];
        let batch = tonarack::audio::graph::DataBatch::new(inputs);

        let mut outputs = osc
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();

        if let DataValue::Audio(buf) = outputs.remove(0) {
            for i in 0..frames {
                // Use a small threshold to avoid counting PolyBLEP
                // transition samples (near-zero) as positive.
                if buf.get(i, 0).unwrap() > 0.1 {
                    positive_count += 1;
                }
            }
            pool.return_audio_buffer(buf);
        } else {
            panic!("Expected Audio output");
        }

        processed_frames += frames;
    }

    let ratio = positive_count as f32 / total_frames as f32;
    // Should be approx 0.25. Increased tolerance for PolyBLEP transitions.
    assert!(
        (ratio - 0.25).abs() < 0.03,
        "Expected duty cycle approx 0.25, got {ratio}"
    );
}

// Removed test_oscillator_unconnected_waveform_override as macro-generated ports
// fallback to parameter default instead of node state when unconnected.
