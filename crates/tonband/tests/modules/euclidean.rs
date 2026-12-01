use tonband::{graph::GraphNode, modules::euclidean::EuclideanSequencerNode};

use crate::harness::TestHarness;

#[test]
fn test_euclidean_sequencer() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = EuclideanSequencerNode::default();

    // Set parameters: 4 steps, 1 hit
    node.set_parameter("steps", harness.create_control(4.0));
    node.set_parameter("hits", harness.create_control(1.0));
    node.set_parameter("probability", harness.create_control(1.0));

    // Process for a full beat (at 120 BPM, 1 beat = 0.5 seconds)
    // 44_100 samples/sec * 0.5 sec = 22_050 samples.

    let mut total_hits = 0;
    // Process in chunks to simulate real engine processing
    for _ in 0..10 {
        // Clock input: 120 BPM (recreated because DataValue is not Clone)
        let inputs = vec![harness.create_control(120.0)];
        let outputs = harness.process(&mut node, inputs, 2205);
        let data = TestHarness::get_audio_data(&outputs[0]);
        for &val in &data {
            if val > 0.5 {
                total_hits += 1;
            }
        }
    }

    assert_eq!(
        total_hits, 1,
        "Should generate exactly one hit in 0.5 seconds"
    );
}

#[test]
fn test_euclidean_parameters() {
    let mut node = EuclideanSequencerNode::default();

    node.set_parameter("hits", tonband::graph::DataValue::Control(5.0));
    if let Some(tonband::graph::DataValue::Control(v)) = node.get_parameter("hits") {
        assert_eq!(v, 5.0);
    } else {
        panic!("Failed to get hits parameter");
    }
}

#[test]
fn test_euclidean_distribution() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = EuclideanSequencerNode::default();

    node.set_parameter("steps", harness.create_control(4.0));
    node.set_parameter("hits", harness.create_control(2.0));
    node.set_parameter("offset", harness.create_control(0.0));
    node.set_parameter("probability", harness.create_control(1.0));

    // At 120 BPM, 16th notes are 8Hz. 4 steps = 0.5s. 2 hits = separated by 0.25s.
    // Process for 1.0 second (2 full cycles of 4 steps, 44_100 samples).

    let mut hit_samples: Vec<i32> = Vec::new();
    let mut current_sample = 0;

    for _ in 0..20 {
        // 20 * 2205 = 44_100 samples
        let inputs = vec![harness.create_control(120.0)];
        let outputs = harness.process(&mut node, inputs, 2205);
        let data = TestHarness::get_audio_data(&outputs[0]);
        for &val in &data {
            if val > 0.5 {
                hit_samples.push(current_sample);
            }
            current_sample += 1;
        }
    }

    // We expect 4 hits in 1.0 second (2 hits per cycle * 2 cycles).
    assert_eq!(hit_samples.len(), 4, "Should have triggered exactly 4 hits");

    // Check spacing. They should be roughly 11_025 samples apart (0.25s).
    let diff1 = hit_samples[1] - hit_samples[0];
    let diff2 = hit_samples[2] - hit_samples[1];
    let diff3 = hit_samples[3] - hit_samples[2];

    let expected_diff = 11_025;
    let tolerance = 100; // Allow some jitter due to float math in node

    assert!((diff1 - expected_diff).abs() < tolerance, "Diff1: {diff1}");
    assert!((diff2 - expected_diff).abs() < tolerance, "Diff2: {diff2}");
    assert!((diff3 - expected_diff).abs() < tolerance, "Diff3: {diff3}");
}

#[test]
fn test_euclidean_probability_zero() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = EuclideanSequencerNode::default();

    node.set_parameter("steps", harness.create_control(4.0));
    node.set_parameter("hits", harness.create_control(2.0));
    node.set_parameter("probability", harness.create_control(0.0));

    let mut total_hits = 0;
    for _ in 0..20 {
        let inputs = vec![harness.create_control(120.0)];
        let outputs = harness.process(&mut node, inputs, 2205);
        let data = TestHarness::get_audio_data(&outputs[0]);
        for &val in &data {
            if val > 0.5 {
                total_hits += 1;
            }
        }
    }

    assert_eq!(
        total_hits, 0,
        "Should have triggered 0 hits with 0 probability"
    );
}
