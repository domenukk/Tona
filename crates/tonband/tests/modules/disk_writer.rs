use tonband::{
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::disk_writer::DiskWriterNode,
};

/// Integration test for `DiskWriterNode` pass-through and record toggle.
/// These complement the unit tests already in `disk_writer.rs`.
#[test]
fn test_disk_writer_passthrough() {
    let (producer, _consumer) = rtrb::RingBuffer::new(4096);
    let (bounce_p, _bounce_c) = rtrb::RingBuffer::new(4096);
    let mut node = DiskWriterNode::new(producer, bounce_p);

    let mut pool = tonband::buffer_pool::AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let mut batch = DataBatch::new(Vec::default());
    let mut audio_buf = pool.get_audio_buffer(128, 2);
    for i in 0..128 {
        audio_buf.as_raw_mut()[i * 2] = (i as f32 * 0.1).sin();
        audio_buf.as_raw_mut()[i * 2 + 1] = (i as f32 * 0.1).cos();
    }
    batch.push(DataValue::Audio(audio_buf));
    batch.push(DataValue::Control(0.0)); // Not recording

    let out = node.process_buffer(batch, 128, &mut pool, &context);
    assert_eq!(out.len(), 1);

    if let DataValue::Audio(buf) = out.get(0).unwrap() {
        // Verify pass-through integrity
        for i in 0..128 {
            let expected_l = (i as f32 * 0.1).sin();
            let expected_r = (i as f32 * 0.1).cos();
            let actual_l = buf.as_raw()[i * 2];
            let actual_r = buf.as_raw()[i * 2 + 1];
            assert!(
                (actual_l - expected_l).abs() < 1e-5,
                "Pass-through L mismatch at frame {i}: expected {expected_l}, got {actual_l}"
            );
            assert!(
                (actual_r - expected_r).abs() < 1e-5,
                "Pass-through R mismatch at frame {i}: expected {expected_r}, got {actual_r}"
            );
        }
    } else {
        panic!("Expected Audio output");
    }
}

/// Toggle recording on, verify data is written, toggle off, verify no more writes.
#[test]
fn test_disk_writer_record_toggle() {
    let (producer, mut consumer) = rtrb::RingBuffer::new(8192);
    let (bounce_p, _bounce_c) = rtrb::RingBuffer::new(4096);
    let mut node = DiskWriterNode::new(producer, bounce_p);

    let mut pool = tonband::buffer_pool::AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    // Process with recording ON
    let mut batch = DataBatch::new(Vec::default());
    let mut audio_buf = pool.get_audio_buffer(64, 2);
    audio_buf.as_raw_mut().fill(0.42);
    batch.push(DataValue::Audio(audio_buf));
    batch.push(DataValue::Control(1.0)); // Recording

    node.process_buffer(batch, 64, &mut pool, &context);
    let recorded = consumer.slots();
    assert_eq!(
        recorded,
        64 * 2,
        "Should have recorded 128 samples (64 frames * 2 channels), got {recorded}"
    );

    // Process with recording OFF
    let mut batch2 = DataBatch::new(Vec::default());
    let mut audio_buf2 = pool.get_audio_buffer(64, 2);
    audio_buf2.as_raw_mut().fill(0.0);
    batch2.push(DataValue::Audio(audio_buf2));
    batch2.push(DataValue::Control(0.0)); // Not recording

    // Drain the consumer first
    while consumer.pop().is_ok() {}

    node.process_buffer(batch2, 64, &mut pool, &context);
    let recorded_after_off = consumer.slots();
    assert_eq!(
        recorded_after_off, 0,
        "Should not record when gate is off, got {recorded_after_off}"
    );
}

/// Verify `max_samples` auto-stop.
#[test]
fn test_disk_writer_max_samples() {
    let (producer, mut consumer) = rtrb::RingBuffer::new(8192);
    let (bounce_p, _bounce_c) = rtrb::RingBuffer::new(4096);
    let mut node = DiskWriterNode::new(producer, bounce_p);

    node.max_samples = Some(128);

    let mut pool = tonband::buffer_pool::AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    // First block: 64 frames * 2ch = 128 samples -> should record
    let mut batch1 = DataBatch::new(Vec::default());
    let mut audio_buf1 = pool.get_audio_buffer(64, 2);
    audio_buf1.as_raw_mut().fill(0.5);
    batch1.push(DataValue::Audio(audio_buf1));
    batch1.push(DataValue::Control(1.0));
    node.process_buffer(batch1, 64, &mut pool, &context);

    let first_batch = consumer.slots();
    assert_eq!(first_batch, 128, "First batch should record 128 samples");

    // Second block: should auto-stop because max_samples reached
    while consumer.pop().is_ok() {}

    let mut batch2 = DataBatch::new(Vec::default());
    let mut audio_buf2 = pool.get_audio_buffer(64, 2);
    audio_buf2.as_raw_mut().fill(0.5);
    batch2.push(DataValue::Audio(audio_buf2));
    batch2.push(DataValue::Control(1.0));
    node.process_buffer(batch2, 64, &mut pool, &context);

    let second_batch = consumer.slots();
    assert_eq!(
        second_batch, 0,
        "Should auto-stop recording after max_samples, got {second_batch}"
    );
}

/// Verify rotation signal injection.
#[test]
fn test_disk_writer_rotation_signal() {
    let (producer, mut consumer) = rtrb::RingBuffer::new(8192);
    let (bounce_p, _bounce_c) = rtrb::RingBuffer::new(4096);
    let mut node = DiskWriterNode::new(producer, bounce_p);

    let mut pool = tonband::buffer_pool::AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    // Start recording
    let mut batch = DataBatch::new(Vec::default());
    let mut audio_buf = pool.get_audio_buffer(64, 2);
    audio_buf.as_raw_mut().fill(0.5);
    batch.push(DataValue::Audio(audio_buf));
    batch.push(DataValue::Control(1.0)); // Recording

    node.process_buffer(batch, 64, &mut pool, &context);

    // Drain consumer
    while consumer.pop().is_ok() {}

    // Signal rotation
    node.handle_message(tonband::graph::GraphMessage::DiskWriterRotateFile);

    // Process another block
    let mut batch2 = DataBatch::new(Vec::default());
    let mut audio_buf2 = pool.get_audio_buffer(64, 2);
    audio_buf2.as_raw_mut().fill(0.5);
    batch2.push(DataValue::Audio(audio_buf2));
    batch2.push(DataValue::Control(1.0)); // Still recording

    node.process_buffer(batch2, 64, &mut pool, &context);

    // Check if NaN was injected
    let mut nan_count = 0;
    while let Ok(val) = consumer.pop() {
        if val.is_nan() {
            nan_count += 1;
        }
    }
    assert_eq!(
        nan_count, 2,
        "Should find exactly 2 NaN samples (1 frame for stereo)"
    );
}
