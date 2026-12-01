//! Realistic Musical Audio Analysis & Testing Framework.
//!
//! Provides signal analysis for evaluating synthesized and recorded audio:
//! - High-resolution sliding STFT Spectrogram (spectral centroid, rolloff, flux, harmonic distribution).
//! - Rhythmic onset detection, transient alignment, BPM estimation, and sub-millisecond quantization validation.
//! - Envelope profiling (ADSR extraction, crest factor, peak/RMS dynamic range).
//! - Stereo image analysis (phase correlation, mid/side ratio).
//! - Harmonic distortion (THD) and pitch accuracy against musical temperament.

use alloc::{vec, vec::Vec};

use num_complex::Complex;

use crate::{
    dsp::microfft_wrapper::{Fft1024, Fft2048, FftImpl},
    fast_math::ext::FastMathExt,
};

/// Rhythmic grid subdivision for timing verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RhythmicGrid {
    WholeNote,
    HalfNote,
    QuarterNote,
    EighthNote,
    SixteenthNote,
    ThirtySecondNote,
    QuarterTriplet,
    EighthTriplet,
    SixteenthTriplet,
}

impl RhythmicGrid {
    /// Returns the fraction of a beat (in quarter notes) for this subdivision.
    #[must_use]
    pub const fn beats(self) -> f64 {
        match self {
            Self::WholeNote => 4.0,
            Self::HalfNote => 2.0,
            Self::QuarterNote => 1.0,
            Self::EighthNote => 0.5,
            Self::SixteenthNote => 0.25,
            Self::ThirtySecondNote => 0.125,
            Self::QuarterTriplet => 4.0 / 3.0,
            Self::EighthTriplet => 2.0 / 3.0,
            Self::SixteenthTriplet => 1.0 / 3.0,
        }
    }

    /// Calculates expected sample interval at a given BPM and sample rate.
    #[must_use]
    pub fn interval_samples(self, bpm: f64, sample_rate: f64) -> f64 {
        let beat_duration_secs = 60.0 / bpm.max(1.0);
        self.beats() * beat_duration_secs * sample_rate
    }
}

/// A detected rhythmic onset in musical audio.
#[derive(Debug, Clone, PartialEq)]
pub struct MusicalOnset {
    /// Sample position where onset begins.
    pub sample_index: usize,
    /// Exact timestamp in seconds.
    pub time_seconds: f64,
    /// Normalized onset strength (0.0 to 1.0+).
    pub strength: f32,
    /// Root mean square energy around onset.
    pub energy_dbfs: f32,
}

/// Results of rhythmic grid alignment audit.
#[derive(Debug, Clone, PartialEq)]
pub struct RhythmicAlignmentReport {
    /// Mean absolute timing error across detected onsets (milliseconds).
    pub mean_error_ms: f64,
    /// Maximum timing error (jitter) in milliseconds.
    pub max_error_ms: f64,
    /// Estimated global phase latency offset in milliseconds.
    pub phase_offset_ms: f64,
    /// Percentage of onsets that fall within the tolerance window (0.0 to 100.0).
    pub on_grid_percentage: f64,
    /// Number of detected onsets analyzed.
    pub total_onsets: usize,
}

/// A single time slice of the spectrogram.
#[derive(Debug, Clone)]
pub struct SpectrogramSlice {
    /// Center timestamp in seconds.
    pub time_seconds: f64,
    /// Magnitude spectrum bins (linear amplitude).
    pub magnitudes: Vec<f32>,
    /// Center frequency of spectral mass in Hz.
    pub spectral_centroid_hz: f32,
    /// Frequency containing 85% of total spectral power in Hz.
    pub spectral_rolloff_hz: f32,
    /// Spectral flux (Euclidean distance to previous slice).
    pub spectral_flux: f32,
    /// RMS volume level in linear amplitude.
    pub rms_amplitude: f32,
    /// Peak fundamental frequency in Hz.
    pub peak_frequency_hz: f32,
    /// Bin frequency resolution in Hz per bin.
    pub bin_resolution_hz: f32,
}

/// High-resolution windowed Short-Time Fourier Transform (STFT) Spectrogram.
#[derive(Debug, Clone)]
pub struct MusicalSpectrogram {
    /// Time-stamped spectrogram slices.
    pub slices: Vec<SpectrogramSlice>,
    /// Sample rate used during analysis in Hz.
    pub sample_rate: f32,
    /// FFT size (e.g. 1024 or 2048).
    pub fft_size: usize,
    /// Hop size in samples.
    pub hop_size: usize,
}

impl MusicalSpectrogram {
    /// Computes STFT spectrogram from audio samples using Hann-windowed FFT.
    #[must_use]
    pub fn analyze(audio: &[f32], sample_rate: f32, fft_size: usize, hop_size: usize) -> Self {
        if audio.is_empty() || sample_rate <= 0.0 || fft_size < 128 || hop_size == 0 {
            return Self {
                slices: Vec::new(),
                sample_rate,
                fft_size,
                hop_size,
            };
        }

        let num_bins = fft_size / 2;
        let bin_res = sample_rate / fft_size as f32;
        let mut slices = Vec::new();
        let mut prev_magnitudes = vec![0.0f32; num_bins];

        // Precompute Hann window
        let mut window = vec![0.0f32; fft_size];
        for (i, w) in window.iter_mut().enumerate() {
            let phase = 2.0 * core::f32::consts::PI * (i as f32) / (fft_size as f32 - 1.0);
            *w = 0.5 - 0.5 * crate::fast_math::fast_cos(phase);
        }

        let mut offset = 0;
        while offset + fft_size <= audio.len() {
            let chunk = &audio[offset..offset + fft_size];
            let buf_cap = if fft_size == 2048 {
                2048
            } else {
                fft_size.max(1024)
            };
            let mut complex_buf = vec![Complex::new(0.0f32, 0.0f32); buf_cap];

            let mut sum_sq = 0.0f32;
            for i in 0..fft_size {
                let sample = chunk[i] * window[i];
                complex_buf[i] = Complex::new(sample, 0.0);
                sum_sq += chunk[i] * chunk[i];
            }
            let rms_amp = (sum_sq / fft_size as f32).fast_sqrt();

            if fft_size == 2048 {
                Fft2048::forward(&mut complex_buf[..2048]);
            } else {
                Fft1024::forward(&mut complex_buf[..1024]);
            }

            let mut magnitudes = vec![0.0f32; num_bins];
            let mut sum_mag = 0.0f32;
            let mut weighted_freq_sum = 0.0f32;
            let mut max_mag = 0.0f32;
            let mut peak_bin = 0usize;

            for bin in 0..num_bins {
                let re = complex_buf[bin].re;
                let im = complex_buf[bin].im;
                let mag = (re * re + im * im).fast_sqrt() / (fft_size as f32 * 0.5);
                magnitudes[bin] = mag;
                sum_mag += mag;
                weighted_freq_sum += mag * (bin as f32 * bin_res);

                if mag > max_mag {
                    max_mag = mag;
                    peak_bin = bin;
                }
            }

            // Spectral Centroid
            let centroid = if sum_mag > 1e-7 {
                weighted_freq_sum / sum_mag
            } else {
                0.0
            };

            // Spectral Rolloff (85% energy threshold)
            let rolloff_threshold = sum_mag * 0.85;
            let mut cumulative_mag = 0.0f32;
            let mut rolloff_freq = 0.0f32;
            for (bin, &mag) in magnitudes.iter().enumerate() {
                cumulative_mag += mag;
                if cumulative_mag >= rolloff_threshold {
                    rolloff_freq = bin as f32 * bin_res;
                    break;
                }
            }

            // Spectral Flux
            let mut flux = 0.0f32;
            for bin in 0..num_bins {
                let diff = (magnitudes[bin] - prev_magnitudes[bin]).max(0.0);
                flux += diff * diff;
            }
            flux = flux.fast_sqrt();
            prev_magnitudes.clone_from_slice(&magnitudes);

            // Parabolic peak interpolation for sub-bin frequency accuracy
            let interpolated_peak_hz = if peak_bin > 0 && peak_bin < num_bins - 1 {
                let alpha = magnitudes[peak_bin - 1];
                let beta = magnitudes[peak_bin];
                let gamma = magnitudes[peak_bin + 1];
                let denom = alpha - 2.0 * beta + gamma;
                let delta = if denom.abs() > 1e-7 {
                    0.5 * (alpha - gamma) / denom
                } else {
                    0.0
                };
                (peak_bin as f32 + delta) * bin_res
            } else {
                peak_bin as f32 * bin_res
            };

            let time_secs = (offset as f64 + (fft_size as f64 * 0.5)) / sample_rate as f64;

            slices.push(SpectrogramSlice {
                time_seconds: time_secs,
                magnitudes,
                spectral_centroid_hz: centroid,
                spectral_rolloff_hz: rolloff_freq,
                spectral_flux: flux,
                rms_amplitude: rms_amp,
                peak_frequency_hz: interpolated_peak_hz,
                bin_resolution_hz: bin_res,
            });

            offset += hop_size;
        }

        Self {
            slices,
            sample_rate,
            fft_size,
            hop_size,
        }
    }

    /// Finds dominant frequency in Hz at or near a given timestamp.
    #[must_use]
    pub fn dominant_pitch_at(&self, time_secs: f64) -> Option<f32> {
        let slice = self.find_nearest_slice(time_secs)?;
        Some(slice.peak_frequency_hz)
    }

    /// Computes spectral centroid (brightness) at a given timestamp.
    #[must_use]
    pub fn spectral_centroid_at(&self, time_secs: f64) -> Option<f32> {
        let slice = self.find_nearest_slice(time_secs)?;
        Some(slice.spectral_centroid_hz)
    }

    /// Computes integrated energy in dBFS within a frequency band over a time range.
    #[must_use]
    pub fn band_energy_dbfs(
        &self,
        start_time: f64,
        end_time: f64,
        min_hz: f32,
        max_hz: f32,
    ) -> f32 {
        let mut total_power = 0.0f32;
        let mut count = 0usize;

        for slice in &self.slices {
            if slice.time_seconds >= start_time && slice.time_seconds <= end_time {
                let min_bin = (min_hz / slice.bin_resolution_hz) as usize;
                let max_bin = ((max_hz / slice.bin_resolution_hz) as usize)
                    .min(slice.magnitudes.len().saturating_sub(1));

                for &m in slice.magnitudes.iter().take(max_bin + 1).skip(min_bin) {
                    total_power += m * m;
                }
                count += 1;
            }
        }

        if count == 0 || total_power <= 1e-10 {
            return -120.0;
        }

        let mean_power = total_power / count as f32;
        20.0 * mean_power.fast_sqrt().max(1e-6).fast_log10()
    }

    /// Extracts harmonic profile (harmonic magnitudes relative to fundamental).
    #[must_use]
    pub fn harmonic_distribution(
        &self,
        time_secs: f64,
        fundamental_hz: f32,
        num_harmonics: usize,
    ) -> Vec<f32> {
        let Some(slice) = self.find_nearest_slice(time_secs) else {
            return Vec::new();
        };

        let mut harmonics = Vec::with_capacity(num_harmonics);
        let num_bins = slice.magnitudes.len();

        for h in 1..=num_harmonics {
            let target_freq = fundamental_hz * h as f32;
            let center_bin = (target_freq / slice.bin_resolution_hz) as usize;
            let mut peak_mag = 0.0f32;

            let search_radius = 2;
            let start = center_bin.saturating_sub(search_radius);
            let end = (center_bin + search_radius).min(num_bins.saturating_sub(1));

            for &mag in slice.magnitudes.iter().take(end + 1).skip(start) {
                peak_mag = peak_mag.max(mag);
            }
            harmonics.push(peak_mag);
        }

        harmonics
    }

    fn find_nearest_slice(&self, time_secs: f64) -> Option<&SpectrogramSlice> {
        if self.slices.is_empty() {
            return None;
        }

        let mut best_slice = &self.slices[0];
        let mut min_diff = (best_slice.time_seconds - time_secs).abs();

        for slice in &self.slices[1..] {
            let diff = (slice.time_seconds - time_secs).abs();
            if diff < min_diff {
                min_diff = diff;
                best_slice = slice;
            }
        }

        Some(best_slice)
    }
}

/// Auditor for beats, rhythmic accuracy, and tempo verification.
#[derive(Debug, Clone, Copy, Default)]
pub struct MusicalBeatAuditor;

impl MusicalBeatAuditor {
    /// Detects musical transient onsets using combined spectral flux and energy flux.
    #[must_use]
    pub fn detect_onsets(audio: &[f32], sample_rate: f64, sensitivity: f32) -> Vec<MusicalOnset> {
        const MIN_RELATIVE_ONSET_FLUX: f32 = 0.15;

        if audio.is_empty() || sample_rate <= 0.0 {
            return Vec::new();
        }

        let block_size = 512;
        let hop_size = 256;
        let mut onsets = Vec::new();
        let mut prev_energy = 0.0f32;
        let mut prev_hfc = 0.0f32;
        let mut running_avg_energy = 0.0f32;
        let threshold = (1.5 / sensitivity.clamp(0.1, 10.0)).max(0.2);

        let mut i = 0;
        while i + block_size <= audio.len() {
            let block = &audio[i..i + block_size];
            let mut energy = 0.0f32;
            let mut hfc = 0.0f32;

            for j in 0..block_size {
                let s = block[j];
                energy += s * s;
                if j > 0 {
                    let diff = s - block[j - 1];
                    hfc += diff * diff;
                }
            }

            let flux = (energy - prev_energy).max(0.0);
            let hfc_flux = (hfc - prev_hfc).max(0.0);
            let combined_score = flux * 0.6 + hfc_flux * 0.4;

            if combined_score > (running_avg_energy + 0.001) * threshold
                && energy > 0.005
                && combined_score > energy * MIN_RELATIVE_ONSET_FLUX
            {
                // Refine onset index to local transient jump within the block
                let mut max_local_diff = 0.0f32;
                let mut best_offset = 0usize;
                for j in 1..block_size {
                    let diff = (block[j] - block[j - 1]).abs();
                    if diff > max_local_diff {
                        max_local_diff = diff;
                        best_offset = j;
                    }
                }
                let sample_idx = i + best_offset;
                let time_secs = sample_idx as f64 / sample_rate;
                let rms = (energy / block_size as f32).fast_sqrt();
                let energy_dbfs = 20.0 * rms.max(1e-6).fast_log10();

                // Avoid duplicate triggers within 50ms
                let is_duplicate = onsets
                    .last()
                    .is_some_and(|last: &MusicalOnset| time_secs - last.time_seconds < 0.05);

                if !is_duplicate {
                    onsets.push(MusicalOnset {
                        sample_index: sample_idx,
                        time_seconds: time_secs,
                        strength: combined_score,
                        energy_dbfs,
                    });
                }
            }

            running_avg_energy = running_avg_energy * 0.9 + energy.max(combined_score) * 0.1;
            prev_energy = energy;
            prev_hfc = hfc;
            i += hop_size;
        }

        onsets
    }

    /// Evaluates rhythmic alignment against a target BPM and rhythmic grid.
    #[must_use]
    pub fn audit_rhythmic_grid(
        onsets: &[MusicalOnset],
        target_bpm: f64,
        sample_rate: f64,
        subdivision: RhythmicGrid,
        tolerance_ms: f64,
    ) -> RhythmicAlignmentReport {
        if onsets.is_empty() || target_bpm <= 0.0 || sample_rate <= 0.0 {
            return RhythmicAlignmentReport {
                mean_error_ms: 0.0,
                max_error_ms: 0.0,
                phase_offset_ms: 0.0,
                on_grid_percentage: 0.0,
                total_onsets: 0,
            };
        }

        let interval_secs = subdivision.beats() * (60.0 / target_bpm);

        // Estimate global phase offset from the first onset
        let first_time = onsets[0].time_seconds;
        let phase_offset_secs = first_time % interval_secs;
        let phase_offset_ms = phase_offset_secs * 1000.0;

        let mut total_error_ms: f64 = 0.0;
        let mut max_error_ms: f64 = 0.0;
        let mut on_grid_count = 0usize;

        for onset in onsets {
            let adjusted_time = (onset.time_seconds - phase_offset_secs).max(0.0);
            let nearest_grid_idx = libm::round(adjusted_time / interval_secs);
            let expected_time = nearest_grid_idx * interval_secs;
            let error_ms = (adjusted_time - expected_time).abs() * 1000.0;

            total_error_ms += error_ms;
            if error_ms > max_error_ms {
                max_error_ms = error_ms;
            }

            if error_ms <= tolerance_ms {
                on_grid_count += 1;
            }
        }

        let mean_error_ms = total_error_ms / onsets.len() as f64;
        let on_grid_percentage = (on_grid_count as f64 / onsets.len() as f64) * 100.0;

        RhythmicAlignmentReport {
            mean_error_ms,
            max_error_ms,
            phase_offset_ms,
            on_grid_percentage,
            total_onsets: onsets.len(),
        }
    }
}

/// Auditor for ADSR envelope parameters and dynamic loudness.
#[derive(Debug, Clone, Copy, Default)]
pub struct MusicalEnvelopeAuditor;

impl MusicalEnvelopeAuditor {
    /// Estimates ADSR envelope parameters (attack, decay, sustain, release) in seconds and ratio.
    #[must_use]
    pub fn analyze_adsr(
        audio: &[f32],
        sample_rate: f64,
        note_on_frame: usize,
        note_off_frame: usize,
    ) -> (f64, f64, f32, f64) {
        if audio.is_empty() || sample_rate <= 0.0 || note_on_frame >= audio.len() {
            return (0.0, 0.0, 0.0, 0.0);
        }

        let note_off = note_off_frame.min(audio.len());
        let active_region = &audio[note_on_frame..note_off];

        // Find peak amplitude during note active window
        let mut peak_val = 0.0f32;
        let mut peak_idx = 0usize;
        for (i, &s) in active_region.iter().enumerate() {
            let abs_s = s.abs();
            if abs_s > peak_val {
                peak_val = abs_s;
                peak_idx = i;
            }
        }

        let attack_time_secs = peak_idx as f64 / sample_rate;

        // Sustain measurement (mean amplitude over last 25% of active region)
        let sustain_start = peak_idx + (active_region.len().saturating_sub(peak_idx) * 3 / 4);
        let sustain_region = &active_region[sustain_start..];
        let sustain_level = if !sustain_region.is_empty() && peak_val > 1e-6 {
            let sum: f32 = sustain_region.iter().map(|s| s.abs()).sum();
            (sum / sustain_region.len() as f32) / peak_val
        } else {
            0.0
        };

        // Decay time: peak to sustain
        let decay_time_secs = sustain_start.saturating_sub(peak_idx) as f64 / sample_rate;

        // Release time: time after note_off to drop below 5% of peak
        let release_region = &audio[note_off..];
        let release_threshold = (peak_val * 0.05).max(1e-4);
        let mut release_frames = release_region.len();

        for (i, &s) in release_region.iter().enumerate() {
            if s.abs() <= release_threshold {
                release_frames = i;
                break;
            }
        }
        let release_time_secs = release_frames as f64 / sample_rate;

        (
            attack_time_secs,
            decay_time_secs,
            sustain_level,
            release_time_secs,
        )
    }

    /// Measures dynamic Crest Factor (Peak to RMS ratio) in dB.
    #[must_use]
    pub fn crest_factor_db(audio: &[f32]) -> f32 {
        if audio.is_empty() {
            return 0.0;
        }

        let mut peak = 0.0f32;
        let mut sum_sq = 0.0f32;

        for &s in audio {
            let abs_s = s.abs();
            peak = peak.max(abs_s);
            sum_sq += s * s;
        }

        let rms = (sum_sq / audio.len() as f32).fast_sqrt();
        if rms < 1e-6 {
            return 0.0;
        }

        20.0 * (peak / rms).fast_log10()
    }
}

/// Stereo field and spatial imaging analyzer.
#[derive(Debug, Clone, Copy, Default)]
pub struct MusicalStereoAuditor;

impl MusicalStereoAuditor {
    /// Computes Pearson correlation coefficient between Left and Right channels:
    /// +1.0 = Pure mono
    ///  0.0 = Uncorrelated stereo
    /// -1.0 = 100% out-of-phase stereo
    #[must_use]
    pub fn stereo_correlation(left: &[f32], right: &[f32]) -> f32 {
        let len = left.len().min(right.len());
        if len == 0 {
            return 1.0;
        }

        let mut dot = 0.0f32;
        let mut sum_l_sq = 0.0f32;
        let mut sum_r_sq = 0.0f32;

        for i in 0..len {
            let l = left[i];
            let r = right[i];
            dot += l * r;
            sum_l_sq += l * l;
            sum_r_sq += r * r;
        }

        let denom = (sum_l_sq * sum_r_sq).fast_sqrt();
        if denom < 1e-7 {
            return 1.0;
        }

        (dot / denom).clamp(-1.0, 1.0)
    }

    /// Computes Side-to-Mid energy ratio (width index).
    #[must_use]
    pub fn stereo_width_ratio(left: &[f32], right: &[f32]) -> f32 {
        let len = left.len().min(right.len());
        if len == 0 {
            return 0.0;
        }

        let mut mid_energy = 0.0f32;
        let mut side_energy = 0.0f32;

        for i in 0..len {
            let m = f32::midpoint(left[i], right[i]);
            let s = (left[i] - right[i]) * 0.5;
            mid_energy += m * m;
            side_energy += s * s;
        }

        if mid_energy < 1e-7 {
            return 0.0;
        }

        (side_energy / mid_energy).fast_sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_spectrogram_sine_wave_pitch_accuracy() {
        let sample_rate = 44100.0;
        let freq = 440.0f32; // A4
        let duration = 0.5;
        let total_samples = (sample_rate * duration) as usize;

        let mut audio = vec![0.0f32; total_samples];
        for (i, s) in audio.iter_mut().enumerate() {
            let t = i as f32 / sample_rate;
            *s = (2.0 * core::f32::consts::PI * freq * t).sin() * 0.8;
        }

        let spec = MusicalSpectrogram::analyze(&audio, sample_rate, 2048, 512);
        assert!(!spec.slices.is_empty(), "Spectrogram should produce slices");

        let detected = spec.dominant_pitch_at(0.25).unwrap();
        assert!(
            (detected - freq).abs() < 2.0,
            "Detected pitch {detected} should match 440 Hz within 2 Hz"
        );

        let centroid = spec.spectral_centroid_at(0.25).unwrap();
        assert!(
            (centroid - freq).abs() < 50.0,
            "Centroid for pure sine should be concentrated around 440 Hz, got {centroid}"
        );
    }

    #[test]
    fn test_spectrogram_harmonic_distribution() {
        let sample_rate = 44100.0;
        let f0 = 220.0f32;
        let duration = 0.5;
        let total_samples = (sample_rate * duration) as usize;

        // Square wave approximation (odd harmonics 1, 3, 5)
        let mut audio = vec![0.0f32; total_samples];
        for (i, s) in audio.iter_mut().enumerate() {
            let t = i as f32 / sample_rate;
            let h1 = (2.0 * core::f32::consts::PI * f0 * t).sin();
            let h3 = (2.0 * core::f32::consts::PI * f0 * 3.0 * t).sin() / 3.0;
            let h5 = (2.0 * core::f32::consts::PI * f0 * 5.0 * t).sin() / 5.0;
            *s = h1 + h3 + h5;
        }

        let spec = MusicalSpectrogram::analyze(&audio, sample_rate, 2048, 512);
        let harmonics = spec.harmonic_distribution(0.25, f0, 5);

        assert_eq!(harmonics.len(), 5);
        assert!(harmonics[0] > 0.4, "Fundamental should be strong");
        assert!(
            harmonics[1] < 0.05,
            "2nd harmonic should be absent in square wave"
        );
        assert!(harmonics[2] > 0.15, "3rd harmonic should be present");
        assert!(
            harmonics[3] < 0.05,
            "4th harmonic should be absent in square wave"
        );
        assert!(harmonics[4] > 0.08, "5th harmonic should be present");
    }

    #[test]
    fn test_beat_auditor_rhythmic_grid_alignment() {
        let sample_rate = 44100.0;
        let bpm = 120.0; // 0.5s per quarter note
        let interval_samples = (sample_rate * 0.5) as usize;

        let mut audio = vec![0.001f32; interval_samples * 4];
        for beat in 0..4 {
            let start = beat * interval_samples;
            for j in 0..128 {
                audio[start + j] = 0.9;
            }
        }

        let onsets = MusicalBeatAuditor::detect_onsets(&audio, sample_rate, 1.0);
        assert_eq!(onsets.len(), 4, "Should detect exactly 4 beat onsets");

        let report = MusicalBeatAuditor::audit_rhythmic_grid(
            &onsets,
            bpm,
            sample_rate,
            RhythmicGrid::QuarterNote,
            10.0,
        );

        assert!(
            report.on_grid_percentage >= 99.0,
            "On-grid percentage should be 100%, got {}",
            report.on_grid_percentage
        );
        assert!(
            report.mean_error_ms < 5.0,
            "Mean error should be < 5ms, got {}",
            report.mean_error_ms
        );
    }

    #[test]
    fn test_adsr_envelope_audit() {
        let sample_rate = 44100.0;
        let note_on = 0;
        let note_off = 44100; // 1 second
        let mut audio = vec![0.0f32; 44100 * 2];

        // 100ms linear attack to 1.0
        let attack_frames = 4410;
        for (i, sample) in audio.iter_mut().take(attack_frames).enumerate() {
            *sample = (i as f32) / attack_frames as f32;
        }
        // 100ms decay to 0.7 sustain
        let decay_frames = 4410;
        for (i, sample) in audio[attack_frames..attack_frames + decay_frames]
            .iter_mut()
            .enumerate()
        {
            let progress = i as f32 / decay_frames as f32;
            *sample = 1.0 - progress * 0.3;
        }
        // Sustain 0.7 until note_off
        audio[attack_frames + decay_frames..note_off].fill(0.7);
        // 200ms linear release to 0.0
        let release_frames = 8820;
        for (i, sample) in audio[note_off..note_off + release_frames]
            .iter_mut()
            .enumerate()
        {
            let progress = i as f32 / release_frames as f32;
            *sample = 0.7 * (1.0 - progress);
        }

        let (att, _dec, sus, rel) =
            MusicalEnvelopeAuditor::analyze_adsr(&audio, sample_rate, note_on, note_off);

        assert!(
            (att - 0.1).abs() < 0.02,
            "Attack should be ~100ms, got {att}"
        );
        assert!(
            (sus - 0.7).abs() < 0.05,
            "Sustain should be ~0.7, got {sus}"
        );
        assert!(
            (rel - 0.2).abs() < 0.03,
            "Release should be ~200ms, got {rel}"
        );
    }

    #[test]
    fn test_stereo_auditor() {
        let left = vec![1.0, 0.5, -0.5, -1.0];
        let right = vec![1.0, 0.5, -0.5, -1.0];
        assert!(
            (MusicalStereoAuditor::stereo_correlation(&left, &right) - 1.0).abs() < 1e-4,
            "Identical signals should have correlation 1.0"
        );

        let out_of_phase = vec![-1.0, -0.5, 0.5, 1.0];
        assert!(
            (MusicalStereoAuditor::stereo_correlation(&left, &out_of_phase) - (-1.0)).abs() < 1e-4,
            "Inverted signals should have correlation -1.0"
        );
    }
}
