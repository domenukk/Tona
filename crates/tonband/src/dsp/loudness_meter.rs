//! Constant-memory ITU-R BS.1770-4 / EBU R128 loudness meter for live and offline use.
//!
//! [`crate::dsp::loudness_meter::LoudnessMeter`] K-weights every channel, sums the channel-weighted energy into 100 ms
//! hops, and derives from them:
//!
//! * **momentary** loudness — sliding 400 ms window, refreshed every hop;
//! * **short-term** loudness — sliding 3 s window, refreshed every hop;
//! * **integrated** (programme) loudness — two-stage gated mean of all 400 ms blocks;
//! * **loudness range** — EBU Tech 3342 spread of the short-term blocks.
//!
//! Gating runs on [`crate::dsp::loudness_histogram::LoudnessHistogram`]s, so memory stays fixed for any programme length and
//! readings are available at every hop. That makes one implementation serve the master bus
//! normalizer, the in-graph LUFS meter and offline master analysis.

use alloc::{vec, vec::Vec};

use crate::dsp::{
    k_weighting::KWeightingFilter,
    loudness_histogram::{LoudnessHistogram, energy_to_lufs, energy_to_lufs_f32},
};

/// Gating-block hop (100 ms, i.e. 75 % overlap of the 400 ms blocks).
pub const LOUDNESS_HOP_SECS: f64 = 0.1;
/// Single-precision gating-block hop duration (`100 ms`) avoiding `f64` conversion on Cortex-M33.
const LOUDNESS_HOP_SECS_F32: f32 = 0.1;
/// Hops per 400 ms momentary / gating block.
pub const MOMENTARY_BLOCK_HOPS: usize = 4;
/// Hops per 3 s short-term block.
pub const SHORT_TERM_BLOCK_HOPS: usize = 30;
/// BS.1770 relative gate for integrated loudness (LU below the absolute-gated mean).
pub const INTEGRATED_RELATIVE_GATE_LU: f64 = -10.0;
/// BS.1770 relative gate for integrated loudness in single precision (LU).
const INTEGRATED_RELATIVE_GATE_LU_F32: f32 = -10.0;
/// EBU Tech 3342 relative gate for loudness range (LU).
pub const LRA_RELATIVE_GATE_LU: f64 = -20.0;
/// EBU Tech 3342 lower loudness-range percentile.
pub const LRA_LOW_PERCENTILE: f64 = 0.10;
/// EBU Tech 3342 upper loudness-range percentile.
pub const LRA_HIGH_PERCENTILE: f64 = 0.95;
/// Leading channels (left, right) carry unity weight; further channels are treated as
/// surrounds, matching the engine's stereo-first channel layout.
const FRONT_CHANNELS: usize = 2;
/// BS.1770 surround channel weight (+1.5 dB) in single precision for per-sample block accumulation.
const SURROUND_CHANNEL_WEIGHT_F32: f32 = 1.41;
/// Sub-hop `f32` accumulation cadence (power of two) keeping summation order independent of caller block size.
const ENERGY_ACCUM_FRAMES: usize = 64;
/// Bitmask for [`ENERGY_ACCUM_FRAMES`].
const ENERGY_ACCUM_MASK: usize = ENERGY_ACCUM_FRAMES - 1;
/// Minimum zero-input frames before checking K-weighting biquad decay completion.
const SILENT_SETTLE_MIN_FRAMES: usize = 256;
/// Consecutive zero-input frames below [`SILENT_DECAY_EPSILON`] confirming both biquad stages have settled.
const SILENT_SETTLE_CONSEC_FRAMES: u8 = 8;
/// Output amplitude threshold (`-240 dBFS`) below which K-weighting biquads are settled.
const SILENT_DECAY_EPSILON: f32 = 1.0e-12;

/// BS.1770 channel weight of interleaved channel `channel` in single precision.
#[inline(always)]
const fn channel_weight_f32(channel: usize) -> f32 {
    if channel < FRONT_CHANNELS {
        1.0
    } else {
        SURROUND_CHANNEL_WEIGHT_F32
    }
}

/// Snapshot of every loudness reading of a [`LoudnessMeter`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoudnessReport {
    /// Gated programme loudness (LUFS); `None` until a block passes the absolute gate.
    pub integrated_lufs: Option<f64>,
    /// Latest 400 ms loudness (LUFS); `None` before the first block or in silence.
    pub momentary_lufs: Option<f64>,
    /// Latest 3 s loudness (LUFS); `None` before the first block or in silence.
    pub short_term_lufs: Option<f64>,
    /// Loudest momentary block so far (LUFS).
    pub max_momentary_lufs: Option<f64>,
    /// Loudest short-term block so far (LUFS).
    pub max_short_term_lufs: Option<f64>,
    /// EBU Tech 3342 loudness range (LU).
    pub loudness_range_lu: f64,
}

/// Streaming multichannel BS.1770 loudness meter with constant memory.
#[derive(Debug, Clone)]
pub struct LoudnessMeter {
    filters: Vec<KWeightingFilter>,
    sample_rate: f32,
    hop_frames: usize,
    frames_in_hop: usize,
    subhop_energy_f32: f32,
    hop_energy_f32: f32,
    hop_energy_comp_f32: f32,
    filters_settled: bool,
    silent_frames_run: usize,
    quiet_output_run: u8,
    /// Mean energy of the newest [`SHORT_TERM_BLOCK_HOPS`] hops (ring buffer).
    recent_hops: [f32; SHORT_TERM_BLOCK_HOPS],
    newest_hop: usize,
    completed_hops: u64,
    momentary_blocks: LoudnessHistogram,
    short_term_blocks: LoudnessHistogram,
    momentary_energy: Option<f32>,
    short_term_energy: Option<f32>,
    max_momentary_energy: Option<f32>,
    max_short_term_energy: Option<f32>,
}

impl LoudnessMeter {
    /// Creates a meter for `channels` interleaved channels at `sample_rate` Hz.
    #[must_use]
    pub fn new(sample_rate: f32, channels: usize) -> Self {
        Self {
            filters: vec![KWeightingFilter::new(sample_rate); channels.max(1)],
            sample_rate,
            hop_frames: hop_frames(sample_rate),
            frames_in_hop: 0,
            subhop_energy_f32: 0.0,
            hop_energy_f32: 0.0,
            hop_energy_comp_f32: 0.0,
            filters_settled: true,
            silent_frames_run: SILENT_SETTLE_MIN_FRAMES,
            quiet_output_run: SILENT_SETTLE_CONSEC_FRAMES,
            recent_hops: [0.0; SHORT_TERM_BLOCK_HOPS],
            newest_hop: 0,
            completed_hops: 0,
            momentary_blocks: LoudnessHistogram::new(),
            short_term_blocks: LoudnessHistogram::new(),
            momentary_energy: None,
            short_term_energy: None,
            max_momentary_energy: None,
            max_short_term_energy: None,
        }
    }

    /// Interleaved channel count.
    #[must_use]
    pub const fn channels(&self) -> usize {
        self.filters.len()
    }

    /// Re-tunes the K-weighting and hop length for a new sample rate (history is kept).
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate == self.sample_rate {
            return;
        }
        for filter in &mut self.filters {
            filter.set_sample_rate(sample_rate);
        }
        self.sample_rate = sample_rate;
        self.hop_frames = hop_frames(sample_rate);
    }

    /// Forgets the programme: filters, windows, histograms and maxima.
    pub fn reset(&mut self) {
        for filter in &mut self.filters {
            filter.reset();
        }
        self.frames_in_hop = 0;
        self.subhop_energy_f32 = 0.0;
        self.hop_energy_f32 = 0.0;
        self.hop_energy_comp_f32 = 0.0;
        self.filters_settled = true;
        self.silent_frames_run = SILENT_SETTLE_MIN_FRAMES;
        self.quiet_output_run = SILENT_SETTLE_CONSEC_FRAMES;
        self.recent_hops = [0.0; SHORT_TERM_BLOCK_HOPS];
        self.newest_hop = 0;
        self.completed_hops = 0;
        self.momentary_blocks.reset();
        self.short_term_blocks.reset();
        self.momentary_energy = None;
        self.short_term_energy = None;
        self.max_momentary_energy = None;
        self.max_short_term_energy = None;
    }

    /// Flushes the accumulated 64-frame `f32` sub-hop into the Kahan-compensated hop total.
    #[inline]
    fn flush_subhop_to_hop(&mut self) {
        let y = self.subhop_energy_f32 - self.hop_energy_comp_f32;
        let t = self.hop_energy_f32 + y;
        self.hop_energy_comp_f32 = (t - self.hop_energy_f32) - y;
        self.hop_energy_f32 = t;
        self.subhop_energy_f32 = 0.0;
    }

    /// Measures one frame (`frame.len()` must equal [`Self::channels`]); returns `true` when
    /// the frame completed a 100 ms hop and the readings were refreshed.
    #[inline]
    pub fn push_frame(&mut self, frame: &[f32]) -> bool {
        self.push_scaled_frame(frame, 1.0)
    }

    /// Measures an interleaved block; trailing partial frames are ignored.
    pub fn push_interleaved(&mut self, samples: &[f32]) {
        self.push_interleaved_scaled(samples, 1.0);
    }

    /// Measures an interleaved block whose samples must be multiplied by `gain` (e.g. an
    /// engine buffer with a deferred gain); trailing partial frames are ignored.
    pub fn push_interleaved_scaled(&mut self, samples: &[f32], gain: f32) {
        let channels = self.filters.len();
        let frames = samples.len() / channels.max(1);
        self.push_scaled_block_with_callback(samples, frames, gain, |_, _| {});
    }

    /// Fast-forwards `frames` of zero input, ringing down active K-weighting states until
    /// `< 1e-12` and then advancing hop counters in $O(1)$ per 100 ms hop.
    pub fn push_silent_frames_with_callback(
        &mut self,
        frames: usize,
        mut on_hop: impl FnMut(&Self, usize),
    ) {
        let mut pushed = 0usize;
        while !self.filters_settled && pushed < frames {
            let mut max_abs = 0.0_f32;
            let mut frame_energy = 0.0_f32;
            for (channel, filter) in self.filters.iter_mut().enumerate() {
                let w = filter.process(0.0);
                max_abs = max_abs.max(w.abs());
                frame_energy += channel_weight_f32(channel) * (w * w);
            }
            self.subhop_energy_f32 += frame_energy;
            self.frames_in_hop += 1;
            if (self.frames_in_hop & ENERGY_ACCUM_MASK) == 0
                || self.frames_in_hop >= self.hop_frames
            {
                self.flush_subhop_to_hop();
            }
            if self.frames_in_hop >= self.hop_frames {
                self.complete_hop();
                on_hop(self, pushed);
            }
            self.silent_frames_run = self.silent_frames_run.saturating_add(1);
            if max_abs < SILENT_DECAY_EPSILON {
                self.quiet_output_run = self.quiet_output_run.saturating_add(1);
            } else {
                self.quiet_output_run = 0;
            }
            if self.silent_frames_run >= SILENT_SETTLE_MIN_FRAMES
                && self.quiet_output_run >= SILENT_SETTLE_CONSEC_FRAMES
            {
                if self.subhop_energy_f32 != 0.0 {
                    self.flush_subhop_to_hop();
                }
                for filter in &mut self.filters {
                    filter.reset();
                }
                self.filters_settled = true;
            }
            pushed += 1;
        }

        let mut rem = frames - pushed;
        let mut frame_idx = pushed;
        while rem > 0 {
            let to_hop = self.hop_frames - self.frames_in_hop;
            if rem < to_hop {
                self.frames_in_hop += rem;
                break;
            }
            self.frames_in_hop += to_hop;
            frame_idx += to_hop;
            rem -= to_hop;
            self.complete_hop();
            on_hop(self, frame_idx - 1);
        }
    }

    /// Processes up to `frames` interleaved frames in `f32` sub-hop chunks, invoking `on_hop`
    /// with the frame index (`0..frames`) whenever a 100 ms hop completes.
    pub fn push_scaled_block_with_callback(
        &mut self,
        samples: &[f32],
        frames: usize,
        gain: f32,
        mut on_hop: impl FnMut(&Self, usize),
    ) {
        let channels = self.filters.len();
        if channels == 0 || frames == 0 {
            return;
        }
        let avail_frames = (samples.len() / channels).min(frames);
        if !gain.is_finite() || gain == 0.0 {
            self.push_silent_frames_with_callback(avail_frames, on_hop);
            return;
        }

        self.filters_settled = false;
        self.silent_frames_run = 0;
        self.quiet_output_run = 0;

        if channels == FRONT_CHANNELS {
            let mut done = 0usize;
            while done < avail_frames {
                let to_flush = ENERGY_ACCUM_FRAMES - (self.frames_in_hop & ENERGY_ACCUM_MASK);
                let to_hop = self.hop_frames - self.frames_in_hop;
                let chunk_len = (avail_frames - done).min(to_flush).min(to_hop);
                let slice = &samples[done * FRONT_CHANNELS..(done + chunk_len) * FRONT_CHANNELS];
                if let [f_l, f_r] = self.filters.as_mut_slice() {
                    let mut acc = self.subhop_energy_f32;
                    for pair in slice.as_chunks::<FRONT_CHANNELS>().0 {
                        let sl = if pair[0].is_finite() {
                            pair[0] * gain
                        } else {
                            0.0
                        };
                        let sr = if pair[1].is_finite() {
                            pair[1] * gain
                        } else {
                            0.0
                        };
                        let wl = f_l.process(sl);
                        let wr = f_r.process(sr);
                        acc += wl * wl + wr * wr;
                    }
                    self.subhop_energy_f32 = acc;
                }
                self.frames_in_hop += chunk_len;
                done += chunk_len;
                if (self.frames_in_hop & ENERGY_ACCUM_MASK) == 0
                    || self.frames_in_hop >= self.hop_frames
                {
                    self.flush_subhop_to_hop();
                }
                if self.frames_in_hop >= self.hop_frames {
                    self.complete_hop();
                    on_hop(self, done - 1);
                }
            }
            return;
        }

        for (frame_idx, frame) in samples
            .chunks_exact(channels)
            .take(avail_frames)
            .enumerate()
        {
            if self.push_scaled_frame(frame, gain) {
                on_hop(self, frame_idx);
            }
        }
    }

    /// Measures one frame whose samples must be multiplied by `gain`; returns `true` when the
    /// frame completed a 100 ms hop and the readings were refreshed.
    #[inline]
    pub fn push_scaled_frame(&mut self, frame: &[f32], gain: f32) -> bool {
        debug_assert_eq!(
            frame.len(),
            self.filters.len(),
            "frame width must match channels"
        );
        let clean_gain = if gain.is_finite() { gain } else { 0.0 };
        let mut any_non_zero = false;
        let mut frame_energy = 0.0_f32;
        for (channel, (&sample, filter)) in frame.iter().zip(&mut self.filters).enumerate() {
            let clean = if sample.is_finite() {
                sample * clean_gain
            } else {
                0.0
            };
            if clean != 0.0 {
                any_non_zero = true;
            }
            let weighted = filter.process(clean);
            frame_energy += channel_weight_f32(channel) * (weighted * weighted);
        }
        if any_non_zero {
            self.filters_settled = false;
            self.silent_frames_run = 0;
            self.quiet_output_run = 0;
        }
        self.subhop_energy_f32 += frame_energy;
        self.frames_in_hop += 1;
        if (self.frames_in_hop & ENERGY_ACCUM_MASK) == 0 || self.frames_in_hop >= self.hop_frames {
            self.flush_subhop_to_hop();
        }
        if self.frames_in_hop < self.hop_frames {
            return false;
        }
        self.complete_hop();
        true
    }

    /// Gated programme loudness (LUFS) so far.
    #[must_use]
    pub fn integrated_lufs(&self) -> Option<f64> {
        self.momentary_blocks
            .gated_loudness(INTEGRATED_RELATIVE_GATE_LU)
    }

    /// Single-precision gated programme loudness (LUFS) so far (`0` `f64` calls).
    #[must_use]
    pub fn integrated_lufs_f32(&self) -> Option<f32> {
        self.momentary_blocks
            .gated_loudness_f32(INTEGRATED_RELATIVE_GATE_LU_F32)
    }

    /// Latest 400 ms loudness (LUFS); `None` before the first block or in silence.
    #[must_use]
    pub fn momentary_lufs(&self) -> Option<f64> {
        self.momentary_energy
            .map(f64::from)
            .and_then(energy_to_lufs)
    }

    /// Single-precision latest 400 ms loudness (LUFS) (`0` `f64` calls).
    #[must_use]
    pub fn momentary_lufs_f32(&self) -> Option<f32> {
        self.momentary_energy.and_then(energy_to_lufs_f32)
    }

    /// Latest 3 s loudness (LUFS); `None` before the first block or in silence.
    #[must_use]
    pub fn short_term_lufs(&self) -> Option<f64> {
        self.short_term_energy
            .map(f64::from)
            .and_then(energy_to_lufs)
    }

    /// Single-precision latest 3 s loudness (LUFS) (`0` `f64` calls).
    #[must_use]
    pub fn short_term_lufs_f32(&self) -> Option<f32> {
        self.short_term_energy.and_then(energy_to_lufs_f32)
    }

    /// Every reading at once.
    #[must_use]
    pub fn report(&self) -> LoudnessReport {
        LoudnessReport {
            integrated_lufs: self.integrated_lufs(),
            momentary_lufs: self.momentary_lufs(),
            short_term_lufs: self.short_term_lufs(),
            max_momentary_lufs: self
                .max_momentary_energy
                .map(f64::from)
                .and_then(energy_to_lufs),
            max_short_term_lufs: self
                .max_short_term_energy
                .map(f64::from)
                .and_then(energy_to_lufs),
            loudness_range_lu: self.short_term_blocks.loudness_range(
                LRA_RELATIVE_GATE_LU,
                LRA_LOW_PERCENTILE,
                LRA_HIGH_PERCENTILE,
            ),
        }
    }

    fn complete_hop(&mut self) {
        if self.subhop_energy_f32 != 0.0 {
            self.flush_subhop_to_hop();
        }
        self.newest_hop = (self.newest_hop + 1) % SHORT_TERM_BLOCK_HOPS;
        self.recent_hops[self.newest_hop] = self.hop_energy_f32 / (self.hop_frames as f32);
        self.hop_energy_f32 = 0.0;
        self.hop_energy_comp_f32 = 0.0;
        self.frames_in_hop = 0;
        self.completed_hops += 1;
        if let Some(energy) = self.window_energy(MOMENTARY_BLOCK_HOPS) {
            self.momentary_blocks.add_f32(energy);
            self.momentary_energy = Some(energy);
            self.max_momentary_energy =
                Some(self.max_momentary_energy.map_or(energy, |m| m.max(energy)));
        }
        if let Some(energy) = self.window_energy(SHORT_TERM_BLOCK_HOPS) {
            self.short_term_blocks.add_f32(energy);
            self.short_term_energy = Some(energy);
            self.max_short_term_energy =
                Some(self.max_short_term_energy.map_or(energy, |m| m.max(energy)));
        }
    }

    /// Mean energy of the newest `hops` hops, once that many have completed.
    fn window_energy(&self, hops: usize) -> Option<f32> {
        if self.completed_hops < hops as u64 {
            return None;
        }
        let mut sum = 0.0_f32;
        for age in 0..hops {
            sum += self.recent_hops
                [(self.newest_hop + SHORT_TERM_BLOCK_HOPS - age) % SHORT_TERM_BLOCK_HOPS];
        }
        Some(sum / (hops as f32))
    }
}

/// Frames per 100 ms hop at `sample_rate` (at least one).
fn hop_frames(sample_rate: f32) -> usize {
    let clean_sr = if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate
    } else {
        1.0
    };
    ((LOUDNESS_HOP_SECS_F32 * clean_sr) as usize).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RATE: f32 = 48_000.0;
    const TONE_HZ: f32 = 997.0;
    /// BS.1770: a full-scale 997 Hz sine in one channel reads -3.01 LUFS.
    const FULL_SCALE_MONO_SINE_LUFS: f64 = -3.01;
    const READING_TOLERANCE_LU: f64 = 0.05;

    fn sine(amplitude: f32, secs: f32) -> Vec<f32> {
        (0..(secs * SAMPLE_RATE) as usize)
            .map(|n| {
                amplitude * libm::sinf(core::f32::consts::TAU * TONE_HZ * n as f32 / SAMPLE_RATE)
            })
            .collect()
    }

    fn interleave_stereo(left: &[f32], right: &[f32]) -> Vec<f32> {
        left.iter().zip(right).flat_map(|(&l, &r)| [l, r]).collect()
    }

    #[test]
    fn full_scale_997_hz_sine_reads_minus_3_lufs() {
        let mut meter = LoudnessMeter::new(SAMPLE_RATE, 1);
        meter.push_interleaved(&sine(1.0, 5.0));
        let report = meter.report();
        for reading in [
            report.integrated_lufs,
            report.momentary_lufs,
            report.short_term_lufs,
        ] {
            let lufs = reading.expect("tone is audible");
            assert!(
                (lufs - FULL_SCALE_MONO_SINE_LUFS).abs() < READING_TOLERANCE_LU,
                "{report:?}"
            );
        }
        assert!(
            report.loudness_range_lu < READING_TOLERANCE_LU,
            "{report:?}"
        );
    }

    #[test]
    fn stereo_channels_sum_their_energy() {
        let tone = sine(1.0, 2.0);
        let mut meter = LoudnessMeter::new(SAMPLE_RATE, 2);
        meter.push_interleaved(&interleave_stereo(&tone, &tone));
        let lufs = meter.integrated_lufs().expect("audible");
        assert!(
            (lufs - (FULL_SCALE_MONO_SINE_LUFS + 3.01)).abs() < READING_TOLERANCE_LU,
            "{lufs}"
        );
    }

    #[test]
    fn readings_do_not_depend_on_block_size() {
        let tone = interleave_stereo(&sine(0.5, 2.0), &sine(0.25, 2.0));
        let mut whole = LoudnessMeter::new(SAMPLE_RATE, 2);
        whole.push_interleaved(&tone);
        let mut chunked = LoudnessMeter::new(SAMPLE_RATE, 2);
        for chunk in tone.chunks(2 * 777) {
            chunked.push_interleaved(chunk);
        }
        assert_eq!(whole.report(), chunked.report());
    }

    #[test]
    fn no_reading_before_first_block_and_hops_are_reported() {
        let mut meter = LoudnessMeter::new(SAMPLE_RATE, 1);
        let hop = hop_frames(SAMPLE_RATE);
        let completed = (0..hop).filter(|_| meter.push_frame(&[0.5])).count();
        assert_eq!(completed, 1, "exactly one hop per 100 ms");
        assert_eq!(
            meter.integrated_lufs(),
            None,
            "a 400 ms block needs four hops"
        );
    }

    #[test]
    fn quiet_passage_is_gated_out_of_integrated_but_not_out_of_lra_entirely() {
        let mut loud_only = LoudnessMeter::new(SAMPLE_RATE, 1);
        loud_only.push_interleaved(&sine(0.5, 6.0));
        let mut with_quiet = loud_only.clone();
        with_quiet.push_interleaved(&sine(0.005, 6.0));
        let loud = loud_only.integrated_lufs().expect("audible");
        let mixed = with_quiet.integrated_lufs().expect("audible");
        assert!(
            (loud - mixed).abs() < 0.2,
            "40 dB quieter blocks must be gated: {loud} vs {mixed}"
        );
        assert!(with_quiet.report().loudness_range_lu <= -LRA_RELATIVE_GATE_LU);
    }

    #[test]
    fn loudness_range_follows_a_level_step() {
        let mut meter = LoudnessMeter::new(SAMPLE_RATE, 1);
        meter.push_interleaved(&sine(0.1, 20.0));
        meter.push_interleaved(&sine(0.4, 20.0));
        let range = meter.report().loudness_range_lu;
        let step_lu = 20.0 * libm::log10(4.0);
        assert!(
            (range - step_lu).abs() < 0.5,
            "LRA {range} vs step {step_lu}"
        );
    }

    #[test]
    fn reset_forgets_the_programme() {
        let mut meter = LoudnessMeter::new(SAMPLE_RATE, 1);
        meter.push_interleaved(&sine(0.5, 1.0));
        meter.reset();
        assert_eq!(meter.report().integrated_lufs, None);
        assert_eq!(meter.report().max_momentary_lufs, None);
    }

    #[test]
    fn silent_fast_forward_matches_frame_by_frame_zeros_within_tolerance() {
        let tone = interleave_stereo(&sine(0.6, 1.25), &sine(0.4, 1.25));
        let silence = vec![0.0_f32; 2 * (SAMPLE_RATE as usize) * 2];

        let mut fast = LoudnessMeter::new(SAMPLE_RATE, 2);
        fast.push_interleaved(&tone);
        fast.push_silent_frames_with_callback(silence.len() / 2, |_, _| {});
        fast.push_interleaved(&tone);

        let mut frame_by_frame = LoudnessMeter::new(SAMPLE_RATE, 2);
        for f in tone.as_chunks::<2>().0 {
            frame_by_frame.push_frame(f);
        }
        for f in silence.as_chunks::<2>().0 {
            frame_by_frame.push_frame(f);
        }
        for f in tone.as_chunks::<2>().0 {
            frame_by_frame.push_frame(f);
        }

        let r_fast = fast.report();
        let r_ref = frame_by_frame.report();
        let diff_int = (r_fast.integrated_lufs.expect("audible")
            - r_ref.integrated_lufs.expect("audible"))
        .abs();
        let diff_st = (r_fast.short_term_lufs.expect("audible")
            - r_ref.short_term_lufs.expect("audible"))
        .abs();
        assert!(
            diff_int < 0.02 && diff_st < 0.02,
            "f32 block + silent fast-forward diverged: fast={r_fast:?} vs ref={r_ref:?}"
        );
    }
}
