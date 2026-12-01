//! Public configuration, window, and report types for bar-aligned multi-stem audio comparison.

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::BEATS_PER_BAR;

/// Default comparison tempo in BPM when constructing [`StemCompareConfig::default`].
pub const DEFAULT_COMPARE_BPM: f64 = 120.0;
/// Minimum allowed comparison tempo in BPM.
pub const MIN_COMPARE_BPM: f64 = 20.0;
/// Minimum allowed beats-per-bar meter length (`1/8` bar).
pub const MIN_BEATS_PER_BAR: f64 = 0.5;
/// Maximum allowed beats-per-bar meter length.
pub const MAX_BEATS_PER_BAR: f64 = 32.0;
/// Default contiguous bar count per suggested side-by-side (`SxS`) listening window.
pub const DEFAULT_SXS_WINDOW_BARS: usize = 4;
/// Default maximum number of suggested side-by-side (`SxS`) listening windows emitted.
pub const DEFAULT_MAX_SXS_WINDOWS: usize = 4;
/// Eighth-note subdivisions per quarter-note beat (`2.0`).
pub const EIGHTH_NOTES_PER_BEAT: f64 = 2.0;
/// Minimum CQT resonator window length in samples for sub-bar 8th-note matching.
pub const MIN_SUBSTEP_CQT_SAMPLES: usize = 512;
/// Number of standard ISO octave bands (`31.5 Hz .. 16 kHz`).
pub const ISO_OCTAVE_BAND_COUNT: usize = 10;
/// Nominal center frequencies (Hz) of the 10 ISO octave bands (`31.5 Hz .. 16 kHz`).
pub const ISO_OCTAVE_CENTERS_HZ: [f32; ISO_OCTAVE_BAND_COUNT] = [
    31.5, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
/// Relative gate below peak bar RMS (dB) for active-bar stem envelope Pearson correlation.
pub const ACTIVE_STEM_REL_GATE_DB: f32 = 24.0;
/// Absolute silence floor (dBFS) for active-bar and active-step gating.
pub const ACTIVE_STEM_ABS_FLOOR_DB: f32 = -60.0;
/// Relative gate below peak step RMS (dB) for sub-bar 8th-note pitch-class evaluation.
pub const ACTIVE_STEP_REL_GATE_DB: f32 = 20.0;
/// Relative gate below peak reference lead bar RMS (dB) for lead active-bar classification.
pub const ACTIVE_LEAD_BAR_REL_GATE_DB: f32 = 18.0;
/// Maximum loudness-compensated drop (dB) before a generated lead bar is treated as absent.
pub const GEN_LEAD_DROP_LIMIT_DB: f32 = 6.0;
/// Label identifying the lowest-scoring contiguous window in [`SuggestedSxsWindow`].
pub const SXS_LABEL_LOWEST_SCORING: &str = "lowest_scoring";
/// Prefix identifying evenly spaced structural anchor windows in [`SuggestedSxsWindow`].
pub const SXS_LABEL_ANCHOR_PREFIX: &str = "anchor_";

/// Minimum substep count per bar.
pub(super) const MIN_EIGHTH_STEPS_PER_BAR: usize = 1;
/// Maximum substep count per bar.
const MAX_EIGHTH_STEPS_PER_BAR: usize = 64;

/// Configuration for bar-aligned multi-stem comparison between reference and candidate audio.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StemCompareConfig {
    /// Tempo in quarter-note beats per minute (`>= 20.0`).
    pub bpm: f64,
    /// Quarter-note beats per bar (`4.0` for `4/4`, `3.0` for `3/4`, `3.5` for `7/8`).
    pub beats_per_bar: f64,
    /// Leading offset in seconds skipped in the reference buffer before bar 1.
    pub ref_offset_secs: f64,
    /// Leading offset in seconds skipped in the candidate buffer before bar 1.
    pub gen_offset_secs: f64,
    /// Number of contiguous bars in each suggested `SxS` listening window.
    pub sxs_window_bars: usize,
    /// Maximum number of suggested `SxS` listening windows emitted.
    pub max_sxs_windows: usize,
}

impl Default for StemCompareConfig {
    fn default() -> Self {
        Self {
            bpm: DEFAULT_COMPARE_BPM,
            beats_per_bar: BEATS_PER_BAR,
            ref_offset_secs: 0.0,
            gen_offset_secs: 0.0,
            sxs_window_bars: DEFAULT_SXS_WINDOW_BARS,
            max_sxs_windows: DEFAULT_MAX_SXS_WINDOWS,
        }
    }
}

impl StemCompareConfig {
    /// Creates a comparison config at `bpm` in `4/4` with zero offsets and default `SxS` windows.
    #[must_use]
    pub const fn new(bpm: f64) -> Self {
        Self {
            bpm,
            beats_per_bar: BEATS_PER_BAR,
            ref_offset_secs: 0.0,
            gen_offset_secs: 0.0,
            sxs_window_bars: DEFAULT_SXS_WINDOW_BARS,
            max_sxs_windows: DEFAULT_MAX_SXS_WINDOWS,
        }
    }

    /// Sets the comparison tempo in BPM.
    #[must_use]
    pub const fn with_bpm(mut self, bpm: f64) -> Self {
        self.bpm = bpm;
        self
    }

    /// Sets the bar length in quarter-note beats (`3.0` for `3/4`, `3.5` for `7/8`, `4.0` for `4/4`).
    #[must_use]
    pub const fn with_beats_per_bar(mut self, beats_per_bar: f64) -> Self {
        self.beats_per_bar = beats_per_bar;
        self
    }

    /// Sets the reference start offset in seconds.
    #[must_use]
    pub const fn with_ref_offset_secs(mut self, ref_offset_secs: f64) -> Self {
        self.ref_offset_secs = ref_offset_secs;
        self
    }

    /// Sets the generated/candidate start offset in seconds.
    #[must_use]
    pub const fn with_gen_offset_secs(mut self, gen_offset_secs: f64) -> Self {
        self.gen_offset_secs = gen_offset_secs;
        self
    }

    /// Sets the number of contiguous bars per suggested `SxS` window.
    #[must_use]
    pub const fn with_sxs_window_bars(mut self, sxs_window_bars: usize) -> Self {
        self.sxs_window_bars = sxs_window_bars;
        self
    }

    /// Sets the maximum number of suggested `SxS` windows emitted.
    #[must_use]
    pub const fn with_max_sxs_windows(mut self, max_sxs_windows: usize) -> Self {
        self.max_sxs_windows = max_sxs_windows;
        self
    }

    #[must_use]
    pub(super) const fn sanitized_bpm(self) -> f64 {
        if self.bpm.is_finite() {
            self.bpm.max(MIN_COMPARE_BPM)
        } else {
            DEFAULT_COMPARE_BPM
        }
    }

    #[must_use]
    pub(super) const fn sanitized_beats_per_bar(self) -> f64 {
        if self.beats_per_bar.is_finite() && self.beats_per_bar >= MIN_BEATS_PER_BAR {
            self.beats_per_bar.min(MAX_BEATS_PER_BAR)
        } else {
            BEATS_PER_BAR
        }
    }

    #[must_use]
    pub(super) fn eighth_steps_per_bar(self) -> usize {
        let raw = libm::round(self.sanitized_beats_per_bar() * EIGHTH_NOTES_PER_BEAT);
        if raw.is_finite() && raw >= 1.0 {
            (raw as usize).clamp(MIN_EIGHTH_STEPS_PER_BAR, MAX_EIGHTH_STEPS_PER_BAR)
        } else {
            MIN_EIGHTH_STEPS_PER_BAR
        }
    }
}

/// Sample-index bounds for one aligned bar across reference and candidate buffers (used for
/// both constant-tempo grids and variable-BPM tempo maps).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarSampleWindow {
    /// Inclusive reference start frame.
    pub ref_start: usize,
    /// Exclusive reference end frame.
    pub ref_end: usize,
    /// Inclusive candidate start frame.
    pub gen_start: usize,
    /// Exclusive candidate end frame.
    pub gen_end: usize,
    /// Number of 8th-note subdivisions within this bar (`8` for `4/4`, `6` for `3/4`, `7` for `7/8`).
    pub eighth_steps: usize,
}

/// Suggested side-by-side (`SxS`) listening window for perceptual comparison tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SuggestedSxsWindow {
    /// Window role label (`"lowest_scoring"` or `"anchor_1"`, `"anchor_2"`, ...).
    pub label: String,
    /// 1-based inclusive starting bar index.
    pub start_bar: usize,
    /// 1-based inclusive ending bar index.
    pub end_bar: usize,
    /// Start timestamp (seconds) in the reference audio.
    pub ref_start_secs: f64,
    /// Start timestamp (seconds) in the generated/candidate audio.
    pub gen_start_secs: f64,
    /// Window duration in seconds.
    pub duration_secs: f64,
    /// Mean normalized bar score (`0.0..=100.0`) across `[start_bar..=end_bar]`.
    pub mean_score_100: f32,
}

/// Per-bar stem and harmonic comparison metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BarStemComparison {
    pub bar_number: usize,
    pub bar_score: f32,
    pub harmonic_similarity: f32,
    pub bass_similarity: f32,
    pub lead_similarity: f32,
    pub pad_similarity: f32,
    pub spectral_similarity: f32,
    pub ref_drums_db: f32,
    pub gen_drums_db: f32,
    pub ref_bass_root: String,
    pub gen_bass_root: String,
}

/// Complete bar-aligned multi-stem comparison report between a reference and rendered track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StemComparisonReport {
    pub bars_compared: usize,
    pub overall_score_100: f32,
    pub mean_harmonic_similarity: f32,
    pub mean_bass_similarity: f32,
    pub mean_lead_similarity: f32,
    pub mean_pad_similarity: f32,
    pub mean_spectral_similarity: f32,
    pub mean_drum_error_db: f32,
    /// Pearson correlation (`-1.0..=1.0`) of per-bar drum stem RMS across active bars.
    #[serde(default)]
    pub drum_envelope_correlation: f32,
    /// Pearson correlation (`-1.0..=1.0`) of per-bar bass stem RMS across active bars.
    #[serde(default)]
    pub bass_envelope_correlation: f32,
    /// Pearson correlation (`-1.0..=1.0`) of per-bar lead stem RMS across active bars.
    #[serde(default)]
    pub lead_envelope_correlation: f32,
    /// Pearson correlation (`-1.0..=1.0`) of per-bar pad stem RMS across active bars.
    #[serde(default)]
    pub pad_envelope_correlation: f32,
    /// Loudness-matched mean absolute error (dB) across the 10 ISO octave bands (`31.5 Hz..16 kHz`).
    #[serde(default)]
    pub octave_spectral_mae_db: f32,
    /// Sub-bar 8th-note dominant pitch-class match rate (`0.0..=1.0`) on active bass steps.
    #[serde(default)]
    pub bass_eighth_note_match: f32,
    /// Sub-bar 8th-note dominant pitch-class match rate (`0.0..=1.0`) on active lead steps.
    #[serde(default)]
    pub lead_eighth_note_match: f32,
    /// Fraction (`0.0..=1.0`) of reference-lead-active bars where generated lead is also active.
    #[serde(default)]
    pub lead_active_bar_coverage: f32,
    /// Suggested side-by-side listening windows covering structural anchors and the worst span.
    #[serde(default)]
    pub suggested_sxs_windows: Vec<SuggestedSxsWindow>,
    pub worst_bars: Vec<BarStemComparison>,
}

impl StemComparisonReport {
    /// Empty report returned when fewer than one full bar overlaps.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            bars_compared: 0,
            overall_score_100: 0.0,
            mean_harmonic_similarity: 0.0,
            mean_bass_similarity: 0.0,
            mean_lead_similarity: 0.0,
            mean_pad_similarity: 0.0,
            mean_spectral_similarity: 0.0,
            mean_drum_error_db: 0.0,
            drum_envelope_correlation: 0.0,
            bass_envelope_correlation: 0.0,
            lead_envelope_correlation: 0.0,
            pad_envelope_correlation: 0.0,
            octave_spectral_mae_db: 0.0,
            bass_eighth_note_match: 0.0,
            lead_eighth_note_match: 0.0,
            lead_active_bar_coverage: 0.0,
            suggested_sxs_windows: Vec::new(),
            worst_bars: Vec::new(),
        }
    }
}
