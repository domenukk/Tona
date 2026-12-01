//! One resolution of a track's `song { }` clips, shared by the derived studio timeline and the
//! clip mutations so what the timeline shows is exactly what the song plays.
//!
//! Section rows give one clip per repeat; track and rest rows then overlay them in row order
//! with the compiler's precedence (`apply_clip_overlay`, SPEC §13.2).

use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    super::song_track_overlap::{UNSIZED_ROW_BARS, row_span_beats_with_meter_and_audio},
    LensMeterMap,
};
use crate::{
    ast::{SongClipContent, SongRestRow, SongRow, SongSectionRow, SongTrackRow},
    evaluator::expressions::song_overlap::{OverlayClip, apply_clip_overlay},
    lens::TonaDocumentLens,
};

/// Clip-id slug used when a track row's content has no identifier characters.
const FALLBACK_CONTENT_SLUG: &str = "clip";
/// First suffix appended (`_2`) when two clips of a track would share an id.
const FIRST_DUPLICATE_SUFFIX: u32 = 2;

/// The track whose clips are resolved: rows may name it by studio track id or script ident.
#[derive(Debug, Clone, Copy)]
pub struct SongTrackRef<'a> {
    /// Studio track id (prefix of derived clip ids).
    pub track_id: &'a str,
    /// Script identifier the `song { }` rows use for the track.
    pub ident: &'a str,
}

impl SongTrackRef<'_> {
    #[must_use]
    pub const fn matches(&self, row_track: &str) -> bool {
        row_track.eq_ignore_ascii_case(self.track_id) || row_track.eq_ignore_ascii_case(self.ident)
    }
}

/// Where a resolved clip comes from in the `song { }` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SongClipOrigin {
    /// One repeat of the section row at `row_idx` (`#intro x2` yields two clips).
    SectionRow { row_idx: usize, section: String },
    /// The explicit track row at `row_idx`.
    TrackRow { row_idx: usize },
    /// A rest row; only an overlay input, never part of a resolved result.
    RestRow,
}

/// A clip of one track exactly as the compiled song plays it.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSongClip {
    pub clip_id: String,
    pub default_derived_id: String,
    pub origin: SongClipOrigin,
    pub start_beat: f64,
    pub end_beat: f64,
    /// Content offset (`from:`) in beats at `start_beat`.
    pub from_beats: f64,
    has_row_name: bool,
}

impl ResolvedSongClip {
    #[must_use]
    pub fn length_beats(&self) -> f64 {
        self.end_beat - self.start_beat
    }
}

impl OverlayClip for ResolvedSongClip {
    fn start_beat(&self) -> f64 {
        self.start_beat
    }

    fn end_beat(&self) -> f64 {
        self.end_beat
    }

    fn content_offset(&self) -> f64 {
        self.from_beats
    }

    fn is_named(&self) -> bool {
        self.has_row_name
    }

    fn is_rest(&self) -> bool {
        self.origin == SongClipOrigin::RestRow
    }

    fn set_end_beat(&mut self, end_beat: f64) {
        self.end_beat = end_beat;
    }

    fn trim_front_to(&mut self, start_beat: f64) {
        self.from_beats += start_beat - self.start_beat;
        self.start_beat = start_beat;
    }
}

pub(crate) fn section_slug(name: &str) -> String {
    name.trim_start_matches(['#', ':']).to_ascii_lowercase()
}

pub(crate) fn content_slug(content: &SongClipContent) -> String {
    if let SongClipContent::SectionRef(name) = content {
        return section_slug(name);
    }
    let slug: String = content
        .display_str()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if slug.is_empty() {
        String::from(FALLBACK_CONTENT_SLUG)
    } else {
        slug
    }
}

pub(crate) fn section_occurrence_id(track_id: &str, slug: &str, occurrence: u32) -> String {
    if occurrence == 0 {
        format!("{track_id}_{slug}")
    } else {
        format!("{track_id}_{slug}_{occurrence}")
    }
}

#[must_use]
pub fn is_track_active_in_section(
    lens: &TonaDocumentLens,
    slug: &str,
    track: SongTrackRef<'_>,
) -> bool {
    let is_bus_node = lens.instruments.iter().any(|inst| {
        track.matches(&inst.instrument_id) && crate::lens::is_bus_module_type(&inst.module_type)
    });
    if is_bus_node {
        return false;
    }
    let is_global_sec = |sec_name: &str| {
        let trimmed = sec_name.trim_start_matches('#').trim();
        trimmed.is_empty() || trimmed.eq_ignore_ascii_case("global")
    };
    let has_global_bed = || {
        lens.melodic_sequences
            .iter()
            .any(|m| track.matches(&m.instrument_id) && is_global_sec(&m.section_name))
            || lens
                .drum_patterns
                .iter()
                .any(|d| track.matches(&d.instrument_id) && is_global_sec(&d.section_name))
    };
    lens.sections
        .iter()
        .find(|s| s.name.trim_start_matches('#').eq_ignore_ascii_case(slug))
        .is_none_or(|s| {
            s.active_instruments.iter().any(|i| track.matches(i))
                || (s.active_instruments.is_empty() && has_global_bed())
        })
}

fn section_length_beats(
    sec: &SongSectionRow,
    slug: &str,
    lens: &TonaDocumentLens,
    start_beat: f64,
    meter_map: &LensMeterMap,
) -> f64 {
    let bpb = meter_map.bpb_at_beat(start_beat).max(0.25);
    sec.dur.as_ref().map_or_else(
        || {
            lens.sections
                .iter()
                .find(|s| s.name.trim_start_matches('#').eq_ignore_ascii_case(slug))
                .map_or(UNSIZED_ROW_BARS * bpb, |s| s.duration_beats)
        },
        |d| meter_map.duration_at_beat(d, start_beat),
    )
}

/// The clips section rows give `track`, before any track or rest row overlays them.
pub(crate) fn section_layer_clips_with_meter(
    rows: &[SongRow],
    track: SongTrackRef<'_>,
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
) -> Vec<ResolvedSongClip> {
    let mut clips = Vec::new();
    let mut occurrences: BTreeMap<String, u32> = BTreeMap::new();
    let mut cursor_beat = 0.0_f64;
    for (row_idx, row) in rows.iter().enumerate() {
        let SongRow::Section(sec) = row else {
            continue;
        };
        let slug = section_slug(&sec.section_name);
        let start = sec
            .pos
            .as_ref()
            .map_or(cursor_beat, |p| meter_map.pos_to_beats(p));
        let len = section_length_beats(sec, &slug, lens, start, meter_map);
        let active = is_track_active_in_section(lens, &slug, track);
        let sec_from = sec
            .from_offset()
            .map_or(0.0, |d| meter_map.duration_at_beat(d, start));
        let mut rep_start = start;
        for _ in 0..sec.repeats.max(1) {
            let occurrence = occurrences.entry(slug.clone()).or_default();
            if active {
                let derived_id = section_occurrence_id(track.track_id, &slug, *occurrence);
                clips.push(ResolvedSongClip {
                    clip_id: derived_id.clone(),
                    default_derived_id: derived_id,
                    origin: SongClipOrigin::SectionRow {
                        row_idx,
                        section: slug.clone(),
                    },
                    start_beat: rep_start,
                    end_beat: rep_start + len,
                    from_beats: sec_from,
                    has_row_name: false,
                });
            }
            *occurrence += 1;
            rep_start += len;
        }
        cursor_beat = rep_start;
    }
    clips
}

fn track_row_clip_with_meter<F>(
    row_idx: usize,
    trk: &SongTrackRow,
    track: SongTrackRef<'_>,
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
    audio_beats_fn: F,
) -> ResolvedSongClip
where
    F: FnMut(&str, f64, f64) -> Option<f64>,
{
    let (start_beat, end_beat) =
        row_span_beats_with_meter_and_audio(trk, lens, meter_map, audio_beats_fn);
    let default_derived_id = format!("{}_{}", track.track_id, content_slug(&trk.content));
    ResolvedSongClip {
        clip_id: trk
            .name()
            .map_or_else(|| default_derived_id.clone(), ToString::to_string),
        default_derived_id,
        origin: SongClipOrigin::TrackRow { row_idx },
        start_beat,
        end_beat,
        from_beats: trk
            .from_offset()
            .map_or(0.0, |d| meter_map.duration_at_beat(d, start_beat)),
        has_row_name: trk.name().is_some(),
    }
}

fn rest_row_clip_with_meter(
    rst: &SongRestRow,
    clips: &[ResolvedSongClip],
    meter_map: &LensMeterMap,
) -> ResolvedSongClip {
    let start_beat = meter_map.pos_to_beats(&rst.pos);
    let bpb = meter_map.bpb_at_beat(start_beat).max(0.25);
    let dur = rst.dur.as_ref().map_or_else(
        || {
            clips
                .iter()
                .find(|c| start_beat >= c.start_beat && start_beat < c.end_beat)
                .map_or(UNSIZED_ROW_BARS * bpb, |c| c.end_beat - start_beat)
        },
        |d| meter_map.duration_at_beat(d, start_beat),
    );
    ResolvedSongClip {
        clip_id: String::new(),
        default_derived_id: String::new(),
        origin: SongClipOrigin::RestRow,
        start_beat,
        end_beat: start_beat + dur,
        from_beats: 0.0,
        has_row_name: false,
    }
}

fn assign_unique_ids(clips: &mut [ResolvedSongClip]) {
    let mut order: Vec<usize> = (0..clips.len()).collect();
    order.sort_by_key(|&i| match clips[i].origin {
        SongClipOrigin::TrackRow { row_idx } => (0, row_idx),
        _ => (1, i),
    });
    let mut taken: Vec<String> = Vec::with_capacity(clips.len());
    for idx in order {
        let base = clips[idx].clip_id.clone();
        let def_base = clips[idx].default_derived_id.clone();
        let mut candidate = base.clone();
        let mut def_candidate = def_base.clone();
        let mut suffix = FIRST_DUPLICATE_SUFFIX;
        while taken.contains(&candidate) {
            candidate = format!("{base}_{suffix}");
            if base == def_base {
                def_candidate.clone_from(&candidate);
            }
            suffix += 1;
        }
        taken.push(candidate.clone());
        clips[idx].clip_id = candidate;
        clips[idx].default_derived_id = def_candidate;
    }
}

/// Resolves the clips `track` plays using `meter_map` and optional audio buffer duration lookup.
#[must_use]
pub fn resolve_song_track_clips_with_meter_and_audio<F>(
    rows: &[SongRow],
    track: SongTrackRef<'_>,
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
    mut audio_beats_fn: F,
) -> Vec<ResolvedSongClip>
where
    F: FnMut(&str, f64, f64) -> Option<f64>,
{
    let mut clips = section_layer_clips_with_meter(rows, track, lens, meter_map);
    for (row_idx, row) in rows.iter().enumerate() {
        match row {
            SongRow::Track(trk) if track.matches(&trk.track) => {
                if matches!(trk.content, SongClipContent::Rest) {
                    let rst = SongRestRow {
                        track: trk.track.clone(),
                        pos: trk.pos.clone(),
                        dur: trk.dur().cloned(),
                        loc: trk.loc.clone(),
                        span: trk.span,
                    };
                    let rest = rest_row_clip_with_meter(&rst, &clips, meter_map);
                    apply_clip_overlay(&mut clips, rest);
                } else {
                    let clip = track_row_clip_with_meter(
                        row_idx,
                        trk,
                        track,
                        lens,
                        meter_map,
                        &mut audio_beats_fn,
                    );
                    apply_clip_overlay(&mut clips, clip);
                }
            }
            SongRow::Rest(rst) if track.matches(&rst.track) => {
                let rest = rest_row_clip_with_meter(rst, &clips, meter_map);
                apply_clip_overlay(&mut clips, rest);
            }
            _ => {}
        }
    }
    assign_unique_ids(&mut clips);
    clips
}

/// Resolves the clips `track` plays using `meter_map`.
#[must_use]
pub fn resolve_song_track_clips_with_meter(
    rows: &[SongRow],
    track: SongTrackRef<'_>,
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
) -> Vec<ResolvedSongClip> {
    resolve_song_track_clips_with_meter_and_audio(rows, track, lens, meter_map, |_, _, _| None)
}

/// Resolves the clips `track` plays, in time order, with stable unique ids.
#[must_use]
pub fn resolve_song_track_clips(
    rows: &[SongRow],
    track: SongTrackRef<'_>,
    lens: &TonaDocumentLens,
    bpb: f64,
) -> Vec<ResolvedSongClip> {
    let meter_map = LensMeterMap::from_rows(rows, bpb);
    resolve_song_track_clips_with_meter(rows, track, lens, &meter_map)
}

/// End beat of the section content still reaching `track` once its rest rows are applied.
#[must_use]
pub fn uncovered_section_layer_end_with_meter(
    rows: &[SongRow],
    track: SongTrackRef<'_>,
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
) -> Option<f64> {
    let mut clips = section_layer_clips_with_meter(rows, track, lens, meter_map);
    for row in rows {
        if let SongRow::Rest(rst) = row
            && track.matches(&rst.track)
        {
            let rest = rest_row_clip_with_meter(rst, &clips, meter_map);
            apply_clip_overlay(&mut clips, rest);
        }
    }
    clips.iter().map(|c| c.end_beat).reduce(f64::max)
}

/// End beat of the section content still reaching `track` once its rest rows are applied.
#[must_use]
pub fn uncovered_section_layer_end(
    rows: &[SongRow],
    track: SongTrackRef<'_>,
    lens: &TonaDocumentLens,
    bpb: f64,
) -> Option<f64> {
    let meter_map = LensMeterMap::from_rows(rows, bpb);
    uncovered_section_layer_end_with_meter(rows, track, lens, &meter_map)
}
