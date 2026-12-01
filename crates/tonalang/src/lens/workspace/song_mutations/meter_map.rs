//! Piecewise `meter` lane time-signature schedule for `TonaWorkspaceLens` and `song { }` mutations.

use alloc::{string::String, vec, vec::Vec};

use super::extract_source_beats_per_bar;
use crate::ast::{
    SongAutomationValue, SongBlock, SongDuration, SongRow, SongTimeOffset, SongTimePos,
};

const QUARTERS_PER_WHOLE: f64 = 4.0;
const MIN_METER_BPB: f64 = 0.25;
const BEAT_TOL: f64 = 1.0e-4;
const PARAM_METER: &str = "meter";

/// A single time-signature segment on the `song { }` timeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LensMeterSegment {
    pub start_bar: u32,
    pub start_beat: f64,
    pub numerator: u32,
    pub denominator: u32,
    pub beats_per_bar: f64,
}

/// Piecewise-constant time-signature map built from top-level `meter:` and `song { meter ... }`.
#[derive(Debug, Clone)]
pub struct LensMeterMap {
    segments: Vec<LensMeterSegment>,
    has_meter_lane: bool,
}

impl LensMeterMap {
    /// Builds a `LensMeterMap` from `source` and an optional parsed `SongBlock`.
    #[must_use]
    pub fn from_source_and_song(source: &str, song: Option<&SongBlock>) -> Self {
        let default_bpb = extract_source_beats_per_bar(source);
        if let Some(sb) = song {
            return Self::from_rows(&sb.rows, default_bpb);
        }
        if let Some(cached) = crate::lens::peek_cached_compile(source)
            && let Some(ref ast) = cached.ast
        {
            let maybe_sb = ast.body.iter().find_map(|s| match s {
                crate::types::Statement::Song(b) => Some(b),
                _ => None,
            });
            return maybe_sb.map_or_else(
                || Self::constant(default_bpb),
                |sb| Self::from_rows(&sb.rows, default_bpb),
            );
        }
        let parse_slice = crate::lens::incremental::find_clean_tail_block_byte_start(source)
            .filter(|&idx| idx < source.len())
            .map_or(source, |idx| &source[idx..]);
        let prog = crate::parser::parse_script_lenient(parse_slice);
        let maybe_sb = prog.body.iter().find_map(|s| match s {
            crate::types::Statement::Song(b) => Some(b),
            _ => None,
        });
        maybe_sb.map_or_else(
            || Self::constant(default_bpb),
            |sb| Self::from_rows(&sb.rows, default_bpb),
        )
    }

    /// Builds a constant-meter map with `default_bpb` quarter-note beats per bar.
    #[must_use]
    pub fn constant(default_bpb: f64) -> Self {
        let base_bpb = if default_bpb > 0.0 {
            default_bpb
        } else {
            QUARTERS_PER_WHOLE
        };
        Self {
            segments: vec![LensMeterSegment {
                start_bar: 1,
                start_beat: 0.0,
                numerator: base_bpb.round().max(1.0) as u32,
                denominator: 4,
                beats_per_bar: base_bpb,
            }],
            has_meter_lane: false,
        }
    }

    /// Builds a piecewise `LensMeterMap` from `song.rows` and `default_bpb`.
    #[must_use]
    pub fn from_rows(rows: &[SongRow], default_bpb: f64) -> Self {
        let base_bpb = if default_bpb > 0.0 {
            default_bpb
        } else {
            QUARTERS_PER_WHOLE
        };
        let mut raw_changes: Vec<(u32, u32, u32, f64)> = Vec::new();
        for row in rows {
            if let SongRow::Automation(lane) = row
                && lane.target.trim().eq_ignore_ascii_case(PARAM_METER)
            {
                for pt in &lane.points {
                    if let Some((num, den, bpb)) = parse_meter_value(&pt.value) {
                        let bar = pt.pos.bar.max(1);
                        if let Some(existing) = raw_changes.iter_mut().find(|c| c.0 == bar) {
                            *existing = (bar, num, den, bpb);
                        } else {
                            raw_changes.push((bar, num, den, bpb));
                        }
                    }
                }
            }
        }
        if raw_changes.is_empty() {
            return Self::constant(base_bpb);
        }
        raw_changes.sort_by_key(|c| c.0);
        let mut segments: Vec<LensMeterSegment> = Vec::with_capacity(raw_changes.len() + 1);
        if raw_changes[0].0 > 1 {
            segments.push(LensMeterSegment {
                start_bar: 1,
                start_beat: 0.0,
                numerator: base_bpb.round().max(1.0) as u32,
                denominator: 4,
                beats_per_bar: base_bpb,
            });
        }
        for (bar, num, den, bpb) in raw_changes {
            let start_beat = match segments.last() {
                None => 0.0,
                Some(prev) => {
                    prev.start_beat
                        + f64::from(bar.saturating_sub(prev.start_bar)) * prev.beats_per_bar
                }
            };
            segments.push(LensMeterSegment {
                start_bar: bar,
                start_beat,
                numerator: num,
                denominator: den,
                beats_per_bar: bpb,
            });
        }
        Self {
            segments,
            has_meter_lane: true,
        }
    }

    #[must_use]
    pub fn default_bpb(&self) -> f64 {
        self.segments[0].beats_per_bar
    }

    #[must_use]
    pub fn bpb_at_beat(&self, beat: f64) -> f64 {
        let mut active = &self.segments[0];
        for seg in &self.segments[1..] {
            if beat >= seg.start_beat - BEAT_TOL {
                active = seg;
            } else {
                break;
            }
        }
        active.beats_per_bar
    }

    /// Converts a 1-based `SongTimePos` into cumulative quarter-note beats.
    #[must_use]
    pub fn pos_to_beats(&self, pos: &SongTimePos) -> f64 {
        if !self.has_meter_lane {
            return pos.to_beats(self.segments[0].beats_per_bar);
        }
        let bar = pos.bar.max(1);
        let seg = self.segment_at_bar(bar);
        let bar_beats =
            seg.start_beat + f64::from(bar.saturating_sub(seg.start_bar)) * seg.beats_per_bar;
        let beat_off = f64::from(pos.beat.unwrap_or(1).saturating_sub(1));
        let rel_off = pos
            .offset
            .as_ref()
            .map_or(0.0, |off| off.to_beats(seg.beats_per_bar));
        (bar_beats + beat_off + rel_off).max(0.0)
    }

    /// Converts a 1-based `SongTimePos` into 1-based floating-point bar position.
    #[must_use]
    pub fn pos_to_bar_f64(&self, pos: &SongTimePos) -> f64 {
        if !self.has_meter_lane {
            return pos.to_bar_f64(self.segments[0].beats_per_bar);
        }
        let bar = pos.bar.max(1);
        let seg = self.segment_at_bar(bar);
        let beat_off = f64::from(pos.beat.unwrap_or(1).saturating_sub(1));
        let rel_off = pos
            .offset
            .as_ref()
            .map_or(0.0, |off| off.to_beats(seg.beats_per_bar));
        f64::from(bar) + (beat_off + rel_off) / seg.beats_per_bar.max(MIN_METER_BPB)
    }

    /// Converts cumulative quarter-note beats to a canonical `SongTimePos` across meter changes.
    #[must_use]
    pub fn beats_to_song_time_pos(&self, beat: f64) -> SongTimePos {
        let safe_beat = beat.max(0.0);
        let seg_idx = self.segment_index_at_beat(safe_beat);
        let seg = &self.segments[seg_idx];
        let bpb = seg.beats_per_bar.max(MIN_METER_BPB);
        let rel_beats = (safe_beat - seg.start_beat).max(0.0);
        let whole_bars = ((rel_beats + BEAT_TOL) / bpb).floor().max(0.0) as u32;
        let bar_idx = seg.start_bar.saturating_add(whole_bars);
        let rem_beats = ((rel_beats - f64::from(whole_bars) * bpb) * 10_000.0).round() / 10_000.0;
        if rem_beats.abs() < BEAT_TOL {
            SongTimePos::bar(bar_idx)
        } else if (rem_beats - rem_beats.round()).abs() < BEAT_TOL {
            let beat_idx = (rem_beats.round() as u32) + 1;
            if beat_idx <= 1 {
                SongTimePos::bar(bar_idx)
            } else if f64::from(beat_idx) <= bpb + BEAT_TOL {
                SongTimePos::bar_beat(bar_idx, beat_idx)
            } else {
                SongTimePos::bar(bar_idx.saturating_add(1))
            }
        } else {
            let unit = if (rem_beats - 1.0).abs() < BEAT_TOL {
                "beat"
            } else {
                "beats"
            };
            SongTimePos::bar(bar_idx)
                .with_offset(SongTimeOffset::new(rem_beats, String::from(unit)))
        }
    }

    /// Converts a `SongDuration` starting at `start_beat` into beats across any meter changes.
    #[must_use]
    pub fn duration_at_beat(&self, dur: &SongDuration, start_beat: f64) -> f64 {
        let local_bpb = self.bpb_at_beat(start_beat);
        if !self.has_meter_lane {
            return dur.to_beats(local_bpb);
        }
        let unit_clean = dur.unit.trim_start_matches('.').to_ascii_lowercase();
        if !matches!(unit_clean.as_str(), "bar" | "bars" | "") || dur.value <= 0.0 {
            return dur.to_beats(local_bpb);
        }
        let mut remaining_bars = dur.value;
        let mut cur_beat = start_beat.max(0.0);
        let mut total_beats = 0.0_f64;
        for _ in 0..self.segments.len() {
            if remaining_bars <= BEAT_TOL {
                break;
            }
            let idx = self.segment_index_at_beat(cur_beat);
            let seg = &self.segments[idx];
            if let Some(next_seg) = self.segments.get(idx + 1) {
                let avail_beats = (next_seg.start_beat - cur_beat).max(0.0);
                let avail_bars = avail_beats / seg.beats_per_bar.max(MIN_METER_BPB);
                if avail_bars > BEAT_TOL && remaining_bars > avail_bars {
                    total_beats += avail_beats;
                    cur_beat = next_seg.start_beat;
                    remaining_bars -= avail_bars;
                    continue;
                }
            }
            total_beats += remaining_bars * seg.beats_per_bar;
            break;
        }
        total_beats
    }

    fn segment_at_bar(&self, bar: u32) -> &LensMeterSegment {
        let mut active = &self.segments[0];
        for seg in &self.segments[1..] {
            if seg.start_bar <= bar {
                active = seg;
            } else {
                break;
            }
        }
        active
    }

    fn segment_index_at_beat(&self, beat: f64) -> usize {
        let mut idx = 0usize;
        for (i, seg) in self.segments.iter().enumerate().skip(1) {
            if beat >= seg.start_beat - BEAT_TOL {
                idx = i;
            } else {
                break;
            }
        }
        idx
    }
}

fn parse_meter_value(val: &SongAutomationValue) -> Option<(u32, u32, f64)> {
    if let Some((num, den)) = val.fraction
        && num >= 1
        && den >= 1
    {
        let bpb = (QUARTERS_PER_WHOLE * f64::from(num) / f64::from(den)).max(MIN_METER_BPB);
        return Some((num, den, bpb));
    }
    if let Some((n_str, d_str)) = val.raw.trim().split_once('/')
        && let (Ok(num), Ok(den)) = (n_str.trim().parse::<u32>(), d_str.trim().parse::<u32>())
        && num >= 1
        && den >= 1
    {
        let bpb = (QUARTERS_PER_WHOLE * f64::from(num) / f64::from(den)).max(MIN_METER_BPB);
        return Some((num, den, bpb));
    }
    None
}
