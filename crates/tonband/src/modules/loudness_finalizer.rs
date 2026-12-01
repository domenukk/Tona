//! Static programme-loudness finalizer: one gain plus a true-peak ceiling, latency aligned.
//!
//! Once a programme's integrated loudness is known — measured by a first offline pass, or
//! taken from an earlier render of a live set — the most transparent way to hit a loudness
//! target is ONE static gain (`target - measured`), with the [`TruePeakMaximizerNode`]
//! catching only the peaks that the gain pushes over the ceiling. Section-to-section
//! dynamics stay exactly as composed.
//!
//! [`crate::modules::loudness_finalizer::LoudnessFinalizer`] hides the maximizer's look-ahead: the first
//! [`crate::modules::loudness_finalizer::LoudnessFinalizer::latency_frames`] processed frames are
//! dropped and [`crate::modules::loudness_finalizer::LoudnessFinalizer::finish`] flushes the tail, so exactly as
//! many frames come out as went in, sample-aligned with the input. `#![no_std]`, constant
//! memory, usable from any streaming consumer.

use alloc::vec::Vec;

use super::true_peak_maximizer::{MAXIMIZER_CEILING_DBTP, TruePeakMaximizerNode};

/// Ceiling a finalized programme is limited to (dBTP).
pub const FINALIZER_CEILING_DBTP: f32 = MAXIMIZER_CEILING_DBTP;

/// Static gain (dB) that moves a programme measured at `measured_lufs` to `target_lufs`.
#[must_use]
pub fn programme_gain_db(measured_lufs: f32, target_lufs: f32) -> f32 {
    target_lufs - measured_lufs
}

/// Streaming static-gain + true-peak finalizer with hidden look-ahead latency.
#[derive(Debug)]
pub struct LoudnessFinalizer {
    maximizer: TruePeakMaximizerNode,
    channels: usize,
    sample_rate: f32,
    /// Leading processed frames still to drop (look-ahead latency).
    frames_to_skip: usize,
    /// Whether the look-ahead tail was already flushed.
    finished: bool,
    /// Lowest maximizer gain (linear) seen so far.
    deepest_gain: f32,
    tail: Vec<f32>,
}

impl LoudnessFinalizer {
    /// Creates a finalizer applying `gain_db` to `channels` interleaved channels and limiting
    /// to [`FINALIZER_CEILING_DBTP`].
    #[must_use]
    pub fn new(sample_rate: f32, channels: usize, gain_db: f32) -> Self {
        let mut maximizer = TruePeakMaximizerNode::default();
        maximizer.drive = gain_db;
        maximizer.ceiling = FINALIZER_CEILING_DBTP;
        maximizer.activate(sample_rate, 0);
        let latency = maximizer.latency_samples() as usize;
        Self {
            maximizer,
            channels: channels.max(1),
            sample_rate,
            frames_to_skip: latency,
            finished: false,
            deepest_gain: 1.0,
            tail: Vec::new(),
        }
    }

    /// Static gain applied (dB).
    #[must_use]
    pub const fn gain_db(&self) -> f32 {
        self.maximizer.drive
    }

    /// Look-ahead latency hidden by the finalizer, in frames.
    #[must_use]
    pub fn latency_frames(&self) -> usize {
        self.maximizer.latency_samples() as usize
    }

    /// Deepest true-peak gain reduction applied so far (dB, `<= 0`).
    #[must_use]
    pub fn deepest_limiting_db(&self) -> f32 {
        20.0 * libm::log10f(self.deepest_gain.max(f32::MIN_POSITIVE))
    }

    /// Processes an interleaved block in place and returns its finished part: the block
    /// minus any look-ahead frames still being dropped.
    pub fn process<'a>(&mut self, block: &'a mut [f32]) -> &'a [f32] {
        let frames = block.len() / self.channels;
        self.run(block, frames)
    }

    /// Flushes the look-ahead and returns the remaining finished frames, so the total output
    /// equals the total input. Later calls return nothing.
    pub fn finish(&mut self) -> &[f32] {
        if self.finished {
            return &[];
        }
        self.finished = true;
        let latency = self.latency_frames();
        let mut tail = core::mem::take(&mut self.tail);
        tail.clear();
        tail.resize(latency * self.channels, 0.0);
        // The frames still to skip are exactly the look-ahead that never received input, so
        // the flush returns `min(latency, frames processed)` frames.
        let finished_start = tail.len() - self.run(&mut tail, latency).len();
        self.tail = tail;
        &self.tail[finished_start..]
    }

    fn run<'a>(&mut self, block: &'a mut [f32], frames: usize) -> &'a [f32] {
        let _denormal_guard = crate::dsp::denormal::ScopedFlushDenormal::new();
        self.maximizer
            .process_in_place(block, self.channels, frames, self.sample_rate);
        self.deepest_gain = self
            .deepest_gain
            .min(self.maximizer.current_gain_reduction());
        let skipped = self.frames_to_skip.min(frames);
        self.frames_to_skip -= skipped;
        &block[skipped * self.channels..frames * self.channels]
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    const SAMPLE_RATE: f32 = 44_100.0;
    const CHANNELS: usize = 2;
    const TONE_HZ: f32 = 220.0;
    const TONE_AMPLITUDE: f32 = 0.1;
    const GAIN_DB: f32 = 6.0;
    const BLOCK_FRAMES: usize = 1_000;
    const SAMPLE_TOLERANCE: f32 = 1e-5;

    fn stereo_tone(frames: usize, amplitude: f32) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let s = amplitude
                    * libm::sinf(core::f32::consts::TAU * TONE_HZ * i as f32 / SAMPLE_RATE);
                [s, -s]
            })
            .collect()
    }

    fn finalize_in_blocks(finalizer: &mut LoudnessFinalizer, input: &[f32]) -> Vec<f32> {
        let mut output = Vec::with_capacity(input.len());
        for block in input.chunks(BLOCK_FRAMES * CHANNELS) {
            let mut block = block.to_vec();
            output.extend_from_slice(finalizer.process(&mut block));
        }
        output.extend_from_slice(finalizer.finish());
        output
    }

    #[test]
    fn programme_gain_moves_measured_loudness_to_target() {
        assert!((programme_gain_db(-15.6, -12.0) - 3.6).abs() < 1e-5);
    }

    #[test]
    fn applies_static_gain_sample_aligned_without_limiting() {
        let input = stereo_tone(150_000, TONE_AMPLITUDE);
        let mut finalizer = LoudnessFinalizer::new(SAMPLE_RATE, CHANNELS, GAIN_DB);
        let output = finalize_in_blocks(&mut finalizer, &input);
        assert_eq!(output.len(), input.len(), "frame count must be preserved");
        assert!(finalizer.deepest_limiting_db().abs() < 1e-3);
        let linear = libm::powf(10.0, GAIN_DB / 20.0);
        for (index, (&out, &inp)) in output.iter().zip(&input).enumerate() {
            assert!(
                (out - inp * linear).abs() < SAMPLE_TOLERANCE,
                "sample {index}: {out} vs {inp}"
            );
        }
    }

    #[test]
    fn hot_programme_is_limited_to_the_ceiling() {
        let input = stereo_tone(44_100, 0.9);
        let mut finalizer = LoudnessFinalizer::new(SAMPLE_RATE, CHANNELS, GAIN_DB);
        let output = finalize_in_blocks(&mut finalizer, &input);
        let ceiling = libm::powf(10.0, FINALIZER_CEILING_DBTP / 20.0);
        let peak = output.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
        assert!(
            peak <= ceiling + SAMPLE_TOLERANCE,
            "peak {peak} over ceiling {ceiling}"
        );
        assert!(finalizer.deepest_limiting_db() < -GAIN_DB);
    }

    #[test]
    fn programme_shorter_than_latency_keeps_its_length() {
        let mut finalizer = LoudnessFinalizer::new(SAMPLE_RATE, CHANNELS, 0.0);
        let short_frames = finalizer.latency_frames() / 2;
        let input = stereo_tone(short_frames, TONE_AMPLITUDE);
        let output = finalize_in_blocks(&mut finalizer, &input);
        assert_eq!(output.len(), input.len());
        for (&out, &inp) in output.iter().zip(&input) {
            assert!((out - inp).abs() < SAMPLE_TOLERANCE);
        }
    }

    #[test]
    fn empty_programme_emits_nothing() {
        let mut finalizer = LoudnessFinalizer::new(SAMPLE_RATE, CHANNELS, GAIN_DB);
        assert_eq!(finalizer.finish().len(), 0);
        let mut empty = vec![];
        assert_eq!(finalizer.process(&mut empty).len(), 0);
    }
}
