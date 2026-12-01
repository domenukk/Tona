//! Finds the `song { }` row a studio clip gesture edits, detaching the track from the section
//! layer first when its clip still comes from (or would reveal) section rows, and materializing
//! split track-row halves cleanly whenever a rest row sits after a track row (`[P0-3]`).

use alloc::{format, string::String, vec, vec::Vec};

use super::{
    LensMeterMap, audio_sample_basename,
    clip_resolution::{
        ResolvedSongClip, SongClipOrigin, SongTrackRef, resolve_song_track_clips_with_meter,
        section_layer_clips_with_meter, uncovered_section_layer_end_with_meter,
    },
    row_mutations::{from_entry, name_entry},
};
use crate::{
    ast::{
        SongClipContent, SongClipProp, SongClipPropEntry, SongDuration, SongRestRow, SongRow,
        SongSectionRow, SongTimePos, SongTrackRow,
    },
    lens::TonaDocumentLens,
    types::SourceLocation,
};

const WHOLE_BAR_EPSILON: f64 = 1e-4;
const UNIT_BAR: &str = "bar";
const UNIT_BARS: &str = "bars";
const UNIT_BEAT: &str = "beat";
const UNIT_BEATS: &str = "beats";

fn song_duration_from_beats(beats: f64, bpb: f64) -> SongDuration {
    let safe_bpb = if bpb <= 0.0 { 4.0 } else { bpb };
    let bars = beats / safe_bpb;
    let is_one = |v: f64| (v - 1.0).abs() < WHOLE_BAR_EPSILON;
    if (bars - bars.round()).abs() < WHOLE_BAR_EPSILON && bars.round() >= 1.0 {
        let rounded = bars.round();
        let unit = if is_one(rounded) { UNIT_BAR } else { UNIT_BARS };
        SongDuration::new(rounded, String::from(unit))
    } else {
        let rounded = (beats * 10_000.0).round() / 10_000.0;
        let unit = if is_one(rounded) {
            UNIT_BEAT
        } else {
            UNIT_BEATS
        };
        SongDuration::new(rounded, String::from(unit))
    }
}

fn dur_prop(beats: f64, bpb: f64) -> SongClipPropEntry {
    SongClipPropEntry {
        prop: SongClipProp::Dur(song_duration_from_beats(beats, bpb)),
        span: None,
    }
}

fn inherit_section_row_props(props: &mut Vec<SongClipPropEntry>, sec: &SongSectionRow) {
    if let Some(loop_d) = sec.loop_dur() {
        props.push(SongClipPropEntry {
            prop: SongClipProp::Loop(loop_d.clone()),
            span: None,
        });
    }
    if let Some(gain) = sec.gain_db() {
        props.push(SongClipPropEntry {
            prop: SongClipProp::GainDb(gain),
            span: None,
        });
    }
    if let Some((d, c)) = sec.fade_in() {
        props.push(SongClipPropEntry {
            prop: SongClipProp::FadeIn {
                dur: d.clone(),
                curve: c.map(String::from),
            },
            span: None,
        });
    }
    if let Some((d, c)) = sec.fade_out() {
        props.push(SongClipPropEntry {
            prop: SongClipProp::FadeOut {
                dur: d.clone(),
                curve: c.map(String::from),
            },
            span: None,
        });
    }
    if sec.is_muted() {
        props.push(SongClipPropEntry {
            prop: SongClipProp::Mute,
            span: None,
        });
    }
    if let Some(col) = sec.color() {
        props.push(SongClipPropEntry {
            prop: SongClipProp::Color(String::from(col)),
            span: None,
        });
    }
}

/// Builds a named explicit row reproducing a section clip identically (including `SongSectionRow`
/// properties `from:`, `loop:`, `gain:`, `fade_in:`, `fade_out:`, `mute`, `color:`).
fn section_clip_row(
    clip: &ResolvedSongClip,
    section: &str,
    sec_row: Option<&SongSectionRow>,
    ident: &str,
    meter_map: &LensMeterMap,
) -> SongTrackRow {
    let bpb = meter_map.bpb_at_beat(clip.start_beat).max(0.25);
    let mut props = vec![dur_prop(clip.length_beats(), bpb)];
    if clip.from_beats > WHOLE_BAR_EPSILON {
        props.push(from_entry(clip.from_beats));
    }
    if let Some(sec) = sec_row {
        inherit_section_row_props(&mut props, sec);
    }
    props.push(name_entry(clip.clip_id.clone()));
    SongTrackRow {
        track: String::from(ident),
        pos: meter_map.beats_to_song_time_pos(clip.start_beat),
        content: SongClipContent::SectionRef(format!("#{section}")),
        props,
        loc: SourceLocation::default(),
        span: None,
    }
}

fn name_unnamed_track_rows(rows: &mut [SongRow], resolved: &[ResolvedSongClip]) {
    for clip in resolved {
        if let SongClipOrigin::TrackRow { row_idx } = clip.origin
            && let Some(SongRow::Track(trk)) = rows.get_mut(row_idx)
            && trk.name().is_none()
        {
            trk.props.push(name_entry(clip.clip_id.clone()));
        }
    }
}

fn has_rest_after_track_row(rows: &[SongRow], track: SongTrackRef<'_>) -> bool {
    let mut seen_track_row = false;
    for row in rows {
        match row {
            SongRow::Track(trk) if track.matches(&trk.track) => {
                if matches!(trk.content, SongClipContent::Rest) {
                    if seen_track_row {
                        return true;
                    }
                } else {
                    seen_track_row = true;
                }
            }
            SongRow::Rest(rst) if track.matches(&rst.track) && seen_track_row => return true,
            _ => {}
        }
    }
    false
}

fn max_rest_end_on_track(
    rows: &[SongRow],
    track: SongTrackRef<'_>,
    meter_map: &LensMeterMap,
) -> f64 {
    let mut max_end = 0.0_f64;
    for row in rows {
        if let SongRow::Rest(rst) = row
            && track.matches(&rst.track)
        {
            let start = meter_map.pos_to_beats(&rst.pos);
            let bpb = meter_map.bpb_at_beat(start).max(0.25);
            let end = start
                + rst
                    .dur
                    .as_ref()
                    .map_or(4.0 * bpb, |d| meter_map.duration_at_beat(d, start));
            max_end = max_end.max(end);
        }
    }
    max_end
}

/// Materializes a track whose `SongRow::Track` rows were split or overlaid by trailing `Rest` rows
/// into clean non-overlapping `SongRow::Track` rows with at most one leading `SongRow::Rest` row.
fn materialize_resolved_track_rows(
    rows: &mut Vec<SongRow>,
    track: SongTrackRef<'_>,
    resolved: &[ResolvedSongClip],
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
) {
    let sec_clips = section_layer_clips_with_meter(rows, track, lens, meter_map);
    let sec_max_end = sec_clips
        .iter()
        .map(|c| c.end_beat)
        .fold(0.0_f64, f64::max)
        .max(max_rest_end_on_track(rows, track, meter_map));

    let mut new_track_rows: Vec<SongRow> = Vec::with_capacity(resolved.len());
    for clip in resolved {
        let bpb = meter_map.bpb_at_beat(clip.start_beat).max(0.25);
        match &clip.origin {
            SongClipOrigin::SectionRow { row_idx, section } => {
                let sec_row = match rows.get(*row_idx) {
                    Some(SongRow::Section(s)) => Some(s),
                    _ => None,
                };
                new_track_rows.push(SongRow::Track(section_clip_row(
                    clip,
                    section,
                    sec_row,
                    track.ident,
                    meter_map,
                )));
            }
            SongClipOrigin::TrackRow { row_idx } => {
                if let Some(SongRow::Track(orig_trk)) = rows.get(*row_idx) {
                    let mut trk = orig_trk.clone();
                    trk.track = String::from(track.ident);
                    trk.pos = meter_map.beats_to_song_time_pos(clip.start_beat);
                    trk.props.retain(|p| {
                        !matches!(
                            p.prop,
                            SongClipProp::Dur(_) | SongClipProp::From(_) | SongClipProp::Name(_)
                        )
                    });
                    trk.props.push(dur_prop(clip.length_beats(), bpb));
                    if clip.from_beats > WHOLE_BAR_EPSILON {
                        trk.props.push(from_entry(clip.from_beats));
                    }
                    trk.props.push(name_entry(clip.clip_id.clone()));
                    new_track_rows.push(SongRow::Track(trk));
                }
            }
            SongClipOrigin::RestRow => {}
        }
    }

    rows.retain(|r| match r {
        SongRow::Track(t) => !track.matches(&t.track),
        SongRow::Rest(rst) => !track.matches(&rst.track),
        _ => true,
    });

    if sec_max_end > WHOLE_BAR_EPSILON {
        let bpb0 = meter_map.bpb_at_beat(0.0).max(0.25);
        let rest = SongRow::Rest(SongRestRow {
            track: String::from(track.ident),
            pos: SongTimePos::bar(1),
            dur: Some(song_duration_from_beats(sec_max_end, bpb0)),
            loc: SourceLocation::default(),
            span: None,
        });
        let first_track_or_rest = rows
            .iter()
            .position(|r| matches!(r, SongRow::Track(_) | SongRow::Rest(_)))
            .unwrap_or(rows.len());
        rows.insert(first_track_or_rest, rest);
    }
    rows.extend(new_track_rows);
}

fn detach_track_from_sections(
    rows: &mut Vec<SongRow>,
    track: SongTrackRef<'_>,
    resolved: &[ResolvedSongClip],
    section_end_beat: f64,
    meter_map: &LensMeterMap,
) {
    name_unnamed_track_rows(rows, resolved);
    let section_rows: Vec<SongRow> = resolved
        .iter()
        .filter_map(|clip| match &clip.origin {
            SongClipOrigin::SectionRow { row_idx, section } => {
                let sec_row = match rows.get(*row_idx) {
                    Some(SongRow::Section(s)) => Some(s),
                    _ => None,
                };
                Some(SongRow::Track(section_clip_row(
                    clip,
                    section,
                    sec_row,
                    track.ident,
                    meter_map,
                )))
            }
            _ => None,
        })
        .collect();

    let combined_end = section_end_beat.max(max_rest_end_on_track(rows, track, meter_map));
    rows.retain(|r| !matches!(r, SongRow::Rest(rst) if track.matches(&rst.track)));

    let bpb0 = meter_map.bpb_at_beat(0.0).max(0.25);
    let rest = SongRow::Rest(SongRestRow {
        track: String::from(track.ident),
        pos: SongTimePos::bar(1),
        dur: Some(song_duration_from_beats(combined_end, bpb0)),
        loc: SourceLocation::default(),
        span: None,
    });
    let first_track_row = rows
        .iter()
        .position(|r| matches!(r, SongRow::Track(_) | SongRow::Rest(_)))
        .unwrap_or(rows.len());
    rows.insert(first_track_row, rest);
    rows.extend(section_rows);
}

/// Detaches `track` from uncovered section rows when needed (used for destination tracks on
/// cross-track `Move` and `Paste` so `dest` never overlaps its own section layer).
pub(in crate::lens::workspace) fn detach_track_if_uncovered(
    rows: &mut Vec<SongRow>,
    track: SongTrackRef<'_>,
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
) {
    let resolved = resolve_song_track_clips_with_meter(rows, track, lens, meter_map);
    if has_rest_after_track_row(rows, track) {
        materialize_resolved_track_rows(rows, track, &resolved, lens, meter_map);
        return;
    }
    if let Some(sec_end) = uncovered_section_layer_end_with_meter(rows, track, lens, meter_map) {
        detach_track_from_sections(rows, track, &resolved, sec_end, meter_map);
    }
}

/// Resolves a requested `clip_id` (supporting `<track>_loop` -> `<track>_main`, `start_beat`
/// fallback, and audio sample basename matching) against `resolved` clips.
#[must_use]
pub(super) fn match_resolved_clip_id(
    rows: &[SongRow],
    track: SongTrackRef<'_>,
    resolved: &[ResolvedSongClip],
    requested_clip_id: &str,
    fallback_start_beat: Option<f64>,
    allow_fuzzy_fallback: bool,
) -> Option<(String, bool)> {
    let trimmed = requested_clip_id.trim();
    if let Some(exact) = resolved.iter().find(|c| c.clip_id == trimmed) {
        let had_explicit_name = matches!(
            exact.origin,
            SongClipOrigin::TrackRow { row_idx }
                if matches!(rows.get(row_idx), Some(SongRow::Track(t)) if t.name().is_some())
        );
        return Some((exact.clip_id.clone(), had_explicit_name));
    }
    // `<track>_loop` synthesized before `#main` materialization maps to `<track>_main`
    if trimmed.ends_with("_loop") {
        let main_id = format!("{}_main", track.track_id);
        let ident_main = format!("{}_main", track.ident);
        if let Some(m) = resolved.iter().find(|c| {
            c.clip_id.eq_ignore_ascii_case(&main_id) || c.clip_id.eq_ignore_ascii_case(&ident_main)
        }) {
            return Some((m.clip_id.clone(), false));
        }
    }
    if !allow_fuzzy_fallback {
        return None;
    }
    if let Some(sb) = fallback_start_beat
        && let Some(by_beat) = resolved.iter().find(|c| (c.start_beat - sb).abs() < 0.1)
    {
        let had_name = matches!(
            by_beat.origin,
            SongClipOrigin::TrackRow { row_idx }
                if matches!(rows.get(row_idx), Some(SongRow::Track(t)) if t.name().is_some())
        );
        return Some((by_beat.clip_id.clone(), had_name));
    }
    let req_base = audio_sample_basename(trimmed);
    if !req_base.is_empty() {
        for c in resolved {
            if let SongClipOrigin::TrackRow { row_idx } = c.origin
                && let Some(SongRow::Track(t)) = rows.get(row_idx)
                && let SongClipContent::AudioFile(path) = &t.content
                && (path.eq_ignore_ascii_case(trimmed)
                    || audio_sample_basename(path).eq_ignore_ascii_case(req_base))
            {
                return Some((c.clip_id.clone(), t.name().is_some()));
            }
        }
    }
    if resolved.len() == 1 {
        let only = &resolved[0];
        let had_name = matches!(
            only.origin,
            SongClipOrigin::TrackRow { row_idx }
                if matches!(rows.get(row_idx), Some(SongRow::Track(t)) if t.name().is_some())
        );
        return Some((only.clip_id.clone(), had_name));
    }
    None
}

/// Returns `(target_row_idx, resolved_clip_id, preserve_unnamed_if_not_detached)`.
pub(in crate::lens::workspace) fn ensure_target_track_row_ext(
    rows: &mut Vec<SongRow>,
    track: SongTrackRef<'_>,
    clip_id: &str,
    fallback_start_beat: Option<f64>,
    allow_fuzzy_fallback: bool,
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
) -> Result<(usize, String, bool), String> {
    let resolved = resolve_song_track_clips_with_meter(rows, track, lens, meter_map);
    let Some((effective_id, had_explicit_name)) = match_resolved_clip_id(
        rows,
        track,
        &resolved,
        clip_id,
        fallback_start_beat,
        allow_fuzzy_fallback,
    ) else {
        let known: Vec<&str> = resolved.iter().map(|c| c.clip_id.as_str()).collect();
        return Err(format!(
            "Clip '{clip_id}' is not a clip of track '{}' in the song block (clips: {known:?})",
            track.track_id
        ));
    };

    let split_by_rest = has_rest_after_track_row(rows, track)
        || resolved
            .iter()
            .filter(|c| matches!(c.origin, SongClipOrigin::TrackRow { .. }))
            .any(|c| {
                resolved
                    .iter()
                    .any(|other| other.clip_id != c.clip_id && other.origin == c.origin)
            });

    let mut detached_from_sections = false;
    if split_by_rest {
        materialize_resolved_track_rows(rows, track, &resolved, lens, meter_map);
        detached_from_sections = true;
    } else if let Some(section_end_beat) =
        uncovered_section_layer_end_with_meter(rows, track, lens, meter_map)
    {
        detach_track_from_sections(rows, track, &resolved, section_end_beat, meter_map);
        detached_from_sections = true;
    } else {
        name_unnamed_track_rows(rows, &resolved);
    }

    let idx = rows
        .iter()
        .position(|r| {
            matches!(
                r,
                SongRow::Track(t) if track.matches(&t.track) && t.name() == Some(effective_id.as_str())
            )
        })
        .ok_or_else(|| {
            format!(
                "Clip '{effective_id}' on track '{}' could not be resolved to an explicit track row",
                track.track_id
            )
        })?;
    let keep_auto_name = detached_from_sections || had_explicit_name;
    Ok((idx, effective_id, keep_auto_name))
}
