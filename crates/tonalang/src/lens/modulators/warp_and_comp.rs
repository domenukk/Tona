//! Surgical AST extraction and mutation for per-clip `warp_markers:` and adjacent clip
//! `fade_out:` / `fade_in:` / `crossfade:` properties inside `song { ... }` (`M40.3`).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use super::format_decimal;
use crate::{
    ast::{SongClipContent, SongClipProp, SongRow, SongTrackRow, Statement},
    evaluator::audio_clip_warp::{ClipWarpMarker, parse_clip_warp_markers},
    lens::{
        TonaDocumentLens,
        workspace::{LensMeterMap, SongClipMutation, apply_song_clip_mutation_to_source},
    },
};

const DEFAULT_BPM: f64 = 120.0;
const MIN_BPM: f64 = 20.0;
const DEFAULT_CLIP_BARS: f64 = 4.0;
const BEAT_MATCH_TOLERANCE: f64 = 0.125;
const FADE_ZERO_EPS: f64 = 1.0e-4;
const MARKER_DUP_EPS: f64 = 1.0e-4;

/// A single extracted or mutated per-clip warp anchor (`source_beat -> target_beat`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WarpMarkerPointSpec {
    /// Beat coordinate within the source audio asset (`>= 0.0`).
    pub source_beat: f64,
    /// Clip-relative timeline beat offset (`>= 0.0`).
    pub target_beat: f64,
}

/// Extracted `warp_markers:` record for a `song { ... }` track clip row (`M40.3`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtractedClipWarpMarkers {
    /// Canonical track identifier in `song { ... }`.
    pub track_id: String,
    /// Optional explicit `name: "..."` property on the clip row.
    pub clip_name: Option<String>,
    /// Clip timeline start beat (`0`-based).
    pub start_beat: f64,
    /// Clip timeline duration in beats.
    pub duration_beats: f64,
    /// Canonical `"src->tgt, ..."` marker specification string.
    pub encoded: String,
    /// Parsed sorted warp marker points.
    pub markers: Vec<WarpMarkerPointSpec>,
}

/// Canonicalizes a lookup key `"<track_lower>::<start_beat_milli>"` for `StudioStateSnapshot`.
#[must_use]
pub fn clip_warp_marker_state_key(track_id: &str, start_beat: f64) -> String {
    let beat_milli = (start_beat.max(0.0) * 1000.0).round() as i64;
    format!("{}::{beat_milli}", track_id.trim().to_ascii_lowercase())
}

/// Resolves a wire marker's `source_beat` from explicit `source_beat`, `sample_frame`, or `target_beat`.
#[must_use]
pub fn resolve_wire_warp_marker_point(
    explicit_source_beat: Option<f64>,
    sample_frame: Option<i64>,
    target_beat: f64,
    bpm: f64,
    sample_rate_hz: f64,
) -> WarpMarkerPointSpec {
    let safe_bpm = if bpm.is_finite() && bpm >= MIN_BPM {
        bpm
    } else {
        DEFAULT_BPM
    };
    let safe_sr = if sample_rate_hz.is_finite() && sample_rate_hz >= 8_000.0 {
        sample_rate_hz
    } else {
        48_000.0
    };
    let frames_per_beat = (safe_sr * 60.0) / safe_bpm;
    let source_beat = explicit_source_beat.unwrap_or_else(|| {
        sample_frame.map_or_else(
            || target_beat.max(0.0),
            |sf| (sf.max(0) as f64) / frames_per_beat,
        )
    });
    WarpMarkerPointSpec {
        source_beat: source_beat.max(0.0),
        target_beat: target_beat.max(0.0),
    }
}

fn extract_script_bpm(program: &crate::ast::Program) -> f64 {
    for stmt in &program.body {
        if let Statement::GlobalSetting {
            setting,
            value: crate::ast::Expression::NumberLiteral { value: bpm_val, .. },
            ..
        } = stmt
            && setting.eq_ignore_ascii_case("bpm")
            && bpm_val.is_finite()
            && *bpm_val >= MIN_BPM
        {
            return *bpm_val;
        }
    }
    DEFAULT_BPM
}

fn compute_row_start_and_dur_beats(row: &SongTrackRow, meter_map: &LensMeterMap) -> (f64, f64) {
    let start_beat = meter_map.pos_to_beats(&row.pos);
    let dur_beats = row.dur().map_or_else(
        || DEFAULT_CLIP_BARS * meter_map.bpb_at_beat(start_beat),
        |d| meter_map.duration_at_beat(d, start_beat).max(0.25),
    );
    (start_beat, dur_beats)
}

fn format_warp_marker_specs(markers: &[WarpMarkerPointSpec]) -> String {
    markers
        .iter()
        .map(|m| {
            format!(
                "{}->{}",
                format_decimal(m.source_beat.max(0.0)),
                format_decimal(m.target_beat.max(0.0))
            )
        })
        .collect::<Vec<String>>()
        .join(", ")
}

fn normalize_warp_marker_specs(
    raw_markers: &[WarpMarkerPointSpec],
    clip_duration_beats: f64,
) -> Vec<WarpMarkerPointSpec> {
    let safe_dur = clip_duration_beats.max(0.25);
    let mut cleaned: Vec<WarpMarkerPointSpec> = Vec::with_capacity(raw_markers.len() + 2);
    for item in raw_markers {
        if !item.source_beat.is_finite() || !item.target_beat.is_finite() {
            continue;
        }
        let src = item.source_beat.max(0.0);
        let tgt = item.target_beat.clamp(0.0, safe_dur);
        if let Some(existing) = cleaned
            .iter_mut()
            .find(|m| (m.target_beat - tgt).abs() < MARKER_DUP_EPS)
        {
            existing.source_beat = src;
        } else {
            cleaned.push(WarpMarkerPointSpec {
                source_beat: src,
                target_beat: tgt,
            });
        }
    }
    cleaned.sort_by(|a, b| a.target_beat.total_cmp(&b.target_beat));
    if cleaned.len() == 1 {
        let single = cleaned[0];
        if single.target_beat > MARKER_DUP_EPS {
            cleaned.insert(
                0,
                WarpMarkerPointSpec {
                    source_beat: 0.0,
                    target_beat: 0.0,
                },
            );
        }
        if (safe_dur - single.target_beat).abs() > MARKER_DUP_EPS {
            cleaned.push(WarpMarkerPointSpec {
                source_beat: safe_dur,
                target_beat: safe_dur,
            });
        }
    }
    cleaned
}

fn parse_trailing_clip_index(clip_id: &str) -> Option<usize> {
    let trimmed = clip_id.trim();
    let suffix = trimmed
        .rsplit_once("_c")
        .map(|(_, s)| s)
        .or_else(|| trimmed.rsplit_once('_').map(|(_, s)| s))?;
    if suffix.is_empty() {
        return None;
    }
    let mut acc = 0usize;
    for &byte in suffix.as_bytes() {
        if !byte.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add(usize::from(byte - b'0'))?;
    }
    Some(acc)
}

fn find_matching_song_track_row_index(
    rows: &[SongRow],
    meter_map: &LensMeterMap,
    track_id: &str,
    clip_id: &str,
    clip_start_beat: Option<f64>,
) -> Option<usize> {
    let clean_track = track_id.trim();
    let clean_clip = clip_id.trim();
    let track_indices: Vec<(usize, f64)> = rows
        .iter()
        .enumerate()
        .filter_map(|(idx, row)| match row {
            SongRow::Track(trk)
                if trk.track.eq_ignore_ascii_case(clean_track)
                    && !matches!(trk.content, SongClipContent::Rest) =>
            {
                let (sb, _) = compute_row_start_and_dur_beats(trk, meter_map);
                Some((idx, sb))
            }
            _ => None,
        })
        .collect();
    if track_indices.is_empty() {
        return None;
    }
    if let Some(target_start) = clip_start_beat
        && let Some(&(best_idx, best_sb)) = track_indices.iter().min_by(|a, b| {
            (a.1 - target_start)
                .abs()
                .total_cmp(&(b.1 - target_start).abs())
        })
        && (best_sb - target_start).abs() <= BEAT_MATCH_TOLERANCE
    {
        return Some(best_idx);
    }
    if !clean_clip.is_empty() {
        for &(row_idx, _) in &track_indices {
            if let SongRow::Track(trk) = &rows[row_idx]
                && trk
                    .name()
                    .is_some_and(|n| n.eq_ignore_ascii_case(clean_clip))
            {
                return Some(row_idx);
            }
        }
        if let Some(parsed_num) = parse_trailing_clip_index(clean_clip) {
            if parsed_num > 0
                && let Some(&(idx, _)) = track_indices.get(parsed_num - 1)
            {
                return Some(idx);
            }
            if let Some(&(idx, _)) = track_indices.get(parsed_num) {
                return Some(idx);
            }
        }
    }
    if track_indices.len() == 1 {
        return Some(track_indices[0].0);
    }
    None
}

fn trim_prop_removal_range(source: &str, row_start: usize, span: (usize, usize)) -> (usize, usize) {
    let bytes = source.as_bytes();
    let mut start = span.0.max(row_start).min(bytes.len());
    let end = span.1.min(bytes.len());
    while start > row_start && matches!(bytes[start - 1], b' ' | b'\t') {
        start -= 1;
    }
    (start, end)
}

fn upsert_or_remove_row_prop_text(
    source: &str,
    row: &SongTrackRow,
    existing_span: Option<(usize, usize)>,
    replacement_prop: Option<&str>,
) -> Result<String, String> {
    let Some((row_start, row_end)) = row.span else {
        return Err(String::from("Target song track row has no byte span"));
    };
    if row_end > source.len() || row_start >= row_end {
        return Err(String::from("Target song track row byte span out of range"));
    }
    let mut next = String::with_capacity(source.len() + 48);
    match (existing_span, replacement_prop) {
        (Some((p_start, p_end)), Some(prop_text))
            if p_start >= row_start && p_end <= row_end && p_start < p_end =>
        {
            next.push_str(&source[..p_start]);
            next.push_str(prop_text);
            next.push_str(&source[p_end..]);
        }
        (Some(p_span), None) if p_span.0 >= row_start && p_span.1 <= row_end => {
            let (rm_start, rm_end) = trim_prop_removal_range(source, row_start, p_span);
            next.push_str(&source[..rm_start]);
            next.push_str(&source[rm_end..]);
        }
        (_, Some(prop_text)) => {
            let row_slice = &source[row_start..row_end];
            let comment_rel = row_slice.find("//").unwrap_or(row_slice.len());
            let trimmed_rel = row_slice[..comment_rel]
                .trim_end_matches([' ', '\t', '\r', '\n'])
                .len();
            let insert_at = row_start + trimmed_rel;
            next.push_str(&source[..insert_at]);
            next.push_str("  ");
            next.push_str(prop_text);
            next.push_str(&source[insert_at..]);
        }
        (_, None) => return Ok(source.to_string()),
    }
    Ok(next)
}

fn normalize_crossfade_curve_tag(raw: Option<&str>) -> &'static str {
    let clean = raw
        .unwrap_or("")
        .trim()
        .trim_start_matches(['#', ':'])
        .to_ascii_lowercase();
    match clean.as_str() {
        "lin" | "linear" => "#lin",
        "exp" | "exponential" => "#exp",
        "log" | "logarithmic" => "#log",
        _ => "#equal_power",
    }
}

fn normalize_fade_curve_suffix(curve_tag: &str) -> &'static str {
    match curve_tag {
        "#lin" => " #lin",
        "#exp" => " #exp",
        _ => "",
    }
}

fn format_beat_duration_prop(prop_name: &str, beats: f64, curve_tag: &str) -> Option<String> {
    if !beats.is_finite() || beats <= FADE_ZERO_EPS {
        return None;
    }
    let unit = if (beats - 1.0).abs() < FADE_ZERO_EPS {
        "beat"
    } else {
        "beats"
    };
    let val_str = format_decimal(beats);
    let curve_suffix = normalize_fade_curve_suffix(curve_tag);
    Some(format!("{prop_name}: {val_str}{unit}{curve_suffix}"))
}

/// Extracts all `warp_markers:` declarations from `song { ... }` audio rows via the AST (`M40.3`).
#[must_use]
pub fn extract_all_clip_warp_markers_ast(source: &str) -> Vec<ExtractedClipWarpMarkers> {
    if !source.contains("warp_markers") && !source.contains("markers") {
        return Vec::new();
    }
    let program = crate::parser::parse_script_lenient(source);
    let bpm = extract_script_bpm(&program);
    let Some(song) = program.body.iter().find_map(|stmt| match stmt {
        Statement::Song(sb) => Some(sb),
        _ => None,
    }) else {
        return Vec::new();
    };
    let meter_map = LensMeterMap::from_source_and_song(source, Some(song));
    let mut extracted = Vec::new();
    for row in &song.rows {
        let SongRow::Track(trk) = row else {
            continue;
        };
        let raw_val = trk.props.iter().find_map(|entry| match &entry.prop {
            SongClipProp::Custom { key, val }
                if key.eq_ignore_ascii_case("warp_markers")
                    || key.eq_ignore_ascii_case("markers") =>
            {
                Some(val.as_str())
            }
            _ => None,
        });
        let Some(val_str) = raw_val else {
            continue;
        };
        let parsed: Vec<ClipWarpMarker> = parse_clip_warp_markers(val_str, bpm);
        if parsed.is_empty() {
            continue;
        }
        let (start_beat, duration_beats) = compute_row_start_and_dur_beats(trk, &meter_map);
        let specs: Vec<WarpMarkerPointSpec> = parsed
            .into_iter()
            .map(|m| WarpMarkerPointSpec {
                source_beat: m.source_beat,
                target_beat: m.target_beat,
            })
            .collect();
        let encoded = format_warp_marker_specs(&specs);
        extracted.push(ExtractedClipWarpMarkers {
            track_id: trk.track.clone(),
            clip_name: trk.name().map(ToString::to_string),
            start_beat,
            duration_beats,
            encoded,
            markers: specs,
        });
    }
    extracted
}

/// Surgically inserts, updates, or removes `warp_markers: "0->0, ..."` on a `song { ... }` clip row (`M40.3`).
///
/// # Errors
/// Returns an error if `track_id` or the target `song { ... }` clip row cannot be resolved.
pub fn upsert_clip_warp_markers_ast(
    source: &str,
    track_id: &str,
    clip_id: &str,
    clip_start_beat: Option<f64>,
    clip_duration_beats: Option<f64>,
    markers: &[WarpMarkerPointSpec],
) -> Result<String, String> {
    if track_id.trim().is_empty() {
        return Err(String::from(
            "track_id is required for warp marker mutation",
        ));
    }
    let program = crate::parser::parse_script_lenient(source);
    let song = program
        .body
        .iter()
        .find_map(|stmt| match stmt {
            Statement::Song(sb) => Some(sb),
            _ => None,
        })
        .ok_or_else(|| String::from("No song { } block found for warp marker mutation"))?;
    let meter_map = LensMeterMap::from_source_and_song(source, Some(song));
    let row_idx = find_matching_song_track_row_index(
        &song.rows,
        &meter_map,
        track_id,
        clip_id,
        clip_start_beat,
    )
    .ok_or_else(|| {
        format!(
            "No matching clip row on track '{}' for clip '{}'",
            track_id.trim(),
            clip_id.trim()
        )
    })?;
    let SongRow::Track(trk) = &song.rows[row_idx] else {
        return Err(String::from("Resolved song row is not a track row"));
    };
    let (_, inferred_dur) = compute_row_start_and_dur_beats(trk, &meter_map);
    let effective_dur = clip_duration_beats.unwrap_or(inferred_dur).max(0.25);
    let normalized = normalize_warp_marker_specs(markers, effective_dur);
    let existing_wm_span = trk.props.iter().find_map(|entry| match &entry.prop {
        SongClipProp::Custom { key, .. }
            if key.eq_ignore_ascii_case("warp_markers") || key.eq_ignore_ascii_case("markers") =>
        {
            entry.span
        }
        _ => None,
    });
    let prop_text = if normalized.len() >= 2 {
        Some(format!(
            "warp_markers: \"{}\"",
            format_warp_marker_specs(&normalized)
        ))
    } else {
        None
    };
    upsert_or_remove_row_prop_text(source, trk, existing_wm_span, prop_text.as_deref())
}

fn format_plain_beat_prop(prop_name: &str, beats: f64) -> Option<String> {
    if !beats.is_finite() || beats <= FADE_ZERO_EPS {
        return None;
    }
    let unit = if (beats - 1.0).abs() < FADE_ZERO_EPS {
        "beat"
    } else {
        "beats"
    };
    Some(format!("{prop_name}: {}{unit}", format_decimal(beats)))
}

fn replace_row_pos_text(
    source: &str,
    row: &SongTrackRow,
    new_pos_text: &str,
) -> Result<String, String> {
    let Some((row_start, row_end)) = row.span else {
        return Err(String::from("Target song track row has no byte span"));
    };
    let Some((pos_start, pos_end)) = row.pos.span else {
        return Err(String::from("Target song track position has no byte span"));
    };
    if pos_start < row_start || pos_end > row_end || pos_start >= pos_end || row_end > source.len()
    {
        return Err(String::from(
            "Target song track position byte span out of range",
        ));
    }
    let mut next = String::with_capacity(source.len() + new_pos_text.len());
    next.push_str(&source[..pos_start]);
    next.push_str(new_pos_text);
    next.push_str(&source[pos_end..]);
    Ok(next)
}

fn ensure_abutting_audio_crossfade_overlap(
    source: &str,
    track_id: &str,
    spec: &AdjacentClipCrossfadeSpec<'_>,
    safe_xfade: f64,
) -> Result<(String, f64, Option<f64>), String> {
    const ABUTTING_EPS: f64 = 1.0e-3;
    const MIN_NON_OVERLAP_BEATS: f64 = 0.0625;

    if safe_xfade <= FADE_ZERO_EPS {
        return Ok((source.to_string(), safe_xfade, spec.incoming_start_beat));
    }
    let (out_start, in_start, in_dur, in_from, pull_left, extend_right) = {
        let program = crate::parser::parse_script_lenient(source);
        let bpm = extract_script_bpm(&program);
        let Some(song) = program.body.iter().find_map(|stmt| match stmt {
            Statement::Song(sb) => Some(sb),
            _ => None,
        }) else {
            return Ok((source.to_string(), safe_xfade, spec.incoming_start_beat));
        };
        let mm = LensMeterMap::from_source_and_song(source, Some(song));
        let Some(out_idx) = find_matching_song_track_row_index(
            &song.rows,
            &mm,
            track_id,
            spec.outgoing_clip_id,
            spec.outgoing_start_beat,
        ) else {
            return Ok((source.to_string(), safe_xfade, spec.incoming_start_beat));
        };
        let Some(in_idx) = find_matching_song_track_row_index(
            &song.rows,
            &mm,
            track_id,
            spec.incoming_clip_id,
            spec.incoming_start_beat,
        ) else {
            return Ok((source.to_string(), safe_xfade, spec.incoming_start_beat));
        };
        if out_idx == in_idx {
            return Ok((source.to_string(), safe_xfade, spec.incoming_start_beat));
        }
        let (SongRow::Track(out_trk), SongRow::Track(in_trk)) =
            (&song.rows[out_idx], &song.rows[in_idx])
        else {
            return Ok((source.to_string(), safe_xfade, spec.incoming_start_beat));
        };
        if !matches!(out_trk.content, SongClipContent::AudioFile(_))
            || !matches!(in_trk.content, SongClipContent::AudioFile(_))
        {
            return Ok((source.to_string(), safe_xfade, spec.incoming_start_beat));
        }
        let (o_start, o_dur) = compute_row_start_and_dur_beats(out_trk, &mm);
        let (i_start, i_dur) = compute_row_start_and_dur_beats(in_trk, &mm);
        let o_end = o_start + o_dur;
        if i_start <= o_start + MIN_NON_OVERLAP_BEATS
            || o_end > i_start + ABUTTING_EPS
            || (i_start - o_end) > ABUTTING_EPS
        {
            return Ok((source.to_string(), safe_xfade, spec.incoming_start_beat));
        }
        let in_bpb = mm.bpb_at_beat(i_start);
        let i_from = in_trk
            .from_offset()
            .map_or(0.0, |d| d.to_beats_with_bpm(in_bpb, bpm))
            .max(0.0);
        let max_pull_from = i_from;
        let max_pull_start = (i_start - o_start - MIN_NON_OVERLAP_BEATS).max(0.0);
        let mut pull = (safe_xfade * 0.5)
            .min(max_pull_from)
            .min(max_pull_start)
            .max(0.0);
        let max_extend = (i_dur - MIN_NON_OVERLAP_BEATS).max(0.0);
        let extend = (safe_xfade - pull).max(0.0).min(max_extend);
        let extra_pull = (safe_xfade - pull - extend)
            .max(0.0)
            .min((max_pull_from - pull).max(0.0))
            .min((max_pull_start - pull).max(0.0));
        pull += extra_pull;
        (o_start, i_start, i_dur, i_from, pull, extend)
    };

    let effective_xfade = pull_left + extend_right;
    if effective_xfade <= FADE_ZERO_EPS {
        return Ok((source.to_string(), safe_xfade, spec.incoming_start_beat));
    }

    let mut working = source.to_string();
    if extend_right > FADE_ZERO_EPS {
        let new_out_dur = (in_start - out_start + extend_right).max(0.25);
        let dur_prop = format_plain_beat_prop("dur", new_out_dur);
        let prog = crate::parser::parse_script_lenient(&working);
        if let Some(song) = prog.body.iter().find_map(|s| match s {
            Statement::Song(sb) => Some(sb),
            _ => None,
        }) {
            let mm = LensMeterMap::from_source_and_song(&working, Some(song));
            if let Some(idx) = find_matching_song_track_row_index(
                &song.rows,
                &mm,
                track_id,
                spec.outgoing_clip_id,
                Some(out_start),
            ) && let SongRow::Track(trk) = &song.rows[idx]
            {
                let dur_span = trk.props.iter().find_map(|entry| match &entry.prop {
                    SongClipProp::Dur(_) => entry.span,
                    _ => None,
                });
                working =
                    upsert_or_remove_row_prop_text(&working, trk, dur_span, dur_prop.as_deref())?;
            }
        }
    }

    let mut effective_in_start = Some(in_start);
    if pull_left > FADE_ZERO_EPS {
        let new_in_start = (in_start - pull_left).max(0.0);
        let new_in_from = (in_from - pull_left).max(0.0);
        let new_in_dur = (in_dur + pull_left).max(0.25);
        // 1. Update `pos`
        {
            let prog = crate::parser::parse_script_lenient(&working);
            if let Some(song) = prog.body.iter().find_map(|s| match s {
                Statement::Song(sb) => Some(sb),
                _ => None,
            }) {
                let mm = LensMeterMap::from_source_and_song(&working, Some(song));
                let pos_text = mm.beats_to_song_time_pos(new_in_start).to_string();
                if let Some(idx) = find_matching_song_track_row_index(
                    &song.rows,
                    &mm,
                    track_id,
                    spec.incoming_clip_id,
                    Some(in_start),
                ) && let SongRow::Track(trk) = &song.rows[idx]
                {
                    working = replace_row_pos_text(&working, trk, &pos_text)?;
                    effective_in_start = Some(new_in_start);
                }
            }
        }
        // 2. Update `from:` (clamped >= 0.0)
        {
            let from_prop = format_plain_beat_prop("from", new_in_from);
            let prog = crate::parser::parse_script_lenient(&working);
            if let Some(song) = prog.body.iter().find_map(|s| match s {
                Statement::Song(sb) => Some(sb),
                _ => None,
            }) {
                let mm = LensMeterMap::from_source_and_song(&working, Some(song));
                if let Some(idx) = find_matching_song_track_row_index(
                    &song.rows,
                    &mm,
                    track_id,
                    spec.incoming_clip_id,
                    effective_in_start,
                ) && let SongRow::Track(trk) = &song.rows[idx]
                {
                    let from_span = trk.props.iter().find_map(|entry| match &entry.prop {
                        SongClipProp::From(_) => entry.span,
                        _ => None,
                    });
                    working = upsert_or_remove_row_prop_text(
                        &working,
                        trk,
                        from_span,
                        from_prop.as_deref(),
                    )?;
                }
            }
        }
        // 3. Update `dur:` so clip end remains anchored at `in_start + in_dur`
        {
            let dur_prop = format_plain_beat_prop("dur", new_in_dur);
            let prog = crate::parser::parse_script_lenient(&working);
            if let Some(song) = prog.body.iter().find_map(|s| match s {
                Statement::Song(sb) => Some(sb),
                _ => None,
            }) {
                let mm = LensMeterMap::from_source_and_song(&working, Some(song));
                if let Some(idx) = find_matching_song_track_row_index(
                    &song.rows,
                    &mm,
                    track_id,
                    spec.incoming_clip_id,
                    effective_in_start,
                ) && let SongRow::Track(trk) = &song.rows[idx]
                {
                    let dur_span = trk.props.iter().find_map(|entry| match &entry.prop {
                        SongClipProp::Dur(_) => entry.span,
                        _ => None,
                    });
                    working = upsert_or_remove_row_prop_text(
                        &working,
                        trk,
                        dur_span,
                        dur_prop.as_deref(),
                    )?;
                }
            }
        }
    }

    Ok((working, effective_xfade, effective_in_start))
}

fn update_single_row_crossfade_props(
    source: &str,
    track_id: &str,
    clip_id: &str,
    clip_start_beat: Option<f64>,
    is_outgoing: bool,
    crossfade_beats: f64,
    curve_tag: &str,
) -> Result<String, String> {
    let mut working = source.to_string();
    let fade_prop_name = if is_outgoing { "fade_out" } else { "fade_in" };
    let new_fade_prop = format_beat_duration_prop(fade_prop_name, crossfade_beats, curve_tag);
    {
        let program = crate::parser::parse_script_lenient(&working);
        let song = program
            .body
            .iter()
            .find_map(|stmt| match stmt {
                Statement::Song(sb) => Some(sb),
                _ => None,
            })
            .ok_or_else(|| String::from("No song { } block found for clip crossfade"))?;
        let meter_map = LensMeterMap::from_source_and_song(&working, Some(song));
        let row_idx = find_matching_song_track_row_index(
            &song.rows,
            &meter_map,
            track_id,
            clip_id,
            clip_start_beat,
        )
        .ok_or_else(|| {
            format!(
                "Could not locate {} clip '{}' on track '{}'",
                if is_outgoing { "outgoing" } else { "incoming" },
                clip_id.trim(),
                track_id.trim()
            )
        })?;
        let SongRow::Track(trk) = &song.rows[row_idx] else {
            return Err(String::from("Resolved crossfade row is not a track row"));
        };
        let fade_span = trk.props.iter().find_map(|entry| match &entry.prop {
            SongClipProp::FadeOut { .. } if is_outgoing => entry.span,
            SongClipProp::FadeIn { .. } if !is_outgoing => entry.span,
            _ => None,
        });
        working =
            upsert_or_remove_row_prop_text(&working, trk, fade_span, new_fade_prop.as_deref())?;
    }

    // Re-parse after fade update so byte spans are exact when updating `crossfade: #<curve>`.
    let program_after = crate::parser::parse_script_lenient(&working);
    if let Some(song_after) = program_after.body.iter().find_map(|stmt| match stmt {
        Statement::Song(sb) => Some(sb),
        _ => None,
    }) {
        let meter_after = LensMeterMap::from_source_and_song(&working, Some(song_after));
        if let Some(row_idx) = find_matching_song_track_row_index(
            &song_after.rows,
            &meter_after,
            track_id,
            clip_id,
            clip_start_beat,
        ) && let SongRow::Track(trk) = &song_after.rows[row_idx]
        {
            let xfade_span = trk.props.iter().find_map(|entry| match &entry.prop {
                SongClipProp::Custom { key, .. }
                    if key.eq_ignore_ascii_case("crossfade")
                        || key.eq_ignore_ascii_case("xfade") =>
                {
                    entry.span
                }
                _ => None,
            });
            let xfade_prop = if crossfade_beats > FADE_ZERO_EPS {
                Some(format!("crossfade: {curve_tag}"))
            } else {
                None
            };
            working =
                upsert_or_remove_row_prop_text(&working, trk, xfade_span, xfade_prop.as_deref())?;
        }
    }
    Ok(working)
}

/// Strongly-typed specification for an adjacent-clip crossfade mutation (`M40.3`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdjacentClipCrossfadeSpec<'a> {
    /// Target track identifier in `song { ... }`.
    pub track_id: &'a str,
    /// Outgoing clip identifier.
    pub outgoing_clip_id: &'a str,
    /// Optional 0-based timeline start beat of the outgoing clip.
    pub outgoing_start_beat: Option<f64>,
    /// Existing fade-in duration (beats) on the outgoing clip.
    pub outgoing_fade_in_beats: f64,
    /// Incoming clip identifier.
    pub incoming_clip_id: &'a str,
    /// Optional 0-based timeline start beat of the incoming clip.
    pub incoming_start_beat: Option<f64>,
    /// Existing fade-out duration (beats) on the incoming clip.
    pub incoming_fade_out_beats: f64,
    /// Symmetric crossfade duration in beats (`0.0` clears crossfade).
    pub crossfade_beats: f64,
    /// Optional fade/crossfade curve tag (`#equal_power`, `#lin`, `#exp`, `#log`).
    pub curve_tag: Option<&'a str>,
}

const FADE_DECIMAL_PRECISION_SCALE: f64 = 10_000.0;

fn quantize_fade_beats(beats: f64) -> f64 {
    if !beats.is_finite() || beats <= FADE_ZERO_EPS {
        0.0
    } else {
        (beats * FADE_DECIMAL_PRECISION_SCALE).round() / FADE_DECIMAL_PRECISION_SCALE
    }
}

/// Surgically applies an equal-power or shaped crossfade across adjacent clips on `spec.track_id` (`M40.3`).
///
/// Preserves existing `warp_markers:` and all sibling properties on both `song { ... }` clip rows.
///
/// # Errors
/// Returns an error if `spec.track_id` is empty or the clip rows cannot be resolved/mutated.
pub fn set_adjacent_clip_crossfade_ast(
    source: &str,
    lens: &TonaDocumentLens,
    spec: &AdjacentClipCrossfadeSpec<'_>,
) -> Result<String, String> {
    let clean_track = spec.track_id.trim();
    if clean_track.is_empty() {
        return Err(String::from("track_id is required for set_clip_crossfade"));
    }
    let safe_xfade = quantize_fade_beats(spec.crossfade_beats.max(0.0));
    let resolved_curve = normalize_crossfade_curve_tag(spec.curve_tag);

    let mut working = source.to_string();
    // If either clip comes from an implicit `#section` row not yet materialized as an explicit
    // `SongRow::Track`, materialize via `apply_song_clip_mutation_to_source` first.
    let needs_materialize = {
        let prog = crate::parser::parse_script_lenient(&working);
        prog.body
            .iter()
            .find_map(|s| match s {
                Statement::Song(sb) => Some(sb),
                _ => None,
            })
            .is_none_or(|sb| {
                let mm = LensMeterMap::from_source_and_song(&working, Some(sb));
                find_matching_song_track_row_index(
                    &sb.rows,
                    &mm,
                    clean_track,
                    spec.outgoing_clip_id,
                    spec.outgoing_start_beat,
                )
                .is_none()
                    || find_matching_song_track_row_index(
                        &sb.rows,
                        &mm,
                        clean_track,
                        spec.incoming_clip_id,
                        spec.incoming_start_beat,
                    )
                    .is_none()
            })
    };
    if safe_xfade <= FADE_ZERO_EPS && needs_materialize {
        return Ok(working);
    }
    if needs_materialize {
        let (after_out, _) = apply_song_clip_mutation_to_source(
            &working,
            clean_track,
            spec.outgoing_clip_id,
            &SongClipMutation::Fade {
                fade_in_beats: spec.outgoing_fade_in_beats.max(0.0),
                fade_out_beats: safe_xfade,
            },
            lens,
        )?;
        let mid_lens = crate::lens::extract_document_lens(&after_out);
        let (after_in, _) = apply_song_clip_mutation_to_source(
            &after_out,
            clean_track,
            spec.incoming_clip_id,
            &SongClipMutation::Fade {
                fade_in_beats: safe_xfade,
                fade_out_beats: spec.incoming_fade_out_beats.max(0.0),
            },
            &mid_lens,
        )?;
        working = after_in;
    }

    let (mut working, effective_xfade, effective_in_start) =
        ensure_abutting_audio_crossfade_overlap(&working, clean_track, spec, safe_xfade)?;

    working = update_single_row_crossfade_props(
        &working,
        clean_track,
        spec.outgoing_clip_id,
        spec.outgoing_start_beat,
        true,
        effective_xfade,
        resolved_curve,
    )?;
    working = update_single_row_crossfade_props(
        &working,
        clean_track,
        spec.incoming_clip_id,
        effective_in_start,
        false,
        effective_xfade,
        resolved_curve,
    )?;
    Ok(working)
}
