//! Part balance from mute-one renders: how loud each part sits against everything else.
//!
//! For every part the song is rendered once more with that part muted. The energy the part adds
//! in each octave band is `mix - rest`, so its level against the rest of the arrangement is
//! `10 log10((mix - rest) / rest)`. This keeps all the real mixing in the picture (buses,
//! sidechain ducking, master compression), which a solo render would not.

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::{
    meter::{BAND_CENTERS_HZ, BAND_COUNT, BarEnergy, BarEnergyTrack},
    notes::PartRole,
};

/// Bands more than this far below a part's strongest band are ignored when judging it.
const RELEVANT_BAND_RANGE_DB: f64 = 20.0;
/// Level reported when the rest of the mix is silent in a band the part fills.
pub const ALONE_RATIO_DB: f64 = 30.0;
/// A part whose strongest band sits at least this far over the rest leads the mix there.
pub const LEADING_RATIO_DB: f64 = 3.0;
/// At or above this level against the rest a part is clearly heard.
pub const CLEAR_RATIO_DB: f64 = -6.0;
/// At or above this level a part blends in; below it the part is most likely masked.
pub const BLENDED_RATIO_DB: f64 = -15.0;
/// Energy share below which a band difference is treated as render noise.
const MIN_PART_ENERGY_SHARE: f64 = 1e-6;

/// How well a part can be heard in context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Audibility {
    /// Louder than everything else in its main band.
    Leading,
    /// Within [`CLEAR_RATIO_DB`] of the rest in its main band.
    Clear,
    /// Present but under the rest; adds colour rather than a line.
    Blended,
    /// More than [`BLENDED_RATIO_DB`] under the rest in every band it fills.
    Buried,
    /// Muting it changes nothing measurable.
    Inaudible,
}

impl Audibility {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Leading => "leading",
            Self::Clear => "clear",
            Self::Blended => "blended",
            Self::Buried => "buried",
            Self::Inaudible => "inaudible",
        }
    }

    fn from_ratio(best_ratio_db: Option<f64>) -> Self {
        match best_ratio_db {
            None => Self::Inaudible,
            Some(ratio) if ratio >= LEADING_RATIO_DB => Self::Leading,
            Some(ratio) if ratio >= CLEAR_RATIO_DB => Self::Clear,
            Some(ratio) if ratio >= BLENDED_RATIO_DB => Self::Blended,
            Some(_) => Self::Buried,
        }
    }
}

/// A part's level against the rest of the mix over some span of bars.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartLevel {
    pub part: String,
    pub role: PartRole,
    /// Bars of the span in which the part sounds.
    pub bars_playing: usize,
    /// Level against the rest per octave band (dB); `None` where the part adds nothing.
    pub band_ratio_db: Vec<Option<f64>>,
    /// Centre (Hz) of the band where the part stands out most.
    pub main_band_hz: Option<f32>,
    /// Level against the rest in that band (dB).
    pub main_ratio_db: Option<f64>,
    /// Loudness drop when the part is muted (LU).
    pub loudness_share_lu: f64,
    pub audibility: Audibility,
    /// Isolated solo loudness over the measured bars (LUFS), when a solo render ran for this span.
    #[serde(default)]
    pub solo_lufs: Option<f64>,
    /// Isolated solo L/R phase correlation in `[-1.0, 1.0]`, when a solo render ran for this span.
    #[serde(default)]
    pub solo_correlation: Option<f64>,
}

/// Measures one part over the bars in `bars` (those where it plays).
#[must_use]
pub fn part_level(
    part: &str,
    role: PartRole,
    mix: &BarEnergyTrack,
    rest: &BarEnergyTrack,
    bars: &[usize],
) -> PartLevel {
    part_level_with_solo(part, role, mix, rest, None, bars)
}

/// Measures one part over `bars`, including optional isolated solo-render bar energies.
#[must_use]
pub fn part_level_with_solo(
    part: &str,
    role: PartRole,
    mix: &BarEnergyTrack,
    rest: &BarEnergyTrack,
    solo: Option<&BarEnergyTrack>,
    bars: &[usize],
) -> PartLevel {
    let mut mix_total = BarEnergy::default();
    let mut rest_total = BarEnergy::default();
    let mut solo_total = BarEnergy::default();
    for &bar in bars {
        if let (Some(mix_bar), Some(rest_bar)) = (mix.bar(bar), rest.bar(bar)) {
            mix_total.accumulate(mix_bar);
            rest_total.accumulate(rest_bar);
        }
        if let Some(solo_bar) = solo.and_then(|track| track.bar(bar)) {
            solo_total.accumulate(solo_bar);
        }
    }
    let total_mix_energy: f64 = mix_total.band_energy.iter().sum();
    let part_energy: [f64; BAND_COUNT] = core::array::from_fn(|band| {
        let added = mix_total.band_energy[band] - rest_total.band_energy[band];
        if added > total_mix_energy * MIN_PART_ENERGY_SHARE {
            added
        } else {
            0.0
        }
    });
    let strongest = part_energy.iter().copied().fold(0.0, f64::max);
    let relevance_floor = strongest * 10_f64.powf(-RELEVANT_BAND_RANGE_DB / 10.0);
    let band_ratio_db: Vec<Option<f64>> = part_energy
        .iter()
        .zip(rest_total.band_energy)
        .map(|(&added, rest_energy)| {
            (added > 0.0 && added >= relevance_floor).then(|| {
                if rest_energy > 0.0 {
                    (10.0 * (added / rest_energy).log10()).min(ALONE_RATIO_DB)
                } else {
                    ALONE_RATIO_DB
                }
            })
        })
        .collect();
    let main = band_ratio_db
        .iter()
        .enumerate()
        .filter_map(|(band, ratio)| ratio.map(|r| (band, r)))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let has_solo = solo_total.frames > 0;
    PartLevel {
        part: part.into(),
        role,
        bars_playing: bars.len(),
        main_band_hz: main.map(|(band, _)| BAND_CENTERS_HZ[band]),
        main_ratio_db: main.map(|(_, ratio)| ratio),
        band_ratio_db,
        loudness_share_lu: mix_total.loudness_lufs() - rest_total.loudness_lufs(),
        audibility: Audibility::from_ratio(main.map(|(_, ratio)| ratio)),
        solo_lufs: has_solo.then(|| solo_total.loudness_lufs()),
        solo_correlation: has_solo.then(|| solo_total.stereo_correlation()),
    }
}

/// Per-bar level of one part against the rest in its strongest band, for the arrangement map.
#[must_use]
pub fn bar_ratio_db(mix: &BarEnergyTrack, rest: &BarEnergyTrack, bar: usize) -> Option<f64> {
    let (mix_bar, rest_bar) = (mix.bar(bar)?, rest.bar(bar)?);
    let total: f64 = mix_bar.band_energy.iter().sum();
    mix_bar
        .band_energy
        .iter()
        .zip(rest_bar.band_energy)
        .filter_map(|(&mix_energy, rest_energy)| {
            let added = mix_energy - rest_energy;
            (added > total * MIN_PART_ENERGY_SHARE).then(|| {
                if rest_energy > 0.0 {
                    (10.0 * (added / rest_energy).log10()).min(ALONE_RATIO_DB)
                } else {
                    ALONE_RATIO_DB
                }
            })
        })
        .max_by(f64::total_cmp)
}

/// Strongest band (index) of the part with the given band ratios, ignoring bands it does not fill.
#[must_use]
pub fn main_band_index(level: &PartLevel) -> Option<usize> {
    level
        .band_ratio_db
        .iter()
        .enumerate()
        .filter_map(|(band, ratio)| ratio.map(|r| (band, r)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(band, _)| band)
}

/// Name of the part that owns band `band` in `levels` (highest ratio), excluding `except`.
#[must_use]
pub fn band_owner<'a>(levels: &'a [PartLevel], band: usize, except: &str) -> Option<&'a PartLevel> {
    levels
        .iter()
        .filter(|level| level.part != except)
        .filter_map(|level| level.band_ratio_db[band].map(|ratio| (level, ratio)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(level, _)| level)
}

/// Collects owned strings of part ids for reports.
#[must_use]
pub fn part_names(levels: &[PartLevel]) -> Vec<String> {
    levels.iter().map(|level| level.part.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::listening::meter::silent_track;

    const BARS: usize = 2;
    const FRAMES: u32 = 1_000;
    const BAND_1K: usize = 5;
    const BAND_125: usize = 2;

    fn track_with(band_energy: [(usize, f64); 2]) -> BarEnergyTrack {
        let mut track = silent_track(0, BARS);
        for bar in &mut track.bars {
            bar.frames = FRAMES;
            for (band, energy) in band_energy {
                bar.band_energy[band] = energy;
            }
            bar.k_weighted_energy = band_energy.iter().map(|(_, e)| e).sum();
        }
        track
    }

    #[test]
    fn equal_part_and_rest_is_zero_db_and_clear() {
        let mix = track_with([(BAND_1K, 2.0), (BAND_125, 10.0)]);
        let rest = track_with([(BAND_1K, 1.0), (BAND_125, 10.0)]);
        let level = part_level("lead", PartRole::Melody, &mix, &rest, &[0, 1]);
        assert_eq!(level.main_band_hz, Some(1_000.0));
        assert!(level.main_ratio_db.is_some_and(|r| r.abs() < 1e-9));
        assert_eq!(level.audibility, Audibility::Clear);
        assert!(
            level.band_ratio_db[BAND_125].is_none(),
            "no energy added at 125 Hz"
        );
    }

    #[test]
    fn a_part_twenty_db_under_the_rest_is_buried() {
        let mix = track_with([(BAND_1K, 1.01), (BAND_125, 1.0)]);
        let rest = track_with([(BAND_1K, 1.0), (BAND_125, 1.0)]);
        let level = part_level("pad", PartRole::Harmony, &mix, &rest, &[0, 1]);
        assert!(level.main_ratio_db.is_some_and(|r| (r + 20.0).abs() < 0.01));
        assert_eq!(level.audibility, Audibility::Buried);
    }

    #[test]
    fn muting_without_change_is_inaudible() {
        let mix = track_with([(BAND_1K, 1.0), (BAND_125, 1.0)]);
        let level = part_level("ghost", PartRole::Harmony, &mix, &mix.clone(), &[0, 1]);
        assert_eq!(level.audibility, Audibility::Inaudible);
        assert!(level.main_band_hz.is_none());
        assert!(bar_ratio_db(&mix, &mix, 0).is_none());
    }

    #[test]
    fn a_part_alone_in_its_band_is_capped_and_leading() {
        let mix = track_with([(BAND_1K, 1.0), (BAND_125, 1.0)]);
        let rest = track_with([(BAND_1K, 0.0), (BAND_125, 1.0)]);
        let level = part_level("lead", PartRole::Melody, &mix, &rest, &[0]);
        assert_eq!(level.main_ratio_db, Some(ALONE_RATIO_DB));
        assert_eq!(level.audibility, Audibility::Leading);
    }
}
