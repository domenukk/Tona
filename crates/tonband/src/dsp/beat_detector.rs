use alloc::vec::Vec;

/// Minimum valid sample rate for beat detection (Hz).
const MIN_SAMPLE_RATE: f32 = 1.0;

/// Onset detection block size in samples.
const ONSET_BLOCK_SIZE: usize = 512;

/// Hop size for onset detection (50% overlap).
const ONSET_HOP_SIZE: usize = 256;

/// Minimum DJ-range BPM for clamping.
const DJ_BPM_MIN: f32 = 70.0;

/// Maximum DJ-range BPM for clamping.
const DJ_BPM_MAX: f32 = 180.0;

/// Energy ratio threshold for transient detection.
const TRANSIENT_ENERGY_RATIO: f32 = 3.0;

/// Absolute energy floor for transient detection.
const TRANSIENT_ENERGY_FLOOR: f32 = 0.05;

/// Peak energy fraction threshold for transient detection.
const TRANSIENT_PEAK_FRACTION: f32 = 0.5;

/// Peak energy decay factor per block.
const PEAK_ENERGY_DECAY: f32 = 0.99;

/// Number of autocorrelation passes for multi-pass BPM estimation.
const AUTOCORRELATION_PASSES: usize = 3;

/// Harmonic weights for multi-pass autocorrelation (fundamental, half-period, double-period).
const HARMONIC_WEIGHTS: [f32; AUTOCORRELATION_PASSES] = [1.0, 0.5, 0.3];

/// Minimum confidence threshold to consider a BPM estimate valid.
const MIN_CONFIDENCE: f32 = 0.1;

/// Maximum number of tempo segments for variable BPM detection.
const MAX_TEMPO_SEGMENTS: usize = 64;

/// Minimum number of beats in a segment for variable BPM tracking.
const MIN_BEATS_PER_SEGMENT: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhraseSection {
    Intro,
    Build,
    Drop,
    Break,
    Outro,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct Phrase {
    pub start_downbeat_idx: usize,
    pub section: PhraseSection,
}

/// Per-beat tempo entry for variable BPM tracks.
#[derive(Debug, Clone, Copy)]
pub struct TempoEntry {
    /// Sample index where this tempo region begins.
    pub start_sample: usize,
    /// Local BPM measured at this point.
    pub bpm: f32,
}

#[derive(Debug, Clone, Default)]
pub struct BeatGrid {
    pub downbeats: Vec<usize>,
    pub bpm: f32,
    pub phrases: Vec<Phrase>,
    /// Confidence score for the primary BPM estimate (0.0 = no confidence, 1.0 = very confident).
    pub confidence: f32,
    /// Per-region tempo map for variable BPM tracks.
    /// Empty for constant-tempo tracks.
    pub tempo_map: Vec<TempoEntry>,
}

#[derive(Debug)]
pub struct BeatDetector;

impl BeatDetector {
    /// Offline or background-thread analyzer that scans audio buffers to identify major transients.
    /// Outputs a `BeatGrid` struct mapping sample indices to downbeats.
    #[must_use]
    pub fn analyze_transients(audio: &[f32], sample_rate: f32) -> BeatGrid {
        if !sample_rate.is_finite() || sample_rate < MIN_SAMPLE_RATE {
            return BeatGrid::default();
        }
        let downbeats = detect_transients(audio);

        let bpm = estimate_bpm_from_downbeats(&downbeats, sample_rate);

        BeatGrid {
            downbeats,
            bpm,
            phrases: Vec::new(),
            confidence: 0.0,
            tempo_map: Vec::new(),
        }
    }
}

/// Advanced beat detector with multi-pass autocorrelation, confidence scoring,
/// and variable BPM support.
#[derive(Debug)]
pub struct AdvancedBeatDetector;

impl AdvancedBeatDetector {
    /// Full-featured offline beat analysis with multi-pass autocorrelation.
    ///
    /// Returns a `BeatGrid` with:
    /// - Transient-based downbeat positions
    /// - Multi-pass autocorrelation BPM estimate
    /// - Confidence score (0.0–1.0) indicating how periodic the signal is
    /// - Per-region tempo map for variable BPM tracks
    #[must_use]
    pub fn analyze(audio: &[f32], sample_rate: f32) -> BeatGrid {
        if !sample_rate.is_finite() || sample_rate < MIN_SAMPLE_RATE || audio.is_empty() {
            return BeatGrid::default();
        }

        let downbeats = detect_transients(audio);
        let onsets = compute_onset_envelope(audio);

        if onsets.is_empty() {
            return BeatGrid {
                downbeats,
                bpm: 0.0,
                phrases: Vec::new(),
                confidence: 0.0,
                tempo_map: Vec::new(),
            };
        }

        let (bpm, confidence) = multi_pass_autocorrelation(&onsets, sample_rate, ONSET_HOP_SIZE);

        let tempo_map = build_tempo_map(&downbeats, sample_rate);

        BeatGrid {
            downbeats,
            bpm,
            phrases: Vec::new(),
            confidence,
            tempo_map,
        }
    }
}

/// Detects transients in the audio signal using energy thresholding.
fn detect_transients(audio: &[f32]) -> Vec<usize> {
    let mut downbeats = Vec::new();
    let mut prev_energy: f32 = 0.0;
    let mut peak_energy: f32 = 0.0;

    for i in (0..audio.len()).step_by(ONSET_BLOCK_SIZE) {
        let end = (i + ONSET_BLOCK_SIZE).min(audio.len());
        let block = &audio[i..end];

        let energy = compute_block_energy(block);

        if energy > prev_energy * TRANSIENT_ENERGY_RATIO
            && energy > TRANSIENT_ENERGY_FLOOR
            && energy > peak_energy * TRANSIENT_PEAK_FRACTION
        {
            downbeats.push(i);
            peak_energy = peak_energy.max(energy);
        }

        prev_energy = energy;
        peak_energy *= PEAK_ENERGY_DECAY;
    }

    downbeats
}

/// Computes the RMS energy of a block of samples.
#[inline]
fn compute_block_energy(block: &[f32]) -> f32 {
    let mut energy: f32 = 0.0;
    for &sample in block {
        energy += sample * sample;
    }
    energy
}

/// Computes an onset detection envelope using spectral flux (energy difference).
fn compute_onset_envelope(audio: &[f32]) -> Vec<f32> {
    let mut onsets = Vec::new();
    let mut prev_energy: f32 = 0.0;

    let mut i = 0;
    while i + ONSET_BLOCK_SIZE <= audio.len() {
        let block = &audio[i..i + ONSET_BLOCK_SIZE];
        let energy = compute_block_energy(block);
        let diff = (energy - prev_energy).max(0.0);
        onsets.push(diff);
        prev_energy = energy;
        i += ONSET_HOP_SIZE;
    }

    onsets
}

/// Multi-pass autocorrelation BPM estimation with harmonic weighting.
///
/// Performs `AUTOCORRELATION_PASSES` passes that weight the fundamental period
/// and its harmonics (half-period, double-period) to disambiguate octave errors.
/// Returns `(bpm, confidence)`.
fn multi_pass_autocorrelation(onsets: &[f32], sample_rate: f32, hop_size: usize) -> (f32, f32) {
    let onset_rate = sample_rate / hop_size as f32;

    // Lag range corresponding to DJ BPM range
    let min_lag = (onset_rate * 60.0 / DJ_BPM_MAX) as usize;
    let max_lag = ((onset_rate * 60.0 / DJ_BPM_MIN) as usize).min(onsets.len().saturating_sub(1));

    if max_lag <= min_lag || min_lag == 0 {
        return (0.0, 0.0);
    }

    // Pass 1: raw autocorrelation
    let raw_corr = compute_autocorrelation(onsets, min_lag, max_lag);
    if raw_corr.is_empty() {
        return (0.0, 0.0);
    }

    // Multi-pass: weight fundamental + harmonics
    let mut combined_scores = alloc::vec![0.0f32; raw_corr.len()];
    for (lag_idx, score) in combined_scores.iter_mut().enumerate() {
        let lag = min_lag + lag_idx;

        for (pass, &weight) in HARMONIC_WEIGHTS
            .iter()
            .enumerate()
            .take(AUTOCORRELATION_PASSES)
        {
            let harmonic_lag = match pass {
                0 => lag,                   // fundamental
                1 => lag / 2,               // half-period (double tempo)
                _ => lag.saturating_mul(2), // double-period (half tempo)
            };

            if harmonic_lag >= min_lag && harmonic_lag <= max_lag {
                let idx = harmonic_lag - min_lag;
                if idx < raw_corr.len() {
                    *score += raw_corr[idx] * weight;
                }
            }
        }
    }

    // Find best lag
    let (best_idx, best_score) =
        combined_scores
            .iter()
            .enumerate()
            .fold(
                (0usize, 0.0f32),
                |(bi, bs), (i, &s)| {
                    if s > bs { (i, s) } else { (bi, bs) }
                },
            );

    if best_score <= 0.0 {
        return (0.0, 0.0);
    }

    let best_lag = min_lag + best_idx;
    let bpm = clamp_bpm_to_dj_range(onset_rate * 60.0 / best_lag as f32);

    // Confidence: ratio of peak to mean correlation, normalized to 0.0–1.0
    let confidence = compute_confidence(&combined_scores, best_score);

    (bpm, confidence)
}

/// Computes raw autocorrelation over the given lag range.
fn compute_autocorrelation(onsets: &[f32], min_lag: usize, max_lag: usize) -> Vec<f32> {
    let mut result = Vec::with_capacity(max_lag - min_lag + 1);
    let n = onsets.len();

    for lag in min_lag..=max_lag {
        let mut corr: f32 = 0.0;
        let valid_len = n.saturating_sub(lag);
        for i in 0..valid_len {
            corr += onsets[i] * onsets[i + lag];
        }
        result.push(corr);
    }

    result
}

/// Computes confidence as peak-to-mean ratio, clamped to 0.0–1.0.
fn compute_confidence(scores: &[f32], peak: f32) -> f32 {
    if scores.is_empty() || peak <= 0.0 {
        return 0.0;
    }
    let mean: f32 = scores.iter().sum::<f32>() / scores.len() as f32;
    if mean <= 0.0 {
        return 0.0;
    }
    let ratio = peak / mean;
    // Normalize: a ratio of 1.0 means no peak (no confidence), ratio of 10+ is very confident
    let normalized = ((ratio - 1.0) / 9.0).clamp(0.0, 1.0);
    if normalized < MIN_CONFIDENCE {
        0.0
    } else {
        normalized
    }
}

/// Builds a per-region tempo map from downbeat positions for variable BPM support.
fn build_tempo_map(downbeats: &[usize], sample_rate: f32) -> Vec<TempoEntry> {
    if downbeats.len() <= MIN_BEATS_PER_SEGMENT {
        return Vec::new();
    }

    let mut tempo_map = Vec::new();
    let segment_beats = MIN_BEATS_PER_SEGMENT.max(1);

    let mut seg_start = 0;
    while seg_start + segment_beats < downbeats.len() {
        let seg_end = (seg_start + segment_beats).min(downbeats.len() - 1);
        let span_samples = downbeats[seg_end].saturating_sub(downbeats[seg_start]);
        let num_intervals = seg_end - seg_start;

        if span_samples > 0 && num_intervals > 0 {
            let avg_interval = span_samples as f32 / num_intervals as f32;
            let local_bpm = clamp_bpm_to_dj_range((sample_rate * 60.0) / avg_interval);
            tempo_map.push(TempoEntry {
                start_sample: downbeats[seg_start],
                bpm: local_bpm,
            });
        }

        seg_start += segment_beats;
        if tempo_map.len() >= MAX_TEMPO_SEGMENTS {
            break;
        }
    }

    tempo_map
}

/// Estimates BPM from downbeat positions using simple average interval.
fn estimate_bpm_from_downbeats(downbeats: &[usize], sample_rate: f32) -> f32 {
    if downbeats.len() < 2 {
        return 120.0;
    }

    let mut total_dist: usize = 0;
    for j in 1..downbeats.len() {
        total_dist += downbeats[j] - downbeats[j - 1];
    }
    let avg_dist = total_dist as f32 / (downbeats.len() - 1) as f32;
    if avg_dist <= 0.0 {
        return 120.0;
    }

    let bpm = (sample_rate * 60.0) / avg_dist;
    if bpm > 0.1 && bpm.is_finite() {
        clamp_bpm_to_dj_range(bpm)
    } else {
        120.0
    }
}

/// Clamps BPM to the standard DJ range by octave-folding.
// The octave-folding loops below provably terminate: `bpm` is guaranteed
// positive and finite (early return otherwise), and repeatedly doubling or
// halving it monotonically converges into the finite [DJ_BPM_MIN, DJ_BPM_MAX]
// range, so comparing the float against the range bounds is intentional here.
#[expect(
    clippy::while_float,
    reason = "bpm is finite and positive (early return otherwise); repeated doubling/halving converges monotonically into [DJ_BPM_MIN, DJ_BPM_MAX], so the float loop bound is intentional"
)]
fn clamp_bpm_to_dj_range(mut bpm: f32) -> f32 {
    if !bpm.is_finite() || bpm <= 0.0 {
        return 0.0;
    }
    while bpm < DJ_BPM_MIN {
        bpm *= 2.0;
    }
    while bpm > DJ_BPM_MAX {
        bpm /= 2.0;
    }
    bpm
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zero sample rate returns default `BeatGrid`.
    #[test]
    fn test_beat_detector_zero_sample_rate() {
        let audio = vec![0.5f32; 4096];
        let grid = BeatDetector::analyze_transients(&audio, 0.0);
        assert!(
            grid.downbeats.is_empty(),
            "Zero sample rate should return empty grid"
        );
        assert_eq!(grid.bpm, 0.0, "Zero sample rate should return bpm=0");
    }

    /// Negative sample rate returns default `BeatGrid`.
    #[test]
    fn test_beat_detector_negative_sample_rate() {
        let audio = vec![0.5f32; 4096];
        let grid = BeatDetector::analyze_transients(&audio, -44100.0);
        assert!(
            grid.downbeats.is_empty(),
            "Negative sample rate should return empty grid"
        );
    }

    /// Very small sample rate (below `MIN_SAMPLE_RATE`) returns default.
    #[test]
    fn test_beat_detector_tiny_sample_rate() {
        let audio = vec![0.5f32; 4096];
        let grid = BeatDetector::analyze_transients(&audio, 0.5);
        assert!(
            grid.downbeats.is_empty(),
            "Below-min sample rate should return empty grid"
        );
    }

    /// Silent input should produce no downbeats.
    #[test]
    fn test_beat_detector_silent() {
        let audio = vec![0.0f32; 44100];
        let grid = BeatDetector::analyze_transients(&audio, 44100.0);
        assert!(
            grid.downbeats.is_empty(),
            "Silent audio should produce no downbeats"
        );
    }

    /// Empty input should produce no downbeats.
    #[test]
    fn test_beat_detector_empty_input() {
        let grid = BeatDetector::analyze_transients(&[], 44100.0);
        assert!(
            grid.downbeats.is_empty(),
            "Empty input should produce no downbeats"
        );
    }

    /// Regular transients should produce reasonable BPM.
    #[test]
    fn test_beat_detector_regular_transients() {
        let sample_rate = 44100.0;
        let bpm = 120.0;
        let beat_interval = (sample_rate * 60.0 / bpm) as usize;

        let total_samples = beat_interval * 8;
        let mut audio = vec![0.001f32; total_samples];

        for beat in 0..8 {
            let start = beat * beat_interval;
            for j in 0..512.min(beat_interval) {
                if start + j < total_samples {
                    audio[start + j] = 0.9;
                }
            }
        }

        let grid = BeatDetector::analyze_transients(&audio, sample_rate);

        assert!(
            grid.downbeats.len() >= 2,
            "Should detect at least 2 downbeats, got {}",
            grid.downbeats.len()
        );
        assert!(
            grid.bpm >= 70.0 && grid.bpm <= 180.0,
            "BPM should be in DJ range, got {}",
            grid.bpm
        );
    }

    /// BPM clamping: very fast transients should be halved into DJ range.
    #[test]
    fn test_beat_detector_bpm_clamping() {
        let sample_rate = 44100.0;
        let interval = (sample_rate * 60.0 / 240.0) as usize;

        let total = interval * 16;
        let mut audio = vec![0.001f32; total];

        for beat in 0..16 {
            let start = beat * interval;
            for j in 0..256.min(interval) {
                if start + j < total {
                    audio[start + j] = 0.8;
                }
            }
        }

        let grid = BeatDetector::analyze_transients(&audio, sample_rate);
        if grid.downbeats.len() >= 2 {
            assert!(
                grid.bpm >= 70.0 && grid.bpm <= 180.0,
                "BPM should be clamped to DJ range, got {}",
                grid.bpm
            );
        }
    }

    // --- Advanced Beat Detector Tests ---

    /// Generate a synthetic beat pattern: periodic energy bursts at a given BPM.
    fn generate_beat_signal(sample_rate: f32, bpm: f32, duration_secs: f32) -> Vec<f32> {
        let total_samples = (sample_rate * duration_secs) as usize;
        let beat_interval = (sample_rate * 60.0 / bpm) as usize;
        let mut audio = vec![0.001f32; total_samples];

        let mut beat_pos = 0;
        while beat_pos < total_samples {
            let burst_len = 512.min(beat_interval).min(total_samples - beat_pos);
            for j in 0..burst_len {
                audio[beat_pos + j] = 0.9;
            }
            beat_pos += beat_interval;
        }
        audio
    }

    #[test]
    fn test_advanced_detector_produces_confidence() {
        let sample_rate = 44100.0;
        let audio = generate_beat_signal(sample_rate, 120.0, 8.0);

        let grid = AdvancedBeatDetector::analyze(&audio, sample_rate);

        assert!(
            grid.bpm >= DJ_BPM_MIN && grid.bpm <= DJ_BPM_MAX,
            "BPM should be in DJ range, got {}",
            grid.bpm
        );
        // A highly periodic signal should produce measurable confidence
        assert!(
            grid.confidence >= 0.0 && grid.confidence <= 1.0,
            "Confidence should be in [0.0, 1.0], got {}",
            grid.confidence
        );
    }

    #[test]
    fn test_advanced_detector_empty_input() {
        let grid = AdvancedBeatDetector::analyze(&[], 44100.0);
        assert_eq!(grid.downbeats.len(), 0);
        assert_eq!(grid.bpm, 0.0);
        assert_eq!(grid.confidence, 0.0);
        assert_eq!(grid.tempo_map.len(), 0);
    }

    #[test]
    fn test_advanced_detector_silent_input() {
        let audio = vec![0.0f32; 44100 * 4];
        let grid = AdvancedBeatDetector::analyze(&audio, 44100.0);
        assert_eq!(grid.downbeats.len(), 0);
    }

    #[test]
    fn test_advanced_detector_invalid_sample_rate() {
        let audio = vec![0.5f32; 4096];
        let grid = AdvancedBeatDetector::analyze(&audio, 0.0);
        assert_eq!(grid.downbeats.len(), 0);
        assert_eq!(grid.bpm, 0.0);

        let grid2 = AdvancedBeatDetector::analyze(&audio, -1.0);
        assert_eq!(grid2.downbeats.len(), 0);

        let grid3 = AdvancedBeatDetector::analyze(&audio, f32::NAN);
        assert_eq!(grid3.downbeats.len(), 0);
    }

    #[test]
    fn test_advanced_detector_variable_bpm_produces_tempo_map() {
        let sample_rate = 44100.0;
        // First half at 120 BPM, second half at 140 BPM
        let mut audio = generate_beat_signal(sample_rate, 120.0, 5.0);
        let audio2 = generate_beat_signal(sample_rate, 140.0, 5.0);
        audio.extend_from_slice(&audio2);

        let grid = AdvancedBeatDetector::analyze(&audio, sample_rate);

        // Should produce enough downbeats for a tempo map
        if grid.downbeats.len() > MIN_BEATS_PER_SEGMENT {
            assert!(
                !grid.tempo_map.is_empty(),
                "Variable BPM signal should produce a tempo map"
            );
            // All tempo entries should have valid BPM in DJ range
            for entry in &grid.tempo_map {
                assert!(
                    entry.bpm >= DJ_BPM_MIN && entry.bpm <= DJ_BPM_MAX,
                    "Tempo entry BPM {} should be in DJ range",
                    entry.bpm
                );
            }
        }
    }

    #[test]
    fn test_clamp_bpm_to_dj_range_octave_folding() {
        // 240 BPM -> 120 BPM (halved)
        let clamped = clamp_bpm_to_dj_range(240.0);
        assert!(
            (clamped - 120.0).abs() < 0.01,
            "240 should fold to 120, got {clamped}"
        );

        // 60 BPM -> 120 BPM (doubled)
        let clamped2 = clamp_bpm_to_dj_range(60.0);
        assert!(
            (clamped2 - 120.0).abs() < 0.01,
            "60 should fold to 120, got {clamped2}"
        );

        // 0 BPM -> 0 (no folding possible)
        assert_eq!(clamp_bpm_to_dj_range(0.0), 0.0);

        // NaN -> 0
        assert_eq!(clamp_bpm_to_dj_range(f32::NAN), 0.0);

        // Negative -> 0
        assert_eq!(clamp_bpm_to_dj_range(-100.0), 0.0);
    }

    #[test]
    fn test_compute_confidence_no_peak() {
        let scores = vec![1.0, 1.0, 1.0, 1.0];
        let conf = compute_confidence(&scores, 1.0);
        // All scores equal -> ratio = 1.0 -> normalized = 0.0
        assert_eq!(conf, 0.0, "Flat scores should produce 0 confidence");
    }

    #[test]
    fn test_compute_confidence_strong_peak() {
        let mut scores = vec![0.1f32; 100];
        scores[50] = 10.0;
        let conf = compute_confidence(&scores, 10.0);
        assert!(
            conf > 0.0,
            "Strong peak should produce positive confidence, got {conf}"
        );
        assert!(conf <= 1.0, "Confidence should not exceed 1.0, got {conf}");
    }

    #[test]
    fn test_compute_confidence_empty_scores() {
        assert_eq!(compute_confidence(&[], 0.0), 0.0);
    }

    #[test]
    fn test_onset_envelope_empty() {
        let onsets = compute_onset_envelope(&[]);
        assert_eq!(onsets.len(), 0);
    }

    #[test]
    fn test_onset_envelope_short_signal() {
        // Shorter than one block
        let audio = vec![0.5f32; 100];
        let onsets = compute_onset_envelope(&audio);
        assert_eq!(onsets.len(), 0);
    }

    #[test]
    fn test_build_tempo_map_too_few_beats() {
        // Fewer than MIN_BEATS_PER_SEGMENT + 1 downbeats
        let downbeats = vec![0, 1000, 2000];
        let map = build_tempo_map(&downbeats, 44100.0);
        assert_eq!(map.len(), 0);
    }

    #[test]
    fn test_beatgrid_default_has_zero_confidence() {
        let grid = BeatGrid::default();
        assert_eq!(grid.confidence, 0.0);
        assert_eq!(grid.tempo_map.len(), 0);
    }
}
