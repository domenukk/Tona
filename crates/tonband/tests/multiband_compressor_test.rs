use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, node::GraphNode},
    modules::multiband_compressor::MultibandCompressorNode,
};

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const CHANNELS_MONO: usize = 1;
const BLOCK_FRAMES: usize = 512;
const IMPULSE_BLOCKS: usize = 2;
const SETTLE_BLOCKS: usize = 5;
const COMBINED_PORT: usize = 0;
const LOW_PORT: usize = 1;
const MID_PORT: usize = 2;
const HIGH_PORT: usize = 3;
const RECONSTRUCTION_TOLERANCE: f32 = 1e-4;
const GAIN_REDUCTION_TOLERANCE: f32 = 0.05;

#[test]
fn test_multiband_phase_coherence() {
    let mut mbc = MultibandCompressorNode::default();
    mbc.l_thresh = 0.0;
    mbc.m_thresh = 0.0;
    mbc.h_thresh = 0.0;
    mbc.l_ratio = 1.0;
    mbc.m_ratio = 1.0;
    mbc.h_ratio = 1.0;
    mbc.activate(f64::from(SAMPLE_RATE_HZ), BLOCK_FRAMES);

    let delay_samples = mbc.latency_samples() as usize;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_HZ, CHANNELS_MONO, 0);

    let total_frames = BLOCK_FRAMES * IMPULSE_BLOCKS;
    let mut summed = Vec::with_capacity(total_frames);

    for block_idx in 0..IMPULSE_BLOCKS {
        let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, CHANNELS_MONO);
        if block_idx == 0 {
            in_buf.as_raw_mut()[0] = 1.0;
        }
        batch.set(0, DataValue::Audio(in_buf), &mut pool);

        let out_batch = mbc.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        let low = out_batch.get(LOW_PORT).unwrap().as_audio().unwrap();
        let mid = out_batch.get(MID_PORT).unwrap().as_audio().unwrap();
        let high = out_batch.get(HIGH_PORT).unwrap().as_audio().unwrap();
        for i in 0..BLOCK_FRAMES {
            summed.push(low.as_raw()[i] + mid.as_raw()[i] + high.as_raw()[i]);
        }
        out_batch.return_to_pool(&mut pool);
    }

    let mut reconstructed_impulse = 0.0_f32;
    for (i, &sum) in summed.iter().enumerate() {
        if i == delay_samples {
            reconstructed_impulse = sum;
        } else {
            assert!(
                sum.abs() < RECONSTRUCTION_TOLERANCE,
                "FIR crossover failed perfect reconstruction at sample {i}, sum = {sum}"
            );
        }
    }

    assert!(
        (reconstructed_impulse - 1.0).abs() < RECONSTRUCTION_TOLERANCE,
        "Reconstructed impulse amplitude incorrect: {reconstructed_impulse}"
    );
}

#[test]
fn test_multiband_gain_reduction() {
    let mut mbc = MultibandCompressorNode::default();
    mbc.l_thresh = -20.0;
    mbc.l_ratio = 10.0;
    mbc.l_attack = 1.0;
    mbc.l_release = 10.0;
    mbc.m_thresh = 0.0;
    mbc.h_thresh = 0.0;
    mbc.m_ratio = 1.0;
    mbc.h_ratio = 1.0;
    mbc.activate(f64::from(SAMPLE_RATE_HZ), BLOCK_FRAMES);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_HZ, CHANNELS_MONO, 0);

    let mut final_low = 1.0_f32;
    for _ in 0..SETTLE_BLOCKS {
        let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, CHANNELS_MONO);
        in_buf.as_raw_mut().fill(1.0);
        batch.set(0, DataValue::Audio(in_buf), &mut pool);

        let out_batch = mbc.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        let combined = out_batch.get(COMBINED_PORT).unwrap().as_audio().unwrap();
        final_low = combined.as_raw()[BLOCK_FRAMES - 1];
        out_batch.return_to_pool(&mut pool);
    }

    let expected_linear = tonband::fast_math::db_to_linear(-18.0);
    assert!(
        final_low.abs() < expected_linear + GAIN_REDUCTION_TOLERANCE,
        "Gain reduction incorrect. Expected ~{expected_linear}, got {final_low}"
    );
}
