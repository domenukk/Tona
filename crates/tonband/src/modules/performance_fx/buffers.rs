//! Sample-rate-scaled stereo ring-buffer sizing and zero-allocation ring helpers for
//! [`super::PerformanceFxNode`].

use alloc::vec::Vec;

use super::HALF_COSINE_SCALE;
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
use super::STEREO_CHANNELS;

/// Embedded (`target_os = "none"`) stutter buffer length in stereo frames (`0.5 s` at `44.1 kHz`).
pub const EMBEDDED_STUTTER_FRAMES: usize = 22_050;
/// Embedded (`target_os = "none"`) tape/reverse/riser buffer length in stereo frames (`0.5 s` at `44.1 kHz`).
pub const EMBEDDED_TAPE_FRAMES: usize = 22_050;

/// Host minimum/default stutter buffer length (`1.0 s` at `44.1 kHz`, yielding `0.5 s` lookback).
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub(super) const DEFAULT_HOST_STUTTER_FRAMES: usize = 44_100;
/// Host maximum stutter buffer length (`1.0 s` at `384 kHz`).
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const MAX_HOST_STUTTER_FRAMES: usize = 384_000;
/// Host minimum/default tape buffer length (`2.0 s` at `44.1 kHz`).
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub(super) const DEFAULT_HOST_TAPE_FRAMES: usize = 88_200;
/// Host maximum tape buffer length (`2.0 s` at `384 kHz`).
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const MAX_HOST_TAPE_FRAMES: usize = 768_000;

/// Default stutter buffer length in stereo frames prior to `activate_impl`.
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub(super) const INITIAL_STUTTER_FRAMES: usize = DEFAULT_HOST_STUTTER_FRAMES;
/// Default stutter buffer length on bare-metal embedded targets.
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
pub(super) const INITIAL_STUTTER_FRAMES: usize = EMBEDDED_STUTTER_FRAMES;

/// Default tape buffer length in stereo frames prior to `activate_impl`.
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub(super) const INITIAL_TAPE_FRAMES: usize = DEFAULT_HOST_TAPE_FRAMES;
/// Default tape buffer length on bare-metal embedded targets.
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
pub(super) const INITIAL_TAPE_FRAMES: usize = EMBEDDED_TAPE_FRAMES;

/// Computes the sample-rate-invariant `(stutter_frames, tape_frames)` pair (`1.0 s` stutter ring
/// and `2.0 s` tape/reverse ring on host, bounded to `EMBEDDED_*` on bare-metal targets).
#[inline]
#[must_use]
pub(super) fn buffer_frames_for_sample_rate(sample_rate_hz: f32) -> (usize, usize) {
    #[cfg(any(target_os = "none", feature = "embedded-dsp"))]
    {
        debug_assert!(sample_rate_hz >= 0.0 || !sample_rate_hz.is_finite());
        (EMBEDDED_STUTTER_FRAMES, EMBEDDED_TAPE_FRAMES)
    }
    #[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
    {
        let sr_frames = if sample_rate_hz.is_finite() && sample_rate_hz > 0.0 {
            libm::roundf(sample_rate_hz) as usize
        } else {
            DEFAULT_HOST_STUTTER_FRAMES
        };
        let stutter = sr_frames.clamp(DEFAULT_HOST_STUTTER_FRAMES, MAX_HOST_STUTTER_FRAMES);
        let tape = sr_frames
            .saturating_mul(STEREO_CHANNELS)
            .clamp(DEFAULT_HOST_TAPE_FRAMES, MAX_HOST_TAPE_FRAMES);
        (stutter, tape)
    }
}

#[inline(always)]
pub(super) fn raised_cosine_01(x: f32) -> f32 {
    if x <= 0.0 {
        0.0
    } else if x >= 1.0 {
        1.0
    } else {
        HALF_COSINE_SCALE * (1.0 - crate::fast_math::fast_cos_norm(HALF_COSINE_SCALE * x))
    }
}

#[inline(always)]
pub(super) fn step_svf(
    sample: f32,
    (a1, a2, a3): (f32, f32, f32),
    ic1: &mut f32,
    ic2: &mut f32,
) -> (f32, f32) {
    let v3 = sample - *ic2;
    let v1 = a1 * *ic1 + a2 * v3;
    let v2 = *ic2 + a2 * *ic1 + a3 * v3;
    *ic1 = 2.0 * v1 - *ic1;
    *ic2 = 2.0 * v2 - *ic2;
    (v1, v2)
}

#[inline]
pub(super) fn write_ring_contiguous(ring: &mut [f32], write_ptr: &mut usize, src: &[f32]) {
    let ring_len = ring.len();
    if ring_len == 0 || src.is_empty() {
        return;
    }
    let (mut offset, mut wp) = (0usize, *write_ptr % ring_len);
    while offset < src.len() {
        let n = (src.len() - offset).min(ring_len - wp);
        ring[wp..wp + n].copy_from_slice(&src[offset..offset + n]);
        wp = if wp + n == ring_len { 0 } else { wp + n };
        offset += n;
    }
    *write_ptr = wp;
}

#[inline]
pub(super) fn zero_ring_contiguous(ring: &mut [f32], write_ptr: &mut usize, mut rem: usize) {
    let ring_len = ring.len();
    if ring_len == 0 || rem == 0 {
        return;
    }
    let mut wp = *write_ptr % ring_len;
    while rem > 0 {
        let n = rem.min(ring_len - wp);
        ring[wp..wp + n].fill(0.0);
        wp = if wp + n == ring_len { 0 } else { wp + n };
        rem -= n;
    }
    *write_ptr = wp;
}

#[inline]
pub(super) fn resize_exact_zeroed(buf: &mut Vec<f32>, cap: usize) {
    if buf.len() == cap && buf.capacity() == cap {
        buf.fill(0.0);
    } else {
        buf.clear();
        buf.shrink_to_fit();
        buf.reserve_exact(cap);
        buf.resize(cap, 0.0);
    }
}
