//! Linear-phase FIR band splits of the multiband compressor.
//!
//! The low (`crossover1`) and high (`crossover2`) splits are Hann-windowed sinc kernels that
//! share one delay line per channel and are centred on the same sample, so the mid band
//! (`delayed - low - high`) reconstructs the input exactly. Kernel lengths scale with the
//! sample rate, giving the same frequency resolution — and the same lowest realisable
//! crossover — at every rate.

use alloc::{vec, vec::Vec};

#[cfg(not(feature = "simd"))]
use crate::fast_math::FastMathExt;
use crate::fast_math::ext::MissingFloatExt;

/// Duration of the low-split kernel (1023 taps at 48 kHz). Its Hann main lobe (first null
/// at `2 / duration` ≈ 94 Hz) places the -6 dB point within 10 % of `crossover1` down to
/// 60 Hz.
const LOW_SPLIT_KERNEL_SECONDS: f32 = 1023.0 / 48_000.0;
/// Duration of the high-split kernel (255 taps at 48 kHz); `crossover2` ≥ 500 Hz needs far
/// less resolution than the low split.
const HIGH_SPLIT_KERNEL_SECONDS: f32 = 255.0 / 48_000.0;
/// Shortest kernel (one tap each side of the centre).
const MIN_TAPS: usize = 3;
/// Lowest sample rate used for kernel sizing and design.
const MIN_DESIGN_SAMPLE_RATE_HZ: f32 = 1.0;

/// Odd tap count covering `seconds` at `sample_rate`.
fn odd_taps(seconds: f32, sample_rate: f32) -> usize {
    ((MissingFloatExt::round(seconds * sample_rate.max(MIN_DESIGN_SAMPLE_RATE_HZ)) as usize) | 1)
        .max(MIN_TAPS)
}

/// Low-split tap count at `sample_rate`; its centre is the crossover latency.
pub(super) fn low_split_taps_for_mode(sample_rate: f32, low_latency: bool) -> usize {
    let kernel_secs = if low_latency {
        HIGH_SPLIT_KERNEL_SECONDS
    } else {
        LOW_SPLIT_KERNEL_SECONDS
    };
    odd_taps(kernel_secs, sample_rate)
}

/// Fills `half` (index 0 = centre tap, index `d` = taps `d` samples away on either side)
/// with a Hann-windowed sinc low-pass at `cutoff_hz`, normalised to unity DC gain.
fn design_lowpass_half(cutoff_hz: f32, sample_rate: f32, half: &mut [f32]) {
    let normalized_cutoff = cutoff_hz / sample_rate.max(MIN_DESIGN_SAMPLE_RATE_HZ);
    let window_span = half.len() as f32;
    for (distance, tap) in half.iter_mut().enumerate() {
        let d = distance as f32;
        let sinc = if distance == 0 {
            2.0 * normalized_cutoff
        } else {
            crate::fast_math::sin_exact_f32(core::f32::consts::TAU * normalized_cutoff * d)
                / (core::f32::consts::PI * d)
        };
        let window =
            0.5 + 0.5 * crate::fast_math::cos_exact_f32(core::f32::consts::PI * d / window_span);
        *tap = sinc * window;
    }
    let dc_gain = half.first().copied().unwrap_or(0.0) + 2.0 * half.iter().skip(1).sum::<f32>();
    if dc_gain.abs() > f32::EPSILON {
        for tap in half.iter_mut() {
            *tap /= dc_gain;
        }
    }
}

/// Complementary high-pass of [`design_lowpass_half`] (unit impulse minus the low-pass).
fn design_highpass_half(cutoff_hz: f32, sample_rate: f32, half: &mut [f32]) {
    design_lowpass_half(cutoff_hz, sample_rate, half);
    for tap in half.iter_mut() {
        *tap = -*tap;
    }
    if let Some(center) = half.first_mut() {
        *center += 1.0;
    }
}

/// Symmetric half kernels of both splits, shared by all channels.
#[derive(Debug, Clone)]
pub(super) struct SplitKernels {
    /// Low-pass half kernel (`crossover1`).
    low_half: Vec<f32>,
    /// High-pass half kernel (`crossover2`), centred on the same sample.
    high_half: Vec<f32>,
}

impl SplitKernels {
    /// Allocates kernels sized for `sample_rate` (zeroed until [`Self::design`]).
    pub(super) fn new_with_mode(sample_rate: f32, low_latency: bool) -> Self {
        let low_taps = low_split_taps_for_mode(sample_rate, low_latency);
        let high_taps = odd_taps(HIGH_SPLIT_KERNEL_SECONDS, sample_rate).min(low_taps);
        Self {
            low_half: vec![0.0; low_taps.div_ceil(2)],
            high_half: vec![0.0; high_taps.div_ceil(2)],
        }
    }

    /// Full low-split length in taps.
    pub(super) const fn taps(&self) -> usize {
        self.low_half.len() * 2 - 1
    }

    /// Delay of the band splits (centre tap) in samples.
    pub(super) const fn center(&self) -> usize {
        self.low_half.len() - 1
    }

    /// Redesigns both kernels in place (no allocation).
    pub(super) fn design(&mut self, crossover1: f32, crossover2: f32, sample_rate: f32) {
        design_lowpass_half(crossover1, sample_rate, &mut self.low_half);
        design_highpass_half(crossover2, sample_rate, &mut self.high_half);
    }
}

/// Maximum frames processed per contiguous sliding-window FIR chunk without heap allocation
/// (`128` frames keeps stack scratch `<= 1.5 KiB << 4 KiB` on Cortex-M33).
pub(super) const FIR_CHUNK_FRAMES: usize = 128;

/// Per-channel contiguous sliding-window delay line for vertical `f32x8` symmetric FIR splits.
///
/// Layout: `hist[0 .. 2*center]` holds the most recent `2*center` samples in chronological order;
/// `process_channel_block` appends up to [`FIR_CHUNK_FRAMES`] new samples at `hist[2*center ..]`
/// so 8 consecutive output frames `i .. i+8` can be convolved simultaneously in `f32x8` without
/// horizontal vector reductions, sharing `older + newer` pair loads between `low` and `high`.
#[derive(Debug, Clone)]
pub(super) struct SplitHistory {
    hist: Vec<f32>,
    taps: usize,
    silent_frames: usize,
}

pub(super) struct StridedBandOutputs<'a> {
    pub low: &'a mut [f32],
    pub mid: &'a mut [f32],
    pub high: &'a mut [f32],
    pub peaks: &'a mut [[f32; 3]],
}

impl SplitHistory {
    pub(super) fn new(taps: usize) -> Self {
        let history_len = taps.saturating_sub(1);
        Self {
            hist: vec![0.0; history_len + FIR_CHUNK_FRAMES],
            taps,
            silent_frames: history_len,
        }
    }

    pub(super) const fn taps(&self) -> usize {
        self.taps
    }

    pub(super) const fn is_silent(&self) -> bool {
        self.silent_frames >= self.taps.saturating_sub(1)
    }

    pub(super) fn reset(&mut self) {
        self.hist.fill(0.0);
        self.silent_frames = self.taps.saturating_sub(1);
    }

    /// Maintains the warm `2 * center` FIR history and emits the exact `center`-delayed signal
    /// into `out_combined` (`low + mid + high == hist[center .. center + chunk_frames]`) with
    /// zero FIR multiplications when all 3 bands are at unity gain.
    pub(super) fn push_delay_only_strided(
        &mut self,
        in_raw: &[f32],
        in_is_silent: bool,
        ch: usize,
        channels: usize,
        frames: usize,
        out_combined: &mut [f32],
    ) {
        let center = (self.taps - 1) / 2;
        let hist_len = 2 * center;
        if in_is_silent && self.silent_frames >= hist_len {
            return;
        }
        let mut offset = 0usize;
        while offset < frames {
            let chunk_frames = (frames - offset).min(FIR_CHUNK_FRAMES);
            if in_is_silent {
                self.hist[hist_len..hist_len + chunk_frames].fill(0.0);
            } else if channels == 1 {
                let src = &in_raw[offset..offset + chunk_frames];
                self.hist[hist_len..hist_len + chunk_frames].copy_from_slice(src);
            } else {
                for f in 0..chunk_frames {
                    self.hist[hist_len + f] = in_raw[(offset + f) * channels + ch];
                }
            }

            let delayed_slice = &self.hist[center..center + chunk_frames];
            if channels == 1 {
                out_combined[offset..offset + chunk_frames].copy_from_slice(delayed_slice);
            } else {
                for (f, &d_val) in delayed_slice.iter().enumerate() {
                    out_combined[(offset + f) * channels + ch] = d_val;
                }
            }

            if hist_len > 0 {
                self.hist
                    .copy_within(chunk_frames..chunk_frames + hist_len, 0);
            }
            if in_is_silent {
                self.silent_frames = self.silent_frames.saturating_add(chunk_frames);
            } else {
                self.silent_frames = 0;
            }
            offset += chunk_frames;
        }
    }

    /// Processes `frames` interleaved input samples for channel `ch` (`stride = channels`),
    /// writing `out_low`, `out_mid` (`delayed - low - high`), and `out_high` with interleaved
    /// stride `channels` and updating `peaks[frame][band]` with `max_ch(|band|)`.
    pub(super) fn process_channel_strided(
        &mut self,
        kernels: &SplitKernels,
        in_raw: &[f32],
        ch: usize,
        channels: usize,
        frames: usize,
        outputs: StridedBandOutputs<'_>,
    ) {
        let StridedBandOutputs {
            low: out_low,
            mid: out_mid,
            high: out_high,
            peaks,
        } = outputs;
        let center = (self.taps - 1) / 2;
        let hist_len = 2 * center;
        let low_center = kernels.low_half.first().copied().unwrap_or(0.0);
        let high_center = kernels.high_half.first().copied().unwrap_or(0.0);
        let low_side = kernels.low_half.get(1..).unwrap_or(&[]);
        let high_side = kernels.high_half.get(1..).unwrap_or(&[]);
        let shared_pairs = high_side.len().min(low_side.len()).min(center);
        let low_pairs = low_side.len().min(center);

        let mut offset = 0usize;
        while offset < frames {
            let chunk_frames = (frames - offset).min(FIR_CHUNK_FRAMES);
            for f in 0..chunk_frames {
                self.hist[hist_len + f] = in_raw[(offset + f) * channels + ch];
            }

            let mut f = 0usize;
            #[cfg(feature = "simd")]
            {
                use wide::f32x8;
                let low_c_v = f32x8::splat(low_center);
                let high_c_v = f32x8::splat(high_center);
                while f + 8 <= chunk_frames {
                    let base = center + f;
                    let delayed_arr: [f32; 8] =
                        self.hist[base..base + 8].try_into().unwrap_or([0.0; 8]);
                    let delayed_v = f32x8::from_array(delayed_arr);
                    let mut low_v0 = low_c_v * delayed_v;
                    let mut low_v1 = f32x8::ZERO;
                    let mut high_v0 = high_c_v * delayed_v;
                    let mut high_v1 = f32x8::ZERO;

                    let mut d = 1usize;
                    while d < shared_pairs {
                        let o0: [f32; 8] = self.hist[base - d..base - d + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        let n0: [f32; 8] = self.hist[base + d..base + d + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        let p0 = f32x8::from_array(o0) + f32x8::from_array(n0);
                        low_v0 += f32x8::splat(low_side[d - 1]) * p0;
                        high_v0 += f32x8::splat(high_side[d - 1]) * p0;

                        let d1 = d + 1;
                        let o1: [f32; 8] = self.hist[base - d1..base - d1 + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        let n1: [f32; 8] = self.hist[base + d1..base + d1 + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        let p1 = f32x8::from_array(o1) + f32x8::from_array(n1);
                        low_v1 += f32x8::splat(low_side[d1 - 1]) * p1;
                        high_v1 += f32x8::splat(high_side[d1 - 1]) * p1;
                        d += 2;
                    }
                    while d <= shared_pairs {
                        let o0: [f32; 8] = self.hist[base - d..base - d + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        let n0: [f32; 8] = self.hist[base + d..base + d + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        let p0 = f32x8::from_array(o0) + f32x8::from_array(n0);
                        low_v0 += f32x8::splat(low_side[d - 1]) * p0;
                        high_v0 += f32x8::splat(high_side[d - 1]) * p0;
                        d += 1;
                    }

                    let mut low_v2 = f32x8::ZERO;
                    let mut low_v3 = f32x8::ZERO;
                    while d + 3 <= low_pairs {
                        let o0: [f32; 8] = self.hist[base - d..base - d + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        let n0: [f32; 8] = self.hist[base + d..base + d + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        low_v0 += f32x8::splat(low_side[d - 1])
                            * (f32x8::from_array(o0) + f32x8::from_array(n0));

                        let d1 = d + 1;
                        let o1: [f32; 8] = self.hist[base - d1..base - d1 + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        let n1: [f32; 8] = self.hist[base + d1..base + d1 + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        low_v1 += f32x8::splat(low_side[d1 - 1])
                            * (f32x8::from_array(o1) + f32x8::from_array(n1));

                        let d2 = d + 2;
                        let o2: [f32; 8] = self.hist[base - d2..base - d2 + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        let n2: [f32; 8] = self.hist[base + d2..base + d2 + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        low_v2 += f32x8::splat(low_side[d2 - 1])
                            * (f32x8::from_array(o2) + f32x8::from_array(n2));

                        let d3 = d + 3;
                        let o3: [f32; 8] = self.hist[base - d3..base - d3 + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        let n3: [f32; 8] = self.hist[base + d3..base + d3 + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        low_v3 += f32x8::splat(low_side[d3 - 1])
                            * (f32x8::from_array(o3) + f32x8::from_array(n3));
                        d += 4;
                    }
                    while d <= low_pairs {
                        let o0: [f32; 8] = self.hist[base - d..base - d + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        let n0: [f32; 8] = self.hist[base + d..base + d + 8]
                            .try_into()
                            .unwrap_or([0.0; 8]);
                        low_v0 += f32x8::splat(low_side[d - 1])
                            * (f32x8::from_array(o0) + f32x8::from_array(n0));
                        d += 1;
                    }

                    let low_v = (low_v0 + low_v1) + (low_v2 + low_v3);
                    let high_v = high_v0 + high_v1;
                    let mid_v = delayed_v - low_v - high_v;
                    let low_arr = low_v.to_array();
                    let mid_arr = mid_v.to_array();
                    let high_arr = high_v.to_array();

                    for lane in 0..8 {
                        let frame_idx = offset + f + lane;
                        let out_idx = frame_idx * channels + ch;
                        let lv = low_arr[lane];
                        let mv = mid_arr[lane];
                        let hv = high_arr[lane];
                        out_low[out_idx] = lv;
                        out_mid[out_idx] = mv;
                        out_high[out_idx] = hv;
                        let pk = &mut peaks[f + lane];
                        pk[0] = pk[0].max(lv.abs());
                        pk[1] = pk[1].max(mv.abs());
                        pk[2] = pk[2].max(hv.abs());
                    }
                    f += 8;
                }
            }

            #[cfg(not(feature = "simd"))]
            {
                while f + 4 <= chunk_frames {
                    let base = center + f;
                    let d0 = self.hist[base];
                    let d1 = self.hist[base + 1];
                    let d2 = self.hist[base + 2];
                    let d3 = self.hist[base + 3];
                    let (mut l0, mut l1, mut l2, mut l3) = (
                        low_center * d0,
                        low_center * d1,
                        low_center * d2,
                        low_center * d3,
                    );
                    let (mut h0, mut h1, mut h2, mut h3) = (
                        high_center * d0,
                        high_center * d1,
                        high_center * d2,
                        high_center * d3,
                    );

                    for d in 1..=shared_pairs {
                        let lc = low_side[d - 1];
                        let hc = high_side[d - 1];
                        let o = &self.hist[base - d..base - d + 4];
                        let n = &self.hist[base + d..base + d + 4];
                        let (p0, p1, p2, p3) = (o[0] + n[0], o[1] + n[1], o[2] + n[2], o[3] + n[3]);
                        l0 = lc.fast_mul_add(p0, l0);
                        l1 = lc.fast_mul_add(p1, l1);
                        l2 = lc.fast_mul_add(p2, l2);
                        l3 = lc.fast_mul_add(p3, l3);
                        h0 = hc.fast_mul_add(p0, h0);
                        h1 = hc.fast_mul_add(p1, h1);
                        h2 = hc.fast_mul_add(p2, h2);
                        h3 = hc.fast_mul_add(p3, h3);
                    }
                    for d in (shared_pairs + 1)..=low_pairs {
                        let lc = low_side[d - 1];
                        let o = &self.hist[base - d..base - d + 4];
                        let n = &self.hist[base + d..base + d + 4];
                        l0 = lc.fast_mul_add(o[0] + n[0], l0);
                        l1 = lc.fast_mul_add(o[1] + n[1], l1);
                        l2 = lc.fast_mul_add(o[2] + n[2], l2);
                        l3 = lc.fast_mul_add(o[3] + n[3], l3);
                    }

                    let delayed_arr = [d0, d1, d2, d3];
                    let low_arr = [l0, l1, l2, l3];
                    let high_arr = [h0, h1, h2, h3];
                    for lane in 0..4 {
                        let lv = low_arr[lane];
                        let hv = high_arr[lane];
                        let mv = delayed_arr[lane] - lv - hv;
                        let out_idx = (offset + f + lane) * channels + ch;
                        out_low[out_idx] = lv;
                        out_mid[out_idx] = mv;
                        out_high[out_idx] = hv;
                        let pk = &mut peaks[f + lane];
                        pk[0] = pk[0].max(lv.abs());
                        pk[1] = pk[1].max(mv.abs());
                        pk[2] = pk[2].max(hv.abs());
                    }
                    f += 4;
                }
            }

            while f < chunk_frames {
                let base = center + f;
                let delayed = self.hist[base];
                let mut low = low_center * delayed;
                let mut high = high_center * delayed;
                for d in 1..=shared_pairs {
                    let pair = self.hist[base - d] + self.hist[base + d];
                    low += low_side[d - 1] * pair;
                    high += high_side[d - 1] * pair;
                }
                for d in (shared_pairs + 1)..=low_pairs {
                    let pair = self.hist[base - d] + self.hist[base + d];
                    low += low_side[d - 1] * pair;
                }
                let mid = delayed - low - high;
                let frame_idx = offset + f;
                let out_idx = frame_idx * channels + ch;
                out_low[out_idx] = low;
                out_mid[out_idx] = mid;
                out_high[out_idx] = high;
                let pk = &mut peaks[f];
                pk[0] = pk[0].max(low.abs());
                pk[1] = pk[1].max(mid.abs());
                pk[2] = pk[2].max(high.abs());
                f += 1;
            }

            if hist_len > 0 {
                self.hist
                    .copy_within(chunk_frames..chunk_frames + hist_len, 0);
            }
            self.silent_frames = 0;
            offset += chunk_frames;
        }
    }
}
