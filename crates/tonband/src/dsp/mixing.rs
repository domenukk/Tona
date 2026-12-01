use serde::{Deserialize, Serialize};

/// Fade curve type for audio clip fades.
///
/// Controls the shape of fade-in and fade-out amplitude envelopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum FadeCurve {
    /// Linear fade: gain changes at a constant rate.
    #[default]
    Linear,
    /// Equal-power fade: uses sine/cosine curves to maintain constant
    /// perceived loudness during crossfades.
    /// Fade-in:  `gain = sin(t * PI/2)`
    /// Fade-out: `gain = cos(t * PI/2)`
    EqualPower,
    /// Smooth S-curve: `gain = 0.5 * (1 - cos(t * PI))`
    /// Starts and ends with zero slope for a gentle transition.
    SCurve,
}

/// Applies the given [`FadeCurve`] to a normalised fade position `t` (0.0..=1.0).
///
/// For fade-in, pass `t` directly (0→1 over the fade region).
/// For fade-out, pass `1.0 - t` (i.e. the distance-to-end fraction).
#[inline]
#[must_use]
pub fn apply_fade_curve(curve: FadeCurve, t: f32) -> f32 {
    let t_clamped = t.clamp(0.0, 1.0);
    match curve {
        FadeCurve::Linear => t_clamped,
        FadeCurve::EqualPower => {
            let angle = t_clamped * core::f32::consts::FRAC_PI_2;
            crate::fast_math::fast_sin(angle)
        }
        FadeCurve::SCurve => {
            let angle = t_clamped * core::f32::consts::PI;
            0.5 * (1.0 - crate::fast_math::fast_cos(angle))
        }
    }
}

/// Mixes `source` into `dest` with a given `gain`.
#[inline]
pub fn mix_buffers(dest: &mut [f32], source: &[f32], gain: f32) {
    crate::dsp::simd::mix_accumulate(dest, source, gain);
}

/// Applies a constant `gain` to `buffer`.
#[inline]
pub fn apply_gain(buffer: &mut [f32], gain: f32) {
    crate::dsp::simd::scale(buffer, gain);
}

/// Accumulates a mono source into a stereo destination (L=R) with gain.
#[inline]
pub fn mix_mono_to_stereo_accumulate(dest: &mut [f32], source: &[f32], gain: f32) {
    let frames = source.len();
    let dest_limit = frames * 2;
    if dest.len() < dest_limit {
        return;
    }
    crate::dsp::simd::mix_accumulate_mono_to_stereo(dest, source, gain, gain);
}

/// Interleaves non-interleaved planar channel slices into an interleaved destination buffer.
#[inline]
pub fn interleave(channels: &[&[f32]], frames: usize, dest: &mut [f32]) {
    let num_channels = channels.len();
    for frame in 0..frames {
        for (ch, channel_slice) in channels.iter().enumerate() {
            let dest_idx = frame * num_channels + ch;
            if dest_idx < dest.len() && frame < channel_slice.len() {
                dest[dest_idx] = channel_slice[frame];
            }
        }
    }
}

/// Deinterleaves an interleaved source buffer into planar channel slices.
#[inline]
pub fn deinterleave(
    source: &[f32],
    num_channels: usize,
    frames: usize,
    dest: &mut [alloc::vec::Vec<f32>],
) {
    if num_channels == 0 {
        return;
    }
    for (ch, channel_vec) in dest.iter_mut().enumerate().take(num_channels) {
        if channel_vec.len() < frames {
            channel_vec.resize(frames, 0.0);
        }
        for (frame, sample) in channel_vec.iter_mut().enumerate().take(frames) {
            let src_idx = frame * num_channels + ch;
            if src_idx < source.len() {
                *sample = source[src_idx];
            } else {
                *sample = 0.0;
            }
        }
    }
}

/// Accumulates a mono source into a mono destination with gain.
#[inline]
pub fn mix_mono_accumulate(dest: &mut [f32], source: &[f32], gain: f32) {
    crate::dsp::simd::mix_accumulate(dest, source, gain);
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    #[test]
    fn test_mix_buffers() {
        let mut dest = vec![1.0, 2.0, 3.0, 4.0];
        let source = vec![0.5, 0.5, 0.5, 0.5];

        mix_buffers(&mut dest, &source, 2.0);
        assert_eq!(dest, vec![2.0, 3.0, 4.0, 5.0]);
    }

    #[test]
    fn test_apply_gain() {
        let mut buffer = vec![1.0, -2.0, 3.0, -4.0];
        apply_gain(&mut buffer, 0.5);
        assert_eq!(buffer, vec![0.5, -1.0, 1.5, -2.0]);
    }

    #[test]
    fn test_mix_mono_to_stereo_accumulate() {
        let mut dest = vec![1.0, 1.0, 1.0, 1.0]; // 2 stereo frames
        let source = vec![0.5, -0.5]; // 2 mono frames

        mix_mono_to_stereo_accumulate(&mut dest, &source, 2.0);

        // first frame: 1.0 + 0.5*2 = 2.0
        // second frame: 1.0 - 0.5*2 = 0.0
        assert_eq!(dest, vec![2.0, 2.0, 0.0, 0.0]);
    }

    #[test]
    fn test_mix_mono_accumulate() {
        let mut dest = vec![1.0, 2.0, 3.0];
        let source = vec![1.0, 1.0, 1.0];

        mix_mono_accumulate(&mut dest, &source, -1.0);
        assert_eq!(dest, vec![0.0, 1.0, 2.0]);
    }

    #[test]
    fn test_mix_buffers_mismatched_lengths() {
        // mix_buffers should handle mismatched lengths safely (use the shorter)
        let mut dest = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        let source = vec![1.0, 1.0];

        mix_buffers(&mut dest, &source, 1.0);
        // Only the first 2 elements should be modified
        assert!((dest[0] - 2.0).abs() < f32::EPSILON);
        assert!((dest[1] - 3.0).abs() < f32::EPSILON);
        // Rest should be unchanged
        assert!((dest[2] - 3.0).abs() < f32::EPSILON);
        assert!((dest[3] - 4.0).abs() < f32::EPSILON);
        assert!((dest[4] - 5.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_fade_curve_default_is_linear() {
        assert_eq!(FadeCurve::default(), FadeCurve::Linear);
    }

    #[test]
    fn test_apply_fade_curve_linear_boundaries() {
        // Linear: t=0 → 0, t=1 → 1, t=0.5 → 0.5
        assert!((apply_fade_curve(FadeCurve::Linear, 0.0)).abs() < f32::EPSILON);
        assert!((apply_fade_curve(FadeCurve::Linear, 1.0) - 1.0).abs() < f32::EPSILON);
        assert!((apply_fade_curve(FadeCurve::Linear, 0.5) - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn test_apply_fade_curve_equal_power_boundaries() {
        // EqualPower: t=0 → sin(0) = 0, t=1 → sin(PI/2) = 1
        let at_zero = apply_fade_curve(FadeCurve::EqualPower, 0.0);
        let at_one = apply_fade_curve(FadeCurve::EqualPower, 1.0);
        assert!(
            at_zero.abs() < 0.01,
            "EqualPower at 0 should be ~0, got {at_zero}"
        );
        assert!(
            (at_one - 1.0).abs() < 0.01,
            "EqualPower at 1 should be ~1, got {at_one}"
        );
    }

    #[test]
    fn test_apply_fade_curve_equal_power_midpoint() {
        // EqualPower at t=0.5: sin(PI/4) ≈ 0.707
        let at_mid = apply_fade_curve(FadeCurve::EqualPower, 0.5);
        assert!(
            (at_mid - 0.707).abs() < 0.02,
            "EqualPower at 0.5 should be ~0.707, got {at_mid}"
        );
    }

    #[test]
    fn test_apply_fade_curve_scurve_boundaries() {
        // SCurve: t=0 → 0.5*(1-cos(0)) = 0, t=1 → 0.5*(1-cos(PI)) = 1
        let at_zero = apply_fade_curve(FadeCurve::SCurve, 0.0);
        let at_one = apply_fade_curve(FadeCurve::SCurve, 1.0);
        assert!(
            at_zero.abs() < 0.01,
            "SCurve at 0 should be ~0, got {at_zero}"
        );
        assert!(
            (at_one - 1.0).abs() < 0.01,
            "SCurve at 1 should be ~1, got {at_one}"
        );
    }

    #[test]
    fn test_apply_fade_curve_scurve_midpoint() {
        // SCurve at t=0.5: 0.5*(1-cos(PI/2)) = 0.5*(1-0) = 0.5
        let at_mid = apply_fade_curve(FadeCurve::SCurve, 0.5);
        assert!(
            (at_mid - 0.5).abs() < 0.02,
            "SCurve at 0.5 should be ~0.5, got {at_mid}"
        );
    }

    #[test]
    fn test_apply_fade_curve_clamps_out_of_range() {
        // Values below 0 should clamp to 0 (all curve types return 0 at t=0)
        assert!(apply_fade_curve(FadeCurve::Linear, -1.0).abs() < f32::EPSILON);
        assert!(apply_fade_curve(FadeCurve::EqualPower, -0.5).abs() < 0.01);
        assert!(apply_fade_curve(FadeCurve::SCurve, -2.0).abs() < 0.01);

        // Values above 1 should clamp to 1 (all curve types return 1 at t=1)
        assert!((apply_fade_curve(FadeCurve::Linear, 2.0) - 1.0).abs() < f32::EPSILON);
        assert!((apply_fade_curve(FadeCurve::EqualPower, 1.5) - 1.0).abs() < 0.01);
        assert!((apply_fade_curve(FadeCurve::SCurve, 3.0) - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_apply_fade_curve_monotonically_increasing() {
        // All fade curves should be monotonically increasing from 0 to 1
        for curve in [FadeCurve::Linear, FadeCurve::EqualPower, FadeCurve::SCurve] {
            let mut prev = apply_fade_curve(curve, 0.0);
            for i in 1..=100 {
                let t = i as f32 / 100.0;
                let val = apply_fade_curve(curve, t);
                assert!(
                    val >= prev - f32::EPSILON,
                    "{curve:?} not monotonic at t={t}: prev={prev}, val={val}"
                );
                prev = val;
            }
        }
    }
}
