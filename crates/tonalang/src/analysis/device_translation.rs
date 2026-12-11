//! Playback device simulation and multi-device translation advisories (`no_std + alloc`).
//!
//! Single-source-of-truth Rust implementation mirroring `scripts/device_translation.py`:
//! RBJ biquad speaker models (built on [`audio_engine::dsp::biquad::BiquadCoeffs`]) across Studio,
//! Laptop Speakers, Smart Phone Speaker, Earbuds/Car Audio, and Mono fold-down, evaluated on the
//! loudest 8-second window against all 9 canonical [`DeliveryTarget`] threshold profiles.

use alloc::{format, string::String, vec, vec::Vec};
use core::{f32::consts::FRAC_1_SQRT_2, fmt, str::FromStr};

use audio_engine::dsp::biquad::{BiquadCoeffs, Df2tBiquadState};
use serde::{Deserialize, Serialize};

/// Duration (seconds) of the loudest programme section used for fundamental, harshness, and crest.
pub const TRANSLATION_WINDOW_SECONDS: f64 = 8.0;
/// Sliding hop (seconds) used when scanning for the loudest programme window.
pub const WINDOW_SEARCH_STEP_SECONDS: f64 = 0.5;
/// ITU-R BS.1770 block duration (seconds) for gated programme power.
pub const LOUDNESS_WINDOW_SECONDS: f64 = 0.4;
/// ITU-R BS.1770 absolute silence gate (LUFS).
pub const LOUDNESS_ABSOLUTE_GATE_LUFS: f64 = -70.0;
/// ITU-R BS.1770 relative quiet-passage gate below absolute-gated mean (LU).
pub const LOUDNESS_RELATIVE_GATE_LU: f64 = -10.0;
/// ITU-R BS.1770 loudness offset (dB).
pub const LUFS_OFFSET_DB: f64 = -0.691;
/// JSON-safe sentinel value representing `-inf dBFS` (digital silence).
pub const NO_SIGNAL_DBFS: f64 = -999.0;
/// Maximum acceptable gated loudness drop (dB) on a simulated device before `SEVERE LEVEL DROP`.
pub const MAX_ACCEPTABLE_DEVICE_LEVEL_LOSS_DB: f64 = 6.50;
/// Maximum loudest-window crest factor (dB) on small speakers before `PEAKY TRANSIENTS`.
pub const MAX_SMALL_SPEAKER_CREST_DB: f64 = 18.0;
/// Minimum loudest-window crest factor (dB) on any device before `SQUASHED DYNAMICS`.
pub const MIN_DEVICE_CREST_DB: f64 = 4.0;
/// Starting informational translation score before advisory deductions.
pub const MAX_TRANSLATION_SCORE: u8 = 100;
/// Finite ceiling (dB) reported for complete anti-phase mono cancellation (`L == -R`).
pub const MAX_MONO_LOSS_CAP_DB: f64 = 120.0;
/// Sub-bass fundamental band (`20..60 Hz`).
pub const SUB_BAND: FrequencyBand = FrequencyBand::new(20.0, 60.0);
/// Upper-bass missing-fundamental harmonics band (`100..350 Hz`).
pub const BASS_HARMONICS_BAND: FrequencyBand = FrequencyBand::new(100.0, 350.0);
/// Small-speaker harshness/glare band (`2500..5500 Hz`).
pub const HARSH_BAND: FrequencyBand = FrequencyBand::new(2500.0, 5500.0);
/// Warm midrange body reference band (`150..800 Hz`).
pub const BODY_BAND: FrequencyBand = FrequencyBand::new(150.0, 800.0);

const MIN_MEASURABLE_LUFS: f64 = -100.0;
const RATIO_FLOOR: f64 = 1e-9;
const FUNDAMENTAL_RATIO_WITHOUT_SUB: f64 = 1.0;
const MIN_BAND_ENERGY_SAMPLES: usize = 64;
const BUTTERWORTH_4TH_Q1: f32 = 0.541_196_1;
const BUTTERWORTH_4TH_Q2: f32 = 1.306_563;
const MAX_NYQUIST_RATIO: f32 = 0.495;
const FALLBACK_SAMPLE_RATE_HZ: f32 = 44_100.0;
const CRITICAL_FUNDAMENTAL_PENALTY: u16 = 25;
const WEAK_FUNDAMENTAL_PENALTY: u16 = 10;
const LAPTOP_HARSHNESS_PENALTY: u16 = 20;
const MONO_LOSS_PENALTY: u16 = 15;
const DB_ROUND_SCALE: f64 = 100.0;
const RATIO_ROUND_SCALE: f64 = 1000.0;
const AMP_TO_DB: f64 = 20.0;
const POW_TO_DB: f64 = 10.0;

// Speaker profile filter constants (hpf_hz, res_hz, res_gain_db, res_q, lpf_hz).
const LAPTOP_PARAMS: (f32, f32, f32, f32, f32) = (180.0, 3200.0, 3.5, 1.8, 13_500.0);
const PHONE_PARAMS: (f32, f32, f32, f32, f32) = (250.0, 2600.0, 4.5, 2.2, 11_500.0);
const EARBUDS_HPF_HZ: f32 = 45.0;
const EARBUDS_DIP: (f32, f32, f32) = (350.0, 1.0, -1.5);
const EARBUDS_SHELF: (f32, f32) = (8000.0, 2.2);

/// Frequency interval `[low_hz, high_hz]` used for band-energy ratios.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FrequencyBand {
    pub low_hz: f64,
    pub high_hz: f64,
}

impl FrequencyBand {
    /// Constructs a frequency band `[low_hz, high_hz]`.
    #[must_use]
    pub const fn new(low_hz: f64, high_hz: f64) -> Self {
        Self { low_hz, high_hz }
    }

    /// Arithmetic midpoint frequency in Hz.
    #[must_use]
    pub const fn center_hz(self) -> f64 {
        f64::midpoint(self.low_hz, self.high_hz)
    }
}

/// Playback device simulated by [`simulate_device_audio`] and [`evaluate_device_translation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackDevice {
    Studio,
    Laptop,
    Phone,
    Earbuds,
    Mono,
}

impl PlaybackDevice {
    /// All 5 supported simulation devices.
    pub const ALL: [Self; 5] = [
        Self::Studio,
        Self::Laptop,
        Self::Phone,
        Self::Earbuds,
        Self::Mono,
    ];
    /// The 4 filtered playback profiles included in [`MultiDeviceTranslationReport::devices`].
    pub const EVALUATED: [Self; 4] = [Self::Studio, Self::Laptop, Self::Phone, Self::Earbuds];
    const META: [(&'static str, &'static str); 5] = [
        ("studio", "Studio / Club PA (Full Range)"),
        ("laptop", "Laptop Speakers (180 Hz HPF + 3.2 kHz Res)"),
        ("phone", "Smart Phone Speaker (250 Hz HPF + 2.6 kHz Res)"),
        ("earbuds", "Earbuds / Car Audio (45 Hz HPF + Treble Shelf)"),
        ("mono", "Mono Sum (L+R Fold-Down)"),
    ];

    /// Canonical lowercase identifier matching `scripts/device_translation.py`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        Self::META[self as usize].0
    }

    /// Human-readable model description matching `scripts/device_translation.py`.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        Self::META[self as usize].1
    }

    /// True for bass-limited micro-speakers (`Laptop`, `Phone`) subject to peaky-transient checks.
    #[must_use]
    pub const fn is_small_speaker(self) -> bool {
        matches!(self, Self::Laptop | Self::Phone)
    }
}

impl fmt::Display for PlaybackDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PlaybackDevice {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let clean = raw.trim().trim_start_matches('#').trim_start_matches(':');
        Self::ALL
            .into_iter()
            .find(|d| clean.eq_ignore_ascii_case(d.as_str()))
            .ok_or_else(|| {
                format!("unknown playback device '{raw}' (expected studio, laptop, phone, earbuds, or mono)")
            })
    }
}

/// Canonical 9-variant genre/delivery target shared across device translation and tonal balance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryTarget {
    #[default]
    Auto,
    Club,
    Streaming,
    Mobile,
    Ambient,
    DeepHouse,
    DubTechno,
    Lofi,
    BoomBap,
}

/// Per-target advisory limits for mono loss, missing-fundamental ratio, and harshness index.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TranslationThresholds {
    pub max_mono_loss_db: f64,
    pub min_fundamental_ratio: f64,
    pub critical_fundamental_ratio: f64,
    pub max_harshness_index: f64,
}

impl TranslationThresholds {
    /// Constructs a threshold tuple.
    #[must_use]
    pub const fn new(mono: f64, min_f: f64, crit_f: f64, harsh: f64) -> Self {
        Self {
            max_mono_loss_db: mono,
            min_fundamental_ratio: min_f,
            critical_fundamental_ratio: crit_f,
            max_harshness_index: harsh,
        }
    }
}

impl DeliveryTarget {
    /// All 9 canonical delivery targets.
    pub const ALL: [Self; 9] = [
        Self::Auto,
        Self::Club,
        Self::Streaming,
        Self::Mobile,
        Self::Ambient,
        Self::DeepHouse,
        Self::DubTechno,
        Self::Lofi,
        Self::BoomBap,
    ];

    const META: [(&'static str, &'static str, f64, f64, f64, f64); 9] = [
        ("auto", "AUTO", 1.50, 0.30, 0.22, 1.80),
        ("club", "CLUB", 1.40, 0.30, 0.22, 1.70),
        ("streaming", "STREAMING", 1.80, 0.28, 0.20, 1.80),
        ("mobile", "MOBILE", 1.20, 0.35, 0.25, 1.65),
        ("ambient", "AMBIENT", 4.00, 0.15, 0.10, 2.20),
        ("deep_house", "DEEP_HOUSE", 1.40, 0.30, 0.22, 1.70),
        ("dub_techno", "DUB_TECHNO", 1.60, 0.25, 0.18, 1.75),
        ("lofi", "LOFI", 1.80, 0.25, 0.18, 1.65),
        ("boom_bap", "BOOM_BAP", 1.50, 0.30, 0.22, 1.70),
    ];

    /// Canonical lowercase `snake_case` identifier matching `scripts/audio_signal.py`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        Self::META[self as usize].0
    }

    /// Uppercase display label used in recommendations and headings.
    #[must_use]
    pub const fn upper_str(self) -> &'static str {
        Self::META[self as usize].1
    }

    /// Exact advisory threshold table matching `TRANSLATION_THRESHOLDS` in `device_translation.py`.
    #[must_use]
    pub const fn thresholds(self) -> TranslationThresholds {
        let (_, _, m, mf, cf, h) = Self::META[self as usize];
        TranslationThresholds::new(m, mf, cf, h)
    }

    #[must_use]
    fn parse_exact(clean: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|t| clean.eq_ignore_ascii_case(t.as_str()))
    }

    /// Genre and delivery synonyms accepted by `mastering:`, `tona-render --target`,
    /// `tona-measure --target`, and `scripts/analyze_audio.py --target` (single source of truth;
    /// mirrored by `DELIVERY_TARGET_SYNONYMS` in `scripts/audio_signal.py`).
    pub const GENRE_SYNONYMS: &'static [(&'static str, Self)] = &[
        // Club / dancefloor profiles: full-range systems, narrow mono-safe low end.
        ("edm", Self::Club),
        ("dance", Self::Club),
        ("electronic", Self::Club),
        ("techno", Self::Club),
        ("hard_techno", Self::Club),
        ("industrial", Self::Club),
        ("acid", Self::Club),
        ("trance", Self::Club),
        ("eurodance", Self::Club),
        ("electro", Self::Club),
        ("dnb", Self::Club),
        ("drum_and_bass", Self::Club),
        ("breakbeat", Self::Club),
        ("dubstep", Self::Club),
        ("trap", Self::Club),
        ("synthwave", Self::Club),
        ("outrun", Self::Club),
        ("nu_disco", Self::Club),
        ("disco", Self::Club),
        // Deep house family.
        ("house", Self::DeepHouse),
        ("progressive_house", Self::DeepHouse),
        ("microhouse", Self::DeepHouse),
        // Dub techno family.
        ("dub", Self::DubTechno),
        // Lo-fi / tape family: dark top end and narrow stereo are stylistic.
        ("lo_fi", Self::Lofi),
        ("lo-fi", Self::Lofi),
        ("chillhop", Self::Lofi),
        ("vaporwave", Self::Lofi),
        ("chiptune", Self::Lofi),
        ("tape", Self::Lofi),
        // Boom bap / hip-hop family.
        ("boombap", Self::BoomBap),
        ("hip_hop", Self::BoomBap),
        ("hiphop", Self::BoomBap),
        // Ambient / cinematic family: wide, dark, dynamic.
        ("cinematic", Self::Ambient),
        ("wide", Self::Ambient),
        ("soundtrack", Self::Ambient),
        ("soundscape", Self::Ambient),
        ("drone", Self::Ambient),
        ("orchestral", Self::Ambient),
        ("space", Self::Ambient),
        // Broad streaming profiles.
        ("pop", Self::Streaming),
        ("synthpop", Self::Streaming),
        ("citypop", Self::Streaming),
        ("city_pop", Self::Streaming),
        ("jazz", Self::Streaming),
        ("nu_jazz", Self::Streaming),
        ("rock", Self::Streaming),
        ("folk", Self::Streaming),
        ("acoustic", Self::Streaming),
        ("classical", Self::Streaming),
        ("vocal", Self::Streaming),
        ("schlager", Self::Streaming),
    ];

    /// Parses a canonical target name or a [`Self::GENRE_SYNONYMS`] alias (case-insensitive,
    /// tolerating a leading `#`/`:`), returning `None` for unknown labels.
    #[must_use]
    pub fn parse_label(raw: &str) -> Option<Self> {
        let clean = raw.trim().trim_start_matches('#').trim_start_matches(':');
        Self::parse_exact(clean).or_else(|| {
            Self::GENRE_SYNONYMS
                .iter()
                .find(|(alias, _)| clean.eq_ignore_ascii_case(alias))
                .map(|&(_, mapped)| mapped)
        })
    }

    /// Parses an optional target name (including genre synonyms), defaulting to [`Self::Auto`]
    /// for `None` or unknown labels.
    #[must_use]
    pub fn from_optional_label(target: Option<&str>) -> Self {
        target.and_then(Self::parse_label).unwrap_or(Self::Auto)
    }
}

impl fmt::Display for DeliveryTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DeliveryTarget {
    type Err = String;

    /// Accepts canonical names and [`Self::GENRE_SYNONYMS`] (e.g. `synthwave`, `vaporwave`).
    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse_label(raw).ok_or_else(|| {
            format!(
                "unknown delivery target '{raw}' (expected auto, club, streaming, mobile, ambient, deep_house, dub_techno, lofi, boom_bap, or a genre alias such as synthwave, vaporwave, chiptune, hip_hop, cinematic, pop)"
            )
        })
    }
}

/// Advisory verdict for a simulated playback device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeviceVerdict {
    #[serde(rename = "OPTIMAL")]
    Optimal,
    #[serde(rename = "TINNY / HARSH")]
    TinnyHarsh,
    #[serde(rename = "SEVERE LEVEL DROP")]
    SevereLevelDrop,
    #[serde(rename = "SQUASHED DYNAMICS")]
    SquashedDynamics,
    #[serde(rename = "PEAKY TRANSIENTS")]
    PeakyTransients,
}

impl DeviceVerdict {
    const META: [(&'static str, &'static str, u16); 5] = [
        ("OPTIMAL", "optimal", 0),
        ("TINNY / HARSH", "tinny / harsh", 20),
        ("SEVERE LEVEL DROP", "severe level drop", 15),
        ("SQUASHED DYNAMICS", "squashed dynamics", 10),
        ("PEAKY TRANSIENTS", "peaky transients", 10),
    ];

    /// Exact serialized label matching `scripts/device_translation.py`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        Self::META[self as usize].0
    }

    /// Lowercase advisory phrase used in `analyze_audio.py` summary lines.
    #[must_use]
    pub const fn lower_str(self) -> &'static str {
        Self::META[self as usize].1
    }

    /// Informational score deduction for this verdict.
    #[must_use]
    pub const fn penalty(self) -> u16 {
        Self::META[self as usize].2
    }
}

impl fmt::Display for DeviceVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Classification of upper-bass harmonic reinforcement (`100..350 Hz` vs `20..60 Hz`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FundamentalStatus {
    #[serde(rename = "STRONG (Punchy on small speakers)")]
    Strong,
    #[serde(rename = "MODERATE (Noticeable low-end drop on laptops)")]
    Moderate,
    #[serde(rename = "DEFICIENT (Bass disappears on laptop/phone speakers)")]
    Deficient,
}

impl FundamentalStatus {
    /// Exact human-readable label matching `scripts/device_translation.py`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Strong => "STRONG (Punchy on small speakers)",
            Self::Moderate => "MODERATE (Noticeable low-end drop on laptops)",
            Self::Deficient => "DEFICIENT (Bass disappears on laptop/phone speakers)",
        }
    }
}

impl fmt::Display for FundamentalStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Advisory acoustic measurements for a single simulated playback device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DevicePlaybackResult {
    pub device: PlaybackDevice,
    pub display_name: String,
    pub peak_dbfs: f64,
    pub rms_dbfs: f64,
    pub approx_lufs: f64,
    pub level_loss_db: f64,
    pub crest_factor_db: f64,
    pub harshness_index: f64,
    pub verdict: DeviceVerdict,
}

const fn default_phase_corr() -> f64 {
    1.0
}

/// Complete multi-device playback translation report (JSON-compatible with `MultiDeviceReport`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiDeviceTranslationReport {
    pub target_profile: DeliveryTarget,
    pub missing_fundamental_ratio: f64,
    pub missing_fundamental_status: FundamentalStatus,
    pub laptop_harshness_index: f64,
    pub mono_compatibility_loss_db: f64,
    #[serde(default = "default_phase_corr")]
    pub phase_correlation: f64,
    pub mid_rms_dbfs: f64,
    pub side_rms_dbfs: f64,
    pub side_to_mid_ratio_db: f64,
    pub stereo_width: f64,
    #[serde(rename = "overall_translation_score", alias = "translation_score")]
    pub translation_score: u8,
    pub devices: Vec<DevicePlaybackResult>,
    pub recommendations: Vec<String>,
}

#[must_use]
fn small_speaker_stages(p: (f32, f32, f32, f32, f32), sr: f32) -> Vec<BiquadCoeffs> {
    let cap = MAX_NYQUIST_RATIO * sr;
    let mut out = vec![
        BiquadCoeffs::highpass(sr, p.0, BUTTERWORTH_4TH_Q1),
        BiquadCoeffs::highpass(sr, p.0, BUTTERWORTH_4TH_Q2),
    ];
    if p.1 < cap {
        out.push(BiquadCoeffs::peaking(sr, p.1, p.3, p.2));
    }
    if p.4 < cap {
        out.push(BiquadCoeffs::lowpass(sr, p.4, FRAC_1_SQRT_2));
    }
    out
}

#[must_use]
fn device_stages(device: PlaybackDevice, sr: f32) -> Vec<BiquadCoeffs> {
    let cap = MAX_NYQUIST_RATIO * sr;
    match device {
        PlaybackDevice::Studio | PlaybackDevice::Mono => Vec::new(),
        PlaybackDevice::Laptop => small_speaker_stages(LAPTOP_PARAMS, sr),
        PlaybackDevice::Phone => small_speaker_stages(PHONE_PARAMS, sr),
        PlaybackDevice::Earbuds => {
            let mut out = vec![BiquadCoeffs::highpass(sr, EARBUDS_HPF_HZ, FRAC_1_SQRT_2)];
            if EARBUDS_DIP.0 < cap {
                out.push(BiquadCoeffs::peaking(
                    sr,
                    EARBUDS_DIP.0,
                    EARBUDS_DIP.1,
                    EARBUDS_DIP.2,
                ));
            }
            if EARBUDS_SHELF.0 < cap {
                out.push(BiquadCoeffs::high_shelf(
                    sr,
                    EARBUDS_SHELF.0,
                    FRAC_1_SQRT_2,
                    EARBUDS_SHELF.1,
                ));
            }
            out
        }
    }
}

#[must_use]
fn filter_channel(samples: &[f32], stages: &[BiquadCoeffs]) -> Vec<f32> {
    if stages.is_empty() || samples.is_empty() {
        return samples.to_vec();
    }
    let mut states = vec![Df2tBiquadState::new(); stages.len()];
    samples
        .iter()
        .map(|&s| {
            let mut x = if s.is_finite() { s } else { 0.0 };
            for (c, st) in stages.iter().zip(&mut states) {
                x = st.process(x, c);
            }
            x
        })
        .collect()
}

/// Filters a stereo signal through `device`'s frequency response (`Mono` folds to dual-mono).
#[must_use]
pub fn simulate_device_audio(
    left: &[f32],
    right: &[f32],
    sample_rate: f32,
    device: PlaybackDevice,
) -> (Vec<f32>, Vec<f32>) {
    let n = left.len().min(right.len());
    if n == 0 {
        return (Vec::new(), Vec::new());
    }
    if device == PlaybackDevice::Mono {
        let mono: Vec<f32> = left[..n]
            .iter()
            .zip(&right[..n])
            .map(|(&l, &r)| f32::midpoint(l, r))
            .collect();
        return (mono.clone(), mono);
    }
    let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate
    } else {
        FALLBACK_SAMPLE_RATE_HZ
    };
    let stages = device_stages(device, sr);
    (
        filter_channel(&left[..n], &stages),
        filter_channel(&right[..n], &stages),
    )
}

#[must_use]
pub(crate) fn round_db(v: f64) -> f64 {
    if v.is_finite() {
        libm::round(v * DB_ROUND_SCALE) / DB_ROUND_SCALE
    } else {
        NO_SIGNAL_DBFS
    }
}

#[must_use]
pub(crate) fn round_ratio(v: f64) -> f64 {
    if v.is_finite() {
        libm::round(v * RATIO_ROUND_SCALE) / RATIO_ROUND_SCALE
    } else {
        0.0
    }
}

#[must_use]
pub(crate) fn to_dbfs(mag: f64) -> f64 {
    if mag.is_finite() && mag > 0.0 {
        AMP_TO_DB * libm::log10(mag)
    } else {
        f64::NEG_INFINITY
    }
}

#[must_use]
pub(crate) fn report_dbfs(mag: f64) -> f64 {
    if mag.is_finite() && mag > 0.0 {
        round_db(to_dbfs(mag))
    } else {
        NO_SIGNAL_DBFS
    }
}

#[must_use]
pub(crate) fn rms_f64(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples
        .iter()
        .filter(|s| s.is_finite())
        .map(|&s| f64::from(s) * f64::from(s))
        .sum();
    libm::sqrt(sum / (samples.len() as f64))
}

/// Returns `[start, end)` sample bounds of the highest-energy `window_seconds` span in `mono`.
#[must_use]
pub(crate) fn loudest_window_bounds(
    mono: &[f32],
    sample_rate: f64,
    window_seconds: f64,
) -> (usize, usize) {
    if mono.is_empty() || sample_rate <= 0.0 || window_seconds <= 0.0 {
        return (0, mono.len());
    }
    let window = ((sample_rate * window_seconds) as usize)
        .max(1)
        .min(mono.len());
    if window >= mono.len() {
        return (0, mono.len());
    }
    let step = ((sample_rate * WINDOW_SEARCH_STEP_SECONDS) as usize).max(1);
    let mut prefix = Vec::with_capacity(mono.len() + 1);
    prefix.push(0.0_f64);
    let mut acc = 0.0_f64;
    for &s in mono {
        if s.is_finite() {
            acc += f64::from(s) * f64::from(s);
        }
        prefix.push(acc);
    }
    let (mut best_start, mut best_e, mut start) = (0_usize, -1.0_f64, 0_usize);
    while start + window <= mono.len() {
        let e = prefix[start + window] - prefix[start];
        if e > best_e {
            (best_e, best_start) = (e, start);
        }
        start += step;
    }
    (best_start, best_start + window)
}

#[must_use]
pub(crate) fn block_powers(mono: &[f32], window: usize) -> Vec<f64> {
    if mono.is_empty() || window == 0 {
        return Vec::new();
    }
    mono.chunks(window)
        .map(|ch| {
            ch.iter()
                .filter(|s| s.is_finite())
                .map(|&s| f64::from(s) * f64::from(s))
                .sum::<f64>()
                / (ch.len() as f64)
        })
        .collect()
}

/// Mean power of ITU-R BS.1770 gated blocks (absolute `-70 LUFS`, then `-10 LU` relative gate).
#[must_use]
pub(crate) fn gated_programme_power(mono: &[f32], sample_rate: f64) -> f64 {
    if mono.is_empty() || sample_rate <= 0.0 {
        return 0.0;
    }
    let win = ((sample_rate * LOUDNESS_WINDOW_SECONDS) as usize).max(1);
    let abs_gate = libm::pow(10.0, LOUDNESS_ABSOLUTE_GATE_LUFS / POW_TO_DB);
    let above: Vec<f64> = block_powers(mono, win)
        .into_iter()
        .filter(|&p| p > abs_gate)
        .collect();
    if above.is_empty() {
        return 0.0;
    }
    let rel = (above.iter().sum::<f64>() / (above.len() as f64))
        * libm::pow(10.0, LOUDNESS_RELATIVE_GATE_LU / POW_TO_DB);
    let (cnt, sum) = above
        .into_iter()
        .filter(|&p| p > rel)
        .fold((0_usize, 0.0_f64), |(c, s), p| (c + 1, s + p));
    if cnt == 0 { 0.0 } else { sum / (cnt as f64) }
}

#[must_use]
pub(crate) fn power_to_lufs(mean_power: f64) -> f64 {
    if mean_power.is_finite() && mean_power > 0.0 {
        LUFS_OFFSET_DB + POW_TO_DB * libm::log10(mean_power)
    } else {
        NO_SIGNAL_DBFS
    }
}

#[must_use]
pub(crate) fn phase_correlation_stereo(left: &[f32], right: &[f32]) -> f64 {
    let n = left.len().min(right.len());
    let (mut lr, mut ll, mut rr) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (&l, &r) in left[..n].iter().zip(&right[..n]) {
        if l.is_finite() && r.is_finite() {
            let (lf, rf) = (f64::from(l), f64::from(r));
            lr += lf * rf;
            ll += lf * lf;
            rr += rf * rf;
        }
    }
    let denom = libm::sqrt(ll * rr);
    if denom <= 0.0 {
        1.0
    } else {
        (lr / denom).clamp(-1.0, 1.0)
    }
}

/// Measures mean signal power inside `band` using a 4th-order Butterworth bandpass cascade.
#[must_use]
pub fn measure_band_energy(mono: &[f32], band: FrequencyBand, sample_rate: f64) -> f64 {
    if mono.len() < MIN_BAND_ENERGY_SAMPLES || sample_rate <= 0.0 || band.low_hz >= band.high_hz {
        return 0.0;
    }
    let sr = sample_rate as f32;
    let cap = MAX_NYQUIST_RATIO * sr;
    let lo = band.low_hz as f32;
    if lo >= cap {
        return 0.0;
    }
    let hi = (band.high_hz as f32).min(cap);
    let stages = [
        BiquadCoeffs::highpass(sr, lo, BUTTERWORTH_4TH_Q1),
        BiquadCoeffs::highpass(sr, lo, BUTTERWORTH_4TH_Q2),
        BiquadCoeffs::lowpass(sr, hi, BUTTERWORTH_4TH_Q1),
        BiquadCoeffs::lowpass(sr, hi, BUTTERWORTH_4TH_Q2),
    ];
    let active = if (band.high_hz as f32) < cap {
        &stages[..]
    } else {
        &stages[..2]
    };
    let mut states = [Df2tBiquadState::new(); 4];
    let mut sum = 0.0_f64;
    for &s in mono {
        let mut x = if s.is_finite() { s } else { 0.0 };
        for (c, st) in active.iter().zip(&mut states) {
            x = st.process(x, c);
        }
        sum += f64::from(x) * f64::from(x);
    }
    sum / (mono.len() as f64)
}

struct DeviceEvalCtx<'a> {
    left: &'a [f32],
    right: &'a [f32],
    sr: f64,
    studio_lufs: f64,
    loud_start: usize,
    loud_end: usize,
    limits: TranslationThresholds,
}

#[must_use]
fn measure_single_device(ctx: &DeviceEvalCtx<'_>, device: PlaybackDevice) -> DevicePlaybackResult {
    let (sim_l, sim_r) = simulate_device_audio(ctx.left, ctx.right, ctx.sr as f32, device);
    let sim_mono: Vec<f32> = sim_l
        .iter()
        .zip(&sim_r)
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect();
    let dev_lufs = power_to_lufs(gated_programme_power(&sim_mono, ctx.sr));
    let loss = if ctx.studio_lufs > MIN_MEASURABLE_LUFS && dev_lufs > MIN_MEASURABLE_LUFS {
        round_db(ctx.studio_lufs - dev_lufs)
    } else {
        0.0
    };
    let end = ctx.loud_end.min(sim_mono.len());
    let start = ctx.loud_start.min(end);
    let sec_mono = &sim_mono[start..end];
    let sec_peak = sim_l[start..end]
        .iter()
        .chain(&sim_r[start..end])
        .filter(|s| s.is_finite())
        .fold(0.0_f64, |a, &s| a.max(f64::from(s).abs()));
    let sec_rms = libm::sqrt(gated_programme_power(sec_mono, ctx.sr));
    let (peak_dbfs, rms_dbfs) = (report_dbfs(sec_peak), report_dbfs(sec_rms));
    let crest = if sec_peak > 0.0 && sec_rms > 0.0 {
        round_db(peak_dbfs - rms_dbfs)
    } else {
        0.0
    };
    let body_e = measure_band_energy(sec_mono, BODY_BAND, ctx.sr);
    let harsh = if body_e <= RATIO_FLOOR {
        0.0
    } else {
        round_db(measure_band_energy(sec_mono, HARSH_BAND, ctx.sr) / body_e)
    };
    let verdict = if harsh > ctx.limits.max_harshness_index {
        DeviceVerdict::TinnyHarsh
    } else if loss > MAX_ACCEPTABLE_DEVICE_LEVEL_LOSS_DB {
        DeviceVerdict::SevereLevelDrop
    } else if crest < MIN_DEVICE_CREST_DB {
        DeviceVerdict::SquashedDynamics
    } else if device.is_small_speaker() && crest > MAX_SMALL_SPEAKER_CREST_DB {
        DeviceVerdict::PeakyTransients
    } else {
        DeviceVerdict::Optimal
    };
    DevicePlaybackResult {
        device,
        display_name: device.display_name().into(),
        peak_dbfs,
        rms_dbfs,
        approx_lufs: round_db(dev_lufs),
        level_loss_db: loss,
        crest_factor_db: crest,
        harshness_index: harsh,
        verdict,
    }
}

fn build_findings(
    fund_ratio: f64,
    laptop_harsh: f64,
    mono_loss_db: f64,
    devices: &[DevicePlaybackResult],
    target: DeliveryTarget,
    lim: TranslationThresholds,
) -> (u8, Vec<String>) {
    let (mut penalty, mut recs) = (0_u16, Vec::new());
    if fund_ratio < lim.critical_fundamental_ratio {
        penalty += CRITICAL_FUNDAMENTAL_PENALTY;
        recs.push(format!("Add 2nd & 3rd harmonic saturation (100-300 Hz) to sub-bass (ratio: {fund_ratio:.2} < {}) so the bass remains audible on small speakers.", lim.critical_fundamental_ratio));
    } else if fund_ratio < lim.min_fundamental_ratio {
        penalty += WEAK_FUNDAMENTAL_PENALTY;
        recs.push(format!("Boost low-mid presence (160-350 Hz) on bass/synths to reinforce missing fundamental translation (ratio: {fund_ratio:.2} < {}).", lim.min_fundamental_ratio));
    }
    if laptop_harsh > lim.max_harshness_index {
        penalty += LAPTOP_HARSHNESS_PENALTY;
        recs.push(format!("Tame harsh upper-mid bite (2.5-4.5 kHz) or back off high-mid EQ boost; laptop harshness index is {laptop_harsh:.2} (target <= {}).", lim.max_harshness_index));
    }
    if mono_loss_db > lim.max_mono_loss_db {
        penalty += MONO_LOSS_PENALTY;
        recs.push(format!("Reduce stereo width / Haas delay on leads and basses; mono summing loss is {mono_loss_db:.2} dB (target <= {} dB).", lim.max_mono_loss_db));
    }
    for d in devices
        .iter()
        .filter(|d| d.verdict != DeviceVerdict::Optimal)
    {
        penalty += d.verdict.penalty();
        recs.push(format!("{}: {} (crest {:.1} dB, loss {:.1} dB); listen to the --simulate-device {} preview before changing the mix.", d.display_name, d.verdict, d.crest_factor_db, d.level_loss_db, d.device));
    }
    if recs.is_empty() {
        recs.push(format!(
            "Mix translates cleanly across Club, Laptop, Phone, and Earbuds for target [{}].",
            target.upper_str()
        ));
    }
    (
        u16::from(MAX_TRANSLATION_SCORE).saturating_sub(penalty) as u8,
        recs,
    )
}

/// Evaluates multi-device playback translation across Studio, Laptop, Phone, Earbuds, and Mono.
#[must_use]
pub fn evaluate_device_translation(
    left: &[f32],
    right: &[f32],
    sample_rate: f32,
    target: DeliveryTarget,
) -> MultiDeviceTranslationReport {
    let n = left.len().min(right.len());
    let sr = f64::from(if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate
    } else {
        FALLBACK_SAMPLE_RATE_HZ
    });
    let (ls, rs) = (&left[..n], &right[..n]);
    let mono: Vec<f32> = ls
        .iter()
        .zip(rs)
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect();
    let side: Vec<f32> = ls.iter().zip(rs).map(|(&l, &r)| 0.5 * (l - r)).collect();
    let studio_lufs = round_db(power_to_lufs(gated_programme_power(&mono, sr)));
    let (loud_start, loud_end) = loudest_window_bounds(&mono, sr, TRANSLATION_WINDOW_SECONDS);

    let sub_e = measure_band_energy(&mono[loud_start..loud_end], SUB_BAND, sr);
    let fund_ratio = if sub_e <= RATIO_FLOOR {
        FUNDAMENTAL_RATIO_WITHOUT_SUB
    } else {
        measure_band_energy(&mono[loud_start..loud_end], BASS_HARMONICS_BAND, sr) / sub_e
    };
    let auto = DeliveryTarget::Auto.thresholds();
    let missing_fundamental_status = if fund_ratio >= auto.min_fundamental_ratio {
        FundamentalStatus::Strong
    } else if fund_ratio >= auto.critical_fundamental_ratio {
        FundamentalStatus::Moderate
    } else {
        FundamentalStatus::Deficient
    };

    let (mid_rms, side_rms) = (rms_f64(&mono), rms_f64(&side));
    let (mid_rms_dbfs, side_rms_dbfs) = (report_dbfs(mid_rms), report_dbfs(side_rms));
    let side_to_mid_ratio_db = if mid_rms > RATIO_FLOOR && side_rms > RATIO_FLOOR {
        round_db(side_rms_dbfs - mid_rms_dbfs)
    } else {
        NO_SIGNAL_DBFS
    };
    let stereo_width = if mid_rms > RATIO_FLOOR {
        round_ratio(side_rms / mid_rms)
    } else {
        0.0
    };
    let (l_rms, r_rms) = (rms_f64(ls), rms_f64(rs));
    let stereo_rms = libm::sqrt(f64::midpoint(l_rms * l_rms, r_rms * r_rms));
    let mono_loss = if stereo_rms <= RATIO_FLOOR {
        0.0
    } else if mid_rms > RATIO_FLOOR {
        (to_dbfs(stereo_rms) - to_dbfs(mid_rms)).clamp(0.0, MAX_MONO_LOSS_CAP_DB)
    } else {
        MAX_MONO_LOSS_CAP_DB
    };

    let limits = target.thresholds();
    let ctx = DeviceEvalCtx {
        left: ls,
        right: rs,
        sr,
        studio_lufs,
        loud_start,
        loud_end,
        limits,
    };
    let devices: Vec<DevicePlaybackResult> = PlaybackDevice::EVALUATED
        .iter()
        .map(|&d| measure_single_device(&ctx, d))
        .collect();
    let laptop_harshness_index = devices
        .iter()
        .find(|d| d.device == PlaybackDevice::Laptop)
        .map_or(0.0, |d| d.harshness_index);
    let (translation_score, recommendations) = build_findings(
        fund_ratio,
        laptop_harshness_index,
        mono_loss,
        &devices,
        target,
        limits,
    );

    MultiDeviceTranslationReport {
        target_profile: target,
        missing_fundamental_ratio: round_ratio(fund_ratio),
        missing_fundamental_status,
        laptop_harshness_index,
        mono_compatibility_loss_db: round_db(mono_loss),
        phase_correlation: round_ratio(phase_correlation_stereo(ls, rs)),
        mid_rms_dbfs,
        side_rms_dbfs,
        side_to_mid_ratio_db,
        stereo_width,
        translation_score,
        devices,
        recommendations,
    }
}
