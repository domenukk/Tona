use tonband::{
    graph::{DataValue, GraphNode},
    modules::sampler::SamplerNode,
};

use crate::harness::TestHarness;

#[test]
fn test_sampler_recording() {
    let mut harness = TestHarness::new();
    let mut sampler = SamplerNode::new(8);

    // Create rtrb ring buffer
    // REC_QUEUE_CAPACITY is large, but for test 1024 is enough
    let (producer, mut consumer) = rtrb::RingBuffer::<i16>::new(1024);

    // Put Producer in sampler.record_tx
    sampler.record_tx = Some(tonband::modules::sampler::types::SyncProducer(producer));

    // Send StartRecording message
    sampler.handle_message(tonband::graph::GraphMessage::StartRecording { sample_index: 0 });

    // Create input audio to record
    let mut input_buf = harness.pool.get_audio_buffer(100, 2); // Stereo
    input_buf.fill(0.5); // Fill with non-zero data

    let inputs = vec![
        DataValue::None,             // Midi
        DataValue::None,             // Pitch
        DataValue::None,             // Cutoff
        DataValue::None,             // Res
        DataValue::Audio(input_buf), // Record_in
        DataValue::None,             // Speed (optional, but good to have)
    ];

    // Process a block
    let outputs = harness.process(&mut sampler, inputs, 100);

    // Verify that outputs are processed (we don't care about audio out here, just recording)
    assert_ne!(outputs.len(), 0);

    let slots = consumer.slots();
    assert!(slots > 0, "Consumer should have data, got {slots}");

    // Read one sample to check
    let first_sample = consumer.pop();
    assert!(first_sample.is_ok(), "Should be able to pop a sample");
    let val = first_sample.unwrap();
    assert!(val != 0, "Recorded value should not be zero, got {val}");
}
