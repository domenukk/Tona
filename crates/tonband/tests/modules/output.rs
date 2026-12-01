use rtrb::RingBuffer;
use tonband::modules::output::OutputNode;

use crate::harness::TestHarness;

#[test]
fn test_output_passthrough() {
    let mut harness = TestHarness::new();
    let mut output = OutputNode::new(None); // No producer

    let frames = 100;
    let input_data = vec![1.0; frames * 2]; // Stereo
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut output, vec![input_buf], frames);

    assert_eq!(outputs.len(), 1);

    let data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(data.len(), frames * 2);
    assert!(data.iter().all(|&x| (x - 1.0).abs() < 1e-6));
}

#[test]
fn test_output_writes_to_buffer() {
    let mut harness = TestHarness::new();

    // Create a ring buffer with capacity for 1000 frames (stereo = 2000 f32s)
    let (producer, mut consumer) = RingBuffer::new(2000);

    let mut output = OutputNode::new(Some(producer));

    let frames = 100;
    let input_data: Vec<f32> = (0..frames * 2).map(|i| i as f32).collect();
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut output, vec![input_buf], frames);

    // Passthrough should still work
    assert_eq!(outputs.len(), 1);

    // Check ring buffer content
    let mut read_data = Vec::with_capacity(frames * 2);
    for _ in 0..frames * 2 {
        // NOLINT: a short read (Err on empty) is caught by the following `assert_eq!(read_data.len(), frames * 2)`.
        if let Ok(val) = consumer.pop() {
            read_data.push(val);
        }
    }

    assert_eq!(read_data.len(), frames * 2);
    assert_eq!(read_data, input_data);
}
