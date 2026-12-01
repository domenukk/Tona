//! Octave-band tonal balance gates for the offline analyzer.
//!
//! Hygiene checks (clipping, DC, clicks) cannot tell a dull, muddy or narrow mix from a
//! balanced one. This module turns the analyzer's per-bin power spectrum into octave-band
//! levels relative to 1 kHz and flags mixes whose high-frequency tilt, low-mid build-up, air
//! or stereo width fall outside streaming-mix limits. Pink noise measures 0 dB in every band
//! and a 0 dB/oct slope. Limits mirror `scripts/tonal_balance.py` (`TonalTarget.AUTO`).

use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

/// Octave-band centre frequencies in Hz.
pub const OCTAVE_CENTERS_HZ: [f32; 9] = [
    63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
const REFERENCE_CENTER_HZ: f32 = 1000.0;
const HF_SLOPE_CENTERS_HZ: [f32; 4] = [1000.0, 2000.0, 4000.0, 8000.0];
const LOW_MID_CENTERS_HZ: [f32; 2] = [250.0, 500.0];
const PRESENCE_CENTERS_HZ: [f32; 2] = [1000.0, 2000.0];
const AIR_CENTER_HZ: f32 = 16000.0;
const POWER_FLOOR: f64 = 1e-20;
const POWER_TO_DB: f64 = 10.0;

/// Steepest acceptable 1-8 kHz slope before a mix reads as dull.
pub const MIN_HF_SLOPE_DB_PER_OCT: f32 = -3.8;
/// Steepest acceptable rising 1-8 kHz slope before a mix reads as harsh.
pub const MAX_HF_SLOPE_DB_PER_OCT: f32 = 1.5;
/// Largest acceptable 250-500 Hz excess over 1-2 kHz.
pub const MAX_LOW_MID_EXCESS_DB: f32 = 6.0;
/// Lowest acceptable 16 kHz band level relative to 1 kHz.
pub const MIN_AIR_REL_DB: f32 = -20.0;
/// Narrowest acceptable side/mid RMS ratio.
pub const MIN_STEREO_WIDTH: f32 = 0.25;

/// A tonal defect found by [`measure_tonal_balance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TonalIssue {
    /// 1-8 kHz falls off faster than `MIN_HF_SLOPE_DB_PER_OCT`.
    Dull,
    /// 1-8 kHz rises faster than `MAX_HF_SLOPE_DB_PER_OCT`.
    Harsh,
    /// 250-500 Hz sits more than `MAX_LOW_MID_EXCESS_DB` over 1-2 kHz.
    Muddy,
    /// 16 kHz band is below `MIN_AIR_REL_DB`.
    NoAir,
    /// Side/mid ratio is below `MIN_STEREO_WIDTH`.
    Narrow,
}

impl TonalIssue {
    /// Short machine-readable tag, identical to the Python analyzer's issue prefix.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Dull => "dull",
            Self::Harsh => "harsh",
            Self::Muddy => "muddy",
            Self::NoAir => "no_air",
            Self::Narrow => "narrow",
        }
    }

    /// Corrective action for this defect.
    #[must_use]
    pub const fn remedy(self) -> &'static str {
        match self {
            Self::Dull => "open filters / lift 3-10 kHz",
            Self::Harsh => "tame 2-8 kHz",
            Self::Muddy => "cut 200-500 Hz",
            Self::NoAir => "raise lowpass cutoffs / add air shelf",
            Self::Narrow => "widen pads/FX above 300 Hz",
        }
    }
}

/// Octave-band tonal balance of a render.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TonalBalance {
    /// `(centre Hz, level dB relative to 1 kHz)` for every measurable band.
    pub band_levels_rel_db: Vec<(f32, f32)>,
    pub hf_slope_db_per_oct: f32,
    pub low_mid_excess_db: f32,
    pub air_rel_db: f32,
    pub issues: Vec<TonalIssue>,
}

impl TonalBalance {
    /// True when no tonal defect was found.
    #[must_use]
    pub const fn passed(&self) -> bool {
        self.issues.is_empty()
    }

    /// Placeholder for silent or empty renders: nothing measurable, reported as dull and airless.
    #[must_use]
    pub fn unmeasurable() -> Self {
        Self {
            band_levels_rel_db: Vec::new(),
            hf_slope_db_per_oct: f32::NEG_INFINITY,
            low_mid_excess_db: 0.0,
            air_rel_db: f32::NEG_INFINITY,
            issues: alloc::vec![TonalIssue::Dull, TonalIssue::NoAir],
        }
    }

    /// One `TONAL:` diagnostics line per issue with the measured value and remedy.
    #[must_use]
    pub fn issue_lines(&self, stereo_width: f32) -> Vec<String> {
        self.issues
            .iter()
            .map(|issue| {
                let measured = match issue {
                    TonalIssue::Dull | TonalIssue::Harsh => {
                        format!("1-8 kHz slope {:.1} dB/oct", self.hf_slope_db_per_oct)
                    }
                    TonalIssue::Muddy => {
                        format!("250-500 Hz +{:.1} dB over 1-2 kHz", self.low_mid_excess_db)
                    }
                    TonalIssue::NoAir => format!("16 kHz band {:.1} dB vs 1 kHz", self.air_rel_db),
                    TonalIssue::Narrow => format!("side/mid {stereo_width:.2}"),
                };
                format!("TONAL: {}: {measured}; {}", issue.tag(), issue.remedy())
            })
            .collect()
    }
}

/// Measures tonal balance from per-bin power (`bin_power[k]` at `k * freq_per_bin` Hz).
#[must_use]
pub fn measure_tonal_balance(
    bin_power: &[f64],
    freq_per_bin: f64,
    stereo_width: f32,
) -> TonalBalance {
    measure_tonal_balance_for_target(bin_power, freq_per_bin, stereo_width, None)
}

/// Measures tonal balance against an optional genre/delivery target (`deep_house`, `dub_techno`,
/// `lofi`, `boom_bap`, `club`, `ambient`, `mobile`, `streaming`, or `auto`).
#[must_use]
pub fn measure_tonal_balance_for_target(
    bin_power: &[f64],
    freq_per_bin: f64,
    stereo_width: f32,
    target: Option<&str>,
) -> TonalBalance {
    let absolute: Vec<(f32, f64)> = OCTAVE_CENTERS_HZ
        .iter()
        .filter_map(|&center| band_level_db(bin_power, freq_per_bin, center).map(|db| (center, db)))
        .collect();
    let level = |center: f32| {
        absolute
            .iter()
            .find(|(c, _)| *c == center)
            .map(|(_, db)| *db)
    };
    let (Some(reference), Some(air)) = (level(REFERENCE_CENTER_HZ), level(AIR_CENTER_HZ)) else {
        return TonalBalance::unmeasurable();
    };
    let slope_points: Option<Vec<(f64, f64)>> = HF_SLOPE_CENTERS_HZ
        .iter()
        .map(|&c| level(c).map(|db| (f64::from(c).log2(), db)))
        .collect();
    let low_mid: Option<Vec<f64>> = LOW_MID_CENTERS_HZ.iter().map(|&c| level(c)).collect();
    let presence: Option<Vec<f64>> = PRESENCE_CENTERS_HZ.iter().map(|&c| level(c)).collect();
    let (Some(slope_points), Some(low_mid), Some(presence)) = (slope_points, low_mid, presence)
    else {
        return TonalBalance::unmeasurable();
    };

    let hf_slope_db_per_oct = least_squares_slope(&slope_points) as f32;
    let low_mid_excess_db = (mean(&low_mid) - mean(&presence)) as f32;
    let air_rel_db = (air - reference) as f32;
    let issues = classify_for_target(
        hf_slope_db_per_oct,
        low_mid_excess_db,
        air_rel_db,
        stereo_width,
        target,
    );
    TonalBalance {
        band_levels_rel_db: absolute
            .iter()
            .map(|(center, db)| (*center, (db - reference) as f32))
            .collect(),
        hf_slope_db_per_oct,
        low_mid_excess_db,
        air_rel_db,
        issues,
    }
}

fn target_thresholds(target: Option<&str>) -> (f32, f32, f32, f32, f32) {
    let clean = target
        .unwrap_or("auto")
        .trim()
        .trim_start_matches('#')
        .trim_start_matches(':');
    if clean.eq_ignore_ascii_case("deep_house") || clean.eq_ignore_ascii_case("house") {
        (-5.5, 1.5, 7.5, -24.0, 0.15)
    } else if clean.eq_ignore_ascii_case("dub_techno") {
        (-6.0, 1.5, 8.0, -28.0, 0.20)
    } else if clean.eq_ignore_ascii_case("lofi")
        || clean.eq_ignore_ascii_case("lo_fi")
        || clean.eq_ignore_ascii_case("lo-fi")
    {
        (-6.5, 1.0, 8.0, -32.0, 0.15)
    } else if clean.eq_ignore_ascii_case("boom_bap") || clean.eq_ignore_ascii_case("boombap") {
        (-5.5, 1.5, 7.0, -28.0, 0.15)
    } else if clean.eq_ignore_ascii_case("club")
        || clean.eq_ignore_ascii_case("edm")
        || clean.eq_ignore_ascii_case("dance")
        || clean.eq_ignore_ascii_case("electronic")
    {
        (
            MIN_HF_SLOPE_DB_PER_OCT,
            MAX_HF_SLOPE_DB_PER_OCT,
            6.5,
            MIN_AIR_REL_DB,
            0.15,
        )
    } else if clean.eq_ignore_ascii_case("mobile") {
        (-4.5, 1.0, 5.0, -30.0, 0.15)
    } else if clean.eq_ignore_ascii_case("ambient")
        || clean.eq_ignore_ascii_case("cinematic")
        || clean.eq_ignore_ascii_case("wide")
        || clean.eq_ignore_ascii_case("soundtrack")
    {
        (-7.0, 1.5, 8.0, -34.0, 0.30)
    } else {
        (
            MIN_HF_SLOPE_DB_PER_OCT,
            MAX_HF_SLOPE_DB_PER_OCT,
            MAX_LOW_MID_EXCESS_DB,
            MIN_AIR_REL_DB,
            MIN_STEREO_WIDTH,
        )
    }
}

fn classify_for_target(
    hf_slope: f32,
    low_mid_excess: f32,
    air_rel: f32,
    stereo_width: f32,
    target: Option<&str>,
) -> Vec<TonalIssue> {
    let (min_slope, max_slope, max_low_mid, min_air, min_width) = target_thresholds(target);
    let checks = [
        (hf_slope < min_slope, TonalIssue::Dull),
        (hf_slope > max_slope, TonalIssue::Harsh),
        (low_mid_excess > max_low_mid, TonalIssue::Muddy),
        (air_rel < min_air, TonalIssue::NoAir),
        (stereo_width < min_width, TonalIssue::Narrow),
    ];
    checks
        .iter()
        .filter(|(failed, _)| *failed)
        .map(|(_, issue)| *issue)
        .collect()
}

/// Summed power (dB) of bins inside `[center / sqrt2, center * sqrt2)`; `None` when the band
/// holds no bin below Nyquist.
fn band_level_db(bin_power: &[f64], freq_per_bin: f64, center: f32) -> Option<f64> {
    let low = f64::from(center) / core::f64::consts::SQRT_2;
    let high = f64::from(center) * core::f64::consts::SQRT_2;
    let (count, power) = bin_power
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(k, _)| {
            let freq = *k as f64 * freq_per_bin;
            freq >= low && freq < high
        })
        .fold((0_usize, 0.0_f64), |(n, sum), (_, p)| (n + 1, sum + p));
    (count > 0).then(|| POWER_TO_DB * (power + POWER_FLOOR).log10())
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

fn least_squares_slope(points: &[(f64, f64)]) -> f64 {
    let n = points.len() as f64;
    let mean_x = points.iter().map(|(x, _)| x).sum::<f64>() / n;
    let mean_y = points.iter().map(|(_, y)| y).sum::<f64>() / n;
    let covariance: f64 = points
        .iter()
        .map(|(x, y)| (x - mean_x) * (y - mean_y))
        .sum();
    let variance: f64 = points.iter().map(|(x, _)| (x - mean_x).powi(2)).sum();
    covariance / variance
}

#[cfg(test)]
mod tests;
