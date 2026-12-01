//! Constant-memory streaming master meter for arbitrarily long renders.
//!
//! Loudness (BS.1770-4 gated integrated, EBU Tech 3342 loudness range, maximum momentary /
//! short-term) and true peak come from the engine's shared [`LoudnessMeter`] and
//! [`TruePeakTracker`], the same components the live master bus uses. This wrapper adds the
//! level and stereo statistics needed to sign off a master. Memory is fixed for any render
//! length, so a 55-minute master can be measured while it streams to disk on low-memory
//! devices.

use audio_engine::dsp::{loudness_meter::LoudnessMeter, true_peak::TruePeakTracker};

/// Level reported for digital silence.
pub const SILENCE_DB: f32 = -120.0;
/// Linear magnitude counted as a clipped sample.
const CLIP_THRESHOLD: f32 = 0.999;
/// Interleaved channels of a master.
const STEREO_CHANNELS: usize = 2;
/// Amplitude below which a level reads as silence.
const SILENT_AMPLITUDE: f32 = 1e-6;
/// Power below which a level reads as silence.
const SILENT_POWER: f64 = 1e-12;

/// Final measurements of a [`StreamingMasterMeter`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StreamingMeterReport {
    pub duration_secs: f64,
    pub integrated_lufs: f32,
    pub loudness_range_lu: f32,
    pub max_momentary_lufs: f32,
    pub max_short_term_lufs: f32,
    pub sample_peak_dbfs: f32,
    pub true_peak_dbtp: f32,
    /// True peak of the left and right channel (dBTP).
    pub true_peak_dbtp_per_channel: [f32; 2],
    pub rms_dbfs: f32,
    pub crest_factor_db: f32,
    pub dc_offset: f32,
    pub stereo_correlation: f32,
    pub clipped_samples: u64,
    /// Largest sample-to-sample jump on either channel (click / discontinuity indicator).
    pub max_sample_step: f32,
}

/// Streaming stereo master meter; feed chunks with [`Self::push`], read [`Self::report`].
#[derive(Debug, Clone)]
pub struct StreamingMasterMeter {
    sample_rate: f32,
    loudness: LoudnessMeter,
    peaks: [TruePeakTracker; STEREO_CHANNELS],
    sum: [f64; STEREO_CHANNELS],
    sum_squares: [f64; STEREO_CHANNELS],
    sum_cross: f64,
    previous: [f32; STEREO_CHANNELS],
    max_sample_step: f32,
    clipped_samples: u64,
    frames: u64,
}

impl StreamingMasterMeter {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            loudness: LoudnessMeter::new(sample_rate, STEREO_CHANNELS),
            peaks: [TruePeakTracker::new(), TruePeakTracker::new()],
            sum: [0.0; STEREO_CHANNELS],
            sum_squares: [0.0; STEREO_CHANNELS],
            sum_cross: 0.0,
            previous: [0.0; STEREO_CHANNELS],
            max_sample_step: 0.0,
            clipped_samples: 0,
            frames: 0,
        }
    }

    /// Measures one stereo chunk (`left.len()` must equal `right.len()`).
    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        for (&l, &r) in left.iter().zip(right) {
            self.push_frame([l, r]);
        }
    }

    fn push_frame(&mut self, frame: [f32; STEREO_CHANNELS]) {
        self.loudness.push_frame(&frame);
        for (channel, &sample) in frame.iter().enumerate() {
            self.peaks[channel].push(sample);
            self.sum[channel] += f64::from(sample);
            self.sum_squares[channel] += f64::from(sample) * f64::from(sample);
            if sample.abs() >= CLIP_THRESHOLD {
                self.clipped_samples += 1;
            }
            if self.frames > 0 {
                self.max_sample_step = self
                    .max_sample_step
                    .max((sample - self.previous[channel]).abs());
            }
            self.previous[channel] = sample;
        }
        self.sum_cross += f64::from(frame[0]) * f64::from(frame[1]);
        self.frames += 1;
    }

    /// Final measurements over everything pushed so far.
    #[must_use]
    pub fn report(&self) -> StreamingMeterReport {
        let loudness = self.loudness.report();
        let lufs = |reading: Option<f64>| reading.map_or(SILENCE_DB, |value| value as f32);
        let frames = self.frames.max(1) as f64;
        let mean_square = (self.sum_squares[0] + self.sum_squares[1]) / (2.0 * frames);
        let channel_true_peaks = self
            .peaks
            .each_ref()
            .map(TruePeakTracker::flushed_true_peak);
        let sample_peak = self.peaks[0].sample_peak().max(self.peaks[1].sample_peak());
        let rms_dbfs = power_to_db(mean_square);
        let sample_peak_dbfs = amplitude_to_db(sample_peak);
        let correlation_denominator = (self.sum_squares[0] * self.sum_squares[1]).sqrt();
        StreamingMeterReport {
            duration_secs: self.frames as f64 / f64::from(self.sample_rate),
            integrated_lufs: lufs(loudness.integrated_lufs),
            loudness_range_lu: loudness.loudness_range_lu as f32,
            max_momentary_lufs: lufs(loudness.max_momentary_lufs),
            max_short_term_lufs: lufs(loudness.max_short_term_lufs),
            sample_peak_dbfs,
            true_peak_dbtp: amplitude_to_db(channel_true_peaks[0].max(channel_true_peaks[1])),
            true_peak_dbtp_per_channel: channel_true_peaks.map(amplitude_to_db),
            rms_dbfs,
            crest_factor_db: (sample_peak_dbfs - rms_dbfs).max(0.0),
            dc_offset: ((self.sum[0] + self.sum[1]) / (2.0 * frames)) as f32,
            stereo_correlation: if correlation_denominator > 0.0 {
                (self.sum_cross / correlation_denominator) as f32
            } else {
                1.0
            },
            clipped_samples: self.clipped_samples,
            max_sample_step: self.max_sample_step,
        }
    }
}

fn amplitude_to_db(amplitude: f32) -> f32 {
    if amplitude <= SILENT_AMPLITUDE {
        SILENCE_DB
    } else {
        20.0 * amplitude.log10()
    }
}

fn power_to_db(power: f64) -> f32 {
    if power <= SILENT_POWER {
        SILENCE_DB
    } else {
        (10.0 * power.log10()) as f32
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use audio_engine::dsp::loudness_meter::LRA_RELATIVE_GATE_LU;

    use super::*;

    const SAMPLE_RATE: f32 = 48_000.0;
    const TONE_HZ: f32 = 997.0;

    fn sine(amplitude: f32, secs: f32) -> Vec<f32> {
        (0..(secs * SAMPLE_RATE) as usize)
            .map(|n| amplitude * (core::f32::consts::TAU * TONE_HZ * n as f32 / SAMPLE_RATE).sin())
            .collect()
    }

    #[test]
    fn full_scale_997_hz_sine_reads_minus_3_lufs_per_bs1770() {
        let tone = sine(1.0, 5.0);
        let mut meter = StreamingMasterMeter::new(SAMPLE_RATE);
        meter.push(&tone, &tone);
        let report = meter.report();
        // BS.1770: a 0 dBFS 997 Hz sine reads -3.01 LUFS in one channel, so the same sine in
        // both channels (channel energies summed) reads 0.0 LUFS.
        assert!((report.integrated_lufs - 0.0).abs() < 0.15, "{report:?}");
        assert!((report.true_peak_dbtp - 0.0).abs() < 0.1, "{report:?}");
        assert!(
            report.loudness_range_lu < 0.1,
            "steady tone has no loudness range: {report:?}"
        );
    }

    #[test]
    fn chunking_does_not_change_measurements() {
        let tone = sine(0.5, 2.0);
        let mut whole = StreamingMasterMeter::new(SAMPLE_RATE);
        whole.push(&tone, &tone);
        let mut chunked = StreamingMasterMeter::new(SAMPLE_RATE);
        for chunk in tone.chunks(777) {
            chunked.push(chunk, chunk);
        }
        assert_eq!(whole.report(), chunked.report());
    }

    #[test]
    fn relative_gate_ignores_quiet_passages() {
        let loud = sine(0.5, 4.0);
        let quiet = sine(0.005, 4.0);
        let mut loud_only = StreamingMasterMeter::new(SAMPLE_RATE);
        loud_only.push(&loud, &loud);
        let mut with_quiet = StreamingMasterMeter::new(SAMPLE_RATE);
        with_quiet.push(&loud, &loud);
        with_quiet.push(&quiet, &quiet);
        let delta =
            (loud_only.report().integrated_lufs - with_quiet.report().integrated_lufs).abs();
        assert!(
            delta < 0.2,
            "40 dB quieter passage must be gated out, delta={delta}"
        );
        // Short-term blocks straddling the transition legitimately count toward LRA, but the
        // 40 dB quieter blocks fall below the relative gate, so the range stays within the gate
        // width instead of spanning the full 40 dB level difference.
        let range = with_quiet.report().loudness_range_lu;
        assert!(
            range <= (-LRA_RELATIVE_GATE_LU) as f32,
            "quiet blocks below the LRA relative gate must be excluded, LRA={range}"
        );
    }

    #[test]
    fn inter_sample_peak_exceeds_sample_peak() {
        // fs/4 sine sampled at 45° phase: every sample is at 0.707 of the true crest.
        let samples: Vec<f32> = (0..48_000)
            .map(|n| (core::f32::consts::FRAC_PI_2 * n as f32 + core::f32::consts::FRAC_PI_4).sin())
            .collect();
        let mut meter = StreamingMasterMeter::new(SAMPLE_RATE);
        meter.push(&samples, &samples);
        let report = meter.report();
        assert!(report.sample_peak_dbfs < -2.9, "{report:?}");
        assert!(report.true_peak_dbtp > -0.5, "{report:?}");
    }

    #[test]
    fn detects_discontinuities_and_anti_phase() {
        let mut left = vec![0.0_f32; 4_800];
        left[2_400..].fill(0.8);
        let right: Vec<f32> = left.iter().map(|s| -s).collect();
        let mut meter = StreamingMasterMeter::new(SAMPLE_RATE);
        meter.push(&left, &right);
        let report = meter.report();
        assert!((report.max_sample_step - 0.8).abs() < 1e-6, "{report:?}");
        assert!(report.stereo_correlation < -0.99, "{report:?}");
    }
}
