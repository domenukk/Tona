#![cfg(test)]

use alloc::{vec, vec::Vec};

use super::*;
use crate::buffer_pool::{AudioBufferPool, PooledBuffer};

const TEST_FRAMES: usize = 64;
const TEST_CHANNELS_MONO: usize = 1;
const TEST_CHANNELS_STEREO: usize = 2;

fn make_buffer(data: Vec<f32>, channels: usize) -> AudioBuffer {
    AudioBuffer::from_pooled(PooledBuffer::new(data), channels)
}

// --- AudioBuffer creation ---

#[test]
fn test_empty_buffer_properties() {
    let buf = AudioBuffer::empty();
    assert_eq!(buf.frames(), 0);
    assert_eq!(buf.channels(), 0);
    assert!(buf.is_silent());
    assert_eq!(buf.peak(), 0.0);
}

#[test]
fn test_from_pooled_non_empty() {
    let data = vec![0.0f32; TEST_FRAMES * TEST_CHANNELS_STEREO];
    let buf = make_buffer(data, TEST_CHANNELS_STEREO);
    assert_eq!(buf.frames(), TEST_FRAMES);
    assert_eq!(buf.channels(), TEST_CHANNELS_STEREO);
}

#[test]
fn test_from_pooled_empty_is_silent() {
    let buf = make_buffer(Vec::new(), TEST_CHANNELS_MONO);
    assert!(buf.is_silent());
    assert_eq!(buf.frames(), 0);
}

#[test]
fn test_wrap_valid() {
    let data = vec![1.0f32; 128];
    let Ok(buf) = AudioBuffer::wrap(PooledBuffer::new(data), 2) else {
        panic!("valid stereo wrap must succeed");
    };
    assert_eq!(buf.frames(), 64);
    assert_eq!(buf.channels(), 2);
}

#[test]
fn test_wrap_zero_channels_empty_buffer() {
    let data = Vec::<f32>::new();
    let Ok(buf) = AudioBuffer::wrap(PooledBuffer::new(data), 0) else {
        panic!("empty zero-channel wrap must succeed");
    };
    assert!(buf.is_silent());
}

#[test]
fn test_wrap_zero_channels_non_empty_is_error() {
    let data = vec![1.0f32; 10];
    let buf = AudioBuffer::wrap(PooledBuffer::new(data), 0);
    assert!(buf.is_err());
}

#[test]
fn test_wrap_mismatched_size_is_error() {
    let data = vec![1.0f32; 10]; // 10 is not divisible by 3
    let buf = AudioBuffer::wrap(PooledBuffer::new(data), 3);
    assert!(buf.is_err());
}

// --- Frames / Channels ---

#[test]
fn test_frames_with_zero_channels_returns_zero() {
    let mut buf = AudioBuffer::empty();
    buf.channels = 0;
    assert_eq!(buf.frames(), 0);
}

#[test]
fn test_simd_items_needed_rounds_up() {
    assert_eq!(AudioBuffer::simd_items_needed(1), 8);
    assert_eq!(AudioBuffer::simd_items_needed(8), 8);
    assert_eq!(AudioBuffer::simd_items_needed(9), 16);
    assert_eq!(AudioBuffer::simd_items_needed(15), 16);
    assert_eq!(AudioBuffer::simd_items_needed(16), 16);
    assert_eq!(AudioBuffer::simd_items_needed(0), 0);
}

// --- Set / Get ---

#[test]
fn test_set_and_get_sample() {
    let data = vec![0.0f32; 4]; // 2 frames, 2 channels
    let mut buf = make_buffer(data, TEST_CHANNELS_STEREO);

    assert!(buf.set(0, 0, 0.5).is_ok());
    assert!(buf.set(0, 1, -0.5).is_ok());
    assert!(buf.set(1, 0, 1.0).is_ok());
    assert!(buf.set(1, 1, -1.0).is_ok());

    assert_eq!(buf.get(0, 0), Some(0.5));
    assert_eq!(buf.get(0, 1), Some(-0.5));
    assert_eq!(buf.get(1, 0), Some(1.0));
    assert_eq!(buf.get(1, 1), Some(-1.0));
}

#[test]
fn test_get_out_of_bounds_channel() {
    let buf = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO);
    assert_eq!(buf.get(0, 2), None);
}

#[test]
fn test_set_out_of_bounds_channel_returns_error() {
    let mut buf = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO);
    assert!(buf.set(0, 2, 1.0).is_err());
}

#[test]
fn test_set_out_of_bounds_frame_returns_error() {
    let mut buf = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO);
    assert!(buf.set(10, 0, 1.0).is_err());
}

#[test]
fn test_set_nonzero_marks_not_silent() {
    let mut buf = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO);
    buf.silent = true;
    assert!(buf.set(0, 0, 0.5).is_ok());
    assert!(!buf.is_silent());
}

// --- Gain ---

#[test]
fn test_apply_gain_scales_get() {
    let data = vec![1.0f32; 4]; // 2 frames, 2 channels, all 1.0
    let mut buf = make_buffer(data, TEST_CHANNELS_STEREO);

    buf.apply_gain(0.5);
    // get() returns value * gain
    assert_eq!(buf.get(0, 0), Some(0.5));
}

#[test]
fn test_apply_gain_zero_makes_silent() {
    let data = vec![1.0f32; 4];
    let mut buf = make_buffer(data, TEST_CHANNELS_STEREO);

    buf.apply_gain(0.0);
    assert!(buf.is_silent());
}

#[test]
fn test_apply_gain_on_silent_buffer_is_noop() {
    let data = vec![0.0f32; 4];
    let mut buf = make_buffer(data, TEST_CHANNELS_STEREO);
    buf.silent = true;
    let original_gain = buf.gain;

    buf.apply_gain(2.0);
    // Gain should not change because buffer was silent
    assert_eq!(buf.gain, original_gain);
}

#[test]
fn test_bake_gain_applies_to_raw_samples() {
    let data = vec![1.0f32; 4];
    let mut buf = make_buffer(data, TEST_CHANNELS_STEREO);
    buf.gain = 0.5;

    buf.bake_gain();
    assert_eq!(buf.gain, 1.0);
    // Raw samples should now be 0.5
    for &s in buf.as_raw() {
        assert!((s - 0.5).abs() < f32::EPSILON);
    }
}

#[test]
fn test_bake_gain_on_silent_resets_to_one() {
    let mut buf = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO);
    buf.silent = true;
    buf.gain = 0.5;

    buf.bake_gain();
    assert_eq!(buf.gain, 1.0);
}

#[test]
fn test_bake_gain_at_unity_is_noop() {
    let data = vec![1.0f32; 4];
    let mut buf = make_buffer(data, TEST_CHANNELS_STEREO);
    buf.gain = 1.0;

    buf.bake_gain();
    for &s in buf.as_raw() {
        assert!((s - 1.0).abs() < f32::EPSILON);
    }
}

// --- Fill / Silence ---

#[test]
fn test_fill_nonzero_marks_not_silent() {
    let mut buf = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO);
    buf.fill(1.0);
    assert!(!buf.is_silent());
    for &s in buf.as_raw() {
        assert_eq!(s, 1.0);
    }
}

#[test]
fn test_fill_zero_marks_silent() {
    let mut buf = make_buffer(vec![1.0; 4], TEST_CHANNELS_STEREO);
    buf.fill(0.0);
    assert!(buf.is_silent());
}

#[test]
fn test_make_silent_zeroes_buffer() {
    let mut buf = make_buffer(vec![1.0; 4], TEST_CHANNELS_STEREO);
    buf.make_silent();
    assert!(buf.is_silent());
    for &s in buf.as_raw() {
        assert_eq!(s, 0.0);
    }
}

// --- Resize ---

#[test]
fn test_resize_same_channels() {
    let mut buf = make_buffer(vec![1.0; 4], TEST_CHANNELS_STEREO);
    buf.resize(8, TEST_CHANNELS_STEREO, 0.0);
    assert_eq!(buf.frames(), 8);
    assert_eq!(buf.channels(), TEST_CHANNELS_STEREO);
}

#[test]
fn test_resize_mono_to_stereo_duplicates_samples() {
    let mut buf = make_buffer(vec![0.5, 1.0], TEST_CHANNELS_MONO); // 2 frames mono
    buf.resize(2, TEST_CHANNELS_STEREO, 0.0);
    assert_eq!(buf.frames(), 2);
    assert_eq!(buf.channels(), TEST_CHANNELS_STEREO);
    // Mono samples should be duplicated to both channels
    let raw = buf.as_raw();
    assert!((raw[0] - 0.5).abs() < f32::EPSILON); // frame 0, ch 0
    assert!((raw[1] - 0.5).abs() < f32::EPSILON); // frame 0, ch 1
    assert!((raw[2] - 1.0).abs() < f32::EPSILON); // frame 1, ch 0
    assert!((raw[3] - 1.0).abs() < f32::EPSILON); // frame 1, ch 1
}

#[test]
fn test_resize_stereo_to_mono_averages() {
    let mut buf = make_buffer(vec![0.4, 0.6, 1.0, 0.0], TEST_CHANNELS_STEREO); // 2 frames
    buf.resize(2, TEST_CHANNELS_MONO, 0.0);
    assert_eq!(buf.frames(), 2);
    assert_eq!(buf.channels(), TEST_CHANNELS_MONO);
    let raw = buf.as_raw();
    assert!((raw[0] - 0.5).abs() < f32::EPSILON); // (0.4 + 0.6) / 2
    assert!((raw[1] - 0.5).abs() < f32::EPSILON); // (1.0 + 0.0) / 2
}

#[test]
fn test_ensure_size_resizes_when_needed() {
    let mut buf = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO); // 2 frames stereo
    buf.ensure_size(8, TEST_CHANNELS_STEREO);
    assert_eq!(buf.frames(), 8);
}

#[test]
fn test_ensure_size_noop_when_correct() {
    let mut buf = make_buffer(vec![1.0; 8], TEST_CHANNELS_STEREO); // 4 frames stereo
    buf.ensure_size(4, TEST_CHANNELS_STEREO);
    // Should not change anything
    assert_eq!(buf.frames(), 4);
}

// --- Pan ---

#[test]
fn test_set_pan_clamps() {
    let mut buf = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO);
    buf.set_pan(2.0);
    assert_eq!(buf.pan, 1.0);
    buf.set_pan(-2.0);
    assert_eq!(buf.pan, -1.0);
    buf.set_pan(0.5);
    assert!((buf.pan - 0.5).abs() < f32::EPSILON);
}

// --- Peak ---

#[test]
fn test_peak_of_silent_buffer_is_zero() {
    let mut buf = make_buffer(vec![0.5; 4], TEST_CHANNELS_STEREO);
    buf.silent = true;
    assert_eq!(buf.peak(), 0.0);
}

#[test]
fn test_peak_finds_max_absolute_value() {
    let buf = make_buffer(vec![0.1, -0.8, 0.3, 0.5], TEST_CHANNELS_STEREO);
    assert!((buf.peak() - 0.8).abs() < f32::EPSILON);
}

#[test]
fn test_peak_respects_gain() {
    let mut buf = make_buffer(vec![0.5; 4], TEST_CHANNELS_STEREO);
    buf.gain = 2.0;
    assert!((buf.peak() - 1.0).abs() < f32::EPSILON);
}

#[test]
fn test_true_peak_of_silent_buffer_is_zero() {
    let mut buf = make_buffer(vec![0.5; 4], TEST_CHANNELS_STEREO);
    buf.silent = true;
    assert_eq!(buf.true_peak(), 0.0);
}

#[test]
fn test_true_peak_zero_channels_is_zero() {
    let buf = AudioBuffer::empty();
    assert_eq!(buf.true_peak(), 0.0);
}

// --- mix_from ---

#[test]
fn test_mix_from_silent_source_is_noop() {
    let mut dst = make_buffer(vec![1.0; 4], TEST_CHANNELS_STEREO);
    let mut src = make_buffer(vec![0.5; 4], TEST_CHANNELS_STEREO);
    src.silent = true;

    assert!(dst.mix_from(&src, 1.0).is_ok());
    // dst should be unchanged
    for &s in dst.as_raw() {
        assert!((s - 1.0).abs() < f32::EPSILON);
    }
}

#[test]
fn test_mix_from_adds_source_with_gain() {
    let mut dst = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO);
    let src = make_buffer(vec![0.5; 4], TEST_CHANNELS_STEREO);

    assert!(dst.mix_from(&src, 2.0).is_ok());
    for &s in dst.as_raw() {
        assert!((s - 1.0).abs() < f32::EPSILON);
    }
}

#[test]
fn test_mix_from_dimension_mismatch_is_error() {
    let mut dst = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO); // 2 frames
    let src = make_buffer(vec![0.5; 8], TEST_CHANNELS_STEREO); // 4 frames

    assert!(dst.mix_from(&src, 1.0).is_err());
}

#[test]
fn test_mix_from_mono_to_stereo() {
    let mut dst = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO); // 2 frames stereo
    let src = make_buffer(vec![1.0; 2], TEST_CHANNELS_MONO); // 2 frames mono

    assert!(dst.mix_from(&src, 1.0).is_ok());
    // All output should be non-zero (mono spread to both channels via pan)
    let raw = dst.as_raw();
    for &s in raw {
        assert!(s.abs() > 0.0);
    }
}

// --- Frames iterator ---

#[test]
fn test_frames_iter_produces_correct_chunks() {
    let buf = make_buffer(vec![1.0, 2.0, 3.0, 4.0], TEST_CHANNELS_STEREO);
    let frames: Vec<&[f32]> = buf.frames_iter().collect();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0], &[1.0, 2.0]);
    assert_eq!(frames[1], &[3.0, 4.0]);
}

#[test]
fn test_frames_iter_mut() {
    let mut buf = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO);
    for frame in buf.frames_iter_mut() {
        frame[0] = 1.0;
        frame[1] = -1.0;
    }
    let raw = buf.as_raw();
    assert_eq!(raw[0], 1.0);
    assert_eq!(raw[1], -1.0);
}

// --- Planar ---

#[test]
fn test_to_planar_stereo() {
    let mut buf = make_buffer(vec![1.0, 2.0, 3.0, 4.0], TEST_CHANNELS_STEREO);
    buf.gain = 1.0;
    let planar = buf.to_planar();
    assert_eq!(planar.len(), 2);
    assert_eq!(planar[0], vec![1.0, 3.0]); // left channel
    assert_eq!(planar[1], vec![2.0, 4.0]); // right channel
}

// --- is_shared ---

#[test]
fn test_is_shared_always_false() {
    let buf = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO);
    assert!(!buf.is_shared());
}

// --- AudioBufferExt ---

#[test]
fn test_unwrap_or_zeroed_with_none_creates_zeroed_buffer() {
    let mut pool = AudioBufferPool::new();
    let opt: Option<AudioBuffer> = None;
    let buf = opt.unwrap_or_zeroed(TEST_FRAMES, TEST_CHANNELS_STEREO, &mut pool);
    assert_eq!(buf.frames(), TEST_FRAMES);
    assert_eq!(buf.channels(), TEST_CHANNELS_STEREO);
}

#[test]
fn test_unwrap_or_zeroed_with_some_ensures_size() {
    let mut pool = AudioBufferPool::new();
    let small_buf = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO); // 2 frames
    let opt = Some(small_buf);
    let buf = opt.unwrap_or_zeroed(TEST_FRAMES, TEST_CHANNELS_STEREO, &mut pool);
    assert_eq!(buf.frames(), TEST_FRAMES);
}

// --- AutomationBuffer ---

#[test]
fn test_automation_buffer_basic_operations() {
    let data = vec![0.5f32; 16];
    let auto_buf = AutomationBuffer::new(PooledBuffer::new(data));
    assert_eq!(auto_buf.as_raw().len(), 16);
    assert_eq!(auto_buf.as_audio_buffer().frames(), 16);
}

#[test]
fn test_automation_buffer_recycle() {
    let mut pool = AudioBufferPool::new();
    let data = vec![0.0f32; 16];
    let auto_buf = AutomationBuffer::new(PooledBuffer::new(data));
    auto_buf.recycle(&mut pool); // Should not panic
}

// --- mix_from_envelope ---

#[test]
fn test_mix_from_envelope_with_empty_envelope_is_noop() {
    let mut dst = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO);
    let src = make_buffer(vec![1.0; 4], TEST_CHANNELS_STEREO);

    // Empty envelope => Ok, no mix
    assert!(dst.mix_from_envelope(&src, 1.0, &[]).is_ok());
    for &s in dst.as_raw() {
        assert_eq!(s, 0.0);
    }
}

#[test]
fn test_mix_from_envelope_applies_per_frame_gain() {
    let mut dst = make_buffer(vec![0.0; 4], TEST_CHANNELS_STEREO); // 2 frames
    let src = make_buffer(vec![1.0; 4], TEST_CHANNELS_STEREO);
    let envelope = [0.5, 1.0]; // frame 0 at 0.5, frame 1 at 1.0

    assert!(dst.mix_from_envelope(&src, 1.0, &envelope).is_ok());
    let raw = dst.as_raw();
    assert!((raw[0] - 0.5).abs() < f32::EPSILON); // frame 0, ch 0
    assert!((raw[1] - 0.5).abs() < f32::EPSILON); // frame 0, ch 1
    assert!((raw[2] - 1.0).abs() < f32::EPSILON); // frame 1, ch 0
    assert!((raw[3] - 1.0).abs() < f32::EPSILON); // frame 1, ch 1
}
