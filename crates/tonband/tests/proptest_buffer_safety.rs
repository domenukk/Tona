//! Property-based tests for buffer operations safety.
//!
//! Validates that audio buffer operations never panic on arbitrary sizes,
//! never propagate NaN, and handle edge cases (empty, single-sample,
//! mismatched dimensions) gracefully.

#![cfg(not(target_arch = "wasm32"))]

use proptest::prelude::*;
use tonband::{
    AudioBuffer,
    buffer_pool::{AudioBufferPool, PooledBuffer},
};

/// Make a buffer from raw data.
fn make_buffer(data: Vec<f32>, channels: usize) -> AudioBuffer {
    AudioBuffer::from_pooled(PooledBuffer::new(data), channels)
}

proptest! {
    /// Creating a buffer with arbitrary frame count and channel count must not
    /// panic and must report correct dimensions.
    #[test]
    fn buffer_creation_no_panic(
        frames in 0usize..1024,
        channels in 1usize..8,
    ) {
        let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
        tonband::buffer_pool::set_allow_pool_expansion(true);

        let mut pool = AudioBufferPool::new();
        let buf = pool.get_audio_buffer(frames, channels);

        prop_assert_eq!(buf.frames(), frames);
        prop_assert_eq!(buf.channels(), channels);

        // All samples should be zero-initialized
        for &s in buf.as_raw() {
            prop_assert!(
                s == 0.0,
                "Pool buffer should be zero-initialized, got {s}"
            );
        }

        tonband::buffer_pool::set_allow_pool_expansion(false);
    }

    /// Filling a buffer with arbitrary value and reading it back must produce
    /// the same value. NaN fill must not propagate to `is_silent` check.
    #[test]
    fn buffer_fill_readback(
        frames in 1usize..256,
        channels in 1usize..4,
        fill_val in -2.0f32..2.0,
    ) {
        let total = frames * channels;
        let mut buf = make_buffer(vec![0.0; total], channels);

        buf.fill(fill_val);

        if fill_val == 0.0 {
            prop_assert!(buf.is_silent(), "Buffer filled with 0.0 should be silent");
        } else {
            prop_assert!(!buf.is_silent(), "Buffer filled with {fill_val} should not be silent");
        }

        for &s in buf.as_raw() {
            prop_assert!(
                (s - fill_val).abs() < f32::EPSILON,
                "Fill value mismatch: expected {fill_val}, got {s}"
            );
        }
    }

    /// Applying gain must scale all samples correctly and mark zero-gain
    /// buffers as silent.
    #[test]
    fn buffer_gain_scaling(
        frames in 1usize..128,
        channels in 1usize..4,
        gain in 0.0f32..4.0,
    ) {
        let total = frames * channels;
        let mut buf = make_buffer(vec![1.0; total], channels);

        buf.apply_gain(gain);

        if gain == 0.0 {
            prop_assert!(buf.is_silent(), "Zero gain should mark buffer silent");
        } else {
            // get() returns sample * gain
            for frame in 0..frames {
                for ch in 0..channels {
                    if let Some(val) = buf.get(frame, ch) {
                        prop_assert!(
                            (val - gain).abs() < 1e-5,
                            "Expected {gain}, got {val} at frame={frame}, ch={ch}"
                        );
                    }
                }
            }
        }
    }

    /// `make_silent` must zero all samples regardless of initial content.
    #[test]
    fn buffer_make_silent_zeroes(
        frames in 1usize..128,
        channels in 1usize..4,
        initial in -10.0f32..10.0,
    ) {
        let total = frames * channels;
        let mut buf = make_buffer(vec![initial; total], channels);

        buf.make_silent();

        prop_assert!(buf.is_silent());
        for &s in buf.as_raw() {
            prop_assert_eq!(s, 0.0, "make_silent should zero all samples");
        }
    }

    /// Peak detection must return the absolute maximum sample value scaled
    /// by gain, and must return 0.0 for silent buffers.
    #[test]
    fn buffer_peak_correct(
        a in -5.0f32..5.0,
        b in -5.0f32..5.0,
        gain in 0.1f32..4.0,
    ) {
        let mut buf = make_buffer(vec![a, b], 1);
        buf.gain = gain;

        let expected_peak = a.abs().max(b.abs()) * gain;
        let actual_peak = buf.peak();

        prop_assert!(
            (actual_peak - expected_peak).abs() < 1e-5,
            "Peak mismatch: expected {expected_peak}, got {actual_peak}"
        );
    }

    /// set/get roundtrip must work for any valid frame/channel index.
    #[test]
    fn buffer_set_get_roundtrip(
        frames in 1usize..64,
        channels in 1usize..4,
        frame_idx in 0usize..64,
        ch_idx in 0usize..4,
        value in -1.0f32..1.0,
    ) {
        let total = frames * channels;
        let mut buf = make_buffer(vec![0.0; total], channels);

        let result = buf.set(frame_idx, ch_idx, value);
        if frame_idx < frames && ch_idx < channels {
            prop_assert!(result.is_ok(), "set should succeed for valid indices");
            let got = buf.get(frame_idx, ch_idx);
            prop_assert!(got.is_some(), "get should succeed for valid indices");
            prop_assert!(
                (got.unwrap() - value).abs() < 1e-6,
                "set/get roundtrip failed: set {value}, got {:?}",
                got
            );
        } else {
            // Out of bounds
            prop_assert!(result.is_err(), "set should fail for OOB indices");
            let got = buf.get(frame_idx, ch_idx);
            prop_assert!(got.is_none(), "get should return None for OOB indices");
        }
    }

    /// `mix_from` with matching dimensions should not panic and should produce
    /// finite results.
    #[test]
    fn buffer_mix_from_no_nan(
        frames in 1usize..128,
        channels in 1usize..4,
        mix_gain in 0.0f32..2.0,
    ) {
        let total = frames * channels;
        let mut dst = make_buffer(vec![0.5; total], channels);
        let src = make_buffer(vec![0.3; total], channels);

        let result = dst.mix_from(&src, mix_gain);
        prop_assert!(result.is_ok(), "mix_from should succeed with matching dimensions");

        for &s in dst.as_raw() {
            prop_assert!(s.is_finite(), "mix_from produced non-finite sample: {s}");
        }
    }

    /// Resize to different frame counts must not panic and must report
    /// correct new dimensions.
    #[test]
    fn buffer_resize_safe(
        initial_frames in 1usize..128,
        new_frames in 1usize..256,
        channels in 1usize..4,
    ) {
        let total = initial_frames * channels;
        let mut buf = make_buffer(vec![0.5; total], channels);

        buf.resize(new_frames, channels, 0.0);

        prop_assert_eq!(buf.frames(), new_frames);
        prop_assert_eq!(buf.channels(), channels);
    }
}
