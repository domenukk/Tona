//! 4-Level Multi-Channel RGB Spectral Mipmap Waveform Pyramid (`MipmapWaveformPyramid`).
//!
//! Precomputes and incrementally updates 4 decimation levels (`1:1`, `1:16`, `1:256`, `1:4096`)
//! per audio channel with `(min_peak, max_peak, rms)` and 3-band spectral RGB coloring
//! (`Low < 250 Hz`, `Mid 250 Hz .. 2.5 kHz`, `High > 2.5 kHz`) for 60-120 FPS timeline rendering.

use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

use crate::fast_math::{FastMathExt, ext::MissingFloatExt};

/// Decimation factors for the 4 mipmap pyramid levels (`Level 0 = 1:1`, `1 = 1:16`, `2 = 1:256`, `3 = 1:4096`).
pub const PYRAMID_LEVEL_FACTORS: [usize; 4] = [1, 16, 256, 4096];

/// Low/Mid crossover frequency in Hz for RGB spectral waveform coloring.
pub const SPECTRAL_LOW_CROSSOVER_HZ: f32 = 250.0;
/// Mid/High crossover frequency in Hz for RGB spectral waveform coloring.
pub const SPECTRAL_HIGH_CROSSOVER_HZ: f32 = 2500.0;

/// Single summary bucket inside a mipmap waveform pyramid level.
#[repr(C)]
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Serialize,
    Deserialize,
    bytemuck::Pod,
    bytemuck::Zeroable,
)]
pub struct WaveformPyramidBucket {
    /// Minimum sample peak in bucket `[-1.0, 1.0]`.
    pub min_peak: f32,
    /// Maximum sample peak in bucket `[-1.0, 1.0]`.
    pub max_peak: f32,
    /// Root-mean-square energy in bucket `[0.0, 1.0]`.
    pub rms: f32,
    /// Normalized 3-band spectral energy (`[low_u8, mid_u8, high_u8, flags_u8]`).
    pub spectral_rgb_flags: [u8; 4],
}

/// Per-channel 4-level mipmap pyramid (`Level 1 = 16`, `Level 2 = 256`, `Level 3 = 4096`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChannelWaveformPyramid {
    /// Level 1 buckets (16 frames per bucket).
    pub level1_16: Vec<WaveformPyramidBucket>,
    /// Level 2 buckets (256 frames per bucket).
    pub level2_256: Vec<WaveformPyramidBucket>,
    /// Level 3 buckets (4096 frames per bucket).
    pub level3_4096: Vec<WaveformPyramidBucket>,
}

/// Complete multi-channel 4-level RGB spectral mipmap waveform pyramid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MipmapWaveformPyramid {
    /// Sample rate in Hz.
    pub sample_rate: f32,
    /// Total source frames indexed.
    pub total_frames: usize,
    /// Per-channel pyramid levels (`channels[0]` = Left/Mono, `channels[1]` = Right).
    pub channels: Vec<ChannelWaveformPyramid>,
}

impl MipmapWaveformPyramid {
    /// Builds a complete 4-level RGB spectral mipmap pyramid from planar channel slices.
    #[must_use]
    pub fn build_from_planar(channel_slices: &[&[f32]], sample_rate: f32) -> Self {
        let sr = sample_rate.max(8000.0);
        let total_frames = channel_slices.first().map_or(0, |s| s.len());
        let mut channels = Vec::with_capacity(channel_slices.len());

        for &samples in channel_slices {
            channels.push(Self::build_channel_pyramid(samples, sr));
        }

        Self {
            sample_rate: sr,
            total_frames,
            channels,
        }
    }

    /// Builds a complete 4-level RGB spectral mipmap pyramid from interleaved PCM samples.
    #[must_use]
    pub fn build_from_interleaved(
        interleaved: &[f32],
        num_channels: usize,
        sample_rate: f32,
    ) -> Self {
        let ch_count = num_channels.max(1);
        let frames = interleaved.len() / ch_count;
        let mut planar: Vec<Vec<f32>> = (0..ch_count).map(|_| Vec::with_capacity(frames)).collect();
        for f in 0..frames {
            for (ch, ch_vec) in planar.iter_mut().enumerate() {
                ch_vec.push(interleaved[f * ch_count + ch]);
            }
        }
        let refs: Vec<&[f32]> = planar.iter().map(Vec::as_slice).collect();
        Self::build_from_planar(&refs, sample_rate)
    }

    /// Selects the optimal mipmap level (`1`, `2`, or `3`) for a given `samples_per_pixel` zoom ratio.
    #[must_use]
    pub const fn select_level_for_zoom(samples_per_pixel: f32) -> usize {
        if samples_per_pixel >= 4096.0 {
            3
        } else if samples_per_pixel >= 256.0 {
            2
        } else if samples_per_pixel >= 16.0 {
            1
        } else {
            0
        }
    }

    fn build_channel_pyramid(samples: &[f32], sample_rate: f32) -> ChannelWaveformPyramid {
        if samples.is_empty() {
            return ChannelWaveformPyramid::default();
        }

        // One-pole crossover coefficients at 250 Hz and 2500 Hz
        let alpha_low = (1.0
            - (-core::f32::consts::TAU * SPECTRAL_LOW_CROSSOVER_HZ / sample_rate).fast_exp())
        .clamp(0.001, 0.999);
        let alpha_high = (1.0
            - (-core::f32::consts::TAU * SPECTRAL_HIGH_CROSSOVER_HZ / sample_rate).fast_exp())
        .clamp(0.001, 0.999);

        let mut lp_low = 0.0f32;
        let mut lp_high = 0.0f32;

        let level1_cap = samples.len().div_ceil(16);
        let mut level1_16 = Vec::with_capacity(level1_cap);

        for chunk in samples.chunks(16) {
            let mut min_p = f32::INFINITY;
            let mut max_p = f32::NEG_INFINITY;
            let mut sum_sq = 0.0f32;
            let mut low_sq = 0.0f32;
            let mut mid_sq = 0.0f32;
            let mut high_sq = 0.0f32;

            for &x in chunk {
                if x < min_p {
                    min_p = x;
                }
                if x > max_p {
                    max_p = x;
                }
                sum_sq += x * x;

                lp_low += alpha_low * (x - lp_low);
                lp_high += alpha_high * (x - lp_high);
                let low = lp_low;
                let mid = lp_high - lp_low;
                let high = x - lp_high;

                low_sq += low * low;
                mid_sq += mid * mid;
                high_sq += high * high;
            }

            let inv_n = 1.0 / (chunk.len() as f32);
            let rms = MissingFloatExt::sqrt(sum_sq * inv_n);
            let low_rms = (low_sq * inv_n).sqrt();
            let mid_rms = (mid_sq * inv_n).sqrt();
            let high_rms = (high_sq * inv_n).sqrt();
            let band_max = low_rms.max(mid_rms).max(high_rms).max(1e-6);

            let low_u8 = ((low_rms / band_max).clamp(0.0, 1.0) * 255.0).fast_round() as u8;
            let mid_u8 = ((mid_rms / band_max).clamp(0.0, 1.0) * 255.0).fast_round() as u8;
            let high_u8 = ((high_rms / band_max).clamp(0.0, 1.0) * 255.0).fast_round() as u8;

            level1_16.push(WaveformPyramidBucket {
                min_peak: min_p.clamp(-1.0, 1.0),
                max_peak: max_p.clamp(-1.0, 1.0),
                rms: rms.clamp(0.0, 1.0),
                spectral_rgb_flags: [low_u8, mid_u8, high_u8, 0],
            });
        }

        let level2_256 = Self::downsample_buckets(&level1_16, 16);
        let level3_4096 = Self::downsample_buckets(&level2_256, 16);

        ChannelWaveformPyramid {
            level1_16,
            level2_256,
            level3_4096,
        }
    }

    fn downsample_buckets(
        source: &[WaveformPyramidBucket],
        group_size: usize,
    ) -> Vec<WaveformPyramidBucket> {
        let mut out = Vec::with_capacity(source.len().div_ceil(group_size));
        for group in source.chunks(group_size) {
            let mut min_p = f32::INFINITY;
            let mut max_p = f32::NEG_INFINITY;
            let mut rms_sq_sum = 0.0f32;
            let mut low_sum = 0u32;
            let mut mid_sum = 0u32;
            let mut high_sum = 0u32;

            for b in group {
                if b.min_peak < min_p {
                    min_p = b.min_peak;
                }
                if b.max_peak > max_p {
                    max_p = b.max_peak;
                }
                rms_sq_sum += b.rms * b.rms;
                low_sum += u32::from(b.spectral_rgb_flags[0]);
                mid_sum += u32::from(b.spectral_rgb_flags[1]);
                high_sum += u32::from(b.spectral_rgb_flags[2]);
            }

            let count = group.len() as u32;
            let rms = libm::sqrtf(rms_sq_sum / (count as f32));
            out.push(WaveformPyramidBucket {
                min_peak: min_p,
                max_peak: max_p,
                rms,
                spectral_rgb_flags: [
                    (low_sum / count) as u8,
                    (mid_sum / count) as u8,
                    (high_sum / count) as u8,
                    0,
                ],
            });
        }
        out
    }
}

/// Stitches selected multi-take regions `(take_idx, start_frame, end_frame)` into one buffer.
///
/// Applies an equal-power ($\cos/\sin$) crossfade of `crossfade_frames` around each segment
/// boundary to eliminate click discontinuities.
#[must_use]
pub fn comp_takes_with_equal_power_crossfade(
    takes: &[&[f32]],
    segments: &[(usize, usize, usize)],
    crossfade_frames: usize,
) -> Vec<f32> {
    use crate::fast_math::trig::{fast_cos, fast_sin};

    if takes.is_empty() || segments.is_empty() {
        return Vec::new();
    }

    let total_len: usize = segments
        .iter()
        .map(|&(_, start, end)| end.saturating_sub(start))
        .sum();
    let mut comped = alloc::vec![0.0_f32; total_len];

    let mut cursor = 0usize;
    for &(take_idx, start, end) in segments {
        let len = end.saturating_sub(start);
        if len == 0 {
            continue;
        }
        let Some(&take) = takes.get(take_idx) else {
            cursor += len;
            continue;
        };
        for i in 0..len {
            let src_idx = start + i;
            comped[cursor + i] = take.get(src_idx).copied().unwrap_or(0.0);
        }
        cursor += len;
    }

    if crossfade_frames == 0 || segments.len() < 2 {
        return comped;
    }

    let mut boundary = 0usize;
    for pair in segments.windows(2) {
        let (prev_take_idx, prev_start, prev_end) = pair[0];
        let (next_take_idx, next_start, next_end) = pair[1];
        let prev_len = prev_end.saturating_sub(prev_start);
        let next_len = next_end.saturating_sub(next_start);
        boundary += prev_len;

        let Some(&prev_take) = takes.get(prev_take_idx) else {
            continue;
        };
        let Some(&next_take) = takes.get(next_take_idx) else {
            continue;
        };

        let half_xfade = (crossfade_frames / 2).min(prev_len / 2).min(next_len / 2);
        let actual_xfade = half_xfade * 2;
        if actual_xfade == 0 {
            continue;
        }

        let xfade_start_out = boundary - half_xfade;
        let prev_tail_start = prev_end - half_xfade;

        for k in 0..actual_xfade {
            let out_idx = xfade_start_out + k;
            let prev_src = prev_tail_start + k;
            let next_src = (next_start + k).saturating_sub(half_xfade);

            let s_prev = prev_take
                .get(prev_src)
                .copied()
                .unwrap_or_else(|| comped[out_idx]);
            let s_next = next_take
                .get(next_src)
                .copied()
                .unwrap_or_else(|| comped[out_idx]);

            let t = (k as f32) / (actual_xfade as f32);
            let angle = t * core::f32::consts::FRAC_PI_2;
            comped[out_idx] = s_prev * fast_cos(angle) + s_next * fast_sin(angle);
        }
    }

    comped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fast_math::trig::fast_sin;

    #[test]
    fn test_stereo_split_waveform_mipmap_pyramid_render() {
        let sample_rate = 48000.0f32;
        let frames = 4096 * 3; // 3 Level-3 buckets: Low (60 Hz), Mid (1000 Hz), High (8000 Hz)
        let mut left = Vec::with_capacity(frames);
        let mut right = Vec::with_capacity(frames);

        for i in 0..frames {
            let t = (i as f32) / sample_rate;
            let freq = if i < 4096 {
                60.0
            } else if i < 8192 {
                1000.0
            } else {
                8000.0
            };
            let s = fast_sin(t * freq * core::f32::consts::TAU) * 0.8;
            left.push(s);
            right.push(-s * 0.5);
        }

        let pyramid = MipmapWaveformPyramid::build_from_planar(&[&left, &right], sample_rate);
        assert_eq!(pyramid.channels.len(), 2);
        assert_eq!(pyramid.channels[0].level1_16.len(), frames / 16);
        assert_eq!(pyramid.channels[0].level2_256.len(), frames / 256);
        assert_eq!(pyramid.channels[0].level3_4096.len(), 3);

        // Verify peak & RMS accuracy on Left vs Right
        let l_b0 = pyramid.channels[0].level3_4096[0];
        let r_b0 = pyramid.channels[1].level3_4096[0];
        assert!((l_b0.max_peak - 0.8).abs() < 0.05);
        assert!((r_b0.max_peak - 0.4).abs() < 0.05);

        // Verify 3-band spectral RGB dominance:
        // Bucket 0 (60 Hz) -> Low dominates
        assert!(l_b0.spectral_rgb_flags[0] > l_b0.spectral_rgb_flags[2]);
        // Bucket 1 (1000 Hz) -> Mid dominates
        let l_b1 = pyramid.channels[0].level3_4096[1];
        assert!(l_b1.spectral_rgb_flags[1] > l_b1.spectral_rgb_flags[0]);
        // Bucket 2 (8000 Hz) -> High dominates
        let l_b2 = pyramid.channels[0].level3_4096[2];
        assert!(l_b2.spectral_rgb_flags[2] > l_b2.spectral_rgb_flags[0]);
    }

    #[test]
    fn test_live_recording_mipmap_waveform_pyramid_and_multitake_comp_crossfades() {
        let sr = 48_000.0_f32;
        let frames = 4_800; // 100 ms
        let xfade_frames = (0.004 * sr) as usize; // 4 ms = 192 frames

        // Take 0: +0.8 DC / low-frequency tone, Take 1: -0.8 inverted tone (worst-case 1.6 step without crossfade)
        let mut take0 = Vec::with_capacity(frames);
        let mut take1 = Vec::with_capacity(frames);
        for n in 0..frames {
            let t = (n as f32) / sr;
            take0.push(0.8 * fast_sin(t * 110.0 * core::f32::consts::TAU + 1.2));
            take1.push(-0.8 * fast_sin(t * 220.0 * core::f32::consts::TAU + 0.7));
        }

        let segments = [(0, 0, 2_400), (1, 2_400, 4_800)];
        let comped =
            comp_takes_with_equal_power_crossfade(&[&take0, &take1], &segments, xfade_frames);
        assert_eq!(comped.len(), frames);

        // Verify zero click discontinuity across the comp boundary at sample 2400
        let mut max_step = 0.0_f32;
        for w in comped[2_200..2_600].windows(2) {
            let step = (w[1] - w[0]).abs();
            if step > max_step {
                max_step = step;
            }
        }
        assert!(
            max_step < 0.05,
            "4 ms equal-power comp crossfade must eliminate step discontinuities, got max_step={max_step}"
        );

        // Build MipmapWaveformPyramid on the comped take and verify zoom level selection
        let pyramid = MipmapWaveformPyramid::build_from_planar(&[&comped], sr);
        assert_eq!(pyramid.total_frames, frames);
        assert_eq!(MipmapWaveformPyramid::select_level_for_zoom(8.0), 0);
        assert_eq!(MipmapWaveformPyramid::select_level_for_zoom(32.0), 1);
        assert_eq!(MipmapWaveformPyramid::select_level_for_zoom(512.0), 2);
        assert_eq!(MipmapWaveformPyramid::select_level_for_zoom(8192.0), 3);
    }
}
