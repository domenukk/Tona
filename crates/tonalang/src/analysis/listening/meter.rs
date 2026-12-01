//! Streaming per-bar meter behind the listening report.
//!
//! Every rendered frame is assigned to its 4/4 bar on the song's beat grid. Per bar the meter
//! keeps the K-weighted energy (BS.1770 channel sum), mid and side energy, the octave-band
//! energy of the mid signal and the sample peak. Memory grows with the number of bars only, so
//! a full song plus one mute-one render per part stays cheap.

use alloc::{vec, vec::Vec};

use audio_engine::dsp::{
    biquad::{BiquadCoeffs, Df2tBiquadState},
    k_weighting::KWeightingFilter,
};
use serde::{Deserialize, Serialize};

use crate::{
    runtime::subsystems_and_video::MasterTempoMap, stem_export::BEATS_PER_BAR, types::CompiledGraph,
};

/// Beat snapping tolerance when partitioning section durations into bars.
const BEAT_SNAP_EPSILON: f64 = 1.0e-4;
/// Minimum positive beats per bar accepted for a meter grid.
const MIN_GRID_BEATS_PER_BAR: f64 = 0.25;
/// Prefix used in `CompiledGraph::section_time_scales` for per-section `beats_per_bar`.
const SECTION_BPB_KEY_PREFIX: &str = "__sec_bpb_";

/// Per-section and song-wide bar-to-beat mapping derived from a [`CompiledGraph`].
///
/// Supports both uniform non-4/4 meters (`meter: 3/4`, `5/4`, `7/8`) and mixed-meter songs
/// where individual `#section` headers override `meter:`.
#[derive(Debug, Clone, PartialEq)]
pub struct SongMeterGrid {
    bar_starts: Vec<f64>,
    section_bpb: Vec<(String, f64)>,
    default_bpb: f64,
}

impl Default for SongMeterGrid {
    fn default() -> Self {
        Self::four_four()
    }
}

impl SongMeterGrid {
    /// Standard 4/4 meter grid (`4.0` beats per bar).
    #[must_use]
    pub fn four_four() -> Self {
        Self::uniform(BEATS_PER_BAR)
    }

    /// Uniform meter grid with `beats_per_bar` beats in every bar.
    #[must_use]
    pub fn uniform(beats_per_bar: f64) -> Self {
        let safe_bpb = if beats_per_bar.is_finite() && beats_per_bar >= MIN_GRID_BEATS_PER_BAR {
            beats_per_bar
        } else {
            BEATS_PER_BAR
        };
        Self {
            bar_starts: vec![0.0],
            section_bpb: Vec::new(),
            default_bpb: safe_bpb,
        }
    }

    /// Builds the bar-to-beat grid for `graph`, honouring song-wide `meter:` and any per-section
    /// `meter:` overrides recorded in `graph.section_time_scales`.
    #[must_use]
    pub fn from_graph(graph: &CompiledGraph) -> Self {
        let default_bpb = graph.beats_per_bar().max(MIN_GRID_BEATS_PER_BAR);
        let mut section_bpb: Vec<(String, f64)> = graph
            .section_time_scales
            .iter()
            .filter_map(|(key, &bpb)| {
                let sec = key.strip_prefix(SECTION_BPB_KEY_PREFIX)?;
                (bpb.is_finite() && bpb >= MIN_GRID_BEATS_PER_BAR).then(|| (sec.to_string(), bpb))
            })
            .collect();
        section_bpb.sort_by(|a, b| a.0.cmp(&b.0));

        let mut sections: Vec<(&str, f64, f64)> = graph
            .sections
            .iter()
            .filter(|(_, (_, dur))| *dur > BEAT_SNAP_EPSILON)
            .map(|(name, &(start, dur))| (name.as_str(), start.max(0.0), (start + dur).max(0.0)))
            .collect();
        sections.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(b.0)));

        let max_section_end = sections.iter().map(|s| s.2).fold(0.0_f64, f64::max);
        let total_beats = graph
            .loop_length_beats
            .max(max_section_end)
            .max(default_bpb);

        let mut bar_starts = vec![0.0];
        let mut cursor = 0.0_f64;
        for (name, start_beat, end_beat) in sections {
            if start_beat > cursor + BEAT_SNAP_EPSILON {
                append_bars_in_span(&mut bar_starts, cursor, start_beat, default_bpb);
                cursor = start_beat;
            }
            let eff_start = start_beat.max(cursor);
            if end_beat > eff_start + BEAT_SNAP_EPSILON {
                let bpb = lookup_sec_bpb(&section_bpb, name).unwrap_or(default_bpb);
                append_bars_in_span(&mut bar_starts, eff_start, end_beat, bpb);
                cursor = end_beat;
            }
        }
        if total_beats > cursor + BEAT_SNAP_EPSILON {
            append_bars_in_span(&mut bar_starts, cursor, total_beats, default_bpb);
        }

        Self {
            bar_starts,
            section_bpb,
            default_bpb,
        }
    }

    /// Song-wide default beats per bar.
    #[must_use]
    pub const fn default_beats_per_bar(&self) -> f64 {
        self.default_bpb
    }

    /// Beats per bar active in section `section_name` (falling back to song default).
    #[must_use]
    pub fn section_beats_per_bar(&self, section_name: &str) -> f64 {
        lookup_sec_bpb(&self.section_bpb, section_name).unwrap_or(self.default_bpb)
    }

    /// Beat position where 0-based `bar` begins.
    #[must_use]
    pub fn bar_to_beat(&self, bar: usize) -> f64 {
        if let Some(&beat) = self.bar_starts.get(bar) {
            return beat;
        }
        let last_idx = self.bar_starts.len().saturating_sub(1);
        let last_beat = self.bar_starts.get(last_idx).copied().unwrap_or(0.0);
        last_beat + (bar - last_idx) as f64 * self.default_bpb
    }

    /// `(start_beat, end_beat)` of 0-based `bar`.
    #[must_use]
    pub fn bar_beat_span(&self, bar: usize) -> (f64, f64) {
        (self.bar_to_beat(bar), self.bar_to_beat(bar + 1))
    }

    /// Length in beats of 0-based `bar`.
    #[must_use]
    pub fn bar_beats(&self, bar: usize) -> f64 {
        let (start, end) = self.bar_beat_span(bar);
        (end - start).max(MIN_GRID_BEATS_PER_BAR)
    }

    /// 0-based bar index containing `beat` (`floor` semantics).
    #[must_use]
    pub fn beat_to_bar_floor(&self, beat: f64) -> usize {
        let clamped = beat.max(0.0);
        let last_idx = self.bar_starts.len().saturating_sub(1);
        let last_beat = self.bar_starts.get(last_idx).copied().unwrap_or(0.0);
        if clamped < last_beat {
            self.bar_starts
                .partition_point(|&start| start <= clamped)
                .saturating_sub(1)
        } else {
            last_idx + ((clamped - last_beat).max(0.0) / self.default_bpb).floor() as usize
        }
    }

    /// Nearest 0-based bar boundary to `beat` (`round` semantics for section boundaries).
    #[must_use]
    pub fn beat_to_nearest_bar(&self, beat: f64) -> usize {
        let clamped = beat.max(0.0);
        let last_idx = self.bar_starts.len().saturating_sub(1);
        let last_beat = self.bar_starts.get(last_idx).copied().unwrap_or(0.0);
        if clamped <= last_beat + BEAT_SNAP_EPSILON {
            let lo = self
                .bar_starts
                .partition_point(|&start| start <= clamped)
                .saturating_sub(1);
            let hi = (lo + 1).min(last_idx);
            let dist_lo = (clamped - self.bar_to_beat(lo)).abs();
            let dist_hi = (self.bar_to_beat(hi) - clamped).abs();
            if dist_hi < dist_lo { hi } else { lo }
        } else {
            last_idx + ((clamped - last_beat) / self.default_bpb).round().max(0.0) as usize
        }
    }

    /// Total number of bars covering `[0, total_beats)`.
    #[must_use]
    pub fn total_bars_for_beats(&self, total_beats: f64) -> usize {
        self.beat_to_nearest_bar(total_beats.max(self.default_bpb))
            .max(1)
    }

    /// Returns 1-based `(bar_number, beat_within_bar)` for `beat`.
    #[must_use]
    pub fn bar_and_beat_1based(&self, beat: f64) -> (usize, f64) {
        let bar = self.beat_to_bar_floor(beat);
        let bar_start = self.bar_to_beat(bar);
        (bar + 1, (beat.max(0.0) - bar_start).max(0.0) + 1.0)
    }
}

fn lookup_sec_bpb(entries: &[(String, f64)], raw_name: &str) -> Option<f64> {
    let clean = raw_name.trim().trim_start_matches(['#', ':']);
    entries
        .iter()
        .find(|(k, _)| k == clean || k.eq_ignore_ascii_case(clean))
        .map(|(_, bpb)| *bpb)
}

fn append_bars_in_span(bar_starts: &mut Vec<f64>, start_beat: f64, end_beat: f64, bpb: f64) {
    let step = bpb.max(MIN_GRID_BEATS_PER_BAR);
    let inner_count =
        ((end_beat - start_beat - BEAT_SNAP_EPSILON).max(0.0) / step).floor() as usize;
    for idx in 1..=inner_count {
        bar_starts.push(start_beat + idx as f64 * step);
    }
    if let Some(&last) = bar_starts.last()
        && end_beat > last + BEAT_SNAP_EPSILON
    {
        bar_starts.push(end_beat);
    }
}

/// Number of octave bands measured per bar.
pub const BAND_COUNT: usize = 10;
/// Octave-band centre frequencies (Hz), from sub bass to air.
pub const BAND_CENTERS_HZ: [f32; BAND_COUNT] = [
    31.5, 63.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
];
/// Ratio between an octave band's centre and its edges.
const OCTAVE_EDGE_RATIO: f32 = core::f32::consts::SQRT_2;
/// Butterworth Q for the band-edge high-pass and low-pass sections.
const BUTTERWORTH_Q: f32 = core::f32::consts::FRAC_1_SQRT_2;
/// Highest band edge as a fraction of the sample rate (keeps the top low-pass below Nyquist).
const MAX_EDGE_FRACTION_OF_RATE: f32 = 0.45;
/// Offset between K-weighted mean-square power and LUFS (ITU-R BS.1770).
pub const LUFS_OFFSET_DB: f64 = -0.691;
/// Level reported for bars without measurable energy.
pub const SILENCE_DB: f64 = -120.0;
/// Power below which a reading counts as silence.
const SILENT_POWER: f64 = 1e-14;
const SECONDS_PER_MINUTE: f64 = 60.0;
const STEREO_CHANNELS: usize = 2;
const MID_SIDE_SCALE: f32 = 0.5;

/// Energy sums of one bar. Sums (not means) aggregate exactly across bars and sections.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct BarEnergy {
    /// Frames of this bar that were rendered.
    pub frames: u32,
    /// Sum over frames of the K-weighted power of both channels.
    pub k_weighted_energy: f64,
    /// Sum over frames of the squared mid signal `(L + R) / 2`.
    pub mid_energy: f64,
    /// Sum over frames of the squared side signal `(L - R) / 2`.
    pub side_energy: f64,
    /// Sum over frames of the squared left channel `L^2`.
    #[serde(default)]
    pub left_energy: f64,
    /// Sum over frames of the squared right channel `R^2`.
    #[serde(default)]
    pub right_energy: f64,
    /// Sum over frames of the left-right product `L * R`.
    #[serde(default)]
    pub lr_dot: f64,
    /// Sum over frames of the squared mid signal in each octave band.
    pub band_energy: [f64; BAND_COUNT],
    /// Largest absolute sample on either channel.
    pub peak: f32,
}

impl BarEnergy {
    /// Adds the sums of `other` (used to aggregate bars into sections).
    pub fn accumulate(&mut self, other: &Self) {
        self.frames += other.frames;
        self.k_weighted_energy += other.k_weighted_energy;
        self.mid_energy += other.mid_energy;
        self.side_energy += other.side_energy;
        self.left_energy += other.left_energy;
        self.right_energy += other.right_energy;
        self.lr_dot += other.lr_dot;
        for (sum, value) in self.band_energy.iter_mut().zip(other.band_energy) {
            *sum += value;
        }
        self.peak = self.peak.max(other.peak);
    }

    /// Pearson L/R phase correlation in `[-1.0, 1.0]` (`1.0` when mono or silent).
    #[must_use]
    pub fn stereo_correlation(&self) -> f64 {
        let denom = (self.left_energy * self.right_energy).sqrt();
        if denom > SILENT_POWER {
            (self.lr_dot / denom).clamp(-1.0, 1.0)
        } else {
            let sum_ms = self.mid_energy + self.side_energy;
            if sum_ms > SILENT_POWER {
                ((self.mid_energy - self.side_energy) / sum_ms).clamp(-1.0, 1.0)
            } else {
                1.0
            }
        }
    }

    /// Ungated loudness of the span in LUFS, [`SILENCE_DB`] when silent.
    #[must_use]
    pub fn loudness_lufs(&self) -> f64 {
        mean_power_db(self.k_weighted_energy, self.frames)
            .map_or(SILENCE_DB, |db| db + LUFS_OFFSET_DB)
    }

    /// Mean power of octave band `band` in dB, `None` when silent.
    #[must_use]
    pub fn band_db(&self, band: usize) -> Option<f64> {
        mean_power_db(self.band_energy[band], self.frames)
    }

    /// Side/mid RMS ratio (0 = mono).
    #[must_use]
    pub fn stereo_width(&self) -> f64 {
        if self.mid_energy <= SILENT_POWER {
            0.0
        } else {
            (self.side_energy / self.mid_energy).sqrt()
        }
    }

    /// Peak level minus RMS level of the mid signal (dB), `None` when silent.
    #[must_use]
    pub fn crest_db(&self) -> Option<f64> {
        let rms_db = mean_power_db(self.mid_energy, self.frames)?;
        (self.peak > 0.0).then(|| 20.0 * f64::from(self.peak).log10() - rms_db)
    }
}

/// Mean power in dB of an energy sum over `frames`, `None` when silent.
#[must_use]
pub fn mean_power_db(energy: f64, frames: u32) -> Option<f64> {
    if frames == 0 {
        return None;
    }
    let power = energy / f64::from(frames);
    (power > SILENT_POWER).then(|| 10.0 * power.log10())
}

/// Per-bar energies of one render, indexed by absolute song bar.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct BarEnergyTrack {
    /// Song bar of `bars[0]`.
    pub first_bar: usize,
    pub bars: Vec<BarEnergy>,
}

impl BarEnergyTrack {
    /// Energy of song bar `bar`, `None` outside the rendered span.
    #[must_use]
    pub fn bar(&self, bar: usize) -> Option<&BarEnergy> {
        bar.checked_sub(self.first_bar)
            .and_then(|index| self.bars.get(index))
    }

    /// Song bar after the last rendered bar.
    #[must_use]
    pub const fn end_bar(&self) -> usize {
        self.first_bar + self.bars.len()
    }

    /// Sum of the bars in `[start_bar, end_bar)` that were rendered.
    #[must_use]
    pub fn span(&self, start_bar: usize, end_bar: usize) -> BarEnergy {
        let mut total = BarEnergy::default();
        for bar in start_bar..end_bar {
            if let Some(energy) = self.bar(bar) {
                total.accumulate(energy);
            }
        }
        total
    }
}

/// One octave band: Butterworth high-pass at the lower edge, low-pass at the upper edge.
#[derive(Debug, Clone, Copy)]
struct OctaveBand {
    highpass: BiquadCoeffs,
    lowpass: BiquadCoeffs,
    highpass_state: Df2tBiquadState,
    lowpass_state: Df2tBiquadState,
}

impl OctaveBand {
    fn new(sample_rate: f32, center_hz: f32) -> Self {
        let max_edge = sample_rate * MAX_EDGE_FRACTION_OF_RATE;
        let low_edge = (center_hz / OCTAVE_EDGE_RATIO).min(max_edge);
        let high_edge = (center_hz * OCTAVE_EDGE_RATIO).min(max_edge);
        Self {
            highpass: BiquadCoeffs::highpass(sample_rate, low_edge, BUTTERWORTH_Q),
            lowpass: BiquadCoeffs::lowpass(sample_rate, high_edge, BUTTERWORTH_Q),
            highpass_state: Df2tBiquadState::new(),
            lowpass_state: Df2tBiquadState::new(),
        }
    }

    #[inline]
    fn process(&mut self, sample: f32) -> f32 {
        let high_passed = self.highpass_state.process(sample, &self.highpass);
        self.lowpass_state.process(high_passed, &self.lowpass)
    }
}

/// Streaming meter: feed stereo chunks with [`Self::push`], collect with [`Self::finish`].
#[derive(Debug, Clone)]
pub struct BarMeter {
    start_beat: f64,
    start_secs: f64,
    inv_sample_rate: f64,
    beats_per_frame: f64,
    tempo_map: Option<MasterTempoMap>,
    frames_seen: u64,
    first_bar: usize,
    grid: SongMeterGrid,
    k_weighting: [KWeightingFilter; STEREO_CHANNELS],
    bands: [OctaveBand; BAND_COUNT],
    bars: Vec<BarEnergy>,
}

impl BarMeter {
    /// Meter for a 4/4 render that starts at song beat `start_beat` and runs at `bpm`.
    #[must_use]
    pub fn new(sample_rate: f32, bpm: f64, start_beat: f64) -> Self {
        Self::from_grid(sample_rate, bpm, start_beat, SongMeterGrid::four_four())
    }

    /// Meter for a render that maps beats onto `grid` (supporting non-4/4 and mixed meters).
    #[must_use]
    pub fn from_grid(sample_rate: f32, bpm: f64, start_beat: f64, grid: SongMeterGrid) -> Self {
        let start_beat = start_beat.max(0.0);
        let safe_sr = f64::from(sample_rate).max(1.0);
        let first_bar = grid.beat_to_bar_floor(start_beat);
        Self {
            start_beat,
            start_secs: 0.0,
            inv_sample_rate: 1.0 / safe_sr,
            beats_per_frame: bpm.max(1.0) / (SECONDS_PER_MINUTE * safe_sr),
            tempo_map: None,
            frames_seen: 0,
            first_bar,
            grid,
            k_weighting: [
                KWeightingFilter::new(sample_rate),
                KWeightingFilter::new(sample_rate),
            ],
            bands: BAND_CENTERS_HZ.map(|center| OctaveBand::new(sample_rate, center)),
            bars: Vec::new(),
        }
    }

    /// Meter mapping rendered frames onto `grid` through a piecewise [`MasterTempoMap`].
    #[must_use]
    pub fn from_grid_and_tempo(
        sample_rate: f32,
        bpm: f64,
        start_beat: f64,
        grid: SongMeterGrid,
        tempo_map: MasterTempoMap,
    ) -> Self {
        let mut meter = Self::from_grid(sample_rate, bpm, start_beat, grid);
        if !tempo_map.is_constant() {
            meter.start_secs = tempo_map.seconds_at_beat(meter.start_beat);
            meter.tempo_map = Some(tempo_map);
        }
        meter
    }

    /// Measures one stereo chunk (`left.len()` must equal `right.len()`).
    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        for (&l, &r) in left.iter().zip(right) {
            self.push_frame(l, r);
        }
    }

    fn push_frame(&mut self, left: f32, right: f32) {
        let beat = match self.tempo_map.as_ref() {
            Some(tm) => {
                tm.beat_at_seconds(self.start_secs + self.frames_seen as f64 * self.inv_sample_rate)
            }
            None => self.start_beat + self.frames_seen as f64 * self.beats_per_frame,
        };
        let bar_index = self
            .grid
            .beat_to_bar_floor(beat)
            .saturating_sub(self.first_bar);
        if bar_index >= self.bars.len() {
            self.bars.resize(bar_index + 1, BarEnergy::default());
        }
        let k_left = self.k_weighting[0].process(left);
        let k_right = self.k_weighting[1].process(right);
        let mid = (left + right) * MID_SIDE_SCALE;
        let side = (left - right) * MID_SIDE_SCALE;
        let bar = &mut self.bars[bar_index];
        bar.frames += 1;
        bar.k_weighted_energy += f64::from(k_left * k_left + k_right * k_right);
        bar.mid_energy += f64::from(mid * mid);
        bar.side_energy += f64::from(side * side);
        bar.left_energy += f64::from(left * left);
        bar.right_energy += f64::from(right * right);
        bar.lr_dot += f64::from(left * right);
        for (band, energy) in self.bands.iter_mut().zip(bar.band_energy.iter_mut()) {
            let filtered = band.process(mid);
            *energy += f64::from(filtered * filtered);
        }
        bar.peak = bar.peak.max(left.abs()).max(right.abs());
        self.frames_seen += 1;
    }

    /// Per-bar energies of everything pushed so far.
    #[must_use]
    pub fn finish(self) -> BarEnergyTrack {
        BarEnergyTrack {
            first_bar: self.first_bar,
            bars: self.bars,
        }
    }
}

/// Builds a silent [`BarEnergyTrack`] spanning `bars` bars from `first_bar` (test helper and
/// placeholder for parts whose mute-one render was skipped).
#[must_use]
pub fn silent_track(first_bar: usize, bars: usize) -> BarEnergyTrack {
    BarEnergyTrack {
        first_bar,
        bars: vec![BarEnergy::default(); bars],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;
    const BPM: f64 = 120.0;
    /// At 120 BPM one 4/4 bar lasts two seconds.
    const FRAMES_PER_BAR: usize = 96_000;
    const TONE_AMPLITUDE: f32 = 0.5;
    const BAND_SELECTIVITY_DB: f64 = 6.0;

    fn sine(frequency: f32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|n| TONE_AMPLITUDE * (core::f32::consts::TAU * frequency * n as f32 / RATE).sin())
            .collect()
    }

    #[test]
    fn frames_are_assigned_to_song_bars_from_the_start_beat() {
        let mut meter = BarMeter::new(RATE, BPM, 8.0);
        let tone = sine(1_000.0, FRAMES_PER_BAR * 2);
        meter.push(&tone, &tone);
        let track = meter.finish();
        assert_eq!(track.first_bar, 2, "beat 8 is the start of bar 2");
        assert_eq!(track.bars.len(), 2);
        assert!(
            track
                .bars
                .iter()
                .all(|bar| bar.frames as usize == FRAMES_PER_BAR)
        );
        assert!(track.bar(1).is_none() && track.bar(3).is_some());
    }

    #[test]
    fn a_tone_lands_in_its_own_octave_band() {
        let mut meter = BarMeter::new(RATE, BPM, 0.0);
        let tone = sine(1_000.0, FRAMES_PER_BAR);
        meter.push(&tone, &tone);
        let bar = meter.finish().bars[0];
        let target = BAND_CENTERS_HZ
            .iter()
            .position(|&c| c == 1_000.0)
            .expect("1 kHz band exists");
        let target_db = bar.band_db(target).unwrap_or(SILENCE_DB);
        for (band, _) in BAND_CENTERS_HZ.iter().enumerate() {
            if band.abs_diff(target) >= 2 {
                let other = bar.band_db(band).unwrap_or(SILENCE_DB);
                assert!(
                    target_db - other > BAND_SELECTIVITY_DB,
                    "band {band} leaks: {other:.1} dB vs {target_db:.1} dB"
                );
            }
        }
    }

    #[test]
    fn mono_signal_has_zero_width_and_sine_crest_of_3_db() {
        let mut meter = BarMeter::new(RATE, BPM, 0.0);
        let tone = sine(440.0, FRAMES_PER_BAR);
        meter.push(&tone, &tone);
        let bar = meter.finish().bars[0];
        assert!(bar.stereo_width() < 1e-6);
        let crest = bar.crest_db().unwrap_or(0.0);
        assert!((crest - 3.01).abs() < 0.1, "sine crest {crest:.2} dB");
    }

    #[test]
    fn span_sums_bars_and_loudness_tracks_level() {
        let mut meter = BarMeter::new(RATE, BPM, 0.0);
        let loud = sine(1_000.0, FRAMES_PER_BAR);
        let quiet: Vec<f32> = loud.iter().map(|s| s * 0.1).collect();
        meter.push(&loud, &loud);
        meter.push(&quiet, &quiet);
        let track = meter.finish();
        let loud_lufs = track.bars[0].loudness_lufs();
        let quiet_lufs = track.bars[1].loudness_lufs();
        assert!((loud_lufs - quiet_lufs - 20.0).abs() < 0.2);
        let both = track.span(0, 2);
        assert_eq!(both.frames as usize, 2 * FRAMES_PER_BAR);
        assert!(both.loudness_lufs() < loud_lufs && both.loudness_lufs() > quiet_lufs);
    }

    #[test]
    fn mixed_meter_grid_maps_per_section_beats_per_bar() {
        let script = "\
bpm: 120
meter: 4/4
kick = Drum(#kick)
#intro 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
#waltz 2bars, meter: 3/4 {
    kick [X _ _ _  X _ _ _  X _ _ _]
}
#outro 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
";
        let graph = crate::compile(script).graph.expect("mixed meter compiles");
        let grid = SongMeterGrid::from_graph(&graph);
        assert!((grid.bar_to_beat(0) - 0.0).abs() < 1e-6);
        assert!((grid.bar_to_beat(1) - 4.0).abs() < 1e-6);
        assert!((grid.bar_to_beat(2) - 8.0).abs() < 1e-6);
        assert!((grid.bar_to_beat(3) - 11.0).abs() < 1e-6);
        assert!((grid.bar_to_beat(4) - 14.0).abs() < 1e-6);
        assert!((grid.bar_to_beat(5) - 18.0).abs() < 1e-6);
        assert_eq!(grid.beat_to_bar_floor(10.5), 2);
        assert_eq!(grid.beat_to_bar_floor(11.5), 3);
        assert!((grid.bar_beats(2) - 3.0).abs() < 1e-6);
    }
}
