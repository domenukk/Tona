use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, node::GraphNode},
    modules::live_looper::LiveLooperNode,
};

const SAMPLE_RATE: f32 = 44_100.0;
const CHANNELS: usize = 2;
const BUDGET_MICROS: u64 = 0;
const BUFFER_SIZE: usize = 512;

#[test]
fn test_live_looper_state_machine() {
    let mut looper = LiveLooperNode::default();

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, CHANNELS, BUDGET_MICROS);

    // Initial state should be Stopped
    assert!(!looper.is_recording);
    assert!(!looper.is_playing);

    // Simulate pressing the Record button
    looper.record = 1.0;

    let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf = pool.get_audio_buffer(BUFFER_SIZE, CHANNELS);
    in_buf.as_raw_mut()[0] = 0.5; // Some signal
    batch.set(0, DataValue::Audio(in_buf), &mut pool);

    let out_batch = looper.process_buffer(batch, BUFFER_SIZE, &mut pool, &ctx);
    out_batch.get(0).unwrap().as_audio().unwrap();

    // After processing a block with record=1.0, it should be Recording
    assert!(looper.is_recording);
    assert!(!looper.is_playing);

    // Simulate stopping recording and going to Play
    looper.record = 0.0;
    looper.play = 1.0;

    let mut batch2 = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf2 = pool.get_audio_buffer(BUFFER_SIZE, CHANNELS);
    in_buf2.as_raw_mut()[0] = 0.0; // Silence input
    batch2.set(0, DataValue::Audio(in_buf2), &mut pool);

    let out_batch2 = looper.process_buffer(batch2, BUFFER_SIZE, &mut pool, &ctx);
    out_batch2.get(0).unwrap().as_audio().unwrap();

    // It should output what was recorded
    assert!(!looper.is_recording);
    assert!(looper.is_playing);
}

#[test]
fn test_live_looper_overdub() {
    let mut looper = LiveLooperNode::default();

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, CHANNELS, BUDGET_MICROS);

    // Simulate pressing the Record button
    looper.record = 1.0;

    let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf = pool.get_audio_buffer(BUFFER_SIZE, CHANNELS);
    in_buf.as_raw_mut()[0] = 0.5; // Some signal
    batch.set(0, DataValue::Audio(in_buf), &mut pool);

    let out_batch = looper.process_buffer(batch, BUFFER_SIZE, &mut pool, &ctx);
    out_batch.get(0).unwrap().as_audio().unwrap();

    assert!(looper.is_recording);

    // Stop recording to set loop length
    looper.record = 0.0;

    let mut batch2 = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf2 = pool.get_audio_buffer(BUFFER_SIZE, CHANNELS);
    in_buf2.as_raw_mut()[0] = 0.25;
    batch2.set(0, DataValue::Audio(in_buf2), &mut pool);

    let out_batch2 = looper.process_buffer(batch2, BUFFER_SIZE, &mut pool, &ctx);
    out_batch2.get(0).unwrap().as_audio().unwrap();

    // Overdub mode
    looper.overdub = 1.0;
    looper.record = 1.0;

    let mut batch3 = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in_buf3 = pool.get_audio_buffer(BUFFER_SIZE, CHANNELS);
    in_buf3.as_raw_mut()[0] = 0.25; // Overdub signal
    batch3.set(0, DataValue::Audio(in_buf3), &mut pool);

    let out_batch3 = looper.process_buffer(batch3, BUFFER_SIZE, &mut pool, &ctx);
    out_batch3.get(0).unwrap().as_audio().unwrap();

    assert!(looper.is_recording);
    assert!(looper.is_playing); // It is playing back the loop while recording
}
