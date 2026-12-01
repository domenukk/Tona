use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::metering::{LufsMeterNode, TruePeakMeterNode},
};

use crate::harness::TestHarness;

const SAMPLE_RATE: f32 = 44_100.0;

#[test]
fn test_lufs_meter_instantiation() {
    let node = LufsMeterNode::default();
    assert_eq!(node.definition().name, "LUFS Meter");
}

#[test]
fn test_lufs_meter_process() {
    let mut node = LufsMeterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let frames = 256;
    let mut inputs = DataBatch::new(Vec::default());
    let mut audio_buf = pool.get_audio_buffer(frames, 2);
    audio_buf.make_silent();
    inputs.push(DataValue::Audio(audio_buf));

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    assert_ne!(outputs.len(), 0);
}

#[test]
fn test_true_peak_meter_instantiation() {
    let node = TruePeakMeterNode::default();
    assert_eq!(node.definition().name, "True Peak Meter");
}

#[test]
fn test_true_peak_meter_process() {
    let mut node = TruePeakMeterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let frames = 256;
    let mut inputs = DataBatch::new(Vec::default());
    let mut audio_buf = pool.get_audio_buffer(frames, 2);
    audio_buf.make_silent();
    inputs.push(DataValue::Audio(audio_buf));

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    assert_ne!(outputs.len(), 0);
}

/// LUFS meter should pass audio through (not silence it).
#[test]
fn test_lufs_meter_passes_audio_through() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = LufsMeterNode::default();

    let frames = 1024;
    let signal: Vec<f32> = (0..frames * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin() * 0.5)
        .collect();
    let in_buf = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_buf], frames);

    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// True peak meter should pass audio through.
#[test]
fn test_true_peak_meter_passes_audio_through() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TruePeakMeterNode::default();

    let frames = 1024;
    let signal: Vec<f32> = (0..frames * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin() * 0.5)
        .collect();
    let in_buf = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_buf], frames);

    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// LUFS meter should produce finite output with loud signal.
#[test]
fn test_lufs_meter_finite_output_with_loud_signal() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = LufsMeterNode::default();

    let frames = 4410;
    let loud: Vec<f32> = vec![0.9; frames * 2];
    let in_buf = harness.create_audio(&loud, 2);
    let outputs = harness.process(&mut node, vec![in_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "LUFS meter output must be finite at sample {i}, got {s}"
        );
    }
}

/// Multi-block LUFS metering stability.
#[test]
fn test_lufs_meter_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = LufsMeterNode::default();

    for block in 0..20 {
        let frames = 256;
        let signal: Vec<f32> = (0..frames * 2)
            .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin() * 0.5)
            .collect();
        let in_buf = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![in_buf], frames);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: LUFS output must be finite, got {s}"
            );
        }
    }
}

/// Multi-block true peak metering stability.
#[test]
fn test_true_peak_meter_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TruePeakMeterNode::default();

    for block in 0..20 {
        let frames = 256;
        let signal: Vec<f32> = (0..frames * 2)
            .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin() * 0.5)
            .collect();
        let in_buf = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![in_buf], frames);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: true peak output must be finite, got {s}"
            );
        }
    }
}

/// NaN input should not crash LUFS meter.
#[test]
fn test_lufs_meter_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = LufsMeterNode::default();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 4);
}

/// NaN input should not crash true peak meter.
#[test]
fn test_true_peak_meter_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TruePeakMeterNode::default();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 2);
}
