use audio_engine::{
    AudioBufferPool,
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::disk_writer::DiskWriterNode,
    status::StatusUpdate,
};
use rtrb::RingBuffer;

#[test]
fn test_disk_writer_parameters() {
    let (producer, _consumer) = RingBuffer::new(1024);
    let (bounce_producer, _bounce_consumer) = RingBuffer::new(1024);
    let mut node = DiskWriterNode::new(producer, bounce_producer);

    // Initial check
    let is_rec = node.get_parameter_impl("is_recording");
    match is_rec {
        Some(DataValue::Control(v)) => assert_eq!(v, 0.0),
        other => panic!("Expected Control(0.0), got {other:?}"),
    }

    let rec_samples = node.get_parameter_impl("recorded_samples");
    match rec_samples {
        Some(DataValue::Control(v)) => assert_eq!(v, 0.0),
        other => panic!("Expected Control(0.0), got {other:?}"),
    }

    // Setting parameters
    node.set_parameter_impl("max_samples", DataValue::Control(100.0));

    // There isn't a getter for max_samples, but we can verify recorded_samples getter works.
    let rec_samples2 = node.get_parameter_impl("recorded_samples");
    match rec_samples2 {
        Some(DataValue::Control(v)) => assert_eq!(v, 0.0),
        other => panic!("Expected Control(0.0), got {other:?}"),
    }

    // Clear max samples
    node.set_parameter_impl("max_samples", DataValue::Control(-1.0));
}

#[test]
fn test_disk_writer_process_and_stubs() {
    let (producer, _consumer) = RingBuffer::new(1024);
    let (bounce_producer, _bounce_consumer) = RingBuffer::new(1024);
    let mut node = DiskWriterNode::new(producer, bounce_producer);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);

    // Provide 2 inputs: Audio ("in"), Control ("record")
    let mut audio_buf = pool.get_audio_buffer(64, 2);
    for i in 0..64 {
        audio_buf.as_raw_mut()[i * 2] = 0.5;
        audio_buf.as_raw_mut()[i * 2 + 1] = 0.5;
    }

    let mut batch = DataBatch::new(Vec::new());
    batch.push(DataValue::Audio(audio_buf));
    batch.push(DataValue::Control(1.0)); // start recording

    let output_batch = node.process_buffer(batch, 64, &mut pool, &context);

    // Verify output
    assert_eq!(output_batch.len(), 1, "Should have 1 output (pass-through)");

    if let DataValue::Audio(out_buf) = &output_batch[0] {
        assert_eq!(out_buf.channels(), 2);
        assert_eq!(out_buf.frames(), 64);
        assert_eq!(out_buf.as_raw()[0], 0.5);
    } else {
        panic!("Expected Audio output");
    }

    // Since we provided record=1.0, is_recording should be true (1.0)
    let is_rec = node.get_parameter_impl("is_recording");
    match is_rec {
        Some(DataValue::Control(v)) => assert_eq!(v, 1.0),
        other => panic!("Expected Control(1.0), got {other:?}"),
    }

    // Test stubs
    let latency = node.latency_samples_impl();
    assert_eq!(latency, 0);

    let voices = node.active_voices_impl();
    assert_eq!(voices, 0);

    let midi_out = node.get_midi_output_impl();
    assert!(midi_out.is_none() || midi_out.unwrap().is_empty());

    let status = node.poll_status_impl();
    if let Some(StatusUpdate::DiskWriterStatus {
        bytes_written,
        is_recording,
        ..
    }) = status
    {
        assert_eq!(bytes_written, 64 * 2 * 4); // 64 frames * 2 channels * 4 bytes
        assert!(is_recording);
    } else {
        panic!("Expected DiskWriterStatus");
    }
}
