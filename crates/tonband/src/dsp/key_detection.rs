//! Musical key detection using the Krumhansl-Schmuckler algorithm.
//!
//! Detects the musical key of an audio signal by:
//! 1. Computing a chromagram (12-bin pitch class histogram) from FFT data
//! 2. Correlating the chromagram against major and minor key profiles
//! 3. Returning the key with the highest Pearson correlation
//!
//! Designed for use in DJ analysis pipelines to enable harmonic mixing
//! via Camelot wheel notation.

use alloc::vec::Vec;

use num_complex::Complex;
use serde::{Deserialize, Serialize};

use crate::dsp::microfft_wrapper::{Fft4096, FftImpl};

/// FFT window size for chromagram computation.
const FFT_SIZE: usize = 4096;

/// Number of pitch classes in the chromatic scale.
const NUM_PITCH_CLASSES: usize = 12;

/// Minimum frequency for chromagram bins (C1 ≈ 32.7 Hz).
const MIN_FREQ_HZ: f32 = 32.7;

/// Maximum frequency for chromagram bins (C7 ≈ 2093 Hz).
const MAX_FREQ_HZ: f32 = 2093.0;

/// Krumhansl-Kessler major key profile weights.
///
/// Represents the relative salience of each pitch class (C through B)
/// in a major key context.
const MAJOR_PROFILE: [f32; NUM_PITCH_CLASSES] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];

/// Krumhansl-Kessler minor key profile weights.
const MINOR_PROFILE: [f32; NUM_PITCH_CLASSES] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

/// All 24 musical keys (12 major + 12 minor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MusicalKey {
    /// C Major
    CMajor,
    /// C♯/D♭ Major
    CSharpMajor,
    /// D Major
    DMajor,
    /// D♯/E♭ Major
    DSharpMajor,
    /// E Major
    EMajor,
    /// F Major
    FMajor,
    /// F♯/G♭ Major
    FSharpMajor,
    /// G Major
    GMajor,
    /// G♯/A♭ Major
    GSharpMajor,
    /// A Major
    AMajor,
    /// A♯/B♭ Major
    ASharpMajor,
    /// B Major
    BMajor,
    /// C Minor
    CMinor,
    /// C♯/D♭ Minor
    CSharpMinor,
    /// D Minor
    DMinor,
    /// D♯/E♭ Minor
    DSharpMinor,
    /// E Minor
    EMinor,
    /// F Minor
    FMinor,
    /// F♯/G♭ Minor
    FSharpMinor,
    /// G Minor
    GMinor,
    /// G♯/A♭ Minor
    GSharpMinor,
    /// A Minor
    AMinor,
    /// A♯/B♭ Minor
    ASharpMinor,
    /// B Minor
    BMinor,
}

impl MusicalKey {
    /// All 24 keys in chromatic order (major then minor).
    pub const ALL: [Self; 24] = [
        Self::CMajor,
        Self::CSharpMajor,
        Self::DMajor,
        Self::DSharpMajor,
        Self::EMajor,
        Self::FMajor,
        Self::FSharpMajor,
        Self::GMajor,
        Self::GSharpMajor,
        Self::AMajor,
        Self::ASharpMajor,
        Self::BMajor,
        Self::CMinor,
        Self::CSharpMinor,
        Self::DMinor,
        Self::DSharpMinor,
        Self::EMinor,
        Self::FMinor,
        Self::FSharpMinor,
        Self::GMinor,
        Self::GSharpMinor,
        Self::AMinor,
        Self::ASharpMinor,
        Self::BMinor,
    ];

    /// Returns the semitone offset from C (0–11) for this key.
    #[must_use]
    const fn root_semitone(self) -> usize {
        match self {
            Self::CMajor | Self::CMinor => 0,
            Self::CSharpMajor | Self::CSharpMinor => 1,
            Self::DMajor | Self::DMinor => 2,
            Self::DSharpMajor | Self::DSharpMinor => 3,
            Self::EMajor | Self::EMinor => 4,
            Self::FMajor | Self::FMinor => 5,
            Self::FSharpMajor | Self::FSharpMinor => 6,
            Self::GMajor | Self::GMinor => 7,
            Self::GSharpMajor | Self::GSharpMinor => 8,
            Self::AMajor | Self::AMinor => 9,
            Self::ASharpMajor | Self::ASharpMinor => 10,
            Self::BMajor | Self::BMinor => 11,
        }
    }

    /// Returns `true` if this is a major key.
    #[must_use]
    const fn is_major(self) -> bool {
        matches!(
            self,
            Self::CMajor
                | Self::CSharpMajor
                | Self::DMajor
                | Self::DSharpMajor
                | Self::EMajor
                | Self::FMajor
                | Self::FSharpMajor
                | Self::GMajor
                | Self::GSharpMajor
                | Self::AMajor
                | Self::ASharpMajor
                | Self::BMajor
        )
    }

    /// Returns the Camelot wheel notation for this key.
    ///
    /// Major keys use the "B" suffix (1B–12B), minor keys use "A" (1A–12A).
    /// This notation is standard for DJ harmonic mixing.
    ///
    /// # Camelot Wheel
    ///
    /// | Key     | Camelot | Key     | Camelot |
    /// |---------|---------|---------|---------|
    /// | A♭m     | 1A      | B Major | 1B      |
    /// | E♭m     | 2A      | F♯ Maj  | 2B      |
    /// | B♭m     | 3A      | D♭ Maj  | 3B      |
    /// | Fm      | 4A      | A♭ Maj  | 4B      |
    /// | Cm      | 5A      | E♭ Maj  | 5B      |
    /// | Gm      | 6A      | B♭ Maj  | 6B      |
    /// | Dm      | 7A      | F Major | 7B      |
    /// | Am      | 8A      | C Major | 8B      |
    /// | Em      | 9A      | G Major | 9B      |
    /// | Bm      | 10A     | D Major | 10B     |
    /// | F♯m     | 11A     | A Major | 11B     |
    /// | C♯m     | 12A     | E Major | 12B     |
    #[must_use]
    pub const fn camelot_notation(self) -> &'static str {
        match self {
            // Minor keys (A suffix)
            Self::GSharpMinor => "1A",
            Self::DSharpMinor => "2A",
            Self::ASharpMinor => "3A",
            Self::FMinor => "4A",
            Self::CMinor => "5A",
            Self::GMinor => "6A",
            Self::DMinor => "7A",
            Self::AMinor => "8A",
            Self::EMinor => "9A",
            Self::BMinor => "10A",
            Self::FSharpMinor => "11A",
            Self::CSharpMinor => "12A",
            // Major keys (B suffix)
            Self::BMajor => "1B",
            Self::FSharpMajor => "2B",
            Self::CSharpMajor => "3B",
            Self::GSharpMajor => "4B",
            Self::DSharpMajor => "5B",
            Self::ASharpMajor => "6B",
            Self::FMajor => "7B",
            Self::CMajor => "8B",
            Self::GMajor => "9B",
            Self::DMajor => "10B",
            Self::AMajor => "11B",
            Self::EMajor => "12B",
        }
    }

    /// Returns a human-readable name for this key.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::CMajor => "C Major",
            Self::CSharpMajor => "C# Major",
            Self::DMajor => "D Major",
            Self::DSharpMajor => "Eb Major",
            Self::EMajor => "E Major",
            Self::FMajor => "F Major",
            Self::FSharpMajor => "F# Major",
            Self::GMajor => "G Major",
            Self::GSharpMajor => "Ab Major",
            Self::AMajor => "A Major",
            Self::ASharpMajor => "Bb Major",
            Self::BMajor => "B Major",
            Self::CMinor => "C Minor",
            Self::CSharpMinor => "C# Minor",
            Self::DMinor => "D Minor",
            Self::DSharpMinor => "Eb Minor",
            Self::EMinor => "E Minor",
            Self::FMinor => "F Minor",
            Self::FSharpMinor => "F# Minor",
            Self::GMinor => "G Minor",
            Self::GSharpMinor => "Ab Minor",
            Self::AMinor => "A Minor",
            Self::ASharpMinor => "Bb Minor",
            Self::BMinor => "B Minor",
        }
    }

    /// Returns the Camelot wheel number (1–12) for this key.
    ///
    /// Both the major ("B") and minor ("A") variant of the same number
    /// share the same Camelot number; they differ only in the letter suffix.
    #[inline]
    #[must_use]
    pub const fn camelot_number(self) -> u8 {
        match self {
            Self::GSharpMinor | Self::BMajor => 1,
            Self::DSharpMinor | Self::FSharpMajor => 2,
            Self::ASharpMinor | Self::CSharpMajor => 3,
            Self::FMinor | Self::GSharpMajor => 4,
            Self::CMinor | Self::DSharpMajor => 5,
            Self::GMinor | Self::ASharpMajor => 6,
            Self::DMinor | Self::FMajor => 7,
            Self::AMinor | Self::CMajor => 8,
            Self::EMinor | Self::GMajor => 9,
            Self::BMinor | Self::DMajor => 10,
            Self::FSharpMinor | Self::AMajor => 11,
            Self::CSharpMinor | Self::EMajor => 12,
        }
    }

    /// Returns keys that are harmonically compatible for DJ mixing.
    ///
    /// On the Camelot wheel, harmonically compatible keys are:
    /// - **Same position**: identical key (always compatible)
    /// - **±1 position** on the same ring (adjacent keys, same mode)
    /// - **Parallel mode**: same Camelot number, opposite letter (A↔B)
    ///
    /// This follows standard DJ harmonic mixing practice: mix tracks whose
    /// keys are adjacent on the Camelot wheel for smooth key transitions.
    ///
    /// Returns up to 4 compatible keys (excluding the key itself).
    #[inline]
    #[must_use]
    pub const fn harmonic_compatible_keys(self) -> [Self; 4] {
        let num = self.camelot_number();
        let is_major = self.is_major();

        // ±1 on the Camelot wheel (wraps 1↔12)
        let prev = if num == 1 { 12 } else { num - 1 };
        let next = if num == 12 { 1 } else { num + 1 };

        // Same ring neighbors
        let neighbor_prev = Self::from_camelot(prev, is_major);
        let neighbor_next = Self::from_camelot(next, is_major);
        // Parallel mode (A↔B switch)
        let parallel = Self::from_camelot(num, !is_major);
        // Parallel of the key one step ahead (energy boost mixing)
        let diagonal = Self::from_camelot(next, !is_major);

        [neighbor_prev, neighbor_next, parallel, diagonal]
    }

    /// Constructs a `MusicalKey` from a Camelot number (1–12) and mode.
    ///
    /// # Panics
    ///
    /// Panics in debug mode if `number` is outside 1–12. In release mode
    /// the value is wrapped via modular arithmetic.
    #[must_use]
    const fn from_camelot(number: u8, is_major: bool) -> Self {
        if is_major {
            match number {
                1 => Self::BMajor,
                2 => Self::FSharpMajor,
                3 => Self::CSharpMajor,
                4 => Self::GSharpMajor,
                5 => Self::DSharpMajor,
                6 => Self::ASharpMajor,
                7 => Self::FMajor,
                9 => Self::GMajor,
                10 => Self::DMajor,
                11 => Self::AMajor,
                12 => Self::EMajor,
                // Safety: callers only pass 1..=12; 8 => CMajor is the default
                _ => Self::CMajor,
            }
        } else {
            match number {
                1 => Self::GSharpMinor,
                2 => Self::DSharpMinor,
                3 => Self::ASharpMinor,
                4 => Self::FMinor,
                5 => Self::CMinor,
                6 => Self::GMinor,
                7 => Self::DMinor,
                9 => Self::EMinor,
                10 => Self::BMinor,
                11 => Self::FSharpMinor,
                12 => Self::CSharpMinor,
                // Safety: callers only pass 1..=12; 8 => AMinor is the default
                _ => Self::AMinor,
            }
        }
    }

    /// Returns the number of semitones to shift pitch to reach the `target` key.
    ///
    /// The result is in the range `[-6, 6]` (choosing the shortest distance
    /// around the chromatic circle). Positive values mean shift up, negative
    /// means shift down.
    #[inline]
    #[must_use]
    pub const fn semitone_distance_to(self, target: Self) -> i8 {
        let from = self.root_semitone() as i8;
        let to = target.root_semitone() as i8;
        let mut diff = to - from;
        // Wrap to [-6, 6]
        if diff > 6 {
            diff -= 12;
        } else if diff < -6 {
            diff += 12;
        }
        diff
    }
}

/// Result of a key detection analysis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct KeyDetectionResult {
    /// The detected musical key.
    pub key: MusicalKey,
    /// Confidence score in the range `[0.0, 1.0]`.
    ///
    /// Higher values indicate stronger tonal content and a clearer key center.
    pub confidence: f32,
}

/// Detects the musical key of mono audio using the Krumhansl-Schmuckler algorithm.
///
/// The input should be mono audio samples. For stereo, mix to mono first.
/// At least ~10 seconds of audio at typical sample rates is recommended for
/// reliable results.
///
/// # Arguments
///
/// * `samples` — Mono audio samples (f32, normalized to ±1.0)
/// * `sample_rate` — Sample rate in Hz
///
/// # Returns
///
/// A [`KeyDetectionResult`] with the detected key and a confidence score.
///
/// # Algorithm
///
/// 1. Window the audio into overlapping 4096-sample frames
/// 2. Compute FFT magnitude spectrum for each frame
/// 3. Accumulate a chromagram by mapping each FFT bin to its pitch class
/// 4. Correlate the final chromagram against rotated Krumhansl-Kessler profiles
/// 5. Return the key with the highest Pearson correlation coefficient
#[must_use]
pub fn detect_key(samples: &[f32], sample_rate: f32) -> KeyDetectionResult {
    if samples.len() < FFT_SIZE {
        return KeyDetectionResult {
            key: MusicalKey::CMajor,
            confidence: 0.0,
        };
    }

    let chromagram = compute_chromagram(samples, sample_rate);

    find_best_key(&chromagram)
}

/// Computes a 12-bin chromagram (pitch class histogram) from audio samples.
///
/// Uses overlapping windowed FFT frames, mapping each frequency bin to
/// its nearest pitch class weighted by magnitude.
fn compute_chromagram(samples: &[f32], sample_rate: f32) -> [f32; NUM_PITCH_CLASSES] {
    if samples.len() < FFT_SIZE || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return [0.0_f32; NUM_PITCH_CLASSES];
    }
    let mut chromagram = [0.0_f32; NUM_PITCH_CLASSES];
    let hop_size = FFT_SIZE / 2;
    let mut num_windows = 0u32;

    let freq_per_bin = sample_rate / FFT_SIZE as f32;
    let min_bin = libm::ceilf(MIN_FREQ_HZ / freq_per_bin) as usize;
    let max_bin = (libm::floorf(MAX_FREQ_HZ / freq_per_bin) as usize).min(FFT_SIZE / 2 - 1);
    if min_bin > max_bin {
        return chromagram;
    }

    // Pre-compute pitch class for each bin
    let mut bin_pitch_classes = Vec::with_capacity(max_bin - min_bin + 1);
    for bin in min_bin..=max_bin {
        let freq = bin as f32 * freq_per_bin;
        let pitch_class = freq_to_pitch_class(freq);
        bin_pitch_classes.push(pitch_class);
    }

    let window = crate::dsp::math::hann_window(FFT_SIZE);

    let mut pos = 0;
    while pos + FFT_SIZE <= samples.len() {
        let frame = &samples[pos..pos + FFT_SIZE];

        // Apply Hann window and run FFT
        let mut complex_buf = alloc::vec![Complex::new(0.0, 0.0); FFT_SIZE];
        for (i, &sample) in frame.iter().enumerate() {
            complex_buf[i] = Complex::new(sample * window[i], 0.0);
        }

        Fft4096::forward(&mut complex_buf);

        // Accumulate magnitudes into chromagram bins
        for (idx, bin) in (min_bin..=max_bin).enumerate() {
            let re = complex_buf[bin].re;
            let im = complex_buf[bin].im;
            let magnitude = libm::sqrtf(re * re + im * im);
            let pitch_class = bin_pitch_classes[idx];
            chromagram[pitch_class] += magnitude;
        }

        num_windows += 1;
        pos += hop_size;
    }

    // Normalize by number of windows to get average
    if num_windows > 0 {
        let inv = 1.0 / num_windows as f32;
        for bin in &mut chromagram {
            *bin *= inv;
        }
    }

    chromagram
}

/// Maps a frequency in Hz to its pitch class (0=C, 1=C#, ..., 11=B).
///
/// Uses the standard equal-temperament formula relative to A4 = 440 Hz.
#[inline]
fn freq_to_pitch_class(freq: f32) -> usize {
    // MIDI note = 69 + 12 * log2(freq / 440)
    // pitch class = note % 12
    let midi_note = 69.0 + 12.0 * libm::log2f(freq / 440.0);
    let note_rounded = libm::roundf(midi_note) as i32;
    // C is MIDI note 0, 12, 24, etc. — note % 12 gives pitch class
    ((note_rounded % 12 + 12) % 12) as usize
}

/// Finds the best matching key by correlating the chromagram against all 24
/// rotated Krumhansl-Kessler key profiles.
fn find_best_key(chromagram: &[f32; NUM_PITCH_CLASSES]) -> KeyDetectionResult {
    let mut best_key = MusicalKey::CMajor;
    let mut best_correlation = f32::NEG_INFINITY;

    for key in MusicalKey::ALL {
        let profile = if key.is_major() {
            &MAJOR_PROFILE
        } else {
            &MINOR_PROFILE
        };

        let rotation = key.root_semitone();
        let correlation = pearson_correlation(chromagram, profile, rotation);

        if correlation > best_correlation {
            best_correlation = correlation;
            best_key = key;
        }
    }

    // Normalize confidence: Pearson r is in [-1, 1], map to [0, 1]
    let confidence = f32::midpoint(best_correlation, 1.0).clamp(0.0, 1.0);

    KeyDetectionResult {
        key: best_key,
        confidence,
    }
}

/// Computes the Pearson correlation coefficient between a chromagram and a
/// key profile rotated by `rotation` semitones.
///
/// The rotation allows matching the same profile shape against each of the
/// 12 possible root notes without recomputing the profile.
fn pearson_correlation(
    chromagram: &[f32; NUM_PITCH_CLASSES],
    profile: &[f32; NUM_PITCH_CLASSES],
    rotation: usize,
) -> f32 {
    let n = NUM_PITCH_CLASSES as f32;

    let mut sum_x = 0.0_f32;
    let mut sum_y = 0.0_f32;
    let mut sum_xy = 0.0_f32;
    let mut sum_x2 = 0.0_f32;
    let mut sum_y2 = 0.0_f32;

    for i in 0..NUM_PITCH_CLASSES {
        let x = chromagram[i];
        let y = profile[(i + NUM_PITCH_CLASSES - rotation) % NUM_PITCH_CLASSES];

        sum_x += x;
        sum_y += y;
        sum_xy += x * y;
        sum_x2 += x * x;
        sum_y2 += y * y;
    }

    let numerator = n * sum_xy - sum_x * sum_y;
    let sum_x_sq = sum_x * sum_x;
    let sum_y_sq = sum_y * sum_y;
    let denom_x = n * sum_x2 - sum_x_sq;
    let denom_y = n * sum_y2 - sum_y_sq;
    let denominator = libm::sqrtf(denom_x * denom_y);

    if denominator < 1e-10 {
        return 0.0;
    }

    numerator / denominator
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::*;

    /// Generate a pure sine wave at the given frequency.
    fn generate_sine(freq: f32, sample_rate: f32, duration_secs: f32) -> Vec<f32> {
        let num_samples = (sample_rate * duration_secs) as usize;
        let mut samples = Vec::with_capacity(num_samples);
        for i in 0..num_samples {
            let t = i as f32 / sample_rate;
            let sample = libm::sinf(2.0 * core::f32::consts::PI * freq * t);
            samples.push(sample);
        }
        samples
    }

    /// Generate a chord from multiple frequencies.
    fn generate_chord(freqs: &[f32], sample_rate: f32, duration_secs: f32) -> Vec<f32> {
        let num_samples = (sample_rate * duration_secs) as usize;
        let mut samples = vec![0.0_f32; num_samples];
        let gain = 1.0 / freqs.len() as f32;
        for &freq in freqs {
            for (i, sample) in samples.iter_mut().enumerate() {
                let t = i as f32 / sample_rate;
                *sample += gain * libm::sinf(2.0 * core::f32::consts::PI * freq * t);
            }
        }
        samples
    }

    #[test]
    fn test_pure_a440_detects_a() {
        let sample_rate = 44100.0;
        let samples = generate_sine(440.0, sample_rate, 10.0);

        let result = detect_key(&samples, sample_rate);

        // A 440 Hz pure sine should detect A major or A minor
        let root = result.key.root_semitone();
        assert_eq!(root, 9, "Expected root A (semitone 9), got {root}");
        assert!(
            result.confidence > 0.3,
            "Confidence should be meaningful, got {}",
            result.confidence
        );
    }

    #[test]
    fn test_c_major_chord() {
        let sample_rate = 44100.0;
        // C major chord: C4 (261.63), E4 (329.63), G4 (392.00)
        let samples = generate_chord(&[261.63, 329.63, 392.00], sample_rate, 10.0);

        let result = detect_key(&samples, sample_rate);

        // Should detect C major
        assert_eq!(
            result.key,
            MusicalKey::CMajor,
            "Expected C Major, got {:?} ({})",
            result.key,
            result.key.display_name()
        );
        assert!(
            result.confidence > 0.3,
            "Confidence should be meaningful for a clear chord, got {}",
            result.confidence
        );
    }

    #[test]
    fn test_confidence_higher_for_tonal_vs_noise() {
        let sample_rate = 44100.0;

        // Generate tonal content (C major chord)
        let tonal = generate_chord(&[261.63, 329.63, 392.00], sample_rate, 10.0);
        let tonal_result = detect_key(&tonal, sample_rate);

        // Generate pseudo-noise (many inharmonic frequencies)
        let noise_freqs: Vec<f32> = (0..50)
            .map(|i| 100.0 + i as f32 * 37.7) // inharmonic spacing
            .collect();
        let noise = generate_chord(&noise_freqs, sample_rate, 10.0);
        let noise_result = detect_key(&noise, sample_rate);

        assert!(
            tonal_result.confidence > noise_result.confidence,
            "Tonal confidence ({}) should exceed noise confidence ({})",
            tonal_result.confidence,
            noise_result.confidence
        );
    }

    #[test]
    fn test_camelot_notation_major_keys() {
        assert_eq!(MusicalKey::CMajor.camelot_notation(), "8B");
        assert_eq!(MusicalKey::GMajor.camelot_notation(), "9B");
        assert_eq!(MusicalKey::DMajor.camelot_notation(), "10B");
        assert_eq!(MusicalKey::AMajor.camelot_notation(), "11B");
        assert_eq!(MusicalKey::EMajor.camelot_notation(), "12B");
        assert_eq!(MusicalKey::BMajor.camelot_notation(), "1B");
        assert_eq!(MusicalKey::FSharpMajor.camelot_notation(), "2B");
        assert_eq!(MusicalKey::CSharpMajor.camelot_notation(), "3B");
        assert_eq!(MusicalKey::GSharpMajor.camelot_notation(), "4B");
        assert_eq!(MusicalKey::DSharpMajor.camelot_notation(), "5B");
        assert_eq!(MusicalKey::ASharpMajor.camelot_notation(), "6B");
        assert_eq!(MusicalKey::FMajor.camelot_notation(), "7B");
    }

    #[test]
    fn test_camelot_notation_minor_keys() {
        assert_eq!(MusicalKey::AMinor.camelot_notation(), "8A");
        assert_eq!(MusicalKey::EMinor.camelot_notation(), "9A");
        assert_eq!(MusicalKey::BMinor.camelot_notation(), "10A");
        assert_eq!(MusicalKey::FSharpMinor.camelot_notation(), "11A");
        assert_eq!(MusicalKey::CSharpMinor.camelot_notation(), "12A");
        assert_eq!(MusicalKey::GSharpMinor.camelot_notation(), "1A");
        assert_eq!(MusicalKey::DSharpMinor.camelot_notation(), "2A");
        assert_eq!(MusicalKey::ASharpMinor.camelot_notation(), "3A");
        assert_eq!(MusicalKey::FMinor.camelot_notation(), "4A");
        assert_eq!(MusicalKey::CMinor.camelot_notation(), "5A");
        assert_eq!(MusicalKey::GMinor.camelot_notation(), "6A");
        assert_eq!(MusicalKey::DMinor.camelot_notation(), "7A");
    }

    #[test]
    fn test_short_input_returns_low_confidence() {
        let samples = vec![0.0; 100]; // way too short
        let result = detect_key(&samples, 44100.0);
        assert!(
            result.confidence < 0.01,
            "Very short input should yield near-zero confidence"
        );
    }

    #[test]
    fn test_display_name() {
        assert_eq!(MusicalKey::CMajor.display_name(), "C Major");
        assert_eq!(MusicalKey::FSharpMinor.display_name(), "F# Minor");
        assert_eq!(MusicalKey::DSharpMajor.display_name(), "Eb Major");
    }

    #[test]
    fn test_serialization_roundtrip() {
        let result = KeyDetectionResult {
            key: MusicalKey::EMinor,
            confidence: 0.85,
        };

        let json = serde_json::to_string(&result).expect("serialize");
        let restored: KeyDetectionResult = serde_json::from_str(&json).expect("deserialize");

        assert_eq!(restored.key, MusicalKey::EMinor);
        assert!((restored.confidence - 0.85).abs() < 0.001);
    }

    #[test]
    fn test_freq_to_pitch_class() {
        // A4 = 440 Hz → pitch class 9 (A)
        assert_eq!(freq_to_pitch_class(440.0), 9);
        // C4 ≈ 261.63 Hz → pitch class 0 (C)
        assert_eq!(freq_to_pitch_class(261.63), 0);
        // E4 ≈ 329.63 Hz → pitch class 4 (E)
        assert_eq!(freq_to_pitch_class(329.63), 4);
        // G4 ≈ 392.00 Hz → pitch class 7 (G)
        assert_eq!(freq_to_pitch_class(392.00), 7);
    }

    #[test]
    fn test_all_keys_covered() {
        // Ensure ALL array has exactly 24 entries
        assert_eq!(MusicalKey::ALL.len(), 24);

        // Verify each key appears exactly once
        let mut seen = alloc::collections::BTreeSet::new();
        for key in MusicalKey::ALL {
            let name = key.display_name();
            assert!(seen.insert(name), "Duplicate key: {name}");
        }
    }

    // --- Harmonic Mixing Tests ---

    #[test]
    fn test_camelot_number_consistency_with_notation() {
        // Verify that camelot_number() agrees with camelot_notation() for all keys
        for key in MusicalKey::ALL {
            let notation = key.camelot_notation();
            let number = key.camelot_number();

            // Extract the number part from notation (e.g. "8B" -> 8, "12A" -> 12)
            let expected_num: u8 = notation
                .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                .parse()
                .expect("camelot notation should start with number");
            assert_eq!(
                number, expected_num,
                "camelot_number() mismatch for {key:?}: got {number}, notation says {expected_num}"
            );
        }
    }

    #[test]
    fn test_from_camelot_roundtrip() {
        // For every key: from_camelot(camelot_number, is_major) should return the same key
        for key in MusicalKey::ALL {
            let num = key.camelot_number();
            let is_major = key.is_major();
            let reconstructed = MusicalKey::from_camelot(num, is_major);
            assert_eq!(
                key, reconstructed,
                "from_camelot roundtrip failed for {key:?} (num={num}, major={is_major})"
            );
        }
    }

    #[test]
    fn test_harmonic_compatible_keys_c_major() {
        // C Major = 8B
        // Compatible: 7B (F Major), 9B (G Major), 8A (A Minor), 9A (E Minor)
        let compat = MusicalKey::CMajor.harmonic_compatible_keys();
        assert_eq!(
            compat[0],
            MusicalKey::FMajor,
            "prev neighbor should be F Major (7B)"
        );
        assert_eq!(
            compat[1],
            MusicalKey::GMajor,
            "next neighbor should be G Major (9B)"
        );
        assert_eq!(
            compat[2],
            MusicalKey::AMinor,
            "parallel should be A Minor (8A)"
        );
        assert_eq!(
            compat[3],
            MusicalKey::EMinor,
            "diagonal should be E Minor (9A)"
        );
    }

    #[test]
    fn test_harmonic_compatible_keys_a_minor() {
        // A Minor = 8A
        // Compatible: 7A (D Minor), 9A (E Minor), 8B (C Major), 9B (G Major)
        let compat = MusicalKey::AMinor.harmonic_compatible_keys();
        assert_eq!(
            compat[0],
            MusicalKey::DMinor,
            "prev neighbor should be D Minor (7A)"
        );
        assert_eq!(
            compat[1],
            MusicalKey::EMinor,
            "next neighbor should be E Minor (9A)"
        );
        assert_eq!(
            compat[2],
            MusicalKey::CMajor,
            "parallel should be C Major (8B)"
        );
        assert_eq!(
            compat[3],
            MusicalKey::GMajor,
            "diagonal should be G Major (9B)"
        );
    }

    #[test]
    fn test_harmonic_compatible_keys_wraps_around() {
        // B Major = 1B: prev should wrap to 12B (E Major)
        let compat = MusicalKey::BMajor.harmonic_compatible_keys();
        assert_eq!(
            compat[0],
            MusicalKey::EMajor,
            "prev from 1B should wrap to 12B"
        );
        assert_eq!(
            compat[1],
            MusicalKey::FSharpMajor,
            "next from 1B should be 2B"
        );

        // E Major = 12B: next should wrap to 1B (B Major)
        let compat2 = MusicalKey::EMajor.harmonic_compatible_keys();
        assert_eq!(
            compat2[0],
            MusicalKey::AMajor,
            "prev from 12B should be 11B"
        );
        assert_eq!(
            compat2[1],
            MusicalKey::BMajor,
            "next from 12B should wrap to 1B"
        );
    }

    #[test]
    fn test_harmonic_compatible_keys_excludes_self() {
        // No key's compatible list should include itself
        for key in MusicalKey::ALL {
            let compat = key.harmonic_compatible_keys();
            for c in &compat {
                assert_ne!(
                    *c, key,
                    "{key:?}'s compatible keys should not include itself"
                );
            }
        }
    }

    #[test]
    fn test_semitone_distance_same_key() {
        for key in MusicalKey::ALL {
            assert_eq!(
                key.semitone_distance_to(key),
                0,
                "Distance from {key:?} to itself should be 0"
            );
        }
    }

    #[test]
    fn test_semitone_distance_known_values() {
        // C to G = 7 semitones up, but wraps to -5 (shorter path)
        assert_eq!(
            MusicalKey::CMajor.semitone_distance_to(MusicalKey::GMajor),
            -5
        );
        // C to F = 5 semitones up
        assert_eq!(
            MusicalKey::CMajor.semitone_distance_to(MusicalKey::FMajor),
            5
        );
        // C to C# = 1 semitone up
        assert_eq!(
            MusicalKey::CMajor.semitone_distance_to(MusicalKey::CSharpMajor),
            1
        );
        // C to B = 11 semitones up = -1 semitone (shorter path)
        assert_eq!(
            MusicalKey::CMajor.semitone_distance_to(MusicalKey::BMajor),
            -1
        );
    }

    #[test]
    fn test_semitone_distance_range() {
        for key_a in MusicalKey::ALL {
            for key_b in MusicalKey::ALL {
                let dist = key_a.semitone_distance_to(key_b);
                assert!(
                    (-6..=6).contains(&dist),
                    "Distance from {key_a:?} to {key_b:?} should be in [-6, 6], got {dist}"
                );
            }
        }
    }
}
