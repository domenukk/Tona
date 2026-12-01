use tonband::{
    graph::{DataValue, GraphNode},
    modules::{
        LadderFilterNode,
        distortion::DistortionNode,
        oversample::{OversampleFactor, OversampleNode},
    },
};

use crate::harness::TestHarness;

/// Oversample wrapping a distortion node: should still produce output.
#[test]
fn test_oversample_produces_output() {
    let mut harness = TestHarness::new();

    let inner = DistortionNode::default();
    let mut os = OversampleNode::new(Box::new(inner));

    os.set_parameter("drive", harness.create_control(0.5));
    os.set_parameter("mix", harness.create_control(1.0));

    let frames = 1000;
    let input_data: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.1).sin() * 0.3).collect();
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut os, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);

    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(
        max > 0.0,
        "Oversampled distortion should produce output, got max={max}"
    );
}

/// Oversampled output should have similar amplitude to non-oversampled.
#[test]
fn test_oversample_amplitude_preserved() {
    let mut harness = TestHarness::new();

    let frames = 4410;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| (i as f32 * 440.0 * 2.0 * core::f32::consts::PI / 44_100.0).sin() * 0.5)
        .collect();

    // Without oversampling
    let mut dist_normal = DistortionNode::default();
    dist_normal.set_parameter("drive", harness.create_control(0.5));
    dist_normal.set_parameter("mix", harness.create_control(1.0));
    let input_buf_normal = harness.create_audio(&input_data, 1);
    let outputs_normal = harness.process(&mut dist_normal, vec![input_buf_normal], frames);
    let data_normal = TestHarness::get_audio_data(&outputs_normal[0]);
    let rms_normal: f32 = data_normal.iter().map(|x| x * x).sum::<f32>() / data_normal.len() as f32;
    let rms_normal = rms_normal.sqrt();

    // With oversampling
    let inner = DistortionNode::default();
    let mut os = OversampleNode::new(Box::new(inner));
    os.set_parameter("drive", harness.create_control(0.5));
    os.set_parameter("mix", harness.create_control(1.0));
    let input_buf_os = harness.create_audio(&input_data, 1);
    let outputs_os = harness.process(&mut os, vec![input_buf_os], frames);
    let data_os = TestHarness::get_audio_data(&outputs_os[0]);
    let rms_os: f32 = data_os.iter().map(|x| x * x).sum::<f32>() / data_os.len() as f32;
    let rms_os = rms_os.sqrt();

    // Amplitudes should be in a similar ballpark (within 10x)
    let ratio = if rms_normal > rms_os {
        rms_normal / rms_os.max(0.0001)
    } else {
        rms_os / rms_normal.max(0.0001)
    };
    assert!(
        ratio < 10.0,
        "Oversampled amplitude should be similar magnitude: normal RMS={rms_normal}, oversampled RMS={rms_os}, ratio={ratio}"
    );
}

/// Output frame count should match input frame count (2x up, 2x down = same).
#[test]
fn test_oversample_frame_count() {
    let mut harness = TestHarness::new();

    let inner = DistortionNode::default();
    let mut os = OversampleNode::new(Box::new(inner));

    let frames = 512;
    let input_data = vec![0.5; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut os, vec![input_buf], frames);
    if let DataValue::Audio(buf) = &outputs[0] {
        assert_eq!(
            buf.frames(),
            frames,
            "Output frames should match input frames: got {}, expected {frames}",
            buf.frames()
        );
    } else {
        panic!("Expected Audio output");
    }
}

/// Latency should match the mode's PDC latency plus inner latency / factor.
#[test]
fn test_oversample_latency() {
    let mut inner = DistortionNode::default();
    inner.set_parameter("oversample", DataValue::Control(0.0));
    let inner_latency = inner.latency_samples();
    let os = OversampleNode::new(Box::new(inner));
    let os_latency = os.latency_samples();

    let expected_latency = inner_latency / 2 + os.mode().latency_samples(2);
    assert_eq!(
        os_latency, expected_latency,
        "Oversample latency should be inner_latency / 2 + mode.latency_samples(2): inner={inner_latency}, oversample={os_latency}"
    );

    let mut limiter = tonband::modules::limiter::LimiterNode::default();
    limiter.set_parameter("oversample", DataValue::Control(0.0));
    let limiter_latency = limiter.latency_samples();
    assert!(
        limiter_latency > 0,
        "LimiterNode lookahead latency must be non-zero"
    );
    let os_limiter = OversampleNode::new(Box::new(limiter));
    let expected_limiter_os_latency = limiter_latency / 2 + os_limiter.mode().latency_samples(2);
    assert_eq!(
        os_limiter.latency_samples(),
        expected_limiter_os_latency,
        "Fixed-latency inner node should report inner_lat / 2 + mode.latency_samples(2): inner={limiter_latency}, oversample={}",
        os_limiter.latency_samples()
    );
}

/// The `is_heavy` flag should always be true for oversampled nodes.
#[test]
fn test_oversample_is_heavy() {
    let inner = DistortionNode::default();
    let os = OversampleNode::new(Box::new(inner));
    assert!(os.is_heavy(), "Oversampled nodes should be marked as heavy");
}

/// Verify that oversampling reduces aliasing energy in the low-frequency band
/// compared to non-oversampled distortion.
#[test]
fn test_oversample_reduces_aliasing() {
    let mut harness = TestHarness::new();

    let frames = 4096;
    let sample_rate = 44_100.0;
    let freq = 15_000.0; // High frequency that will cause aliasing with distortion

    // Generate sine wave
    let input_data: Vec<f32> = (0..frames)
        .map(|i| (i as f32 * freq * 2.0 * core::f32::consts::PI / sample_rate).sin())
        .collect();

    // 1. Process without oversampling (disable internal 2x oversampler so base rate is 1x)
    let mut dist_normal = DistortionNode::default();
    dist_normal.set_parameter("drive", harness.create_control(1.0));
    dist_normal.set_parameter("mix", harness.create_control(1.0));
    dist_normal.set_parameter("oversample", harness.create_control(0.0));
    let input_buf_normal = harness.create_audio(&input_data, 1);
    let outputs_normal = harness.process(&mut dist_normal, vec![input_buf_normal], frames);
    let data_normal = TestHarness::get_audio_data(&outputs_normal[0]);

    // 2. Process with OversampleNode 2x wrapper (internal oversampler off to isolate OversampleNode)
    let mut inner = DistortionNode::default();
    inner.set_parameter("oversample", harness.create_control(0.0));
    let mut os = OversampleNode::new(Box::new(inner));
    os.set_parameter("drive", harness.create_control(1.0));
    os.set_parameter("mix", harness.create_control(1.0));
    os.set_parameter("oversample", harness.create_control(0.0));
    let input_buf_os = harness.create_audio(&input_data, 1);
    let outputs_os = harness.process(&mut os, vec![input_buf_os], frames);
    let data_os = TestHarness::get_audio_data(&outputs_os[0]);

    // 3. Filter both outputs with LPF at 2 kHz. Leftover low frequencies indicate aliasing.
    let mut filter = LadderFilterNode::default();
    filter.set_parameter("cutoff", harness.create_control(2000.0));
    filter.set_parameter("res", harness.create_control(0.0));
    filter.set_parameter("oversample", harness.create_control(0.0)); // Keep it simple

    let buf_normal_for_filter = harness.create_audio(&data_normal, 1);
    let filtered_normal = harness.process(&mut filter, vec![buf_normal_for_filter], frames);
    let data_filtered_normal = TestHarness::get_audio_data(&filtered_normal[0]);

    let mut filter_os = LadderFilterNode::default();
    filter_os.set_parameter("cutoff", harness.create_control(2000.0));
    filter_os.set_parameter("res", harness.create_control(0.0));
    filter_os.set_parameter("oversample", harness.create_control(0.0));

    let buf_os_for_filter = harness.create_audio(&data_os, 1);
    let filtered_os = harness.process(&mut filter_os, vec![buf_os_for_filter], frames);
    let data_filtered_os = TestHarness::get_audio_data(&filtered_os[0]);

    // Calculate energy (sum of squares) after the first 500 samples to avoid filter transients
    let energy_normal: f32 = data_filtered_normal[500..].iter().map(|x| x * x).sum();
    let energy_os: f32 = data_filtered_os[500..].iter().map(|x| x * x).sum();

    tonband::logging::debug!("Energy Normal: {energy_normal}, Energy Oversampled: {energy_os}");

    // The non-oversampled version should have significantly more energy in the low band
    // due to aliasing products falling there.
    assert!(
        energy_normal > energy_os * 2.0,
        "Oversampling should reduce low-frequency aliasing. Normal energy: {energy_normal}, Oversampled energy: {energy_os}"
    );
}

#[test]
fn test_oversample_4x_frame_count() {
    let mut harness = TestHarness::new();

    let inner = DistortionNode::default();
    let mut os = OversampleNode::new_with_factor(Box::new(inner), OversampleFactor::X4);

    let frames = 512;
    let input_data = vec![0.5; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut os, vec![input_buf], frames);
    if let DataValue::Audio(buf) = &outputs[0] {
        assert_eq!(
            buf.frames(),
            frames,
            "Output frames should match input frames: got {}, expected {frames}",
            buf.frames()
        );
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_oversample_8x_frame_count() {
    let mut harness = TestHarness::new();

    let inner = DistortionNode::default();
    let mut os = OversampleNode::new_with_factor(Box::new(inner), OversampleFactor::X8);

    let frames = 512;
    let input_data = vec![0.5; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut os, vec![input_buf], frames);
    if let DataValue::Audio(buf) = &outputs[0] {
        assert_eq!(
            buf.frames(),
            frames,
            "Output frames should match input frames: got {}, expected {frames}",
            buf.frames()
        );
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_oversample_4x_latency() {
    let inner = DistortionNode::default();
    let inner_latency = inner.latency_samples();
    let os = OversampleNode::new_with_factor(Box::new(inner), OversampleFactor::X4);
    let os_latency = os.latency_samples();

    let expected_latency = inner_latency / 4 + os.mode().latency_samples(4);
    assert_eq!(
        os_latency, expected_latency,
        "Oversample 4x latency should be inner_latency / 4 + mode.latency_samples(4): inner={inner_latency}, oversample={os_latency}"
    );
}

#[test]
fn test_oversample_8x_latency() {
    let inner = DistortionNode::default();
    let inner_latency = inner.latency_samples();
    let os = OversampleNode::new_with_factor(Box::new(inner), OversampleFactor::X8);
    let os_latency = os.latency_samples();

    let expected_latency = inner_latency / 8 + os.mode().latency_samples(8);
    assert_eq!(
        os_latency, expected_latency,
        "Oversample 8x latency should be inner_latency / 8 + mode.latency_samples(8): inner={inner_latency}, oversample={os_latency}"
    );
}
