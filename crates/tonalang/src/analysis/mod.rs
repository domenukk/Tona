//! Comprehensive Audio Analysis & Diagnostics Suite for `Tona`.
//!
//! Provides industry-standard audio measurements:
//! - EBU R128 Integrated LUFS loudness metering
//! - True Peak estimation via 4x oversampled interpolation
//! - Peak dBFS, RMS dBFS, Crest Factor, and Dynamic Range
//! - Multi-band FFT spectral energy distribution (Sub, Low, Low-Mid, High-Mid, High, Air)
//! - Spectral Centroid & Spectral Rolloff calculation
//! - Glitch, click, DC offset, and NaN/Inf anomaly detection
//! - Stereo phase correlation and Mid/Side energy ratio
//! - Rhythmic transient grid alignment & tempo tracking

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use crate::evaluator::theory_melody::SWING_TRIPLET_RATIO;

pub mod device_translation;
pub mod digital_artifacts;
#[cfg(feature = "std")]
pub mod file_gate;
mod limiter_load;
pub mod listening;
pub mod processing_budget_lints;
#[cfg(feature = "std")]
pub mod reference_compare;
pub mod streaming;
mod tonal;
pub use audio_engine::stem_separation::{
    BarSampleWindow, BarStemComparison, ISO_OCTAVE_BAND_COUNT, ISO_OCTAVE_CENTERS_HZ,
    SeparatedStems, StemCompareConfig, StemComparisonReport, StemKind, SuggestedSxsWindow,
    compare_master_buffers_by_bar, compare_master_buffers_by_bar_with_config,
    compare_master_buffers_by_windows, compute_bar_spectral_profile, compute_goertzel_chroma,
    compute_iso_octave_band_levels_db, separate_functional_stems,
};
pub use device_translation::{
    DeliveryTarget, DevicePlaybackResult, DeviceVerdict, FundamentalStatus,
    MultiDeviceTranslationReport, PlaybackDevice, evaluate_device_translation,
    simulate_device_audio,
};
pub use digital_artifacts::{
    DigitalArtifactReadings, MAX_ISOLATED_CLICKS_PER_MINUTE, MAX_TOP_OCTAVE_EXCESS_DB,
    MAX_TRUE_PEAK_DBTP, MAX_ZIPPER_SHARPNESS, measure_digital_artifacts,
};
#[cfg(feature = "std")]
pub use file_gate::{
    DecodedAudioBuffer, FileAnalysisOptions, FileQualityReport, FileTonalBalanceReport,
    analyze_audio_file, analyze_decoded_buffer, decode_audio_file, export_simulated_device_wav,
    format_file_quality_report,
};
pub use limiter_load::{MixLintCode, MixLintFinding, MixLintMetadata};
pub use processing_budget_lints::{
    MixLintWarning, WARN_DANGLING_EFFECT_NODE, WARN_DOUBLE_MASTERING_INTO_MASTER_BUS,
    WARN_EXCESSIVE_BUS_STEREO_WIDTH, WARN_INVERTED_HPF_LADDER, WARN_SERIAL_BRICKWALL_LIMITERS,
    WARN_STACKED_ENCLOSURE_NOTCHES, WARN_UNKEYED_SIDECHAIN,
};
#[cfg(feature = "std")]
pub use reference_compare::{
    DEFAULT_AUTO_ALIGN_MAX_SEARCH_SECS, ReferenceAlignMode, ReferenceCompareRequest,
    ReferenceComparisonReport, TonalBandDelta, compare_audio_files,
    compare_rendered_to_reference_file, compare_stereo_buffers_to_reference,
    detect_auto_reference_offset_secs, format_reference_comparison_markdown,
};
pub use tonal::{
    TonalBalance, TonalIssue, measure_tonal_balance, measure_tonal_balance_for_target,
};

/// Verdict when hygiene and tonal balance both pass.
const VERDICT_STUDIO_GRADE: &str = "PASSED (Studio Grade)";
/// Verdict when hygiene passes but the octave-band gates flag the mix.
const VERDICT_TONAL_ISSUES: &str = "PASSED (technical) - TONAL BALANCE ISSUES";
/// Verdict when any hygiene check fails.
const VERDICT_ATTENTION: &str = "ATTENTION REQUIRED";

/// Maximum onset-to-grid tolerance in seconds (18 ms accommodates synth attack envelopes and sidechain pumping).
const RHYTHM_TOLERANCE_SECONDS: f64 = 0.018;
/// Number of phase offset steps searched across an 8th-note pair (`2 * samples_per_16th`).
const RHYTHM_PHASE_SEARCH_STEPS: usize = 64;
/// Number of candidate swing subdivisions searched from `0.0` (straight) to `RHYTHM_MAX_SWING_RATIO`.
const RHYTHM_SWING_SEARCH_STEPS: usize = 16;
/// Maximum MPC swing amount searched during rhythm grid alignment (`0.48`, covering standard shuffle/triplet grooves).
const RHYTHM_MAX_SWING_RATIO: f64 = 0.48;
/// Prime number of spectral DFT windows sampled across the render to prevent stroboscopic aliasing on $2^a \cdot 3^b$ bar grids.
const SPECTRAL_ANALYSIS_WINDOWS: usize = 53;
/// Minimum per-window summed stereo energy before a frame is skipped as digital silence.
const SPECTRAL_WINDOW_SILENCE_FLOOR: f32 = 1e-7;
/// Active-energy gate relative to the peak DFT window (`0.0625` = `-12.0 dB`, mirroring
/// `TONAL_JUDGED_WITHIN_LU`) so quiet ambient intros and fadeouts do not mask active drop tone.
const SPECTRAL_ACTIVE_WINDOW_ENERGY_RATIO: f32 = 0.0625;
/// Minimum sampled windows required before applying the relative active-energy gate.
const SPECTRAL_ACTIVE_GATE_MIN_WINDOWS: usize = 4;

/// Frequency band energy breakdown in decibels and percentage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrequencyBandAnalysis {
    pub sub_db: f32,      // 20 - 60 Hz
    pub low_db: f32,      // 60 - 250 Hz
    pub low_mid_db: f32,  // 250 - 1000 Hz
    pub high_mid_db: f32, // 1000 - 4000 Hz
    pub high_db: f32,     // 4000 - 10000 Hz
    pub air_db: f32,      // 10000 - 20000 Hz
    pub sub_pct: f32,
    pub low_pct: f32,
    pub mid_pct: f32,
    pub high_pct: f32,
    pub air_pct: f32,
}

/// Comprehensive analysis results and quality diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioAnalysisReport {
    pub duration_seconds: f64,
    pub total_samples: usize,
    pub sample_rate: f32,

    // Dynamics & Levels
    pub peak_db_l: f32,
    pub peak_db_r: f32,
    pub true_peak_db_l: f32,
    pub true_peak_db_r: f32,
    pub true_peak_dbtp: f32,
    pub rms_db_l: f32,
    pub rms_db_r: f32,
    pub crest_factor_db: f32,
    pub integrated_lufs: f32,
    pub dynamic_range_db: f32,

    // Glitch & Anomaly Detection
    pub clipping_samples_count: usize,
    pub nan_inf_count: usize,
    pub dc_offset_l: f32,
    pub dc_offset_r: f32,
    pub discontinuities_count: usize,
    pub top_octave_excess_db: f32,
    pub isolated_clicks_per_minute: f32,
    pub zipper_sharpness: f32,
    pub hf_spur_count: usize,

    // Stereo Field & Phase
    pub phase_correlation: f32,
    pub mid_rms_db: f32,
    pub side_rms_db: f32,
    pub stereo_width: f32,

    // Spectral Balance
    pub spectral: FrequencyBandAnalysis,
    pub spectral_centroid_hz: f32,
    pub spectral_rolloff_hz: f32,

    // Rhythmic & Timing
    pub detected_transients_count: usize,
    pub transients_per_sec: f32,
    pub rhythm_grid_accuracy: f32,

    // Quality Verdict
    /// Technical hygiene (NaN, clipping, DC, clicks, phase, loudness range).
    pub all_checks_passed: bool,
    /// Octave-band tonal balance; test tones legitimately fail this, full mixes should not.
    pub tonal: TonalBalance,
    pub diagnostics: Vec<String>,
    /// Static processing-budget warnings (`W012`–`W015`) populated when analyzing a compiled graph.
    #[serde(default)]
    pub processing_budget_warnings: Vec<MixLintWarning>,
    /// Hidden pre-master/pre-limiter crunch in dB populated when analyzing a compiled graph.
    #[serde(default)]
    pub limiter_load_db: Option<f32>,
    /// Advisory multi-device speaker translation report across Studio, Laptop, Phone, and Earbuds.
    #[serde(default)]
    pub device_translation: Option<MultiDeviceTranslationReport>,
    /// Genre/delivery profile whose tonal and translation limits judged this render
    /// (`mastering:` directive, `--target` override, or `auto`).
    #[serde(default)]
    pub delivery_target: DeliveryTarget,
}

impl AudioAnalysisReport {
    /// Human-readable overall verdict combining hygiene and tonal balance.
    #[must_use]
    pub const fn verdict(&self) -> &'static str {
        match (self.all_checks_passed, self.tonal.passed()) {
            (true, true) => VERDICT_STUDIO_GRADE,
            (true, false) => VERDICT_TONAL_ISSUES,
            (false, _) => VERDICT_ATTENTION,
        }
    }

    /// Formats this analysis report into a structured markdown summary.
    #[must_use]
    pub fn to_markdown(&self) -> String {
        AudioAnalyzer::new(self.sample_rate).format_markdown_report(self)
    }
}

struct RawBufferStats {
    peak_l: f32,
    peak_r: f32,
    sum_sq_l: f64,
    sum_sq_r: f64,
    sum_l: f64,
    sum_r: f64,
    sum_lr: f64,
    sum_mid_sq: f64,
    sum_side_sq: f64,
    nan_inf_count: usize,
    clipping_count: usize,
    discontinuities_count: usize,
}

#[must_use]
fn scan_stereo_buffer_stats(left: &[f32], right: &[f32]) -> RawBufferStats {
    const CLIPPING_THRESHOLD: f32 = 0.9999;
    const DISCONTINUITY_JUMP_THRESHOLD: f32 = 1.5;

    let n = left.len().min(right.len());
    let mut s = RawBufferStats {
        peak_l: 0.0,
        peak_r: 0.0,
        sum_sq_l: 0.0,
        sum_sq_r: 0.0,
        sum_l: 0.0,
        sum_r: 0.0,
        sum_lr: 0.0,
        sum_mid_sq: 0.0,
        sum_side_sq: 0.0,
        nan_inf_count: 0,
        clipping_count: 0,
        discontinuities_count: 0,
    };
    for i in 0..n {
        let (s_l, s_r) = (left[i], right[i]);
        if !s_l.is_finite() || !s_r.is_finite() {
            s.nan_inf_count += 1;
            continue;
        }
        let (abs_l, abs_r) = (s_l.abs(), s_r.abs());
        s.peak_l = s.peak_l.max(abs_l);
        s.peak_r = s.peak_r.max(abs_r);
        if abs_l >= CLIPPING_THRESHOLD || abs_r >= CLIPPING_THRESHOLD {
            s.clipping_count += 1;
        }
        s.sum_sq_l += f64::from(s_l) * f64::from(s_l);
        s.sum_sq_r += f64::from(s_r) * f64::from(s_r);
        s.sum_l += f64::from(s_l);
        s.sum_r += f64::from(s_r);
        s.sum_lr += f64::from(s_l) * f64::from(s_r);
        let mid = f32::midpoint(s_l, s_r);
        let side = 0.5 * (s_l - s_r);
        s.sum_mid_sq += f64::from(mid) * f64::from(mid);
        s.sum_side_sq += f64::from(side) * f64::from(side);
        if i >= 1
            && ((left[i] - left[i - 1]).abs() > DISCONTINUITY_JUMP_THRESHOLD
                || (right[i] - right[i - 1]).abs() > DISCONTINUITY_JUMP_THRESHOLD)
        {
            s.discontinuities_count += 1;
        }
    }
    s
}

struct DerivedBufferMetrics {
    peak_db_l: f32,
    peak_db_r: f32,
    rms_db_l: f32,
    rms_db_r: f32,
    max_peak_db: f32,
    crest_factor_db: f32,
    dc_offset_l: f32,
    dc_offset_r: f32,
    phase_correlation: f32,
    mid_rms_db: f32,
    side_rms_db: f32,
    stereo_width: f32,
}

#[must_use]
fn derive_buffer_metrics(stats: &RawBufferStats, inv_n: f64) -> DerivedBufferMetrics {
    let rms_l = (stats.sum_sq_l * inv_n).sqrt() as f32;
    let rms_r = (stats.sum_sq_r * inv_n).sqrt() as f32;
    let dc_offset_l = (stats.sum_l * inv_n) as f32;
    let dc_offset_r = (stats.sum_r * inv_n) as f32;
    let peak_db_l = AudioAnalyzer::linear_to_db(stats.peak_l);
    let peak_db_r = AudioAnalyzer::linear_to_db(stats.peak_r);
    let rms_db_l = AudioAnalyzer::linear_to_db(rms_l);
    let rms_db_r = AudioAnalyzer::linear_to_db(rms_r);
    let max_peak_db = peak_db_l.max(peak_db_r);
    let crest_factor_db = (max_peak_db - f32::midpoint(rms_db_l, rms_db_r)).max(0.0);
    let denom = (stats.sum_sq_l * stats.sum_sq_r).sqrt();
    let phase_correlation = if denom > 1e-9 {
        (stats.sum_lr / denom) as f32
    } else {
        1.0
    };
    let mid_rms = (stats.sum_mid_sq * inv_n).sqrt() as f32;
    let side_rms = (stats.sum_side_sq * inv_n).sqrt() as f32;
    let stereo_width = if mid_rms > 1e-6 {
        (side_rms / mid_rms).min(2.0)
    } else {
        0.0
    };
    DerivedBufferMetrics {
        peak_db_l,
        peak_db_r,
        rms_db_l,
        rms_db_r,
        max_peak_db,
        crest_factor_db,
        dc_offset_l,
        dc_offset_r,
        phase_correlation,
        mid_rms_db: AudioAnalyzer::linear_to_db(mid_rms),
        side_rms_db: AudioAnalyzer::linear_to_db(side_rms),
        stereo_width,
    }
}

struct HygieneCheckInputs<'a> {
    nan_inf_count: usize,
    clipping_count: usize,
    max_peak_db: f32,
    max_true_peak_db: f32,
    dc_offset_l: f32,
    dc_offset_r: f32,
    discontinuities_count: usize,
    phase_correlation: f32,
    stereo_width: f32,
    spectral: &'a FrequencyBandAnalysis,
    tonal: &'a TonalBalance,
    integrated_lufs: f32,
    crest_factor_db: f32,
    rhythm_grid_accuracy: f32,
    detected_transients_count: usize,
}

fn append_signal_integrity_diagnostics(
    inp: &HygieneCheckInputs<'_>,
    all_checks_passed: &mut bool,
    diagnostics: &mut Vec<String>,
) {
    const MAX_DC_OFFSET: f32 = 0.005;

    if inp.nan_inf_count > 0 {
        *all_checks_passed = false;
        diagnostics.push(format!(
            "FAIL: Found {} NaN or Inf floating point values",
            inp.nan_inf_count
        ));
    } else {
        diagnostics.push("PASS: Zero NaN / Inf audio samples detected".to_string());
    }
    if inp.clipping_count > 0 {
        *all_checks_passed = false;
        diagnostics.push(format!(
            "FAIL: {} samples clipped at ceiling",
            inp.clipping_count
        ));
    } else {
        diagnostics.push(format!(
            "PASS: Zero digital clipping (Max Peak: {:.2} dBFS, True Peak: {:.2} dBTP)",
            inp.max_peak_db, inp.max_true_peak_db
        ));
    }
    if inp.dc_offset_l.abs() > MAX_DC_OFFSET || inp.dc_offset_r.abs() > MAX_DC_OFFSET {
        *all_checks_passed = false;
        diagnostics.push(format!(
            "FAIL: High DC offset detected (L: {:.4}, R: {:.4})",
            inp.dc_offset_l, inp.dc_offset_r
        ));
    } else {
        diagnostics.push(format!(
            "PASS: DC offset clean (L: {:.5}, R: {:.5})",
            inp.dc_offset_l, inp.dc_offset_r
        ));
    }
    if inp.discontinuities_count > 0 {
        *all_checks_passed = false;
        diagnostics.push(format!(
            "FAIL: {} audible clicks/discontinuities detected",
            inp.discontinuities_count
        ));
    } else {
        diagnostics.push("PASS: Zero audio buffer discontinuities or click artifacts".to_string());
    }
}

fn append_mix_balance_diagnostics(
    inp: &HygieneCheckInputs<'_>,
    all_checks_passed: &mut bool,
    diagnostics: &mut Vec<String>,
) {
    const LOW_PHASE_CORR_NOTE: f32 = 0.15;
    const CENTERED_PHASE_CORR: f32 = 0.94;
    const MAX_LOW_MID_EXCESS_DB: f32 = 8.5;
    const MIN_LOUDNESS_LUFS: f32 = -32.0;
    const MAX_LOUDNESS_LUFS: f32 = -4.0;
    const MIN_RHYTHM_ACCURACY: f32 = 0.45;

    let (corr, width) = (inp.phase_correlation, inp.stereo_width);
    if corr < 0.0 {
        *all_checks_passed = false;
        diagnostics.push(format!(
            "WARN: Negative phase correlation ({corr:.2}) - severe mono cancellation risk"
        ));
    } else if corr < LOW_PHASE_CORR_NOTE {
        diagnostics.push(format!(
            "NOTE: Wide spatial image / low phase correlation ({corr:.2}) - check mono fold-down"
        ));
    } else if corr > CENTERED_PHASE_CORR {
        diagnostics.push(format!(
            "PASS: Centered/solid mono-compatible stereo image ({corr:.2}, width: {width:.2})"
        ));
    } else {
        diagnostics.push(format!(
            "PASS: Stereo phase correlation and width optimal ({corr:.2}, width: {width:.2})"
        ));
    }

    if inp.spectral.low_mid_db - inp.spectral.high_mid_db > MAX_LOW_MID_EXCESS_DB {
        diagnostics.push(format!(
            "WARN: Low-mid mud excess detected (Low-Mid: {:.1} dB vs High-Mid: {:.1} dB)",
            inp.spectral.low_mid_db, inp.spectral.high_mid_db
        ));
    } else {
        diagnostics.push(format!(
            "PASS: Spectral clarity and midrange balance verified (High-Mid: {:.1} dB, Air: {:.1} dB)",
            inp.spectral.high_mid_db, inp.spectral.air_db
        ));
    }

    if inp.tonal.passed() {
        diagnostics.push(format!(
            "PASS: Tonal balance (1-8 kHz slope {:.1} dB/oct, low-mid excess {:.1} dB, air {:.1} dB)",
            inp.tonal.hf_slope_db_per_oct, inp.tonal.low_mid_excess_db, inp.tonal.air_rel_db
        ));
    } else {
        diagnostics.extend(inp.tonal.issue_lines(width));
    }

    let lufs = inp.integrated_lufs;
    if lufs < MIN_LOUDNESS_LUFS {
        *all_checks_passed = false;
        diagnostics.push(format!("WARN: Output is very quiet ({lufs:.1} LUFS)"));
    } else if lufs > MAX_LOUDNESS_LUFS {
        *all_checks_passed = false;
        diagnostics.push(format!("WARN: Output is over-compressed ({lufs:.1} LUFS)"));
    } else {
        diagnostics.push(format!(
            "PASS: Integrated loudness well-balanced ({lufs:.1} LUFS, Crest Factor: {:.1} dB)",
            inp.crest_factor_db
        ));
    }

    if inp.rhythm_grid_accuracy < MIN_RHYTHM_ACCURACY {
        diagnostics.push(format!(
            "WARN: Rhythmic grid alignment ({:.1}%) below target",
            inp.rhythm_grid_accuracy * 100.0
        ));
    } else {
        diagnostics.push(format!(
            "PASS: Rhythmic grid precision verified ({:.1}% on-time transients, {} hits)",
            inp.rhythm_grid_accuracy * 100.0,
            inp.detected_transients_count
        ));
    }
}

#[derive(Default)]
struct BandEnergies {
    sub: f64,
    low: f64,
    low_mid: f64,
    high_mid: f64,
    high: f64,
    air: f64,
    total: f64,
    weighted_freq_sum: f64,
}

impl BandEnergies {
    fn add_bin(&mut self, freq: f64, pwr: f64) {
        self.total += pwr;
        self.weighted_freq_sum += freq * pwr;
        if freq < 60.0 {
            self.sub += pwr;
        } else if freq < 250.0 {
            self.low += pwr;
        } else if freq < 1000.0 {
            self.low_mid += pwr;
        } else if freq < 4000.0 {
            self.high_mid += pwr;
        } else if freq < 10000.0 {
            self.high += pwr;
        } else {
            self.air += pwr;
        }
    }
}

#[must_use]
fn summarize_band_energies(
    energies: &BandEnergies,
    bin_power: &[f64],
    freq_per_bin: f64,
) -> (FrequencyBandAnalysis, f32, f32) {
    let total = energies.total.max(1e-9);
    let band_db = |e: f64| AudioAnalyzer::linear_to_db((e / total).sqrt() as f32);
    let spectral_centroid_hz = if total > 1e-9 {
        (energies.weighted_freq_sum / total) as f32
    } else {
        1000.0
    };
    let mut accum = 0.0_f64;
    let target_rolloff = total * 0.85;
    let mut spectral_rolloff_hz = 8000.0_f32;
    for (k, p) in bin_power.iter().enumerate() {
        accum += *p;
        if accum >= target_rolloff {
            spectral_rolloff_hz = ((k as f64) * freq_per_bin) as f32;
            break;
        }
    }
    (
        FrequencyBandAnalysis {
            sub_db: band_db(energies.sub),
            low_db: band_db(energies.low),
            low_mid_db: band_db(energies.low_mid),
            high_mid_db: band_db(energies.high_mid),
            high_db: band_db(energies.high),
            air_db: band_db(energies.air),
            sub_pct: (energies.sub / total) as f32,
            low_pct: (energies.low / total) as f32,
            mid_pct: ((energies.low_mid + energies.high_mid) / total) as f32,
            high_pct: (energies.high / total) as f32,
            air_pct: (energies.air / total) as f32,
        },
        spectral_centroid_hz,
        spectral_rolloff_hz,
    )
}

#[must_use]
fn detect_flux_onset_samples(left: &[f32], right: &[f32], sample_rate: f32) -> Vec<usize> {
    let n = left.len().min(right.len());
    let hop_size = ((0.002 * sample_rate) as usize).max(1);
    let num_hops = n / hop_size;
    if num_hops < 8 {
        return Vec::new();
    }
    let mut energy = vec![0.0_f32; num_hops];
    for (h, e_val) in energy.iter_mut().enumerate() {
        let start = h * hop_size;
        let end = (start + hop_size).min(n);
        let mut sum = 0.0_f32;
        for j in start..end {
            let dl = if j > 0 {
                left[j] - left[j - 1]
            } else {
                left[j]
            };
            let dr = if j > 0 {
                right[j] - right[j - 1]
            } else {
                right[j]
            };
            sum += dl * dl + dr * dr;
        }
        *e_val = (sum / (hop_size as f32)).sqrt();
    }
    let mut flux = vec![0.0_f32; num_hops];
    for h in 1..num_hops {
        flux[h] = (energy[h] - energy[h - 1]).max(0.0);
    }
    let min_gap_hops = ((0.050 * sample_rate) as usize / hop_size).max(1);
    let local_win = ((0.150 * sample_rate) as usize / hop_size).max(4);
    let mut onsets_samples = Vec::new();
    let mut last_onset_hop = 0_usize;
    for h in 2..num_hops.saturating_sub(2) {
        if flux[h] <= flux[h - 1] || flux[h] < flux[h + 1] {
            continue;
        }
        if onsets_samples.is_empty() || h >= last_onset_hop + min_gap_hops {
            let w_start = h.saturating_sub(local_win);
            let w_end = (h + local_win).min(num_hops);
            let local_mean = flux[w_start..w_end].iter().sum::<f32>() / ((w_end - w_start) as f32);
            if flux[h] > 0.015 && flux[h] > local_mean * 3.2 {
                let search_start = (h.saturating_sub(1) * hop_size).max(1);
                let search_end = ((h + 1) * hop_size).min(n);
                let mut best_sample = h * hop_size;
                let mut max_deriv = 0.0_f32;
                for s in search_start..search_end {
                    let d = (left[s] - left[s - 1]).abs() + (right[s] - right[s - 1]).abs();
                    if d > max_deriv {
                        max_deriv = d;
                        best_sample = s;
                    }
                }
                onsets_samples.push(best_sample);
                last_onset_hop = h;
            }
        }
    }
    onsets_samples
}

#[must_use]
fn format_limiter_and_budget_sections(report: &AudioAnalysisReport) -> (String, String) {
    const LIMITER_HEAVY_CRUNCH_DB: f32 = 3.0;
    let limiter_line = match report.limiter_load_db {
        Some(load_db) => {
            let status = if load_db < LIMITER_HEAVY_CRUNCH_DB {
                "Clean < 3.0 dB"
            } else {
                "Heavy crunch >= 3.0 dB"
            };
            format!("- **Master Limiter Load:** {load_db:.2} dB ({status})\n")
        }
        None => String::new(),
    };
    let mut budget_section = String::new();
    if !report.processing_budget_warnings.is_empty() {
        budget_section.push_str("\n### Mix Processing-Budget Warnings\n");
        for w in &report.processing_budget_warnings {
            budget_section.push_str("- **[");
            budget_section.push_str(&w.code);
            budget_section.push_str("]**: ");
            budget_section.push_str(&w.message);
            budget_section.push_str(" *(Recommendation: ");
            budget_section.push_str(&w.recommendation);
            budget_section.push_str(")*\n");
        }
    }
    (limiter_line, budget_section)
}

#[derive(Debug, Clone)]
pub struct AudioAnalyzer {
    sample_rate: f32,
}

impl AudioAnalyzer {
    #[must_use]
    pub const fn new(sample_rate: f32) -> Self {
        Self { sample_rate }
    }

    /// Convenience helper to run full audio analysis on stereo buffers at `sample_rate` and `expected_bpm`.
    #[must_use]
    pub fn analyze_samples(
        left: &[f32],
        right: &[f32],
        sample_rate: f32,
        expected_bpm: f64,
    ) -> AudioAnalysisReport {
        Self::new(sample_rate).analyze(left, right, expected_bpm)
    }

    /// Run full analysis on stereo audio buffers.
    #[must_use]
    pub fn analyze(&self, left: &[f32], right: &[f32], expected_bpm: f64) -> AudioAnalysisReport {
        self.analyze_with_target(left, right, expected_bpm, None)
    }

    /// Compute BS.1770-4 gated integrated loudness (LUFS) on a stereo slice using the same
    /// [`audio_engine::dsp::loudness_meter::LoudnessMeter`] as [`Self::analyze`], without running
    /// the 4x-oversampled true-peak, FFT spectral, transient rhythm, or artifact passes.
    #[must_use]
    pub fn compute_integrated_lufs(&self, left: &[f32], right: &[f32]) -> f32 {
        let n = left.len().min(right.len());
        if n == 0 {
            return -100.0;
        }
        let mut loudness =
            audio_engine::dsp::loudness_meter::LoudnessMeter::new(self.sample_rate, 2);
        for (&l, &r) in left[..n].iter().zip(&right[..n]) {
            loudness.push_frame(&[l, r]);
        }
        loudness
            .report()
            .integrated_lufs
            .map_or(streaming::SILENCE_DB, |value| value as f32)
    }

    /// Run full analysis with an optional genre/delivery target label (canonical name or a
    /// [`DeliveryTarget::GENRE_SYNONYMS`] alias); unknown or missing labels fall back to `auto`.
    #[must_use]
    pub fn analyze_with_target(
        &self,
        left: &[f32],
        right: &[f32],
        expected_bpm: f64,
        target: Option<&str>,
    ) -> AudioAnalysisReport {
        self.analyze_for_target(
            left,
            right,
            expected_bpm,
            DeliveryTarget::from_optional_label(target),
        )
    }

    /// Run full analysis on stereo audio buffers, judging tonal balance and device translation
    /// against the limits of a strongly-typed [`DeliveryTarget`].
    #[must_use]
    pub fn analyze_for_target(
        &self,
        left: &[f32],
        right: &[f32],
        expected_bpm: f64,
        target: DeliveryTarget,
    ) -> AudioAnalysisReport {
        let n = left.len().min(right.len());
        if n == 0 {
            return self.empty_report();
        }
        let duration_seconds = if self.sample_rate > 0.0 {
            (n as f64) / f64::from(self.sample_rate)
        } else {
            0.0
        };
        let stats = scan_stereo_buffer_stats(&left[..n], &right[..n]);
        let m = derive_buffer_metrics(&stats, 1.0 / (n as f64));

        let mut master_meter = streaming::StreamingMasterMeter::new(self.sample_rate);
        master_meter.push(&left[..n], &right[..n]);
        let levels = master_meter.report();
        let [true_peak_db_l, true_peak_db_r] = levels.true_peak_dbtp_per_channel;
        let integrated_lufs = levels.integrated_lufs;
        let dynamic_range_db = (m.max_peak_db - integrated_lufs).abs().max(1.0);

        let (spectral, spectral_centroid_hz, spectral_rolloff_hz, tonal) =
            self.compute_spectral_analysis(&left[..n], &right[..n], m.stereo_width, target);
        let (detected_transients_count, transients_per_sec, rhythm_grid_accuracy) =
            self.compute_rhythm_analysis(&left[..n], &right[..n], expected_bpm);

        let mut diagnostics = Vec::new();
        let mut all_checks_passed = true;
        let chk = HygieneCheckInputs {
            nan_inf_count: stats.nan_inf_count,
            clipping_count: stats.clipping_count,
            max_peak_db: m.max_peak_db,
            max_true_peak_db: true_peak_db_l.max(true_peak_db_r),
            dc_offset_l: m.dc_offset_l,
            dc_offset_r: m.dc_offset_r,
            discontinuities_count: stats.discontinuities_count,
            phase_correlation: m.phase_correlation,
            stereo_width: m.stereo_width,
            spectral: &spectral,
            tonal: &tonal,
            integrated_lufs,
            crest_factor_db: m.crest_factor_db,
            rhythm_grid_accuracy,
            detected_transients_count,
        };
        append_signal_integrity_diagnostics(&chk, &mut all_checks_passed, &mut diagnostics);
        append_mix_balance_diagnostics(&chk, &mut all_checks_passed, &mut diagnostics);

        let artifacts = measure_digital_artifacts(&left[..n], &right[..n], self.sample_rate);
        if artifacts.has_hard_defect() {
            all_checks_passed = false;
        }
        diagnostics.extend(digital_artifacts::diagnostic_lines(&artifacts));

        AudioAnalysisReport {
            duration_seconds,
            total_samples: n,
            sample_rate: self.sample_rate,
            peak_db_l: m.peak_db_l,
            peak_db_r: m.peak_db_r,
            true_peak_db_l,
            true_peak_db_r,
            true_peak_dbtp: artifacts.true_peak_dbtp,
            rms_db_l: m.rms_db_l,
            rms_db_r: m.rms_db_r,
            crest_factor_db: m.crest_factor_db,
            integrated_lufs,
            dynamic_range_db,
            clipping_samples_count: stats.clipping_count,
            nan_inf_count: stats.nan_inf_count,
            dc_offset_l: m.dc_offset_l,
            dc_offset_r: m.dc_offset_r,
            discontinuities_count: stats.discontinuities_count,
            top_octave_excess_db: artifacts.top_octave_excess_db,
            isolated_clicks_per_minute: artifacts.isolated_clicks_per_minute,
            zipper_sharpness: artifacts.zipper_sharpness,
            hf_spur_count: artifacts.hf_spurs_hz.len(),
            phase_correlation: m.phase_correlation,
            mid_rms_db: m.mid_rms_db,
            side_rms_db: m.side_rms_db,
            stereo_width: m.stereo_width,
            spectral,
            spectral_centroid_hz,
            spectral_rolloff_hz,
            detected_transients_count,
            transients_per_sec,
            rhythm_grid_accuracy,
            all_checks_passed,
            tonal,
            diagnostics,
            processing_budget_warnings: Vec::new(),
            limiter_load_db: None,
            device_translation: Some(evaluate_device_translation(
                &left[..n],
                &right[..n],
                self.sample_rate,
                target,
            )),
            delivery_target: target,
        }
    }

    fn empty_report(&self) -> AudioAnalysisReport {
        const F: f32 = -120.0;
        let spectral = FrequencyBandAnalysis {
            sub_db: F,
            low_db: F,
            low_mid_db: F,
            high_mid_db: F,
            high_db: F,
            air_db: F,
            sub_pct: 0.0,
            low_pct: 0.0,
            mid_pct: 0.0,
            high_pct: 0.0,
            air_pct: 0.0,
        };
        AudioAnalysisReport {
            duration_seconds: 0.0,
            total_samples: 0,
            sample_rate: self.sample_rate,
            peak_db_l: -120.0,
            peak_db_r: -120.0,
            true_peak_db_l: -120.0,
            true_peak_db_r: -120.0,
            true_peak_dbtp: -120.0,
            rms_db_l: -120.0,
            rms_db_r: -120.0,
            crest_factor_db: 0.0,
            integrated_lufs: -120.0,
            dynamic_range_db: 0.0,
            clipping_samples_count: 0,
            nan_inf_count: 0,
            dc_offset_l: 0.0,
            dc_offset_r: 0.0,
            discontinuities_count: 0,
            top_octave_excess_db: digital_artifacts::NO_TOP_OCTAVE_ENERGY_DB,
            isolated_clicks_per_minute: 0.0,
            zipper_sharpness: 0.0,
            hf_spur_count: 0,
            phase_correlation: 1.0,
            mid_rms_db: -120.0,
            side_rms_db: -120.0,
            stereo_width: 0.0,
            spectral,
            spectral_centroid_hz: 0.0,
            spectral_rolloff_hz: 0.0,
            detected_transients_count: 0,
            transients_per_sec: 0.0,
            rhythm_grid_accuracy: 1.0,
            all_checks_passed: false,
            tonal: TonalBalance::unmeasurable(),
            diagnostics: vec!["Empty audio buffer".to_string()],
            processing_budget_warnings: Vec::new(),
            limiter_load_db: None,
            device_translation: None,
            delivery_target: DeliveryTarget::Auto,
        }
    }

    #[must_use]
    pub fn linear_to_db(linear: f32) -> f32 {
        if linear <= 1e-6 {
            -120.0
        } else {
            20.0 * linear.log10()
        }
    }

    /// Spectral energy band analysis sampled evenly across the entire duration, plus the
    /// octave-band tonal balance derived from the same per-bin power.
    fn compute_spectral_analysis(
        &self,
        left: &[f32],
        right: &[f32],
        stereo_width: f32,
        target: DeliveryTarget,
    ) -> (FrequencyBandAnalysis, f32, f32, TonalBalance) {
        #[cfg(feature = "std")]
        static HANN_WINDOW_1024: std::sync::OnceLock<[f32; 1024]> = std::sync::OnceLock::new();
        fn init_fft_buf<T: Default + Copy>(f: fn(&mut [T]), n: usize) -> (Vec<T>, fn(&mut [T])) {
            (vec![T::default(); n], f)
        }
        let n = left.len().min(right.len());
        let fft_size = 1024;
        let mut energies = BandEnergies::default();
        let mut bin_power = vec![0.0_f64; fft_size / 2];

        let num_total_windows = n / fft_size;
        let target_windows = SPECTRAL_ANALYSIS_WINDOWS.min(num_total_windows.max(1));
        let step_windows = (num_total_windows / target_windows).max(1);
        let freq_per_bin = f64::from(self.sample_rate / (fft_size as f32));
        #[cfg(feature = "std")]
        let hann_win: &[f32; 1024] = HANN_WINDOW_1024.get_or_init(|| {
            core::array::from_fn(|j| {
                (0.5 * (1.0 - (core::f64::consts::TAU * (j as f64) / (fft_size as f64)).cos()))
                    as f32
            })
        });
        #[cfg(not(feature = "std"))]
        let hann_win: [f32; 1024] = core::array::from_fn(|j| {
            (0.5 * (1.0 - (core::f64::consts::TAU * (j as f64) / (fft_size as f64)).cos())) as f32
        });
        let (mut fft_buf, run_fft) = init_fft_buf(
            <audio_engine::dsp::microfft_wrapper::Fft1024 as audio_engine::dsp::microfft_wrapper::FftImpl>::forward,
            fft_size,
        );

        let window_energies: Vec<(usize, usize, f32)> = (0..target_windows)
            .filter_map(|w_idx| {
                let start = w_idx * step_windows * fft_size;
                let end = (start + fft_size).min(n);
                if end - start < fft_size {
                    return None;
                }
                let win_energy: f32 = left[start..end]
                    .iter()
                    .zip(&right[start..end])
                    .map(|(&l, &r)| l * l + r * r)
                    .sum();
                Some((start, end, win_energy))
            })
            .collect();
        let max_win_energy = window_energies
            .iter()
            .map(|(_, _, e)| *e)
            .fold(0.0_f32, f32::max);
        let active_floor = if window_energies.len() > SPECTRAL_ACTIVE_GATE_MIN_WINDOWS {
            (max_win_energy * SPECTRAL_ACTIVE_WINDOW_ENERGY_RATIO)
                .max(SPECTRAL_WINDOW_SILENCE_FLOOR)
        } else if num_total_windows > 1 {
            SPECTRAL_WINDOW_SILENCE_FLOOR
        } else {
            0.0
        };

        for (start, end, win_energy) in window_energies {
            if win_energy < active_floor {
                continue;
            }
            for (j, ((&sl, &sr), &hw)) in left[start..end]
                .iter()
                .zip(&right[start..end])
                .zip(hann_win.iter())
                .enumerate()
            {
                fft_buf[j].re = sl * hw;
                fft_buf[j].im = sr * hw;
            }
            run_fft(&mut fft_buf);
            for (k, bp) in bin_power.iter_mut().enumerate().skip(1) {
                let freq = (k as f64) * freq_per_bin;
                let (z_k, z_nk) = (fft_buf[k], fft_buf[fft_size - k]);
                let pwr = 0.25
                    * (f64::from(z_k.re)
                        .mul_add(f64::from(z_k.re), f64::from(z_k.im) * f64::from(z_k.im))
                        + f64::from(z_nk.re)
                            .mul_add(f64::from(z_nk.re), f64::from(z_nk.im) * f64::from(z_nk.im)));
                energies.add_bin(freq, pwr);
                *bp += pwr;
            }
        }

        let (spectral, centroid_hz, rolloff_hz) =
            summarize_band_energies(&energies, &bin_power, freq_per_bin);
        (
            spectral,
            centroid_hz,
            rolloff_hz,
            measure_tonal_balance_for_target(&bin_power, freq_per_bin, stereo_width, target),
        )
    }

    /// Detect onsets via positive first-order energy difference (flux) with sample-accurate
    /// peak refinement and check timing alignment against the musical beat grid (up to 32nd notes).
    fn compute_rhythm_analysis(
        &self,
        left: &[f32],
        right: &[f32],
        expected_bpm: f64,
    ) -> (usize, f32, f32) {
        let n = left.len().min(right.len());
        if n < 256 || expected_bpm <= 0.0 {
            return (0, 0.0, 1.0);
        }
        let onsets_samples = detect_flux_onset_samples(&left[..n], &right[..n], self.sample_rate);
        if onsets_samples.is_empty() && n / ((0.002 * self.sample_rate) as usize).max(1) < 8 {
            return (0, 0.0, 1.0);
        }
        let detected_transients_count = onsets_samples.len();
        let dur = (n as f32) / self.sample_rate;
        let transients_per_sec = if dur > 0.0 {
            (detected_transients_count as f32) / dur
        } else {
            0.0
        };
        let sr = f64::from(self.sample_rate);
        let tolerance_samples = RHYTHM_TOLERANCE_SECONDS * sr;
        let mut best_aligned_count =
            Self::align_onsets_at_bpm(&onsets_samples, sr, expected_bpm, tolerance_samples);

        if detected_transients_count >= 16
            && (best_aligned_count as f32) < (detected_transients_count as f32) * 0.65
        {
            best_aligned_count = best_aligned_count.max(Self::windowed_multi_bpm_aligned_count(
                &onsets_samples,
                sr,
                expected_bpm,
                tolerance_samples,
            ));
        }
        let rhythm_grid_accuracy = if detected_transients_count > 0 {
            (best_aligned_count as f32) / (detected_transients_count as f32)
        } else {
            1.0
        };
        (
            detected_transients_count,
            transients_per_sec,
            rhythm_grid_accuracy,
        )
    }

    fn windowed_multi_bpm_aligned_count(
        onsets_samples: &[usize],
        sr: f64,
        expected_bpm: f64,
        tolerance_samples: f64,
    ) -> usize {
        let mut windowed_aligned = 0_usize;
        let mut prev_bpm = expected_bpm;
        for chunk in onsets_samples.chunks(16) {
            if chunk.len() < 8 {
                windowed_aligned +=
                    Self::align_onsets_at_bpm(chunk, sr, prev_bpm, tolerance_samples);
                continue;
            }
            let mut candidates = vec![expected_bpm, prev_bpm];
            for pair in chunk.windows(2) {
                let delta = pair[1].saturating_sub(pair[0]) as f64;
                if delta > 1.0 {
                    for mult in [1.0_f64, 2.0, 4.0] {
                        let cand = (15.0 * sr * mult / delta).round();
                        if (50.0..=200.0).contains(&cand) && !candidates.contains(&cand) {
                            candidates.push(cand);
                        }
                    }
                }
            }
            let mut chunk_best = 0_usize;
            for &cand_bpm in &candidates {
                let aligned = Self::align_onsets_at_bpm(chunk, sr, cand_bpm, tolerance_samples);
                if aligned > chunk_best {
                    chunk_best = aligned;
                    prev_bpm = cand_bpm;
                }
            }
            windowed_aligned += chunk_best;
        }
        windowed_aligned
    }

    fn align_onsets_at_bpm(
        onsets: &[usize],
        sample_rate: f64,
        bpm: f64,
        tolerance_samples: f64,
    ) -> usize {
        let beats_per_sec = (bpm / 60.0).max(0.1);
        let samples_per_16th = sample_rate / (beats_per_sec * 4.0);
        let pair_samples = 2.0 * samples_per_16th;
        let mut best_aligned_count = 0;

        for swing_idx in 0..=RHYTHM_SWING_SEARCH_STEPS {
            let swing =
                (swing_idx as f64) * (RHYTHM_MAX_SWING_RATIO / (RHYTHM_SWING_SEARCH_STEPS as f64));
            let offbeat_offset = (1.0 + swing * SWING_TRIPLET_RATIO) * samples_per_16th;
            let phase_steps = if swing_idx == 0 {
                RHYTHM_PHASE_SEARCH_STEPS / 2
            } else {
                RHYTHM_PHASE_SEARCH_STEPS
            };

            for step in 0..phase_steps {
                let phase_shift = (step as f64) * pair_samples / (RHYTHM_PHASE_SEARCH_STEPS as f64);
                let mut count = 0;
                for &onset in onsets {
                    let adj = (onset as f64) + phase_shift;
                    let pair_phase = adj.rem_euclid(pair_samples);
                    let dist_onbeat = pair_phase.min(pair_samples - pair_phase);
                    let dist_offbeat = (pair_phase - offbeat_offset).abs();
                    if dist_onbeat.min(dist_offbeat) <= tolerance_samples {
                        count += 1;
                    }
                }
                if count > best_aligned_count {
                    best_aligned_count = count;
                }
            }
        }

        // Also check compound / triplet subdivisions (3 subdivisions per beat: `step: 1/12`, `1/8t`).
        let triplet_samples = sample_rate / (beats_per_sec * 3.0);
        let triplet_phase_steps = RHYTHM_PHASE_SEARCH_STEPS / 2;
        for step in 0..triplet_phase_steps {
            let phase_shift = (step as f64) * triplet_samples / (triplet_phase_steps as f64);
            let mut count = 0;
            for &onset in onsets {
                let tri_phase = ((onset as f64) + phase_shift).rem_euclid(triplet_samples);
                let dist = tri_phase.min(triplet_samples - tri_phase);
                if dist <= tolerance_samples {
                    count += 1;
                }
            }
            if count > best_aligned_count {
                best_aligned_count = count;
            }
        }
        best_aligned_count
    }

    /// Format analysis report into a structured, readable markdown summary.
    #[must_use]
    pub fn format_markdown_report(&self, report: &AudioAnalysisReport) -> String {
        let bands: Vec<String> = report
            .tonal
            .band_levels_rel_db
            .iter()
            .map(|(center, db)| format!("{center:.0}:{db:+.1}"))
            .collect();
        let mut diag_lines = String::new();
        for diag in &report.diagnostics {
            diag_lines.push_str("- ");
            diag_lines.push_str(diag);
            diag_lines.push('\n');
        }
        let (r, s, t) = (report, &report.spectral, &report.tonal);
        let (limiter_line, budget) = format_limiter_and_budget_sections(r);
        [
            format!("# Tona Audio Quality & Mastering Analysis Report\n\n- **Duration**: {:.2} seconds ({} samples @ {:.0} Hz)\n", r.duration_seconds, r.total_samples, r.sample_rate),
            format!("- **Integrated Loudness**: **{:.2} LUFS**\n- **Peak Level**: L: {:.2} dBFS | R: {:.2} dBFS\n", r.integrated_lufs, r.peak_db_l, r.peak_db_r),
            format!("- **True Peak**: L: {:.2} dBTP | R: {:.2} dBTP\n- **RMS Level**: L: {:.2} dBFS | R: {:.2} dBFS\n", r.true_peak_db_l, r.true_peak_db_r, r.rms_db_l, r.rms_db_r),
            format!("- **Crest Factor / Dynamic Range**: {:.2} dB / {:.2} dB\n{limiter_line}- **Phase Correlation**: **{:.3}** (Mono-Compatible)\n", r.crest_factor_db, r.dynamic_range_db, r.phase_correlation),
            format!("- **Stereo Width**: {:.2} (Mid: {:.1} dB, Side: {:.1} dB)\n\n### Spectral Energy Balance\n", r.stereo_width, r.mid_rms_db, r.side_rms_db),
            format!("- **Sub (20-60 Hz)**: {:.1} dB ({:.1}%)\n- **Low (60-250 Hz)**: {:.1} dB ({:.1}%)\n", s.sub_db, s.sub_pct * 100.0, s.low_db, s.low_pct * 100.0),
            format!("- **Low-Mid (250-1k Hz)**: {:.1} dB\n- **High-Mid (1k-4k Hz)**: {:.1} dB\n", s.low_mid_db, s.high_mid_db),
            format!("- **High (4k-10k Hz)**: {:.1} dB ({:.1}%)\n- **Air (10k-20k Hz)**: {:.1} dB ({:.1}%)\n", s.high_db, s.high_pct * 100.0, s.air_db, s.air_pct * 100.0),
            format!("- **Spectral Centroid**: {:.0} Hz | **Rolloff (85%)**: {:.0} Hz\n\n### Rhythmic & Timing Quality\n", r.spectral_centroid_hz, r.spectral_rolloff_hz),
            format!("- **Detected Transients**: {} ({:.2} hits/sec)\n- **Beat Grid Alignment**: **{:.1}%** accuracy\n\n", r.detected_transients_count, r.transients_per_sec, r.rhythm_grid_accuracy * 100.0),
            format!("### Tonal Balance (octave bands vs 1 kHz; pink noise = 0)\n- **Bands**: {}\n- **1-8 kHz Slope**: {:.1} dB/oct | **Low-Mid Excess**: {:.1} dB | **Air**: {:.1} dB\n\n", bands.join(" "), t.hf_slope_db_per_oct, t.low_mid_excess_db, t.air_rel_db),
            format!("### Digital Artifacts (true peak, aliasing, clicks, zipper, spurs)\n- `true_peak_dbtp`: {:.2} dBTP | `top_octave_excess_db`: {:+.1} dB | `isolated_clicks_per_minute`: {:.2} | `zipper_sharpness`: {:.3} | `hf_spur_count`: {}\n{budget}\n", r.true_peak_dbtp, r.top_octave_excess_db, r.isolated_clicks_per_minute, r.zipper_sharpness, r.hf_spur_count),
            format!("### Diagnostics & Quality Assertions\n{diag_lines}\n**Overall Quality Verdict**: {} (target: {})\n", r.verdict(), r.delivery_target.upper_str()),
        ]
        .concat()
    }
}

#[cfg(test)]
mod tests;
