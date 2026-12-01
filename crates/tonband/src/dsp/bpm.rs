use alloc::vec::Vec;

use crate::constants::{MAX_BPM, MIN_BPM};

/// Simple onset detection function (energy difference)
fn compute_onsets(samples: &[f32], window_size: usize, hop_size: usize) -> Vec<f32> {
    let mut onsets = Vec::new();
    let mut prev_energy = 0.0;

    let mut i = 0;
    while i + window_size <= samples.len() {
        let mut energy = 0.0;
        for j in 0..window_size {
            let s = samples[i + j];
            energy += s * s;
        }
        let diff = (energy - prev_energy).max(0.0);
        onsets.push(diff);
        prev_energy = energy;
        i += hop_size;
    }

    onsets
}

/// Autocorrelation based BPM estimation
#[must_use]
pub fn estimate_bpm(samples: &[f32], sample_rate: f32) -> Option<f32> {
    if samples.is_empty() {
        return None;
    }

    let window_size = 1024;
    let hop_size = 512;
    let onsets = compute_onsets(samples, window_size, hop_size);
    if onsets.is_empty() {
        return None;
    }

    // Autocorrelation of onsets
    let max_lag_val = (sample_rate / hop_size as f32 * (60.0 / MIN_BPM)) as usize;
    let max_lag = onsets.len().min(max_lag_val); // up to ~2 seconds lag (MIN_BPM min)

    let min_lag = (sample_rate / hop_size as f32 * (60.0 / MAX_BPM)) as usize; // min lag ~250ms (MAX_BPM max)

    if max_lag <= min_lag {
        return None;
    }

    let mut best_lag = min_lag;
    let mut max_corr = 0.0;

    for lag in min_lag..=max_lag {
        let mut corr = 0.0;
        for i in 0..(onsets.len() - lag) {
            corr += onsets[i] * onsets[i + lag];
        }
        if corr > max_corr {
            max_corr = corr;
            best_lag = lag;
        }
    }

    if max_corr == 0.0 {
        return None;
    }

    let hop_duration = hop_size as f32 / sample_rate;
    let beat_duration = best_lag as f32 * hop_duration;
    let bpm = 60.0 / beat_duration;

    Some(bpm)
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    #[test]
    fn test_estimate_bpm_perfect_impulses() {
        let sample_rate = 44100.0;
        let bpm = 120.0;
        let beat_duration = 60.0 / bpm;

        // Generate 5 seconds of audio at 120 BPM
        let total_samples = (sample_rate * 5.0) as usize;
        let mut samples = vec![0.0f32; total_samples];

        let samples_per_beat = (sample_rate * beat_duration) as usize;

        for i in 0..10 {
            let idx = i * samples_per_beat;
            if idx < total_samples {
                samples[idx] = 1.0;
            }
        }

        let estimated = estimate_bpm(&samples, sample_rate);
        assert!(estimated.is_some());
        let est = estimated.unwrap();
        // The hop size of 512 limits resolution, but 120 falls nicely on lag 43 (120.16 bpm)
        assert!((est - bpm).abs() < 1.0, "Expected around 120, got {est}");
    }

    #[test]
    fn test_estimate_bpm_acoustic_drum_loop_and_noise() {
        let sample_rate = 44100.0;
        let bpm = 140.0;
        let beat_duration = 60.0 / bpm;
        let total_samples = (sample_rate * 6.0) as usize;
        let mut samples = vec![0.0f32; total_samples];

        let samples_per_beat = (sample_rate * beat_duration) as usize;
        let samples_per_8th = samples_per_beat / 2;

        for i in 0..24 {
            let idx = i * samples_per_8th;
            if idx >= total_samples {
                continue;
            }

            // Add noise burst for every 8th note (hi-hat)
            for j in 0..500 {
                if idx + j < total_samples {
                    // pseudo-random noise
                    let noise = ((idx + j) as f32 * 123.456).sin() * 0.1;
                    samples[idx + j] += noise;
                }
            }

            // Add strong low-freq burst for kicks (downbeats)
            if i % 2 == 0 {
                for j in 0..2000 {
                    if idx + j < total_samples {
                        let envelope = 1.0 - (j as f32 / 2000.0);
                        let kick = (j as f32 * 0.05).sin() * envelope;
                        samples[idx + j] += kick * 0.8;
                    }
                }
            }
        }

        let estimated = estimate_bpm(&samples, sample_rate);
        assert!(estimated.is_some());
        let est = estimated.unwrap();

        // Hop-size quantisation limits resolution to ~1.2 BPM at 140 BPM.
        assert!((est - bpm).abs() < 2.5, "Expected around 140, got {est}");
    }

    #[test]
    fn test_estimate_bpm_empty_input_returns_none() {
        let result = estimate_bpm(&[], 44100.0);
        assert!(result.is_none(), "Empty input should return None");
    }

    #[test]
    fn test_estimate_bpm_short_input_returns_none() {
        // Input shorter than window_size (1024) should return None
        let samples = vec![0.0f32; 500];
        let result = estimate_bpm(&samples, 44100.0);
        assert!(result.is_none(), "Short input should return None");
    }

    #[test]
    fn test_estimate_bpm_result_in_valid_range() {
        let sample_rate = 44100.0;
        let bpm = 90.0;
        let beat_duration = 60.0 / bpm;
        let total_samples = (sample_rate * 8.0) as usize;
        let mut samples = vec![0.0f32; total_samples];
        let samples_per_beat = (sample_rate * beat_duration) as usize;

        for i in 0..12 {
            let idx = i * samples_per_beat;
            if idx < total_samples {
                // Impulse at each beat
                samples[idx] = 1.0;
            }
        }

        let estimated = estimate_bpm(&samples, sample_rate);
        if let Some(est) = estimated {
            assert!(
                est > 30.0 && est < 300.0,
                "BPM estimate should be in a reasonable range, got {est}"
            );
        }
    }
}
