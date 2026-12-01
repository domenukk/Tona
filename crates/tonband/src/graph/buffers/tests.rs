use alloc::{vec, vec::Vec};

use super::*;
use crate::buffer_pool::{AudioBufferPool, PooledBuffer};

fn make_buffer(data: Vec<f32>, channels: usize) -> AudioBuffer {
    AudioBuffer::from_pooled(PooledBuffer::new(data), channels)
}

// ── AudioBuffer construction ──

#[test]
fn test_empty_buffer() {
    let buf = AudioBuffer::empty();
    assert_eq!(buf.channels(), 0);
    assert_eq!(buf.frames(), 0);
    assert!(buf.is_silent());
    assert_eq!(buf.gain, 1.0);
    assert_eq!(buf.pan, 0.0);
}

#[test]
fn test_from_pooled_nonsilent() {
    let buf = make_buffer(vec![1.0, 2.0, 3.0, 4.0], 2);
    assert_eq!(buf.frames(), 2);
    assert_eq!(buf.channels(), 2);
    assert!(!buf.is_silent());
}

#[test]
fn test_from_pooled_empty_is_silent() {
    let buf = make_buffer(vec![], 2);
    assert_eq!(buf.frames(), 0);
    assert!(buf.is_silent());
}

// ── AudioBuffer::wrap ──

#[test]
fn test_wrap_valid() {
    let pb = PooledBuffer::new(vec![0.0; 8]);
    let buf = AudioBuffer::wrap(pb, 2).expect("should succeed");
    assert_eq!(buf.frames(), 4);
    assert_eq!(buf.channels(), 2);
}

#[test]
fn test_wrap_zero_channels_empty_buffer() {
    let pb = PooledBuffer::new(vec![]);
    let buf = AudioBuffer::wrap(pb, 0).expect("should succeed for empty + 0 channels");
    assert_eq!(buf.channels(), 0);
    assert!(buf.is_silent());
}

#[test]
fn test_wrap_zero_channels_nonempty_buffer_is_err() {
    let pb = PooledBuffer::new(vec![1.0]);
    let result = AudioBuffer::wrap(pb, 0);
    assert!(result.is_err());
}

#[test]
fn test_wrap_size_mismatch_is_err() {
    let pb = PooledBuffer::new(vec![0.0; 5]);
    let result = AudioBuffer::wrap(pb, 2);
    assert!(result.is_err());
}

// ── get / set ──

#[test]
fn test_get_returns_gain_scaled_value() {
    let mut buf = make_buffer(vec![2.0, 4.0], 1);
    buf.gain = 0.5;
    assert_eq!(buf.get(0, 0), Some(1.0));
    assert_eq!(buf.get(1, 0), Some(2.0));
}

#[test]
fn test_get_out_of_bounds() {
    let buf = make_buffer(vec![1.0, 2.0], 1);
    assert_eq!(buf.get(0, 1), None); // channel OOB
    assert_eq!(buf.get(5, 0), None); // frame OOB
}

#[test]
fn test_set_valid() {
    let mut buf = make_buffer(vec![0.0, 0.0, 0.0, 0.0], 2);
    assert!(buf.set(1, 0, 3.0).is_ok());
    assert_eq!(buf.as_raw()[2], 3.0);
    assert!(!buf.is_silent()); // set non-zero clears silent
}

#[test]
fn test_set_channel_out_of_bounds() {
    let mut buf = make_buffer(vec![0.0; 4], 2);
    assert!(buf.set(0, 2, 1.0).is_err());
}

#[test]
fn test_set_frame_out_of_bounds() {
    let mut buf = make_buffer(vec![0.0; 4], 2);
    assert!(buf.set(5, 0, 1.0).is_err());
}

// ── Silence tracking ──

#[test]
fn test_make_silent() {
    let mut buf = make_buffer(vec![1.0, 2.0, 3.0, 4.0], 2);
    assert!(!buf.is_silent());
    buf.make_silent();
    assert!(buf.is_silent());
    assert!(buf.as_raw().iter().all(|&x| x == 0.0));
}

#[test]
fn test_fill_zero_marks_silent() {
    let mut buf = make_buffer(vec![1.0, 2.0], 1);
    buf.fill(0.0);
    assert!(buf.is_silent());
}

#[test]
fn test_fill_nonzero_marks_nonsilent() {
    let mut buf = make_buffer(vec![0.0, 0.0], 1);
    buf.fill(0.5);
    assert!(!buf.is_silent());
    assert!(buf.as_raw().iter().all(|&x| x == 0.5));
}

// ── Gain / pan ──

#[test]
fn test_apply_gain_zero_silences() {
    let mut buf = make_buffer(vec![1.0, 2.0], 1);
    buf.apply_gain(0.0);
    assert!(buf.is_silent());
}

#[test]
fn test_apply_gain_multiplies() {
    let mut buf = make_buffer(vec![1.0], 1);
    buf.gain = 1.0;
    buf.apply_gain(0.5);
    assert_eq!(buf.gain, 0.5);
}

#[test]
fn test_apply_gain_on_silent_is_noop() {
    let mut buf = make_buffer(vec![], 1);
    buf.apply_gain(2.0);
    assert!(buf.is_silent());
}

#[test]
fn test_bake_gain() {
    let mut buf = make_buffer(vec![2.0, 4.0], 1);
    buf.gain = 0.5;
    buf.bake_gain();
    assert_eq!(buf.gain, 1.0);
    assert_eq!(buf.as_raw(), &[1.0, 2.0]);
}

#[test]
fn test_bake_gain_unity_is_noop() {
    let mut buf = make_buffer(vec![3.0, 6.0], 1);
    buf.gain = 1.0;
    buf.bake_gain();
    assert_eq!(buf.as_raw(), &[3.0, 6.0]);
}

#[test]
fn test_set_pan_clamps() {
    let mut buf = make_buffer(vec![0.0], 1);
    buf.set_pan(2.0);
    assert_eq!(buf.pan, 1.0);
    buf.set_pan(-5.0);
    assert_eq!(buf.pan, -1.0);
}

// ── Resize ──

#[test]
fn test_resize_grow_same_channels() {
    let mut buf = make_buffer(vec![1.0, 2.0], 1);
    buf.resize(4, 1, 0.0);
    assert_eq!(buf.frames(), 4);
    assert_eq!(buf.as_raw()[0], 1.0);
    assert_eq!(buf.as_raw()[1], 2.0);
    assert_eq!(buf.as_raw()[2], 0.0);
}

#[test]
fn test_resize_mono_to_stereo() {
    let mut buf = make_buffer(vec![1.0, 2.0], 1);
    buf.resize(2, 2, 0.0);
    assert_eq!(buf.channels(), 2);
    assert_eq!(buf.frames(), 2);
    // Mono samples should be duplicated to both channels
    assert_eq!(buf.as_raw()[0], 1.0);
    assert_eq!(buf.as_raw()[1], 1.0);
    assert_eq!(buf.as_raw()[2], 2.0);
    assert_eq!(buf.as_raw()[3], 2.0);
}

#[test]
fn test_resize_stereo_to_mono() {
    let mut buf = make_buffer(vec![1.0, 3.0, 2.0, 4.0], 2);
    buf.resize(2, 1, 0.0);
    assert_eq!(buf.channels(), 1);
    assert_eq!(buf.frames(), 2);
    // (left + right) * 0.5
    assert_eq!(buf.as_raw()[0], 2.0);
    assert_eq!(buf.as_raw()[1], 3.0);
}

#[test]
fn test_ensure_size_no_resize_when_matching() {
    let mut buf = make_buffer(vec![1.0, 2.0, 3.0, 4.0], 2);
    buf.ensure_size(2, 2);
    assert_eq!(buf.as_raw(), &[1.0, 2.0, 3.0, 4.0]);
}

// ── Peak ──

#[test]
fn test_peak_basic() {
    let buf = make_buffer(vec![-3.0, 1.0, 2.0, -0.5], 2);
    assert_eq!(buf.peak(), 3.0);
}

#[test]
fn test_peak_silent_returns_zero() {
    let mut buf = make_buffer(vec![5.0], 1);
    buf.make_silent();
    assert_eq!(buf.peak(), 0.0);
}

#[test]
fn test_peak_with_gain() {
    let mut buf = make_buffer(vec![2.0, -4.0], 1);
    buf.gain = 0.5;
    assert_eq!(buf.peak(), 2.0); // 4.0 * 0.5
}

#[test]
fn test_true_peak_silent_returns_zero() {
    let mut buf = make_buffer(vec![5.0], 1);
    buf.make_silent();
    assert_eq!(buf.true_peak(), 0.0);
}

#[test]
fn test_true_peak_with_interpolation() {
    // Create a signal with inter-sample peak: [0.0, 1.0, 0.0]
    let buf = make_buffer(vec![0.0, 1.0, 0.0], 1);
    // True peak should be >= sample peak
    assert!(buf.true_peak() >= 1.0);
}

// ── SIMD alignment ──

#[test]
fn test_simd_items_needed() {
    assert_eq!(AudioBuffer::simd_items_needed(0), 0);
    assert_eq!(AudioBuffer::simd_items_needed(1), 8);
    assert_eq!(AudioBuffer::simd_items_needed(8), 8);
    assert_eq!(AudioBuffer::simd_items_needed(9), 16);
    assert_eq!(AudioBuffer::simd_items_needed(64), 64);
}

// ── Frames iterator ──

#[test]
fn test_frames_iter() {
    let buf = make_buffer(vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 2);
    let frames: Vec<&[f32]> = buf.frames_iter().collect();
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0], &[1.0, 2.0]);
    assert_eq!(frames[1], &[3.0, 4.0]);
    assert_eq!(frames[2], &[5.0, 6.0]);
}

#[test]
fn test_to_planar() {
    let mut buf = make_buffer(vec![1.0, 2.0, 3.0, 4.0], 2);
    buf.gain = 1.0;
    let planar = buf.to_planar();
    assert_eq!(planar.len(), 2);
    assert_eq!(planar[0], vec![1.0, 3.0]); // left
    assert_eq!(planar[1], vec![2.0, 4.0]); // right
}

// ── Mix dimension mismatch ──

#[test]
fn test_mix_from_dimension_mismatch() {
    let mut dst = make_buffer(vec![0.0; 4], 2);
    let src = make_buffer(vec![1.0; 6], 2); // different frame count
    let result = dst.mix_from(&src, 1.0);
    assert!(result.is_err());
}

#[test]
fn test_mix_from_silent_source_is_noop() {
    let mut dst = make_buffer(vec![1.0; 4], 2);
    let mut src = make_buffer(vec![5.0; 4], 2);
    src.make_silent();
    let result = dst.mix_from(&src, 1.0);
    assert!(result.is_ok());
    // dst should remain unchanged
    assert!(dst.as_raw().iter().all(|&x| x == 1.0));
}

// ── AutomationBuffer ──

#[test]
fn test_automation_buffer_creation() {
    let pb = PooledBuffer::new(vec![0.5, 0.6, 0.7]);
    let auto_buf = AutomationBuffer::new(pb);
    assert_eq!(auto_buf.as_raw(), &[0.5, 0.6, 0.7]);
}

// ── AudioBufferExt ──

#[test]
fn test_unwrap_or_zeroed_none() {
    let mut pool = AudioBufferPool::new();
    let opt: Option<AudioBuffer> = None;
    let buf = opt.unwrap_or_zeroed(64, 2, &mut pool);
    assert_eq!(buf.frames(), 64);
    assert_eq!(buf.channels(), 2);
}

#[test]
fn test_unwrap_or_zeroed_some_resize() {
    let mut pool = AudioBufferPool::new();
    let small = make_buffer(vec![0.0; 4], 2); // 2 frames
    let buf = Some(small).unwrap_or_zeroed(64, 2, &mut pool);
    assert_eq!(buf.frames(), 64);
    assert_eq!(buf.channels(), 2);
}
