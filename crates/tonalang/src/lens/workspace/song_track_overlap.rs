//! SPEC §13.2 "the clip you placed last wins" overlap resolution for studio-written track rows.
//!
//! Track rows on the same track never overlap: when the studio drops a clip (a recorded take, a
//! bounce, a pasted clip) onto a track, every existing row it covers is shortened, split or
//! removed so the new clip plays alone in its time range. Hand-written overlaps stay a compile
//! error (`song_evaluation.rs`).

use alloc::{string::String, vec::Vec};

use super::song_mutations::{
    LensMeterMap, SongClipMutation, extract_source_beats_per_bar, format_song_block_content,
    parse_and_locate_song_block,
};
use crate::{
    ast::{
        SongClipContent, SongClipProp, SongClipPropEntry, SongDuration, SongRestRow, SongRow,
        SongTimePos, SongTrackRow,
    },
    lens::TonaDocumentLens,
};

/// Length in bars of a track row whose content has no intrinsic length and no `dur:` — mirrors
/// the compiler's track-row span (`song_evaluation.rs`, "Overlay track rows").
pub(crate) const UNSIZED_ROW_BARS: f64 = 4.0;
/// Decimal precision (1 / scale) used when writing `from:` / `dur:` beat values.
const BEAT_ROUNDING_SCALE: f64 = 10_000.0;
/// Beat tolerance matching [`BEAT_ROUNDING_SCALE`] (`1 / 10_000`) below which two row boundaries
/// round to the same beat value (`0beats`).
const BEAT_EPSILON: f64 = 1.0 / BEAT_ROUNDING_SCALE;
/// Default 16th-note drum cell step duration in quarter-note beats.
const DRUM_STEP_BEATS: f64 = 0.25;

fn round_beats(beats: f64) -> f64 {
    (beats * BEAT_ROUNDING_SCALE).round() / BEAT_ROUNDING_SCALE
}

fn beats_entry(beats: f64, make: fn(SongDuration) -> SongClipProp) -> SongClipPropEntry {
    let rounded = round_beats(beats);
    let unit = if (rounded - 1.0).abs() < BEAT_EPSILON {
        "beat"
    } else {
        "beats"
    };
    SongClipPropEntry {
        prop: make(SongDuration::new(rounded, String::from(unit))),
        span: None,
    }
}

/// Resolves natural pattern length in beats for `PatternOrFn(pat_name)` from `lens` when available,
/// matching `song_evaluation.rs` (`d.max(row_bpb)`).
#[must_use]
pub(crate) fn resolve_pattern_natural_beats(
    pat_name: &str,
    lens: &TonaDocumentLens,
    row_bpb: f64,
) -> Option<f64> {
    if let Some(mel) = lens
        .melodic_sequences
        .iter()
        .find(|m| m.instrument_id.eq_ignore_ascii_case(pat_name))
        && !mel.steps.is_empty()
    {
        let step_dur = if mel.step_duration_beats > 0.0 {
            mel.step_duration_beats
        } else {
            DRUM_STEP_BEATS
        };
        let beats: f64 = mel
            .steps
            .iter()
            .map(|s| f64::from(s.duration_steps).max(1.0) * step_dur)
            .sum();
        if beats > 0.0 {
            return Some(beats.max(row_bpb));
        }
    }
    if let Some(drm) = lens
        .drum_patterns
        .iter()
        .find(|d| d.instrument_id.eq_ignore_ascii_case(pat_name))
        && !drm.cells.is_empty()
    {
        let beats = (drm.cells.len() as f64) * DRUM_STEP_BEATS;
        if beats > 0.0 {
            return Some(beats.max(row_bpb));
        }
    }
    None
}

/// Song-time span `[start, end)` in beats that `row` occupies using `meter_map` and optional
/// audio natural beat resolver `audio_beats_fn(file_path, from_beats, row_bpb)`.
#[must_use]
pub(crate) fn row_span_beats_with_meter_and_audio<F>(
    row: &SongTrackRow,
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
    mut audio_beats_fn: F,
) -> (f64, f64)
where
    F: FnMut(&str, f64, f64) -> Option<f64>,
{
    let start = meter_map.pos_to_beats(&row.pos);
    let row_bpb = meter_map.bpb_at_beat(start).max(0.25);
    let dur = row.dur().map_or_else(
        || match &row.content {
            SongClipContent::SectionRef(name) => {
                let wanted = name.trim_start_matches(['#', ':']);
                lens.sections
                    .iter()
                    .find(|s| s.name.trim_start_matches('#').eq_ignore_ascii_case(wanted))
                    .map_or(UNSIZED_ROW_BARS * row_bpb, |s| s.duration_beats)
            }
            SongClipContent::PatternOrFn(pat_name) => {
                resolve_pattern_natural_beats(pat_name, lens, row_bpb)
                    .unwrap_or(UNSIZED_ROW_BARS * row_bpb)
            }
            SongClipContent::AudioFile(path) => {
                let from_beats = row
                    .from_offset()
                    .map_or(0.0, |f| meter_map.duration_at_beat(f, start));
                audio_beats_fn(path, from_beats, row_bpb).unwrap_or(UNSIZED_ROW_BARS * row_bpb)
            }
            _ => UNSIZED_ROW_BARS * row_bpb,
        },
        |d| meter_map.duration_at_beat(d, start),
    );
    (start, start + dur)
}

/// Song-time span `[start, end)` in beats using `meter_map`.
#[must_use]
pub(crate) fn row_span_beats_with_meter(
    row: &SongTrackRow,
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
) -> (f64, f64) {
    row_span_beats_with_meter_and_audio(row, lens, meter_map, |_, _, _| None)
}

/// Song-time span `[start, end)` in beats that `row` occupies with constant `bpb`.
#[must_use]
pub(crate) fn row_span_beats(row: &SongTrackRow, lens: &TonaDocumentLens, bpb: f64) -> (f64, f64) {
    let safe_bpb = if bpb <= 0.0 { 4.0 } else { bpb };
    let meter_map = LensMeterMap::constant(safe_bpb);
    row_span_beats_with_meter(row, lens, &meter_map)
}

/// Effective duration in bars of `row` using the compiler's section/pattern/default span rules.
#[must_use]
pub(crate) fn row_dur_bars(row: &SongTrackRow, lens: &TonaDocumentLens, bpb: f64) -> f64 {
    let safe_bpb = if bpb <= 0.0 { 4.0 } else { bpb };
    let (start, end) = row_span_beats(row, lens, safe_bpb);
    ((end - start) / safe_bpb).max(0.015_625)
}

/// Returns `row` trimmed to `[keep_start, keep_end)` of its original `[orig_start, orig_end)`.
fn trimmed_row(
    row: &SongTrackRow,
    (orig_start, orig_end): (f64, f64),
    (keep_start, keep_end): (f64, f64),
    meter_map: &LensMeterMap,
) -> SongTrackRow {
    let mut out = row.clone();
    let bpb = meter_map.bpb_at_beat(keep_start).max(0.25);
    let cut_front = keep_start - orig_start;
    let cut_back = orig_end - keep_end;
    let kept_beats = round_beats(keep_end - keep_start);
    out.props.retain(|p| match &p.prop {
        SongClipProp::Dur(_) | SongClipProp::From(_) => false,
        SongClipProp::FadeIn { .. } => cut_front <= BEAT_EPSILON,
        SongClipProp::FadeOut { .. } => cut_back <= BEAT_EPSILON,
        _ => true,
    });
    for entry in &mut out.props {
        if let SongClipProp::FadeIn { dur, .. } | SongClipProp::FadeOut { dur, .. } =
            &mut entry.prop
            && dur.to_beats(bpb) > kept_beats
        {
            let unit = if (kept_beats - 1.0).abs() < BEAT_EPSILON {
                "beat"
            } else {
                "beats"
            };
            *dur = SongDuration::new(kept_beats, String::from(unit));
        }
    }
    if cut_front > BEAT_EPSILON {
        out.pos = meter_map.beats_to_song_time_pos(keep_start);
    }
    let from = row
        .from_offset()
        .map_or(0.0, |d| meter_map.duration_at_beat(d, orig_start))
        + cut_front;
    out.props.push(beats_entry(kept_beats, SongClipProp::Dur));
    if round_beats(from) > 0.0 {
        out.props.push(beats_entry(from, SongClipProp::From));
    }
    out
}

fn trimmed_rest_row(
    rst: &SongRestRow,
    (keep_start, keep_end): (f64, f64),
    meter_map: &LensMeterMap,
) -> SongRestRow {
    let kept_beats = round_beats(keep_end - keep_start);
    let unit = if (kept_beats - 1.0).abs() < BEAT_EPSILON {
        "beat"
    } else {
        "beats"
    };
    SongRestRow {
        track: rst.track.clone(),
        pos: meter_map.beats_to_song_time_pos(keep_start),
        dur: Some(SongDuration::new(kept_beats, String::from(unit))),
        loc: rst.loc.clone(),
        span: None,
    }
}

fn uncovered_remainders(
    row: &SongTrackRow,
    (start, end): (f64, f64),
    (win_start, win_end): (f64, f64),
    meter_map: &LensMeterMap,
) -> Option<Vec<SongTrackRow>> {
    if win_end <= start + BEAT_EPSILON || win_start >= end - BEAT_EPSILON {
        return None;
    }
    let mut kept = Vec::with_capacity(2);
    if round_beats(win_start - start) > 0.0 {
        kept.push(trimmed_row(
            row,
            (start, end),
            (start, win_start),
            meter_map,
        ));
    }
    if round_beats(end - win_end) > 0.0 {
        kept.push(trimmed_row(row, (start, end), (win_end, end), meter_map));
    }
    Some(kept)
}

fn uncovered_rest_remainders(
    rst: &SongRestRow,
    (start, end): (f64, f64),
    (win_start, win_end): (f64, f64),
    meter_map: &LensMeterMap,
) -> Option<Vec<SongRestRow>> {
    if win_end <= start + BEAT_EPSILON || win_start >= end - BEAT_EPSILON {
        return None;
    }
    let mut kept = Vec::with_capacity(2);
    if round_beats(win_start - start) > 0.0 {
        kept.push(trimmed_rest_row(rst, (start, win_start), meter_map));
    }
    if round_beats(end - win_end) > 0.0 {
        kept.push(trimmed_rest_row(rst, (win_end, end), meter_map));
    }
    Some(kept)
}

fn rest_span_beats(rst: &SongRestRow, meter_map: &LensMeterMap) -> (f64, f64) {
    let start = meter_map.pos_to_beats(&rst.pos);
    let bpb = meter_map.bpb_at_beat(start).max(0.25);
    let dur = rst.dur.as_ref().map_or(UNSIZED_ROW_BARS * bpb, |d| {
        meter_map.duration_at_beat(d, start)
    });
    (start, start + dur)
}

/// Resolves overlaps on `winner_track` against `window`, trimming/splitting/removing covered
/// `SongRow::Track` rows AND any trailing `SongRow::Rest` rows that sit after `SongRow::Track` rows
/// on `winner_track` so newly placed/moved/trimmed clips ALWAYS win (`[P0-3]`).
pub(crate) fn resolve_window_overlaps_on_track(
    rows: &mut Vec<SongRow>,
    winner_track: &str,
    winner_idx: Option<usize>,
    window: (f64, f64),
    lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
) {
    let mut seen_track_row_on_winner = false;
    let mut resolved = Vec::with_capacity(rows.len() + 1);
    for (idx, row) in core::mem::take(rows).into_iter().enumerate() {
        if Some(idx) == winner_idx {
            seen_track_row_on_winner = true;
            resolved.push(row);
            continue;
        }
        match &row {
            SongRow::Track(trk) if trk.track.eq_ignore_ascii_case(winner_track) => {
                seen_track_row_on_winner = true;
                let span = row_span_beats_with_meter(trk, lens, meter_map);
                match uncovered_remainders(trk, span, window, meter_map) {
                    Some(kept) => resolved.extend(kept.into_iter().map(SongRow::Track)),
                    None => resolved.push(row),
                }
            }
            SongRow::Rest(rst)
                if seen_track_row_on_winner && rst.track.eq_ignore_ascii_case(winner_track) =>
            {
                let span = rest_span_beats(rst, meter_map);
                match uncovered_rest_remainders(rst, span, window, meter_map) {
                    Some(kept) => resolved.extend(kept.into_iter().map(SongRow::Rest)),
                    None => resolved.push(row),
                }
            }
            _ => resolved.push(row),
        }
    }
    *rows = resolved;
}

/// Places `new_row` over the song-time window `[start_beat, start_beat + dur_beats)`.
///
/// # Errors
/// Returns an error when the source cannot be parsed or has no locatable `song { }` block.
pub fn place_track_row_last_wins(
    source: &str,
    lens: &TonaDocumentLens,
    mut new_row: SongTrackRow,
    (new_start, dur_beats): (f64, f64),
) -> Result<String, String> {
    let default_bpb = extract_source_beats_per_bar(source);
    let (mut working, song_start, song_end, song_block) =
        parse_and_locate_song_block(source, lens)?;
    let meter_map = LensMeterMap::from_rows(&song_block.rows, default_bpb);
    let safe_dur = round_beats(dur_beats).max(BEAT_EPSILON);
    let window = (new_start, new_start + safe_dur);
    new_row.pos = meter_map.beats_to_song_time_pos(new_start);
    let preserve_bar_dur = new_row.dur().is_some_and(|d| {
        matches!(d.unit.trim_start_matches('.'), "bar" | "bars")
            && (meter_map.duration_at_beat(d, new_start) - safe_dur).abs() <= BEAT_EPSILON
    });
    if !preserve_bar_dur {
        new_row
            .props
            .retain(|p| !matches!(p.prop, SongClipProp::Dur(_)));
        new_row.props.push(beats_entry(safe_dur, SongClipProp::Dur));
    }

    let mut rows: Vec<SongRow> = song_block.rows;
    let target_track = new_row.track.clone();
    resolve_window_overlaps_on_track(&mut rows, &target_track, None, window, lens, &meter_map);
    rows.push(SongRow::Track(new_row));
    working.replace_range(song_start..song_end, &format_song_block_content(&rows));
    Ok(crate::formatter::format_script(&working))
}

/// After a studio clip gesture, resolves overlaps in favour of the row the gesture placed last
/// (SPEC §13.2): the moved / trimmed row, or the inserted duplicate / pasted row.
pub(in crate::lens::workspace) fn resolve_overlaps(
    rows: &mut Vec<SongRow>,
    mutation: &SongClipMutation,
    target_idx: usize,
    lens: &TonaDocumentLens,
    source: &str,
) {
    let default_bpb = extract_source_beats_per_bar(source);
    resolve_overlaps_with_bpb(rows, mutation, target_idx, lens, default_bpb);
}

/// Variant of [`resolve_overlaps`] reusing a pre-extracted `default_bpb` across batched mutations (`M40.8`).
pub(in crate::lens::workspace) fn resolve_overlaps_with_bpb(
    rows: &mut Vec<SongRow>,
    mutation: &SongClipMutation,
    target_idx: usize,
    lens: &TonaDocumentLens,
    default_bpb: f64,
) {
    let winner_idx = match mutation {
        SongClipMutation::Move { .. } | SongClipMutation::Trim { .. } => target_idx,
        SongClipMutation::Duplicate | SongClipMutation::Paste { .. } => target_idx + 1,
        _ => return,
    };
    let Some(SongRow::Track(winner)) = rows.get(winner_idx) else {
        return;
    };
    let meter_map = LensMeterMap::from_rows(rows, default_bpb);
    let winner_track = winner.track.clone();
    let window = row_span_beats_with_meter(winner, lens, &meter_map);
    resolve_window_overlaps_on_track(
        rows,
        &winner_track,
        Some(winner_idx),
        window,
        lens,
        &meter_map,
    );
}

/// Resolves post-batch overlaps across all winners mutated in a single
/// [`super::BatchedClipMutationSpec`] pass (`M40.8`).
///
/// Winner rows carry `trk.loc.offset == seq_1based` (`1..=batch_len`), while untouched rows carry
/// `trk.loc.offset == 0`. Winners are resolved in `1..=batch_len` order so step `seq` trims
/// untouched rows (`0`) and earlier batch steps (`< seq`) that overlap its final span, without ever
/// clobbering sibling clips placed later in the batch (`> seq`) or adjacent batch siblings that
/// shifted off their pre-batch spans.
pub(in crate::lens::workspace) fn resolve_batched_overlaps_with_bpb(
    rows: &mut Vec<SongRow>,
    batch_len: usize,
    lens: &TonaDocumentLens,
    default_bpb: f64,
) {
    if batch_len == 0 || rows.is_empty() {
        return;
    }
    let meter_map = LensMeterMap::from_rows(rows, default_bpb);
    for seq in 1..=batch_len {
        let Some(winner_idx) = rows
            .iter()
            .position(|r| matches!(r, SongRow::Track(t) if t.loc.offset == seq))
        else {
            continue;
        };
        let Some(SongRow::Track(winner)) = rows.get(winner_idx) else {
            continue;
        };
        let winner_track = winner.track.clone();
        let window = row_span_beats_with_meter(winner, lens, &meter_map);

        let mut seen_track_row_on_winner = false;
        let mut resolved = Vec::with_capacity(rows.len() + 1);
        for (idx, row) in core::mem::take(rows).into_iter().enumerate() {
            if idx == winner_idx {
                seen_track_row_on_winner = true;
                resolved.push(row);
                continue;
            }
            match &row {
                SongRow::Track(trk) if trk.track.eq_ignore_ascii_case(&winner_track) => {
                    seen_track_row_on_winner = true;
                    if trk.loc.offset >= seq {
                        resolved.push(row);
                        continue;
                    }
                    let span = row_span_beats_with_meter(trk, lens, &meter_map);
                    match uncovered_remainders(trk, span, window, &meter_map) {
                        Some(kept) => resolved.extend(kept.into_iter().map(SongRow::Track)),
                        None => resolved.push(row),
                    }
                }
                SongRow::Rest(rst)
                    if seen_track_row_on_winner
                        && rst.track.eq_ignore_ascii_case(&winner_track) =>
                {
                    let span = rest_span_beats(rst, &meter_map);
                    match uncovered_rest_remainders(rst, span, window, &meter_map) {
                        Some(kept) => resolved.extend(kept.into_iter().map(SongRow::Rest)),
                        None => resolved.push(row),
                    }
                }
                _ => resolved.push(row),
            }
        }
        *rows = resolved;
    }
}

/// Builds an audio-file track row (`track  "file.wav"  bpm: N`) for [`place_track_row_last_wins`].
#[must_use]
pub fn audio_file_track_row(track: &str, file: &str, bpm: f64) -> SongTrackRow {
    SongTrackRow {
        track: String::from(track),
        pos: SongTimePos::bar(1),
        content: SongClipContent::AudioFile(String::from(file)),
        props: alloc::vec![SongClipPropEntry {
            prop: SongClipProp::Bpm(bpm),
            span: None,
        }],
        loc: crate::types::SourceLocation::default(),
        span: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{audio_file_track_row, place_track_row_last_wins};
    use crate::lens::extract_document_lens;

    const SOURCE: &str = "bpm: 120\nvox = Audio(in: 1)\n\n#verse 4bars {\n    vox \"take.wav\"\n}\n\nsong {\n    vox 1 #verse\n}\n";

    fn place(start_beat: f64, dur_beats: f64) -> String {
        let lens = extract_document_lens(SOURCE);
        let row = audio_file_track_row("vox", "t.wav", 120.0);
        match place_track_row_last_wins(SOURCE, &lens, row, (start_beat, dur_beats)) {
            Ok(src) => src,
            Err(e) => panic!("placement failed: {e}"),
        }
    }

    fn assert_parses_cleanly(src: &str) {
        let res = crate::parse_script(src);
        assert!(
            res.is_ok(),
            "placed source must parse cleanly:\n{src}\n{res:?}"
        );
    }

    #[test]
    fn clip_inside_existing_row_splits_it_around_the_new_clip() {
        let src = place(4.0, 4.0);
        assert!(src.contains("dur: 4beats"), "{src}");
        assert!(
            src.contains("from: 8beats  dur: 8beats") || src.contains("from: 8beats dur: 8beats"),
            "{src}"
        );
        assert!(src.contains("\"t.wav\""), "{src}");
        assert_parses_cleanly(&src);
    }

    #[test]
    fn clip_covering_the_start_shortens_the_row_from_the_front() {
        let src = place(0.0, 4.0);
        assert!(src.contains("dur: 12beats"), "{src}");
        assert_parses_cleanly(&src);
    }

    #[test]
    fn clip_covering_the_whole_row_removes_it() {
        let src = place(0.0, 16.0);
        let song_part = src.split("song {").nth(1).expect("song block present");
        assert!(!song_part.contains("#verse"), "{src}");
        assert!(song_part.contains("dur: 16beats"), "{src}");
        assert_parses_cleanly(&src);
    }

    #[test]
    fn sub_rounding_gap_never_emits_zero_duration_remainder() {
        let src = place(1e-5, 16.0 - 2e-5);
        assert!(!src.contains("dur: 0beats"), "{src}");
        assert_parses_cleanly(&src);
    }

    #[test]
    fn splitting_row_with_fades_keeps_fade_in_on_left_and_fade_out_on_right() {
        let source_with_fades = "bpm: 120\nvox = Audio(in: 1)\n\n#verse 4bars {\n    vox \"take.wav\"\n}\n\nsong {\n    vox 1 #verse fade_in: 1beat #exp fade_out: 2beats #sine\n}\n";
        let lens = extract_document_lens(source_with_fades);
        let row = audio_file_track_row("vox", "t.wav", 120.0);
        let src = match place_track_row_last_wins(source_with_fades, &lens, row, (4.0, 4.0)) {
            Ok(s) => s,
            Err(e) => panic!("placement failed: {e}"),
        };
        assert!(
            src.contains("fade_in: 1beat #exp"),
            "left remainder must keep fade_in:\n{src}"
        );
        assert!(
            src.contains("fade_out: 2beats #sine"),
            "right remainder must keep fade_out:\n{src}"
        );
        assert_parses_cleanly(&src);
    }
}
