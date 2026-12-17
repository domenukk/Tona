//! Batch multi-track mix/delete operations and `< #base` section variation mutators (`SPEC.md` §12, §13, §19).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    MASTER_NAMES, dissolve_emptied_folder_buses_fixpoint, extract_track_groups,
    finalize_canonical_result, is_valid_color_tag, parse_program_fallback,
};
use crate::{
    ast::{SongRow, SongSectionRow, Statement},
    lens::{
        SurgicalEditResult,
        arrangement_and_fx::{
            chain_mutations::sanitize_instrument_identifier, extract_sections_and_routing,
            sanitize_section_slug,
        },
        mix,
        workspace::{
            extract_source_beats_per_bar, find_song_block_span,
            track_directives::delete_track_in_source,
        },
    },
    lexer::Lexer,
};

const VARIATION_LETTERS: [&str; 7] = ["b", "c", "d", "e", "f", "g", "h"];
const BEATS_EPSILON: f64 = 1.0e-4;

/// Clears `mute` across every muted channel strip row in `mix { }`.
///
/// # Errors
/// Returns an error only if an invalid `mix { }` row cannot be updated.
pub fn unmute_all_tracks_in_source(source: &str) -> Result<SurgicalEditResult, String> {
    let Some((rows, _)) = mix::get_mix_block_rows(source) else {
        return Ok(finalize_canonical_result(source, source.to_string()));
    };
    let muted_targets: Vec<String> = rows
        .into_iter()
        .filter(|r| r.is_muted())
        .map(|r| r.target)
        .collect();
    if muted_targets.is_empty() {
        return Ok(finalize_canonical_result(source, source.to_string()));
    }
    let mut working = source.to_string();
    let clear_mute = mix::TrackMixMutation::mute(false);
    for target in muted_targets {
        working = mix::update_mix_row(&working, &target, &clear_mute)?;
    }
    Ok(finalize_canonical_result(source, working))
}

/// Applies `color_hex` across multiple tracks in `mix { }` in one atomic edit.
///
/// # Errors
/// Returns an error if `track_ids` has no valid non-master tracks, `color_hex` is malformed,
/// or `mix { }` cannot be updated.
pub fn set_tracks_color_in_source(
    source: &str,
    track_ids: &[&str],
    color_hex: &str,
) -> Result<SurgicalEditResult, String> {
    if !is_valid_color_tag(color_hex) {
        return Err(format!("Invalid track color tag '{color_hex}'"));
    }
    let mut targets: Vec<String> = Vec::new();
    for raw in track_ids {
        let clean = sanitize_instrument_identifier(raw);
        if clean.is_empty() || MASTER_NAMES.iter().any(|m| m.eq_ignore_ascii_case(&clean)) {
            continue;
        }
        if !targets.iter().any(|t| t.eq_ignore_ascii_case(&clean)) {
            targets.push(clean);
        }
    }
    if targets.is_empty() {
        return Err(String::from(
            "At least one non-master track is required for set_tracks_color",
        ));
    }
    let mut working = source.to_string();
    let mutation = mix::TrackMixMutation::color(color_hex.trim());
    for target in &targets {
        working = mix::update_mix_row(&working, target, &mutation)?;
    }
    Ok(finalize_canonical_result(source, working))
}

/// Deletes multiple tracks and cleans up all cross-track references in one atomic edit,
/// dissolving any non-scoped-kit folder `Bus(...)` whose members were all deleted.
///
/// # Errors
/// Returns an error if `track_ids` contains no valid non-master track identifiers.
pub fn delete_tracks_in_source(
    source: &str,
    track_ids: &[&str],
) -> Result<SurgicalEditResult, String> {
    let mut targets: Vec<String> = Vec::new();
    for raw in track_ids {
        let trimmed = raw
            .trim()
            .trim_start_matches("tracks/")
            .trim_end_matches(".tona");
        let clean = sanitize_instrument_identifier(trimmed);
        if clean.is_empty() || MASTER_NAMES.iter().any(|m| m.eq_ignore_ascii_case(&clean)) {
            continue;
        }
        if !targets.iter().any(|t| t.eq_ignore_ascii_case(&clean)) {
            targets.push(clean);
        }
    }
    if targets.is_empty() {
        return Err(String::from(
            "At least one non-master track is required for delete_tracks",
        ));
    }

    let prior_folder_buses: Vec<String> = extract_track_groups(source, None)
        .into_iter()
        .filter(|g| !g.is_scoped_kit)
        .map(|g| g.bus_id)
        .collect();

    let mut working = source.to_string();
    for target in &targets {
        working = delete_track_in_source(&working, target);
    }

    working = dissolve_emptied_folder_buses_fixpoint(working, &prior_folder_buses);

    Ok(finalize_canonical_result(source, working))
}

fn next_unique_variation_slug(
    base_slug: &str,
    existing_lower: &[String],
    requested: Option<&str>,
) -> String {
    if let Some(req) = requested {
        let clean = sanitize_section_slug(req);
        if !clean.is_empty() && !existing_lower.iter().any(|s| s == &clean) {
            return clean;
        }
    }
    let stem = base_slug
        .rsplit_once('_')
        .filter(|(_, tail)| VARIATION_LETTERS.contains(tail))
        .map_or(base_slug, |(prefix, _)| prefix);
    for letter in VARIATION_LETTERS {
        let candidate = format!("{stem}_{letter}");
        if !existing_lower.iter().any(|s| s == &candidate) {
            return candidate;
        }
    }
    let mut num = 2usize;
    loop {
        let candidate = format!("{stem}_{num}");
        if !existing_lower.iter().any(|s| s == &candidate) {
            return candidate;
        }
        num += 1;
    }
}

fn format_section_length_token(duration_beats: f64, beats_per_bar: f64) -> String {
    let safe_bpb = if beats_per_bar > 0.0 {
        beats_per_bar
    } else {
        4.0
    };
    let bars = duration_beats / safe_bpb;
    let rounded_bars = bars.round();
    if (bars - rounded_bars).abs() < BEATS_EPSILON && rounded_bars >= 1.0 {
        let n = rounded_bars as usize;
        if n == 1 {
            String::from("1bar")
        } else {
            format!("{n}bars")
        }
    } else {
        let beats = duration_beats.round().max(1.0) as usize;
        if beats == 1 {
            String::from("1beat")
        } else {
            format!("{beats}beats")
        }
    }
}

fn line_end_after_byte(source: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(source.len());
    source[clamped..]
        .find('\n')
        .map_or(source.len(), |rel| clamped + rel)
}

fn insert_variation_into_song_block(source: &str, base_slug: &str, var_slug: &str) -> String {
    let Some(prog) = parse_program_fallback(source) else {
        return source.to_string();
    };
    let Some(sb) = prog.body.iter().find_map(|stmt| match stmt {
        Statement::Song(sb) => Some(sb),
        _ => None,
    }) else {
        return source.to_string();
    };
    let section_rows: Vec<&SongSectionRow> = sb
        .rows
        .iter()
        .filter_map(|r| match r {
            SongRow::Section(sr) => Some(sr),
            _ => None,
        })
        .collect();
    if section_rows.is_empty() {
        return source.to_string();
    }

    let matched_idx = section_rows.iter().rposition(|sr| {
        sr.section_name
            .trim_start_matches('#')
            .eq_ignore_ascii_case(base_slug)
    });
    let has_explicit_pos_after = matched_idx.is_some_and(|m_idx| {
        section_rows
            .get((m_idx + 1)..)
            .is_some_and(|tail| tail.iter().any(|sr| sr.pos.is_some()))
    });

    let anchor_row = match matched_idx {
        Some(m_idx) if !has_explicit_pos_after => section_rows.get(m_idx).copied(),
        _ => section_rows.last().copied(),
    };

    if let Some(sr) = anchor_row
        && let Some((_, row_end)) = sr.span
    {
        let insert_at = line_end_after_byte(source, row_end.saturating_sub(1));
        let mut out = String::with_capacity(source.len() + var_slug.len() + 12);
        out.push_str(&source[..insert_at]);
        out.push_str("\n    #");
        out.push_str(var_slug);
        out.push_str(&source[insert_at..]);
        return out;
    }

    let Some((song_start, song_end)) = find_song_block_span(source) else {
        return source.to_string();
    };
    let block = &source[song_start..song_end];
    let mut lines: Vec<String> = block.lines().map(String::from).collect();
    if lines.len() >= 2 {
        lines.insert(lines.len() - 1, format!("    #{var_slug}"));
    }
    let mut out = String::with_capacity(source.len() + var_slug.len() + 12);
    out.push_str(&source[..song_start]);
    out.push_str(&lines.join("\n"));
    out.push_str(&source[song_end..]);
    out
}

/// Creates an inherited section variation (`#<var> <len> < #<base> { }`, `SPEC.md` §12).
///
/// Inserts the variation immediately after `section_idx` and schedules `#<var>` after `#<base>` in
/// `song { }` when an explicit section schedule is present (or after the final section row when
/// subsequent section rows carry explicit bar numbers, preventing `SectionOverlap`).
///
/// # Errors
/// Returns an error if `source` fails to tokenize or `section_idx` is out of range.
pub fn create_section_variation_in_source(
    source: &str,
    section_idx: Option<usize>,
    new_name_opt: Option<&str>,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source)
        .tokenize()
        .map_err(|e| format!("Lexer error while creating section variation: {e}"))?;
    let (sections, _) = extract_sections_and_routing(source, &tokens);
    if sections.is_empty() {
        return Err(String::from(
            "No arrangement sections exist to create a variation from",
        ));
    }
    let target = match section_idx {
        Some(idx) => sections
            .get(idx)
            .ok_or_else(|| format!("Section index {idx} is out of range"))?,
        None => sections.first().ok_or_else(|| {
            String::from("No arrangement sections exist to create a variation from")
        })?,
    };

    let base_slug = sanitize_section_slug(&target.name);
    if base_slug.is_empty() {
        return Err(String::from("Base section has an empty identifier"));
    }
    let existing_lower: Vec<String> = sections
        .iter()
        .map(|s| sanitize_section_slug(&s.name))
        .collect();
    let var_slug = next_unique_variation_slug(&base_slug, &existing_lower, new_name_opt);
    let bpb = extract_source_beats_per_bar(source);
    let len_tok = format_section_length_token(target.duration_beats, bpb);

    let insert_at = target.statement_span.end_byte.min(source.len());
    let snippet = format!("\n\n#{var_slug} {len_tok} < #{base_slug} {{\n}}\n");
    let mut working = String::with_capacity(source.len() + snippet.len() + 24);
    working.push_str(&source[..insert_at]);
    working.push_str(&snippet);
    working.push_str(&source[insert_at..]);

    working = insert_variation_into_song_block(&working, &base_slug, &var_slug);
    Ok(finalize_canonical_result(source, working))
}
