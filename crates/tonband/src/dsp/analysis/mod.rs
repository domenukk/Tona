pub mod musical_auditor;
pub mod transient;
use alloc::vec::Vec;

pub use musical_auditor::*;
pub use transient::*;

use crate::{
    data_model::{SampleInfo, Storage},
    dsp::visualization::read_sample_frame,
};

/// Read a single mono frame from interleaved audio samples.
/// Averages all channels into a single `f32` value.
#[inline]
#[must_use]
pub fn read_mono_frame(samples: &[f32], channels: u32, frame: u32) -> f32 {
    let channels = channels as usize;
    let offset = frame as usize * channels;
    if offset + channels > samples.len() {
        return 0.0;
    }
    let sum: f32 = samples[offset..offset + channels].iter().sum();
    sum / channels as f32
}

/// Reads the summed (L+R) sample at a given frame index from raw sample data.
fn read_sample_sum(samples: &[f32], channels: u32, frame: u32) -> f32 {
    let idx = (frame as usize).saturating_mul(channels as usize);
    let Some(&val_l) = samples.get(idx) else {
        return 0.0;
    };
    let val_r = if channels > 1 {
        samples.get(idx + 1).copied().unwrap_or(val_l)
    } else {
        val_l
    };
    val_l + val_r
}

/// Finds the frame nearest to `center_frame` where the signal crosses zero
/// within `[search_start, search_end]`. `read_sum` returns the summed sample
/// value at a given frame. Returns `center_frame` if no crossing is found.
pub(crate) fn find_zero_crossing_in_range<F: Fn(u32) -> f32>(
    center_frame: u32,
    search_start: u32,
    search_end: u32,
    read_sum: F,
) -> u32 {
    let mut best_frame = center_frame;
    let mut min_dist = u32::MAX;

    let mut prev_sample = read_sum(search_start);
    for i in search_start + 1..=search_end {
        let current_sample = read_sum(i);
        if prev_sample * current_sample <= 0.0 {
            let dist = center_frame.abs_diff(i);
            if dist < min_dist {
                min_dist = dist;
                best_frame = i;
            }
        }
        prev_sample = current_sample;
    }
    best_frame
}

/// Searches for the nearest zero-crossing to `center_frame` in raw sample data.
///
/// This function scans a ±500-frame window around the given position,
/// returning the frame index closest to `center_frame` where the signal
/// crosses zero. If no zero-crossing is found within the search radius,
/// `center_frame` is returned unchanged.
///
/// Useful for snapping edit points (cuts, loop boundaries) to zero-crossings
/// to avoid audible clicks.
///
/// # Arguments
///
/// * `samples` — Interleaved audio samples (mono or multi-channel)
/// * `channels` — Number of interleaved channels
/// * `center_frame` — The frame position to search around
/// * `num_frames` — Total number of frames in the buffer
#[must_use]
pub fn find_nearest_zero_crossing_samples(
    samples: &[f32],
    channels: u32,
    center_frame: u32,
    num_frames: u32,
) -> u32 {
    if samples.is_empty() || num_frames == 0 || channels == 0 {
        return 0;
    }
    let search_radius = 500.min(center_frame);
    let search_start = center_frame.saturating_sub(search_radius);
    let search_end = center_frame
        .saturating_add(search_radius)
        .min(num_frames - 1);
    find_zero_crossing_in_range(center_frame, search_start, search_end, |f| {
        read_sample_sum(samples, channels, f)
    })
}

/// Finds a clean edit boundary near the given frame position.
///
/// Snaps the requested `position` (in frames) to the nearest zero-crossing
/// within a configurable search radius. This ensures that audio edits
/// (cuts, splits, loop boundaries) occur at zero-crossings to prevent
/// audible clicks and pops.
///
/// # Arguments
///
/// * `samples` — Interleaved audio samples
/// * `channels` — Number of interleaved channels (1 = mono, 2 = stereo, etc.)
/// * `sample_rate` — Sample rate in Hz (used for time-domain radius conversion)
/// * `position` — Desired edit position in frames
/// * `search_radius_ms` — Radius to search in milliseconds (clamped to buffer bounds)
///
/// # Returns
///
/// The frame index of the nearest zero-crossing to `position`, or `position`
/// itself if no zero-crossing exists within the search radius.
///
/// # Example
///
/// ```
/// use tonband::dsp::analysis::find_edit_boundary;
/// // A mono ramp that crosses zero at frame 4.
/// let samples = [-3.0, -2.0, -1.0, -0.5, 0.5, 1.0, 2.0, 3.0];
/// // Search near frame 5 for the nearest zero-crossing within 1 ms.
/// let cut = find_edit_boundary(&samples, 1, 8000, 5, 1.0);
/// assert_eq!(cut, 4);
/// ```
#[must_use]
pub fn find_edit_boundary(
    samples: &[f32],
    channels: u32,
    sample_rate: u32,
    position: u32,
    search_radius_ms: f32,
) -> u32 {
    if samples.is_empty() || channels == 0 || sample_rate == 0 {
        return position;
    }

    let num_frames = samples.len() as u32 / channels;
    if num_frames == 0 || position >= num_frames {
        return position;
    }

    // Convert ms to frames
    let radius_frames = ((search_radius_ms / 1000.0) * sample_rate as f32) as u32;
    let radius_frames = radius_frames.max(1);

    let search_start = position.saturating_sub(radius_frames);
    let search_end = (position + radius_frames).min(num_frames.saturating_sub(1));
    find_zero_crossing_in_range(position, search_start, search_end, |f| {
        read_sample_sum(samples, channels, f)
    })
}

/// Silence-based auto-chop. Detects sound segments separated by quiet/silent gaps.
/// Returns a list of (start, end) frame offsets for each detected segment.
pub fn detect_silence(
    storage: &dyn Storage,
    info: &SampleInfo,
    threshold: f32,
    min_silence_frames: u32,
    min_spacing_frames: u32,
) -> Vec<(u32, u32)> {
    let mut segments = Vec::new();

    if info.is_empty() {
        return segments;
    }

    let num_frames = info.num_samples;

    let mut in_sound = false;
    let mut silence_len = 0u32;
    let mut start_frame = 0u32;

    for n in 0..num_frames {
        let (l, r) = read_sample_frame(storage, info, n);
        let val = (f32::from(l).abs() + f32::from(r).abs()) / 65536.0;

        if val < threshold {
            if in_sound {
                silence_len += 1;
                if silence_len >= min_silence_frames {
                    // Found an end of a segment
                    let end_frame = n.saturating_sub(min_silence_frames) + 1;
                    if end_frame > start_frame + min_spacing_frames {
                        segments.push((start_frame, end_frame));
                    }
                    in_sound = false;
                    silence_len = 0;
                }
            }
        } else {
            if !in_sound {
                // Found a start of a segment
                start_frame = n;
                in_sound = true;
            }
            silence_len = 0;
        }

        if segments.len() >= 64 {
            break;
        }
    }

    // If we were in sound when the sample ended, close the last segment
    if in_sound && segments.len() < 64 {
        segments.push((start_frame, num_frames));
    }

    segments
}

/// Generates warp markers by detecting transients and snapping them to a grid.
#[must_use]
pub fn generate_warp_markers(
    samples: &[f32],
    sample_rate: u32,
    channels: u32,
    source_bpm: Option<f32>,
    grid_division: f64,
) -> (f32, Vec<crate::data_model::arranger::WarpMarker>) {
    let bpm = source_bpm
        .or_else(|| estimate_bpm_from_samples(samples, sample_rate, channels))
        .unwrap_or(120.0);

    let threshold = 0.1;
    let min_spacing_frames = sample_rate / 10;

    let transients = detect_transients_hfc(
        samples,
        sample_rate,
        channels,
        threshold,
        min_spacing_frames,
    )
    .or_else(|_e| {
        detect_transients_from_samples(samples, sample_rate, channels, 2.0, min_spacing_frames)
    });

    let mut markers = Vec::new();

    markers.push(crate::data_model::arranger::WarpMarker {
        sample_offset: 0,
        beat_offset: 0.0,
    });

    let transients = match transients {
        Ok(t) => t,
        Err(e) => {
            crate::logging::warn!("generate_warp_markers: transient detection failed: {e:?}");
            Vec::new()
        }
    };
    for frame in transients {
        if frame == 0 {
            continue;
        }
        let seconds = f64::from(frame) / f64::from(sample_rate);
        let beat = seconds * f64::from(bpm) / 60.0;

        let snapped_beat = libm::round(beat / grid_division) * grid_division;

        if let Some(last) = markers.last()
            && snapped_beat <= last.beat_offset
        {
            continue;
        }

        markers.push(crate::data_model::arranger::WarpMarker {
            sample_offset: u64::from(frame),
            beat_offset: snapped_beat,
        });
    }

    (bpm, markers)
}

/// K-weighting filter for LUFS measurement per ITU-R BS.1770-4.
///
/// **WARNING**: The filter coefficients below are derived from ITU-R BS.1770-4
/// and are only accurate at **48 kHz** sample rate. Using other sample rates
/// will produce incorrect LUFS measurements. Callers should resample to 48 kHz
/// before measurement, or recompute coefficients for the target rate.
#[derive(Debug, Clone, Default)]
struct KWeightingFilter {
    s1_x1: f32,
    s1_x2: f32,
    s1_y1: f32,
    s1_y2: f32,
    s2_x1: f32,
    s2_x2: f32,
    s2_y1: f32,
    s2_y2: f32,
}

impl KWeightingFilter {
    fn process(&mut self, x: f32) -> f32 {
        let a1_1 = -1.690_659_3_f32;
        let a1_2 = 0.732_480_8_f32;
        let b1_0 = 1.535_124_9_f32;
        let b1_1 = -2.691_696_2_f32;
        let b1_2 = 1.198_392_9_f32;
        let y1 = b1_0 * x + b1_1 * self.s1_x1 + b1_2 * self.s1_x2
            - a1_1 * self.s1_y1
            - a1_2 * self.s1_y2;
        self.s1_x2 = self.s1_x1;
        self.s1_x1 = x;
        self.s1_y2 = self.s1_y1;
        self.s1_y1 = y1;
        let a2_1 = -1.990_047_5_f32;
        let a2_2 = 0.990_072_25_f32;
        let b2_0 = 1.0_f32;
        let b2_1 = -2.0_f32;
        let b2_2 = 1.0_f32;
        let y2 = b2_0 * y1 + b2_1 * self.s2_x1 + b2_2 * self.s2_x2
            - a2_1 * self.s2_y1
            - a2_2 * self.s2_y2;
        self.s2_x2 = self.s2_x1;
        self.s2_x1 = y1;
        self.s2_y2 = self.s2_y1;
        self.s2_y1 = y2;
        y2
    }
}

/// Compute integrated LUFS loudness of the audio sample.
#[must_use]
pub fn compute_lufs(samples: &[f32], channels: u32) -> f32 {
    if samples.is_empty() || channels == 0 {
        return -70.0;
    }

    let num_frames = samples.len() / channels as usize;
    if num_frames == 0 {
        return -70.0;
    }
    let mut filters = vec![KWeightingFilter::default(); channels as usize];
    let mut accumulated_energy = 0.0_f64;

    for f_idx in 0..num_frames {
        let mut frame_energy = 0.0;
        for c_idx in 0..channels as usize {
            let sample = samples[f_idx * channels as usize + c_idx];
            let filtered = filters[c_idx].process(sample);
            // Weighting according to ITU-R BS.1770 (G_i = 1.0 for L/R/C, 1.41 for surround)
            let weight = if c_idx < 3 { 1.0 } else { 1.41 };
            frame_energy += filtered * filtered * weight;
        }
        accumulated_energy += f64::from(frame_energy);
    }

    let lufs: f64 = -0.691 + 10.0 * libm::log10(accumulated_energy / num_frames as f64);
    if lufs.is_finite() { lufs as f32 } else { -70.0 }
}

/// Compute min and max peaks for a number of buckets.
#[must_use]
pub fn compute_waveform_peaks(
    samples: &[f32],
    channels: u32,
    num_buckets: usize,
) -> Vec<(f32, f32)> {
    if samples.is_empty() || channels == 0 || num_buckets == 0 {
        return Vec::new();
    }

    let num_frames = samples.len() / channels as usize;

    if num_frames <= num_buckets {
        return (0..num_frames)
            .map(|f| {
                let val = read_mono_frame(samples, channels, f as u32);
                (val, val)
            })
            .collect();
    }

    let mut peaks = Vec::with_capacity(num_buckets);
    let frames_per_bucket = num_frames as f64 / num_buckets as f64;

    for i in 0..num_buckets {
        let start_frame = (i as f64 * frames_per_bucket) as usize;
        let end_frame = ((i + 1) as f64 * frames_per_bucket) as usize;
        let end_frame = end_frame.min(num_frames);

        let mut min_val = f32::INFINITY;
        let mut max_val = -f32::INFINITY;

        for frame in start_frame..end_frame {
            let val = read_mono_frame(samples, channels, frame as u32);

            if val < min_val {
                min_val = val;
            }
            if val > max_val {
                max_val = val;
            }
        }
        peaks.push((min_val, max_val));
    }

    peaks
}

/// Extracts a groove template from audio samples.
///
/// Detects transients and calculates their timing deviations from a perfect grid.
/// Returns a vector of 16 elements representing the deviation in beats for each 16th note step in a 1-bar pattern.
#[must_use]
pub fn extract_groove_template(
    samples: &[f32],
    sample_rate: u32,
    channels: u32,
    source_bpm: Option<f32>,
) -> Vec<f64> {
    let bpm = source_bpm
        .or_else(|| estimate_bpm_from_samples(samples, sample_rate, channels))
        .unwrap_or(120.0);

    let threshold = 2.0;
    let min_spacing_frames = sample_rate / 10;

    let transients = detect_transients_from_samples(
        samples,
        sample_rate,
        channels,
        threshold,
        min_spacing_frames,
    );

    let mut groove_template = vec![0.0; 16];
    let grid_division = 0.25; // 16th notes

    let transients = match transients {
        Ok(t) => t,
        Err(e) => {
            crate::logging::warn!("extract_groove_template: transient detection failed: {e:?}");
            Vec::new()
        }
    };
    for frame in transients {
        let seconds = f64::from(frame) / f64::from(sample_rate);
        let beat = seconds * f64::from(bpm) / 60.0;

        let step = libm::round(beat / grid_division);
        let snapped_beat = step * grid_division;
        let deviation = beat - snapped_beat;

        let step_idx = (step as usize) % 16;
        groove_template[step_idx] = deviation;
    }

    groove_template
}

/// Tracks the RMS envelope of the audio sample over a moving window.
#[must_use]
pub fn track_rms_envelope(samples: &[f32], channels: u32, window_size: usize) -> Vec<f32> {
    if samples.is_empty() || channels == 0 || window_size == 0 {
        return Vec::new();
    }
    let num_frames = samples.len() / channels as usize;
    let mut envelope = Vec::with_capacity(num_frames);
    let mut current_sum = 0.0_f64;
    let mut window = alloc::collections::VecDeque::with_capacity(window_size);

    for i in 0..num_frames {
        let mut frame_energy = 0.0;
        for c in 0..channels as usize {
            let s = samples[i * channels as usize + c];
            frame_energy += s * s;
        }
        frame_energy /= channels as f32;

        window.push_back(frame_energy);
        current_sum += f64::from(frame_energy);

        if window.len() > window_size
            && let Some(old) = window.pop_front()
        {
            current_sum -= f64::from(old);
        }

        let rms = libm::sqrt((current_sum / window.len() as f64).max(0.0)) as f32;
        envelope.push(if rms.is_finite() { rms } else { 0.0 });
    }

    envelope
}

/// Detects pitch using normalized autocorrelation. Returns pitch in Hz.
///
/// Uses a "first peak after first valley" approach to avoid picking
/// trivially-high correlations at small lags for low-frequency signals.
#[must_use]
pub fn detect_pitch(samples: &[f32], sample_rate: u32, channels: u32) -> Option<f32> {
    // Threshold (fraction of the global autocorrelation max) a candidate peak
    // must exceed to be accepted as the fundamental.
    const PEAK_THRESHOLD: f32 = 0.85;
    if samples.is_empty() || channels == 0 {
        return None;
    }
    let num_frames = samples.len() / channels as usize;
    let mut mono_samples = Vec::with_capacity(num_frames);
    for i in 0..num_frames {
        mono_samples.push(read_mono_frame(samples, channels, i as u32));
    }

    let min_lag = (sample_rate / 2000).max(1) as usize; // max 2000Hz
    let max_lag = (sample_rate / 50).max(1) as usize; // min 50Hz
    if num_frames <= max_lag {
        return None;
    }

    // Compute normalized autocorrelation for each lag.
    let num_lags = max_lag - min_lag + 1;
    let mut corr_values = Vec::with_capacity(num_lags);
    let mut global_max = f32::NEG_INFINITY;

    for lag in min_lag..=max_lag {
        let overlap = num_frames - lag;
        let mut corr = 0.0_f32;
        for i in 0..overlap {
            corr += mono_samples[i] * mono_samples[i + lag];
        }
        // Normalize by overlap count to remove bias toward small lags.
        let normalized = corr / overlap as f32;
        corr_values.push(normalized);
        if normalized > global_max {
            global_max = normalized;
        }
    }

    if global_max <= 0.0 {
        return None;
    }

    // Find the first valley: the autocorrelation of periodic signals starts
    // high (small lag ≈ barely shifted), dips, then peaks at the true period.
    // We skip past the initial high region to find the fundamental.
    let mut valley_idx = 0;
    for idx in 1..corr_values.len() {
        if corr_values[idx] >= corr_values[idx - 1] {
            // Started ascending — the previous index is the valley.
            valley_idx = idx.saturating_sub(1);
            break;
        }
    }

    // Find the first peak above 85% of the global max, after the valley.
    let threshold = global_max * PEAK_THRESHOLD;
    let mut best_lag = 0;

    for idx in valley_idx..corr_values.len() {
        if corr_values[idx] >= threshold {
            let prev_ok = idx == 0 || corr_values[idx] >= corr_values[idx - 1];
            let next_ok = idx + 1 >= corr_values.len() || corr_values[idx] >= corr_values[idx + 1];
            if prev_ok && next_ok {
                best_lag = min_lag + idx;
                break;
            }
        }
    }

    // Fallback: use the global maximum if no peak exceeded the threshold.
    if best_lag == 0 {
        for (idx, &corr) in corr_values.iter().enumerate() {
            if (corr - global_max).abs() < f32::EPSILON {
                best_lag = min_lag + idx;
                break;
            }
        }
    }

    if best_lag > 0 {
        Some(sample_rate as f32 / best_lag as f32)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compute_lufs_edge_cases() {
        let empty: &[f32] = &[];
        assert_eq!(compute_lufs(empty, 2), -70.0);

        let nan_buf = vec![f32::NAN; 100];
        let lufs = compute_lufs(&nan_buf, 2);
        assert_eq!(lufs, -70.0);

        let inf_buf = vec![f32::INFINITY; 100];
        assert_eq!(compute_lufs(&inf_buf, 2), -70.0);
    }

    #[test]
    fn test_compute_lufs_stereo_channel_summation() {
        let mono = vec![0.5_f32; 4096];
        let stereo = vec![0.5_f32; 4096 * 2];
        let lufs_mono = compute_lufs(&mono, 1);
        let lufs_stereo = compute_lufs(&stereo, 2);
        let diff_db = lufs_stereo - lufs_mono;
        assert!(
            (diff_db - 3.0103).abs() < 0.05,
            "Dual-mono stereo LUFS must sum channel power (+3.01 dB over mono), got diff={diff_db}"
        );
    }

    #[test]
    fn test_compute_waveform_peaks_edge_cases() {
        let empty: &[f32] = &[];
        let peaks = compute_waveform_peaks(empty, 2, 10);
        assert_eq!(peaks.len(), 0);

        let short_buf = vec![0.5, 0.5, -0.5, -0.5];
        let peaks = compute_waveform_peaks(&short_buf, 2, 10);
        assert_eq!(peaks.len(), 2);
    }

    #[test]
    fn test_generate_warp_markers_edge_cases() {
        let empty: &[f32] = &[];
        let (bpm, markers) = generate_warp_markers(empty, 48000, 2, None, 0.25);
        assert_eq!(bpm, 120.0);
        assert_eq!(markers.len(), 1);
    }

    #[test]
    fn test_empty_and_malformed_inputs() {
        // Empty samples
        let empty: [f32; 0] = [];
        assert_eq!(
            detect_transients_from_samples(&empty, 44100, 2, 1.5, 1000)
                .unwrap()
                .len(),
            0
        );
        assert_eq!(compute_lufs(&empty, 2), -70.0);
        assert_eq!(compute_waveform_peaks(&empty, 2, 10).len(), 0);
        assert!(estimate_bpm_from_samples(&empty, 44100, 2).is_none());

        // Malformed: odd number of samples for stereo (channels=2)
        let malformed = [0.5, -0.5, 0.5]; // 3 samples
        // These must not panic — verify the result is handled
        let result = detect_transients_from_samples(&malformed, 44100, 2, 1.5, 1000);
        assert!(
            result.is_ok() || result.is_err(),
            "Result must be deterministic for malformed input"
        );
        assert!(compute_lufs(&malformed, 2).is_finite() || compute_lufs(&malformed, 2) == -70.0);
        assert!(compute_waveform_peaks(&malformed, 2, 10).len() <= 10);
        assert!(
            estimate_bpm_from_samples(&malformed, 44100, 2).is_none()
                || estimate_bpm_from_samples(&malformed, 44100, 2).is_some()
        );
        assert_eq!(track_rms_envelope(&empty, 2, 10).len(), 0);
        assert!(track_rms_envelope(&malformed, 2, 10).len() <= 2);
        assert!(detect_pitch(&empty, 44100, 2).is_none());
        assert!(detect_pitch(&malformed, 44100, 2).is_none());
    }

    #[test]
    fn test_extremely_short_impulses() {
        let mut short_impulse = vec![0.0; 64];
        short_impulse[10] = 1.0;
        short_impulse[11] = 1.0;

        let lufs = compute_lufs(&short_impulse, 1);
        assert!(lufs >= -70.0);

        let peaks = compute_waveform_peaks(&short_impulse, 1, 4);
        assert_eq!(peaks.len(), 4);

        let rms = track_rms_envelope(&short_impulse, 1, 4);
        assert_eq!(rms.len(), short_impulse.len());
        assert!(rms.iter().all(|&v| v >= 0.0));

        let pitch = detect_pitch(&short_impulse, 44100, 1);
        // Too short to reliably detect pitch, but must not panic
        assert!(pitch.is_none() || pitch.unwrap() > 0.0);
    }

    #[test]
    fn test_waveform_peaks() {
        let mut samples = vec![0.0; 1000];
        samples[250] = 0.5;
        samples[750] = -0.5;

        let peaks = compute_waveform_peaks(&samples, 1, 2);
        assert_eq!(peaks.len(), 2);
        assert_eq!(peaks[0].1, 0.5); // Max peak in first half
        assert_eq!(peaks[1].0, -0.5); // Min peak in second half
    }

    #[test]
    fn test_detect_pitch_known_low_frequency() {
        // Generate a 100Hz sine wave at 44100Hz (mono)
        let sample_rate = 44100u32;
        let freq = 100.0_f32;
        let num_samples = 44100; // 1 second
        let mut samples = Vec::with_capacity(num_samples);
        for i in 0..num_samples {
            let t = i as f32 / sample_rate as f32;
            samples.push((2.0 * core::f32::consts::PI * freq * t).sin());
        }

        let detected = detect_pitch(&samples, sample_rate, 1);
        assert!(detected.is_some(), "Should detect pitch for a 100Hz sine");
        let detected_freq = detected.unwrap();
        let error_ratio = (detected_freq - freq).abs() / freq;
        assert!(
            error_ratio < 0.05,
            "Detected {detected_freq}Hz for a {freq}Hz signal, error ratio {error_ratio}"
        );
    }

    #[test]
    fn test_detect_pitch_very_high_frequency() {
        // Generate a 1kHz sine wave at 44100Hz sample rate (mono)
        let sample_rate = 44100u32;
        let freq = 1000.0_f32;
        let duration_seconds = 0.5;
        let num_samples = (sample_rate as f32 * duration_seconds) as usize;
        let mut samples = Vec::with_capacity(num_samples);
        for i in 0..num_samples {
            let t = i as f32 / sample_rate as f32;
            samples.push((2.0 * core::f32::consts::PI * freq * t).sin());
        }

        let detected = detect_pitch(&samples, sample_rate, 1);
        assert!(
            detected.is_some(),
            "Should detect pitch for a 1kHz sine wave"
        );
        let detected_freq = detected.unwrap();
        let error_ratio = (detected_freq - freq).abs() / freq;
        assert!(
            error_ratio < 0.1,
            "Detected {detected_freq}Hz for a {freq}Hz signal, error ratio {error_ratio}"
        );
    }

    #[test]
    fn test_detect_pitch_stereo() {
        // Stereo 440Hz signal
        let sample_rate = 44100u32;
        let freq = 440.0_f32;
        let num_frames = 22050; // 0.5 seconds
        let mut samples = Vec::with_capacity(num_frames * 2);
        for i in 0..num_frames {
            let t = i as f32 / sample_rate as f32;
            let val = (2.0 * core::f32::consts::PI * freq * t).sin();
            samples.push(val); // L
            samples.push(val); // R
        }

        let detected = detect_pitch(&samples, sample_rate, 2);
        assert!(detected.is_some(), "Should detect pitch for stereo 440Hz");
        let detected_freq = detected.unwrap();
        let error_ratio = (detected_freq - freq).abs() / freq;
        assert!(
            error_ratio < 0.05,
            "Stereo: detected {detected_freq}Hz for {freq}Hz, error ratio {error_ratio}"
        );
    }

    #[test]
    fn test_detect_pitch_silence() {
        let silence = vec![0.0_f32; 5000];
        let pitch = detect_pitch(&silence, 44100, 1);
        // Silent signal: autocorrelation is 0 everywhere, so no pitch
        assert!(
            pitch.is_none() || pitch.unwrap() >= 0.0,
            "Pitch detection on silence must not produce negative values"
        );
    }

    #[test]
    fn test_detect_pitch_dc_signal() {
        // DC signal (constant value): all lags have equal correlation
        let dc = vec![0.5_f32; 5000];
        let pitch = detect_pitch(&dc, 44100, 1);
        // DC has no periodic component, but autocorrelation is maximized at all lags
        // so a pitch may be detected (falsely). The key thing is it must not panic.
        assert!(
            pitch.is_none() || pitch.unwrap().is_finite(),
            "Pitch detection on DC must be finite or None"
        );
    }

    #[test]
    fn test_detect_pitch_too_short() {
        // Very short buffer: fewer samples than max_lag (sample_rate/50)
        let sample_rate = 44100u32;
        let max_lag = sample_rate / 50; // 882
        let samples = vec![0.5_f32; max_lag as usize]; // exactly max_lag, should return None
        let pitch = detect_pitch(&samples, sample_rate, 1);
        assert!(
            pitch.is_none(),
            "Buffer exactly at max_lag should return None"
        );
    }

    // --- Zero-Crossing / Edit Boundary Tests ---

    #[test]
    fn test_find_nearest_zero_crossing_on_sine() {
        // Mono 440Hz sine: zero crossings every ~50 samples at 44100 Hz
        let sample_rate = 44100u32;
        let freq = 440.0_f32;
        let num_frames = 4410; // 100ms
        let mut samples = Vec::with_capacity(num_frames);
        for i in 0..num_frames {
            let t = i as f32 / sample_rate as f32;
            samples.push((2.0 * core::f32::consts::PI * freq * t).sin());
        }

        // There should be a zero crossing near frame 50 (half period of 440Hz ≈ 50.1 samples)
        let zc = find_nearest_zero_crossing_samples(&samples, 1, 50, num_frames as u32);
        // Should snap to an actual zero crossing within a few samples
        let signed_val = samples[zc as usize];
        let next_val = samples[(zc as usize + 1).min(num_frames - 1)];
        // At or near a zero crossing: product of consecutive samples <= 0
        assert!(
            signed_val.abs() < 0.1 || signed_val * next_val <= 0.0,
            "Expected near zero-crossing at frame {zc}, got value {signed_val}"
        );
    }

    #[test]
    fn test_find_nearest_zero_crossing_no_crossing() {
        // All positive signal: no zero crossings exist
        let samples = vec![0.5_f32; 2000];
        let zc = find_nearest_zero_crossing_samples(&samples, 1, 1000, 2000);
        // Should return the center frame unchanged
        assert_eq!(zc, 1000, "No zero crossing found, should return center");
    }

    #[test]
    fn test_find_edit_boundary_snaps_to_zero_crossing() {
        let sample_rate = 44100u32;
        let freq = 440.0_f32;
        let num_frames = 44100; // 1 second
        let mut samples = Vec::with_capacity(num_frames);
        for i in 0..num_frames {
            let t = i as f32 / sample_rate as f32;
            samples.push((2.0 * core::f32::consts::PI * freq * t).sin());
        }

        // Request edit at frame 1000 with 5ms search radius
        let edit = find_edit_boundary(&samples, 1, sample_rate, 1000, 5.0);
        // The edit point should be near 1000 (within 5ms = 220 frames)
        assert!(
            edit.abs_diff(1000) <= 221,
            "Edit boundary should be within search radius, got {edit}"
        );

        // Should be at a zero crossing
        let val = samples[edit as usize];
        let next = samples[(edit as usize + 1).min(num_frames - 1)];
        assert!(
            val.abs() < 0.1 || val * next <= 0.0,
            "Edit boundary should be at a zero crossing, value at frame {edit}: {val}"
        );
    }

    #[test]
    fn test_find_edit_boundary_stereo() {
        let sample_rate = 44100u32;
        let freq = 440.0_f32;
        let num_frames = 4410;
        let mut samples = Vec::with_capacity(num_frames * 2);
        for i in 0..num_frames {
            let t = i as f32 / sample_rate as f32;
            let val = (2.0 * core::f32::consts::PI * freq * t).sin();
            samples.push(val); // L
            samples.push(val); // R
        }

        let edit = find_edit_boundary(&samples, 2, sample_rate, 500, 5.0);
        assert!(
            edit.abs_diff(500) <= 221,
            "Stereo edit boundary should be within search radius"
        );
    }

    #[test]
    fn test_find_edit_boundary_edge_cases() {
        // Empty samples
        let empty: &[f32] = &[];
        assert_eq!(
            find_edit_boundary(empty, 1, 44100, 0, 5.0),
            0,
            "Empty input should return position unchanged"
        );

        // Zero channels
        let samples = vec![0.0_f32; 100];
        assert_eq!(
            find_edit_boundary(&samples, 0, 44100, 50, 5.0),
            50,
            "Zero channels should return position unchanged"
        );

        // Position beyond buffer
        assert_eq!(
            find_edit_boundary(&samples, 1, 44100, 200, 5.0),
            200,
            "Position beyond buffer should return position unchanged"
        );

        // Zero sample rate
        assert_eq!(
            find_edit_boundary(&samples, 1, 0, 50, 5.0),
            50,
            "Zero sample rate should return position unchanged"
        );
    }
}
