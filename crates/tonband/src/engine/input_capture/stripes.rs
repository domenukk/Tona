//! Incremental bounded live peak stripes for zero-stutter recording waveform rendering (`Wave 4B`).
//!
//! Accumulates `(min, max)` sample peaks per [`RECORDING_STRIPE_FRAMES`] (`256`) frames
//! incrementally during live capture, folding adjacent stripe pairs whenever the stripe count
//! reaches [`MAX_LIVE_PREVIEW_STRIPES`] (`4096`) so memory stays strictly O(1).

use alloc::{vec, vec::Vec};

/// Default number of audio frames aggregated into each waveform peak stripe before folding.
pub const RECORDING_STRIPE_FRAMES: usize = 256;

/// Maximum number of live preview stripes retained per channel before adjacent pair-folding.
pub const MAX_LIVE_PREVIEW_STRIPES: usize = 4096;

/// Minimum allowed channel count for a [`RecordingPeakStripes`] accumulator.
const MIN_STRIPE_CHANNELS: usize = 1;

/// Minimum frames per stripe allowed when constructing custom limits.
const MIN_FRAMES_PER_STRIPE: usize = 1;

/// Minimum stripe cap allowed when constructing custom limits.
const MIN_MAX_STRIPES: usize = 2;

/// Minimum/maximum sample amplitude bin for one recording waveform stripe.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeakStripeBin {
    /// Minimum finite sample amplitude observed in this bin.
    pub min: f32,
    /// Maximum finite sample amplitude observed in this bin.
    pub max: f32,
}

impl PeakStripeBin {
    /// Creates a new bin initialized from a single sample.
    #[inline]
    #[must_use]
    pub const fn new(sample: f32) -> Self {
        Self {
            min: sample,
            max: sample,
        }
    }

    /// Updates this bin in place to include `sample`.
    #[inline]
    pub const fn include_sample(&mut self, sample: f32) {
        if sample < self.min {
            self.min = sample;
        }
        if sample > self.max {
            self.max = sample;
        }
    }

    /// Merges two adjacent bins into a single combined min/max bin.
    #[inline]
    #[must_use]
    pub const fn merged(self, other: Self) -> Self {
        let min = if self.min < other.min {
            self.min
        } else {
            other.min
        };
        let max = if self.max > other.max {
            self.max
        } else {
            other.max
        };
        Self { min, max }
    }
}

/// Sanitizes non-finite input samples to silence before peak accumulation.
#[inline]
#[must_use]
const fn sanitize_peak_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

/// Bounded incremental min/max waveform peak accumulator for live audio recording.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingPeakStripes {
    channels: usize,
    initial_frames_per_stripe: usize,
    frames_per_stripe: usize,
    max_stripes: usize,
    total_frames: u64,
    frames_in_current_stripe: usize,
    stripes: Vec<Vec<PeakStripeBin>>,
}

impl RecordingPeakStripes {
    /// Creates a new live peak stripe accumulator with canonical defaults
    /// (`256` frames/stripe, `4096` max stripes per channel).
    #[must_use]
    pub fn new(channels: usize) -> Self {
        Self::with_limits(channels, RECORDING_STRIPE_FRAMES, MAX_LIVE_PREVIEW_STRIPES)
    }

    /// Creates a new live peak stripe accumulator with explicit stripe width and capacity limits.
    #[must_use]
    pub fn with_limits(
        channels: usize,
        initial_frames_per_stripe: usize,
        max_stripes: usize,
    ) -> Self {
        let ch = channels.max(MIN_STRIPE_CHANNELS);
        let init_width = initial_frames_per_stripe.max(MIN_FRAMES_PER_STRIPE);
        let cap = max_stripes.max(MIN_MAX_STRIPES);
        Self {
            channels: ch,
            initial_frames_per_stripe: init_width,
            frames_per_stripe: init_width,
            max_stripes: cap,
            total_frames: 0,
            frames_in_current_stripe: 0,
            stripes: vec![Vec::new(); ch],
        }
    }

    /// Resets accumulated stripes for a new take while preserving allocated buffer capacities.
    pub fn reset(&mut self) {
        self.frames_per_stripe = self.initial_frames_per_stripe;
        self.total_frames = 0;
        self.frames_in_current_stripe = 0;
        for ch_stripes in &mut self.stripes {
            ch_stripes.clear();
        }
    }

    /// Number of interleaved audio channels tracked by this accumulator.
    #[inline]
    #[must_use]
    pub const fn channels(&self) -> usize {
        self.channels
    }

    /// Current number of source frames represented by each stripe bin (doubles on pair-folding).
    #[inline]
    #[must_use]
    pub const fn frames_per_stripe(&self) -> usize {
        self.frames_per_stripe
    }

    /// Maximum stripe count per channel before adjacent pair-folding triggers.
    #[inline]
    #[must_use]
    pub const fn max_stripes(&self) -> usize {
        self.max_stripes
    }

    /// Total number of audio frames accumulated into the current take.
    #[inline]
    #[must_use]
    pub const fn total_frames(&self) -> u64 {
        self.total_frames
    }

    /// Number of currently stored stripe bins per channel (`<= max_stripes`).
    #[inline]
    #[must_use]
    pub fn stripe_count(&self) -> usize {
        self.stripes.first().map_or(0, Vec::len)
    }

    /// Whether zero frames have been accumulated yet.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.total_frames == 0
    }

    /// Returns the accumulated peak stripe bins for `channel`, if in range.
    #[inline]
    #[must_use]
    pub fn channel_stripes(&self, channel: usize) -> Option<&[PeakStripeBin]> {
        self.stripes.get(channel).map(Vec::as_slice)
    }

    /// Returns all per-channel stripe bin vectors.
    #[inline]
    #[must_use]
    pub fn all_stripes(&self) -> &[Vec<PeakStripeBin>] {
        &self.stripes
    }

    /// Accumulates an interleaved PCM slice into the peak stripes incrementally.
    pub fn push_interleaved(&mut self, samples: &[f32]) {
        let ch = self.channels;
        for frame in samples.chunks_exact(ch) {
            if self.frames_in_current_stripe == 0 {
                if self.stripe_count() >= self.max_stripes {
                    self.fold_pairs();
                }
                if self.frames_in_current_stripe == 0 {
                    for (channel_idx, &raw_sample) in frame.iter().enumerate() {
                        let sample = sanitize_peak_sample(raw_sample);
                        self.stripes[channel_idx].push(PeakStripeBin::new(sample));
                    }
                } else {
                    self.include_frame_into_last_stripe(frame);
                }
            } else {
                self.include_frame_into_last_stripe(frame);
            }

            self.frames_in_current_stripe += 1;
            if self.frames_in_current_stripe >= self.frames_per_stripe {
                self.frames_in_current_stripe = 0;
            }
            self.total_frames = self.total_frames.saturating_add(1);
        }
    }

    /// Updates the currently open bin on every channel with one interleaved frame.
    fn include_frame_into_last_stripe(&mut self, frame: &[f32]) {
        for (channel_idx, &raw_sample) in frame.iter().enumerate() {
            let sample = sanitize_peak_sample(raw_sample);
            if let Some(last) = self.stripes[channel_idx].last_mut() {
                last.include_sample(sample);
            }
        }
    }

    /// Folds adjacent stripe pairs across every channel and doubles `frames_per_stripe`.
    fn fold_pairs(&mut self) {
        let old_len = self.stripe_count();
        if old_len < MIN_MAX_STRIPES {
            return;
        }
        let had_odd_tail = (old_len & 1) != 0;
        let old_width = self.frames_per_stripe;
        let new_len = old_len.div_ceil(2);

        for ch_stripes in &mut self.stripes {
            for pair_idx in 0..(old_len / 2) {
                let left = ch_stripes[pair_idx * 2];
                let right = ch_stripes[pair_idx * 2 + 1];
                ch_stripes[pair_idx] = left.merged(right);
            }
            if had_odd_tail {
                ch_stripes[new_len - 1] = ch_stripes[old_len - 1];
            }
            ch_stripes.truncate(new_len);
        }

        self.frames_per_stripe = old_width.saturating_mul(2);
        self.frames_in_current_stripe = if had_odd_tail { old_width } else { 0 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_peak_stripes_exact_bin_min_max_per_channel() {
        let mut stripes = RecordingPeakStripes::new(2);
        let mut block = vec![0.0_f32; RECORDING_STRIPE_FRAMES * 2];
        block[0] = -0.75;
        block[1] = 0.25;
        block[20] = 0.85;
        block[21] = -0.40;

        stripes.push_interleaved(&block);

        assert_eq!(stripes.total_frames(), RECORDING_STRIPE_FRAMES as u64);
        assert_eq!(stripes.stripe_count(), 1);
        assert_eq!(stripes.frames_per_stripe(), RECORDING_STRIPE_FRAMES);

        let left = stripes.channel_stripes(0).expect("left channel exists");
        let right = stripes.channel_stripes(1).expect("right channel exists");
        assert!((left[0].min - (-0.75)).abs() < f32::EPSILON);
        assert!((left[0].max - 0.85).abs() < f32::EPSILON);
        assert!((right[0].min - (-0.40)).abs() < f32::EPSILON);
        assert!((right[0].max - 0.25).abs() < f32::EPSILON);
    }

    #[test]
    fn test_peak_stripes_folds_pairs_cleanly_at_max_limit() {
        let mut stripes = RecordingPeakStripes::with_limits(1, 4, 4);
        // Push 5 full stripes (20 frames); stripe #5 triggers folding of 4 -> 2 (width 4 -> 8)
        let samples: [f32; 20] = [
            -0.2, 0.1, 0.3, -0.1, // stripe 0: [-0.2, 0.3]
            -0.9, 0.2, 0.4, 0.0, // stripe 1: [-0.9, 0.4] -> pair (0,1): [-0.9, 0.4]
            0.1, 0.5, 0.2, -0.3, // stripe 2: [-0.3, 0.5]
            0.0, 0.8, -0.4, 0.2, // stripe 3: [-0.4, 0.8] -> pair (2,3): [-0.4, 0.8]
            -0.6, 0.7, 0.0, 0.1, // stripe 4 (new width 8, 4 frames in): [-0.6, 0.7]
        ];
        stripes.push_interleaved(&samples);

        assert_eq!(stripes.total_frames(), 20);
        assert_eq!(stripes.frames_per_stripe(), 8);
        assert_eq!(stripes.stripe_count(), 3);

        let bins = stripes.channel_stripes(0).expect("mono channel exists");
        assert!((bins[0].min - (-0.9)).abs() < f32::EPSILON);
        assert!((bins[0].max - 0.4).abs() < f32::EPSILON);
        assert!((bins[1].min - (-0.4)).abs() < f32::EPSILON);
        assert!((bins[1].max - 0.8).abs() < f32::EPSILON);
        assert!((bins[2].min - (-0.6)).abs() < f32::EPSILON);
        assert!((bins[2].max - 0.7).abs() < f32::EPSILON);
    }
}
