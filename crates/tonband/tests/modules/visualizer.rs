use rtrb::RingBuffer;
use tonband::modules::visualizer::VisualizerNode;

use crate::harness::TestHarness;

/// Tests that the `VisualizerNode` passes audio through and writes it to the producer.
#[test]
fn test_visualizer_process() {
    let mut harness = TestHarness::new();

    let frames = 100;
    let channels = 2; // Assume harness uses 2 channels
    let samples_needed = frames * channels;

    let (p, mut c) = RingBuffer::<f32>::new(samples_needed);
    let mut node = VisualizerNode::new(Some(p));

    let input_data: Vec<f32> = (0..samples_needed).map(|i| i as f32 * 0.01).collect();
    let input_buf = harness.create_audio(&input_data, channels);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);

    // Check passthrough
    let data = TestHarness::get_audio_data(&outputs[0]);
    for i in 0..samples_needed {
        assert!(
            (data[i] - input_data[i]).abs() < 1e-3,
            "Passthrough failed at sample {i}"
        );
    }

    // Check visualizer output (mono-downmixed: 1 sample per frame)
    assert_eq!(c.slots(), frames);
    for frame_idx in 0..frames {
        let val = c.pop().unwrap();
        let expected = f32::midpoint(
            input_data[frame_idx * channels],
            input_data[frame_idx * channels + 1],
        );
        assert!(
            (val - expected).abs() < 1e-3,
            "Visualizer data mismatch at frame {frame_idx}: got {val}, expected {expected}"
        );
    }
}

/// Tests that the `VisualizerNode` handles silence correctly.
#[test]
fn test_visualizer_silence() {
    let mut harness = TestHarness::new();

    let frames = 100;
    let channels = 2;
    let samples_needed = frames * channels;

    let (p, mut c) = RingBuffer::<f32>::new(samples_needed);
    let mut node = VisualizerNode::new(Some(p));

    // Create silent buffer
    let input_data = vec![0.0; samples_needed];
    let input_buf = harness.create_audio(&input_data, channels);

    harness.process(&mut node, vec![input_buf], frames);

    assert_eq!(c.slots(), frames);
    for _ in 0..frames {
        let val = c.pop().unwrap();
        assert!(
            val.abs() < 1e-5,
            "Visualizer should output silence for silent input"
        );
    }
}
