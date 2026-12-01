//! Zoom-LOD signed stereo `MipmapWaveformPyramid` projection for timeline audio clips (`M39.3`).

use alloc::{string::String, vec::Vec};

use audio_engine::dsp::waveform_pyramid::{MipmapWaveformPyramid, WaveformPyramidBucket};
use serde::{Deserialize, Serialize};

use crate::runtime::SampleBuffer;

/// Signed stereo min/max peak summary for one mipmap pyramid bucket.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SignedStereoPeakBucket {
    pub min_l: f32,
    pub max_l: f32,
    pub min_r: f32,
    pub max_r: f32,
}

/// Multi-LOD zoomable signed stereo waveform pyramid derived directly from
/// [`MipmapWaveformPyramid`] (`1:16`, `1:256`, `1:4096`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompactClipWaveformPyramid {
    pub sample_rate: f32,
    pub total_frames: usize,
    pub channels: usize,
    pub duration_secs: f64,
    pub detail_16: Vec<SignedStereoPeakBucket>,
    pub mid_256: Vec<SignedStereoPeakBucket>,
    pub overview_4096: Vec<SignedStereoPeakBucket>,
}

#[cfg(feature = "std")]
fn lookup_or_insert_pyramid_cache(
    buf: &SampleBuffer,
    channels: usize,
    sample_rate: f32,
) -> CompactClipWaveformPyramid {
    const MAX_PYRAMID_CACHE_ENTRIES: usize = 64;
    std::thread_local! {
        static PYRAMID_CACHE: core::cell::RefCell<
            alloc::collections::VecDeque<(u64, usize, CompactClipWaveformPyramid)>
        > = const { core::cell::RefCell::new(alloc::collections::VecDeque::new()) };
    }
    let key = compute_pcm_cache_key(&buf.data, channels, sample_rate);
    if let Some(hit) = PYRAMID_CACHE.with(|cell| {
        cell.borrow()
            .iter()
            .find(|(k, len, _)| *k == key && *len == buf.data.len())
            .map(|(_, _, pyr)| pyr.clone())
    }) {
        return hit;
    }
    let built = CompactClipWaveformPyramid::from_interleaved_pcm(&buf.data, channels, sample_rate);
    PYRAMID_CACHE.with(|cell| {
        let mut q = cell.borrow_mut();
        if q.len() >= MAX_PYRAMID_CACHE_ENTRIES {
            q.pop_front();
        }
        q.push_back((key, buf.data.len(), built.clone()));
    });
    built
}

#[cfg(feature = "std")]
fn compute_pcm_cache_key(samples: &[f32], channels: usize, sample_rate: f32) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    const MAX_SAMPLED_POINTS: usize = 512;

    let mut hash = FNV_OFFSET_BASIS;
    for chunk in [
        samples.len() as u64,
        channels as u64,
        u64::from(sample_rate.to_bits()),
    ] {
        hash ^= chunk;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    if samples.is_empty() {
        return hash;
    }
    let step = (samples.len() / MAX_SAMPLED_POINTS).max(1);
    let mut idx = 0usize;
    while idx < samples.len() {
        hash ^= u64::from(samples[idx].to_bits());
        hash = hash.wrapping_mul(FNV_PRIME);
        idx += step;
    }
    if let Some(&last) = samples.last() {
        hash ^= u64::from(last.to_bits());
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn pair_channel_buckets(
    left: &[WaveformPyramidBucket],
    right: &[WaveformPyramidBucket],
) -> Vec<SignedStereoPeakBucket> {
    let len = left.len();
    let mut out = Vec::with_capacity(len);
    for (idx, lb) in left.iter().enumerate() {
        let rb = right.get(idx).unwrap_or(lb);
        out.push(SignedStereoPeakBucket {
            min_l: lb.min_peak,
            max_l: lb.max_peak,
            min_r: rb.min_peak,
            max_r: rb.max_peak,
        });
    }
    out
}

impl CompactClipWaveformPyramid {
    /// Projects an engine [`MipmapWaveformPyramid`] into compact signed stereo LOD arrays.
    #[must_use]
    pub fn from_mipmap_pyramid(pyramid: &MipmapWaveformPyramid) -> Self {
        let channels = pyramid.channels.len().max(1);
        let sr = pyramid.sample_rate.max(1.0);
        let duration_secs = (pyramid.total_frames as f64) / f64::from(sr);
        let Some(left_ch) = pyramid.channels.first() else {
            return Self {
                sample_rate: sr,
                total_frames: pyramid.total_frames,
                channels,
                duration_secs,
                detail_16: Vec::new(),
                mid_256: Vec::new(),
                overview_4096: Vec::new(),
            };
        };
        let right_ch = pyramid.channels.get(1).unwrap_or(left_ch);
        Self {
            sample_rate: sr,
            total_frames: pyramid.total_frames,
            channels,
            duration_secs,
            detail_16: pair_channel_buckets(&left_ch.level1_16, &right_ch.level1_16),
            mid_256: pair_channel_buckets(&left_ch.level2_256, &right_ch.level2_256),
            overview_4096: pair_channel_buckets(&left_ch.level3_4096, &right_ch.level3_4096),
        }
    }

    /// Builds a [`CompactClipWaveformPyramid`] directly from interleaved PCM frames.
    #[must_use]
    pub fn from_interleaved_pcm(interleaved: &[f32], channels: usize, sample_rate: f32) -> Self {
        let mipmap = MipmapWaveformPyramid::build_from_interleaved(
            interleaved,
            channels.max(1),
            sample_rate.max(1.0),
        );
        Self::from_mipmap_pyramid(&mipmap)
    }

    /// Builds or retrieves a cached [`CompactClipWaveformPyramid`] for a decoded [`SampleBuffer`].
    #[must_use]
    pub fn from_sample_buffer(buf: &SampleBuffer) -> Self {
        let channels = buf.channels.max(1);
        let sample_rate = buf.sample_rate.max(1.0);
        #[cfg(feature = "std")]
        {
            lookup_or_insert_pyramid_cache(buf, channels, sample_rate)
        }
        #[cfg(not(feature = "std"))]
        {
            Self::from_interleaved_pcm(&buf.data, channels, sample_rate)
        }
    }

    /// Selects the optimal LOD bucket slice for a `samples_per_pixel` horizontal zoom ratio.
    #[must_use]
    pub fn select_level_for_zoom(&self, samples_per_pixel: f32) -> &[SignedStereoPeakBucket] {
        match MipmapWaveformPyramid::select_level_for_zoom(samples_per_pixel) {
            3 if !self.overview_4096.is_empty() => &self.overview_4096,
            2 | 3 if !self.mid_256.is_empty() => &self.mid_256,
            _ if !self.detail_16.is_empty() => &self.detail_16,
            _ if !self.mid_256.is_empty() => &self.mid_256,
            _ => &self.overview_4096,
        }
    }

    /// Downsamples the pyramid into a compact magnitude peak array (`<= max_bins`) for legacy
    /// `StudioArrangementClipState::waveform_peaks` consumers.
    #[must_use]
    pub fn magnitude_overview(&self, max_bins: usize) -> Vec<f64> {
        let src = if !self.mid_256.is_empty() {
            &self.mid_256
        } else if !self.detail_16.is_empty() {
            &self.detail_16
        } else {
            &self.overview_4096
        };
        if src.is_empty() || max_bins == 0 {
            return Vec::new();
        }
        let bins = src.len().min(max_bins);
        let mut out = Vec::with_capacity(bins);
        for b in 0..bins {
            let start = (b * src.len()) / bins;
            let end = (((b + 1) * src.len()) / bins).max(start + 1).min(src.len());
            let mut peak = 0.0_f32;
            for bucket in &src[start..end] {
                let mag = bucket
                    .min_l
                    .abs()
                    .max(bucket.max_l.abs())
                    .max(bucket.min_r.abs())
                    .max(bucket.max_r.abs());
                if mag > peak {
                    peak = mag;
                }
            }
            out.push(f64::from(peak.clamp(0.0, 1.0)));
        }
        out
    }
}

/// Parses a `Tona` `pitch:` value (e.g. `"+3semitones"`, `"-2st"`, `"+1.5"`) into semitones.
#[must_use]
pub fn parse_pitch_semitones(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    let num_str: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(*c, '+' | '-' | '.'))
        .collect();
    if num_str.is_empty() {
        return None;
    }
    match num_str.parse::<f64>() {
        Ok(val) if val.is_finite() => Some(val.clamp(-48.0, 48.0)),
        Ok(_) => None,
        Err(err) => {
            tracing::debug!(raw, error = %err, "Failed to parse clip pitch semitones");
            None
        }
    }
}

/// Looks up a decoded [`SampleBuffer`] from any key-value bank using normalized sample path keys.
#[must_use]
pub fn lookup_sample_buffer<'a, F>(sample_path: &str, mut get: F) -> Option<&'a SampleBuffer>
where
    F: FnMut(&str) -> Option<&'a SampleBuffer>,
{
    let raw = sample_path.trim().trim_matches('"');
    if raw.is_empty() {
        return None;
    }
    if let Some(hit) = get(raw) {
        return Some(hit);
    }
    let lower = raw.to_ascii_lowercase();
    if let Some(hit) = get(&lower) {
        return Some(hit);
    }
    for prefix in ["samples/", "audio/", "./"] {
        if let Some(stripped) = lower.strip_prefix(prefix)
            && let Some(hit) = get(stripped)
        {
            return Some(hit);
        }
    }
    if let Some(base) = lower.rsplit(['/', '\\']).next()
        && !base.is_empty()
        && let Some(hit) = get(base)
    {
        return Some(hit);
    }
    None
}
