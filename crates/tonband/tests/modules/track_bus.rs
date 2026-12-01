use rtrb::RingBuffer;
use tonband::{graph::SendConsumer, modules::track_bus::TrackBusNode};

use crate::harness::TestHarness;

/// Tests that the `TrackBusNode` reads data from the consumer and outputs it.
#[test]
fn test_track_bus_process() {
    let mut harness = TestHarness::new();

    let frames = 100;
    let channels = 2; // Assume harness uses 2 channels
    let samples_needed = frames * channels;

    let (mut p, c) = RingBuffer::<f32>::new(samples_needed);
    let send_consumer = SendConsumer(c);
    let mut node = TrackBusNode::new(Some(send_consumer));

    // Push data to the producer
    let mut expected_data = Vec::with_capacity(samples_needed);
    for i in 0..samples_needed {
        let val = i as f32 * 0.01;
        p.push(val).unwrap();
        expected_data.push(val);
    }

    let outputs = harness.process(&mut node, vec![], frames);
    assert_eq!(outputs.len(), 1);

    let data = TestHarness::get_audio_data(&outputs[0]);

    // Verify that the data matches what we pushed (assuming standard 2 channels)
    for i in 0..samples_needed {
        assert!(
            (data[i] - expected_data[i]).abs() < 1e-3,
            "Mismatch at sample {i}: got {}, expected {}",
            data[i],
            expected_data[i]
        );
    }
}

/// Tests that the `TrackBusNode` outputs silence when the consumer is empty.
#[test]
fn test_track_bus_empty() {
    let mut harness = TestHarness::new();

    let (p, c) = RingBuffer::<f32>::new(100);
    let send_consumer = SendConsumer(c);
    let mut node = TrackBusNode::new(Some(send_consumer));

    // Drop the producer to ensure it's empty and stays empty
    drop(p);

    let frames = 100;
    let outputs = harness.process(&mut node, vec![], frames);

    assert!(
        TestHarness::is_silent(&outputs[0]),
        "Track bus should be silent when empty"
    );
}
