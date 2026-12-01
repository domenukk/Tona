use alloc::vec::Vec;

use crate::{
    data_model::{SampleInfo, Storage},
    dsp::visualization::read_sample_frame,
};

const SHORT_WINDOW_MS: u64 = 5;
const LONG_WINDOW_MS: u64 = 50;
const MS_PER_SECOND: u64 = 1_000;
const MIN_SHORT_WINDOW_FRAMES: u64 = 1;
const MIN_LONG_WINDOW_FRAMES: u64 = 2;
/// Maximum supported transient sample rate (`384 kHz`, 8x 48 kHz) bounding the sliding ring
/// (`21,120` `f64` frames ≈ `169 KiB`) so corrupt headers like `u32::MAX` cannot OOM the heap.
const MAX_TRANSIENT_SAMPLE_RATE_HZ: u32 = 384_000;
const MAX_TRANSIENT_MARKERS: usize = 64;
const ONSET_BIN_DIVISOR: u32 = 100;
const ZC_SEARCH_RADIUS_FRAMES: u32 = 500;
const NOISE_FLOOR_OFFSET: f32 = 0.0001;

#[derive(Debug, PartialEq, Eq)]
pub enum AnalysisError {
    SizeExceeded(&'static str),
}

/// Core sliding-window transient detection, parameterised by closures.
///
/// `frame_energy` returns the energy at a given frame index.
/// `find_zc` snaps a detected transient frame to the nearest zero-crossing.
fn detect_transients_impl<E, Z>(
    num_frames: u32,
    sample_rate: u32,
    threshold: f32,
    min_spacing_frames: u32,
    frame_energy: E,
    find_zc: Z,
) -> Vec<u32>
where
    E: Fn(u32) -> f64,
    Z: Fn(u32, u32) -> u32,
{
    let mut transients = Vec::new();
    if sample_rate == 0 {
        crate::logging::warn!(
            "[transient] Ignoring detect_transients request with sample_rate=0 Hz"
        );
        return transients;
    }
    if sample_rate > MAX_TRANSIENT_SAMPLE_RATE_HZ {
        crate::logging::warn!(
            "[transient] Rejecting out-of-range sample_rate={sample_rate} Hz (max {MAX_TRANSIENT_SAMPLE_RATE_HZ} Hz)"
        );
        return transients;
    }

    let sr_u64 = u64::from(sample_rate);
    let short_u64 =
        ((sr_u64.saturating_mul(SHORT_WINDOW_MS)) / MS_PER_SECOND).max(MIN_SHORT_WINDOW_FRAMES);
    let long_u64 = ((sr_u64.saturating_mul(LONG_WINDOW_MS)) / MS_PER_SECOND)
        .max(MIN_LONG_WINDOW_FRAMES)
        .max(short_u64 + 1);
    let short_window = short_u64 as u32;
    let long_window = long_u64 as u32;
    let max_len_u64 = long_u64 + short_u64;

    if u64::from(num_frames) < max_len_u64 {
        return transients;
    }
    let max_len = max_len_u64 as usize;

    let mut energy_ring = Vec::with_capacity(max_len);
    energy_ring.resize(max_len, 0.0_f64);
    let mut ring_idx = 0usize;

    let mut short_sum = 0.0_f64;
    let mut long_sum = 0.0_f64;

    // Pre-fill the sliding window history with the first `max_len` frames
    for i in 0..max_len as u32 {
        let energy = frame_energy(i);
        energy_ring[i as usize] = energy;
        if i < long_window {
            long_sum += energy;
        } else {
            short_sum += energy;
        }
    }

    let mut last_transient = 0u32;

    for n in max_len as u32..num_frames {
        let current_frame = n - short_window;
        let short_avg = (short_sum / f64::from(short_window)) as f32;
        let long_avg = (long_sum / f64::from(long_window)) as f32;

        if short_avg > (long_avg + NOISE_FLOOR_OFFSET) * threshold
            && (transients.is_empty()
                || current_frame > last_transient.saturating_add(min_spacing_frames))
        {
            let best_frame = find_zc(current_frame, num_frames);
            transients.push(best_frame);
            last_transient = current_frame;

            if transients.len() >= MAX_TRANSIENT_MARKERS {
                break;
            }
        }

        let e_in = frame_energy(n);
        advance_energy_window(
            &mut energy_ring,
            &mut ring_idx,
            &mut short_sum,
            &mut long_sum,
            e_in,
            long_window as usize,
            max_len,
        );
    }

    transients
}

/// Algorithmic transient detection using Sliding Window Energy
/// Returns a list of frame offsets where transients were detected ("Machete" slice markers).
///
/// # Errors
///
/// Returns `AnalysisError::SizeExceeded` if the length of the audio buffer exceeds `u32::MAX`.
pub fn detect_transients(
    storage: &dyn Storage,
    info: &SampleInfo,
    threshold: f32,
    min_spacing_frames: u32,
) -> Result<Vec<u32>, AnalysisError> {
    if info.is_empty() {
        return Ok(Vec::new());
    }

    let num_frames = info.num_samples;
    let sample_rate = info.sample_rate;

    Ok(detect_transients_impl(
        num_frames,
        sample_rate,
        threshold,
        min_spacing_frames,
        |frame| {
            let (l, r) = read_sample_frame(storage, info, frame);
            let val = (f64::from(l).abs() + f64::from(r).abs()) / 65536.0;
            val * val
        },
        |center, total| {
            super::find_zero_crossing_in_range(
                center,
                center.saturating_sub(ZC_SEARCH_RADIUS_FRAMES.min(center)),
                center
                    .saturating_add(ZC_SEARCH_RADIUS_FRAMES)
                    .min(total.saturating_sub(1)),
                |f| {
                    let (l, r) = read_sample_frame(storage, info, f);
                    f32::from(l) + f32::from(r)
                },
            )
        },
    ))
}

/// Algorithmic transient detection using Sliding Window Energy on raw samples
/// Detect transients directly from in-memory floating point audio data.
///
/// # Errors
///
/// Returns `AnalysisError::SizeExceeded` if the length of the audio buffer exceeds `u32::MAX`.
pub fn detect_transients_from_samples(
    samples: &[f32],
    sample_rate: u32,
    channels: u32,
    threshold: f32,
    min_spacing_frames: u32,
) -> Result<Vec<u32>, AnalysisError> {
    let Some(channels_nz) = core::num::NonZeroU32::new(channels) else {
        return Ok(Vec::new());
    };
    if samples.is_empty() {
        return Ok(Vec::new());
    }

    let Ok(samples_len_u32) = u32::try_from(samples.len()) else {
        return Err(AnalysisError::SizeExceeded(
            "sample buffer length exceeds u32::MAX",
        ));
    };
    let num_frames = samples_len_u32 / channels_nz;

    Ok(detect_transients_impl(
        num_frames,
        sample_rate,
        threshold,
        min_spacing_frames,
        |frame| sample_frame_energy(samples, channels, frame),
        |center, total| super::find_nearest_zero_crossing_samples(samples, channels, center, total),
    ))
}

/// Advances the sliding energy window by one frame without emitting `rem_by_zero` traps.
pub(crate) fn advance_energy_window(
    energy_ring: &mut [f64],
    ring_idx: &mut usize,
    short_sum: &mut f64,
    long_sum: &mut f64,
    e_in: f64,
    long_window: usize,
    max_len: usize,
) {
    let Some(ring_len) = core::num::NonZeroUsize::new(max_len.min(energy_ring.len())) else {
        return;
    };
    let len = ring_len.get();
    let cur = if *ring_idx < len { *ring_idx } else { 0 };
    let leave_sum = cur.saturating_add(long_window);
    let short_leave_idx = if leave_sum < len {
        leave_sum
    } else if leave_sum - len < len {
        leave_sum - len
    } else {
        leave_sum % ring_len
    };
    let e_leave_short = energy_ring[short_leave_idx];
    let e_leave_long = energy_ring[cur];

    *short_sum = (*short_sum + e_in - e_leave_short).max(0.0);
    *long_sum = (*long_sum + e_leave_short - e_leave_long).max(0.0);

    energy_ring[cur] = e_in;
    let next = cur + 1;
    *ring_idx = if next < len { next } else { 0 };
}

/// Computes the energy of a single frame from raw sample data.
pub(crate) fn sample_frame_energy(samples: &[f32], channels: u32, frame: u32) -> f64 {
    let idx = (frame as usize) * (channels as usize);
    let val_l = samples[idx];
    let val_r = if channels > 1 {
        samples[idx + 1]
    } else {
        val_l
    };
    let val = f64::midpoint(f64::from(val_l).abs(), f64::from(val_r).abs());
    val * val
}

/// Core onset-curve computation, parameterised by a frame-energy closure.
///
/// Divides the audio into 10 ms bins, computes per-bin energy, then returns
/// the positive half-wave-rectified first-difference (the "onset curve").
fn calculate_onset_curve_impl<F: Fn(u32) -> f64>(
    num_frames: u32,
    sample_rate: u32,
    frame_energy: F,
) -> Option<Vec<f32>> {
    let frames_per_onset_bin = core::num::NonZeroU32::new(sample_rate / ONSET_BIN_DIVISOR)?;

    let num_bins = (num_frames / frames_per_onset_bin) as usize;
    let bin_frames = frames_per_onset_bin.get();

    let mut energy_bins = Vec::with_capacity(num_bins);

    for i in 0..num_bins {
        let mut energy = 0.0_f64;
        let Ok(bin_idx) = u32::try_from(i) else {
            return None;
        };
        let start_frame = bin_idx.saturating_mul(bin_frames);
        for j in 0..bin_frames {
            let frame = start_frame.saturating_add(j);
            if frame >= num_frames {
                break;
            }
            energy += frame_energy(frame);
        }
        energy_bins.push(energy as f32);
    }

    let mut onset_curve = Vec::with_capacity(num_bins);
    onset_curve.push(0.0);
    for i in 1..num_bins {
        let diff = energy_bins[i] - energy_bins[i - 1];
        onset_curve.push(if diff > 0.0 { diff } else { 0.0 });
    }

    Some(onset_curve)
}

fn calculate_onset_curve(storage: &dyn Storage, info: &SampleInfo) -> Option<Vec<f32>> {
    if info.is_empty() {
        return None;
    }
    calculate_onset_curve_impl(info.num_samples, info.sample_rate, |frame| {
        let (l, r) = read_sample_frame(storage, info, frame);
        let val_l = f64::from(l) / 32768.0;
        let val_r = f64::from(r) / 32768.0;
        val_l * val_l + val_r * val_r
    })
}

fn calculate_onset_curve_from_samples(
    samples: &[f32],
    sample_rate: u32,
    channels: u32,
) -> Option<Vec<f32>> {
    let channels_nz = core::num::NonZeroU32::new(channels)?;
    if samples.is_empty() {
        return None;
    }
    let Ok(samples_len_u32) = u32::try_from(samples.len()) else {
        return None;
    };
    let num_frames = samples_len_u32 / channels_nz;
    calculate_onset_curve_impl(num_frames, sample_rate, |frame| {
        let idx = (frame as usize) * (channels as usize);
        let val_l = samples[idx];
        let val_r = if channels > 1 {
            samples[idx + 1]
        } else {
            val_l
        };
        f64::from(val_l * val_l + val_r * val_r)
    })
}

/// Shared BPM estimation from an onset curve.
fn estimate_bpm_from_onset(onset_curve: Vec<f32>) -> Option<f32> {
    let min_lag = 30;
    let max_lag = 200;

    let autocorr = autocorrelate(&onset_curve, min_lag, max_lag);
    let best_lag = find_best_lag(&autocorr, min_lag)?;

    let bpm = (6000.0 / best_lag as f64) as f32;

    Some(bpm)
}

/// Estimate BPM of the audio sample.
/// Returns estimated BPM or None if analysis fails.
pub fn estimate_bpm(storage: &dyn Storage, info: &SampleInfo) -> Option<f32> {
    let onset_curve = calculate_onset_curve(storage, info)?;
    estimate_bpm_from_onset(onset_curve)
}

/// Estimate BPM from raw samples.
#[must_use]
pub fn estimate_bpm_from_samples(samples: &[f32], sample_rate: u32, channels: u32) -> Option<f32> {
    let onset_curve = calculate_onset_curve_from_samples(samples, sample_rate, channels)?;
    estimate_bpm_from_onset(onset_curve)
}

fn autocorrelate(signal: &[f32], min_lag: usize, max_lag: usize) -> Vec<f32> {
    let mut autocorr = Vec::with_capacity(max_lag - min_lag);
    autocorr.resize(max_lag - min_lag, 0.0);
    let n = signal.len();

    for lag in min_lag..max_lag {
        if lag >= n {
            break;
        }
        let mut sum = 0.0;
        let mut count = 0usize;
        for i in 0..n - lag {
            sum += signal[i] * signal[i + lag];
            count += 1;
        }
        autocorr[lag - min_lag] = sum / (count as f64) as f32;
    }

    autocorr
}

fn find_best_lag(autocorr: &[f32], min_lag: usize) -> Option<usize> {
    if autocorr.is_empty() {
        return None;
    }
    let mut max_val = autocorr[0];
    let mut best_lag = min_lag;

    for (i, &val) in autocorr.iter().enumerate() {
        if val > max_val {
            max_val = val;
            best_lag = min_lag + i;
        }
    }

    if max_val > 1e-6 { Some(best_lag) } else { None }
}

/// Algorithmic transient detection using Spectral-Flux High Frequency Content (HFC).
/// Returns frame indices where HFC onset peaks are detected, snapped to zero crossings.
///
/// # Errors
///
/// Returns `AnalysisError::SizeExceeded` if the length of the audio buffer exceeds `u32::MAX`.
pub fn detect_transients_hfc(
    samples: &[f32],
    sample_rate: u32,
    channels: u32,
    threshold: f32,
    min_spacing_frames: u32,
) -> Result<Vec<u32>, AnalysisError> {
    let Some(channels_nz) = core::num::NonZeroU32::new(channels) else {
        return Ok(Vec::new());
    };
    if samples.is_empty() || sample_rate == 0 {
        return Ok(Vec::new());
    }

    let Ok(samples_len_u32) = u32::try_from(samples.len()) else {
        return Err(AnalysisError::SizeExceeded(
            "sample buffer length exceeds u32::MAX",
        ));
    };
    let num_frames = samples_len_u32 / channels_nz;
    let frames_per_block_nz =
        match core::num::NonZeroU32::new((sample_rate / ONSET_BIN_DIVISOR).max(1)) {
            Some(nz) => nz,
            None => core::num::NonZeroU32::MIN,
        };
    let frames_per_block = frames_per_block_nz.get();

    let mut transients = Vec::new();
    let mut prev_hfc = 0.0_f32;
    let mut last_transient = 0u32;

    let num_blocks = num_frames / frames_per_block_nz;
    for b in 0..num_blocks {
        let start_frame = b * frames_per_block;
        let mut hfc = 0.0_f32;
        for f in 0..frames_per_block {
            let frame_idx = start_frame + f;
            if frame_idx >= num_frames {
                break;
            }
            let idx = (frame_idx as usize) * (channels as usize);
            let s0 = samples[idx];
            let s1 = if f > 0 {
                samples[idx - channels as usize]
            } else {
                s0
            };
            let diff = s0 - s1;
            hfc += diff * diff;
        }

        let onset = (hfc - prev_hfc).max(0.0);
        prev_hfc = hfc;

        if onset > threshold
            && (transients.is_empty() || start_frame > last_transient + min_spacing_frames)
        {
            let snapped = super::find_nearest_zero_crossing_samples(
                samples,
                channels,
                start_frame,
                num_frames,
            );
            transients.push(snapped);
            last_transient = start_frame;

            if transients.len() >= 64 {
                break;
            }
        }
    }

    Ok(transients)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_transients_from_samples_edge_cases() {
        let empty: &[f32] = &[];
        let t = detect_transients_from_samples(empty, 48000, 2, 2.0, 4800).unwrap();
        assert_eq!(t.len(), 0);

        let impulse = vec![1.0; 2];
        let t = detect_transients_from_samples(&impulse, 48000, 2, 2.0, 4800).unwrap();
        assert_eq!(t.len(), 0);

        let mut silent = vec![0.0; 48000 * 2];
        silent[48000] = 1.0;
        silent[48001] = 1.0;
        let _t = detect_transients_from_samples(&silent, 48000, 2, 0.5, 4800).unwrap();
    }

    #[test]
    fn test_estimate_bpm_from_samples_edge_cases() {
        let empty: &[f32] = &[];
        assert!(estimate_bpm_from_samples(empty, 48000, 2).is_none());

        let short = vec![1.0; 10];
        let result = estimate_bpm_from_samples(&short, 48000, 2);
        assert!(result.is_none() || result.unwrap() > 0.0);
    }

    #[test]
    fn test_extremely_short_impulses_transients() {
        let mut short_impulse = vec![0.0; 64];
        short_impulse[10] = 1.0;
        short_impulse[11] = 1.0;

        let transients = detect_transients_from_samples(&short_impulse, 44100, 1, 0.1, 5).unwrap();
        // May or may not detect depending on window size, but MUST NOT panic
        assert!(transients.len() <= 1);

        let bpm = estimate_bpm_from_samples(&short_impulse, 44100, 1);
        assert!(bpm.is_none() || bpm.unwrap() > 0.0);
    }

    #[test]
    fn test_detect_transients_hfc() {
        let mut audio = vec![0.0_f32; 44100];
        // Inject a high-frequency transient at frame 4410 (100ms)
        for (f, sample) in audio.iter_mut().enumerate().take(4450).skip(4410) {
            *sample = if f % 2 == 0 { 0.8 } else { -0.8 };
        }

        let transients = detect_transients_hfc(&audio, 44100, 1, 0.01, 1000).unwrap();
        assert_ne!(transients.len(), 0);
        assert!((transients[0] as i32 - 4410).abs() < 500);
    }

    #[test]
    fn test_detect_transients_extreme_and_low_sample_rates_no_panic() {
        struct MemStorage {
            bytes: alloc::vec::Vec<u8>,
        }
        impl Storage for MemStorage {
            fn read(&self, offset: usize, buf: &mut [u8]) -> usize {
                if offset >= self.bytes.len() {
                    return 0;
                }
                let avail = (self.bytes.len() - offset).min(buf.len());
                buf[..avail].copy_from_slice(&self.bytes[offset..offset + avail]);
                avail
            }
            fn write(&mut self, _offset: usize, _buf: &[u8]) -> usize {
                0
            }
            fn size(&self) -> usize {
                self.bytes.len()
            }
        }

        let frames = 256usize;
        let mut samples = alloc::vec![0.0_f32; frames];
        samples[128] = 1.0;
        samples[129] = -1.0;
        let mut pcm_bytes = alloc::vec![0_u8; frames * 2];
        pcm_bytes[256..258].copy_from_slice(&28_000_i16.to_le_bytes());
        let storage = MemStorage { bytes: pcm_bytes };

        for sr in [0_u32, 1, 19, 20, 100, 199, 85_900_000, u32::MAX] {
            let from_samples = detect_transients_from_samples(&samples, sr, 1, 2.0, 4)
                .expect("valid sample slice should not exceed u32::MAX");
            let info = SampleInfo {
                data_offset: 0,
                data_length: (frames * 2) as u32,
                sample_rate: sr,
                num_samples: frames as u32,
                channels: 1,
                bit_depth: 16,
                flags: 0,
            };
            let from_storage = detect_transients(&storage, &info, 2.0, 4)
                .expect("valid SampleInfo should not fail");
            if sr == 0 || sr >= 85_900_000 {
                assert!(
                    from_samples.is_empty() && from_storage.is_empty(),
                    "degenerate sample_rate={sr} must yield no transients without panic/OOM"
                );
            } else {
                for &pos in from_samples.iter().chain(from_storage.iter()) {
                    assert!(
                        pos < frames as u32,
                        "detected frame {pos} out of bounds for sample_rate={sr}"
                    );
                }
            }
        }

        // Massive bogus `num_samples` paired with corrupt huge `sample_rate` must return empty immediately without OOM.
        let huge_info = SampleInfo {
            data_offset: 0,
            data_length: u32::MAX,
            sample_rate: u32::MAX,
            num_samples: u32::MAX,
            channels: 1,
            bit_depth: 16,
            flags: 0,
        };
        let huge_res = detect_transients(&storage, &huge_info, 2.0, 4)
            .expect("corrupt huge sample_rate must return empty without OOM");
        assert_eq!(huge_res, Vec::<u32>::new());
    }
}
