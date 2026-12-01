#[cfg(feature = "f64_mixing")]
mod f64_mix_precision_test {
    use tonband::buffer_pool::AudioBufferPool;

    #[test]
    fn test_f64_mix_precision() {
        let mut pool = AudioBufferPool::new();
        let frames = 64;
        let channels = 2;

        let mut sum_f32 = pool.get_audio_buffer(frames, channels);
        let mut sum_f64 = pool.get_audio_buffer(frames, channels);

        sum_f32.fill(0.0);
        sum_f64.fill(0.0);

        // Create a very small signal
        let mut small_signal = pool.get_audio_buffer(frames, channels);
        small_signal.fill(1e-5); // Use a value that shows error faster

        // Mix 10,000 times
        for _ in 0..10000 {
            sum_f32.mix_from(&small_signal, 1.0).unwrap();
            sum_f64.mix_from_f64(&small_signal, 1.0).unwrap();
        }

        let raw_f32 = sum_f32.as_raw();
        let raw_f64 = sum_f64.as_raw();

        // The expected value is 1e-5 * 10_000 = 0.1
        let expected = 0.1f32;

        let diff_f32 = (raw_f32[0] - expected).abs();
        let diff_f64 = (raw_f64[0] - expected).abs();

        println!("f32 sum: {}, diff: {}", raw_f32[0], diff_f32);
        println!("f64 sum: {}, diff: {}", raw_f64[0], diff_f64);

        assert!(
            diff_f64 <= diff_f32,
            "f64 mixing should be more precise or equal to f32"
        );

        pool.return_audio_buffer(sum_f32);
        pool.return_audio_buffer(sum_f64);
        pool.return_audio_buffer(small_signal);
    }
}
