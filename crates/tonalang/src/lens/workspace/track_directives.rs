//! Track-level and project-level top-level source mutations (`meter:`, `swing:`, markers, track CRUD).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::super::TonaDocumentLens;

/// Sanitizes an arbitrary display name into a valid lowercase `Tona` track identifier.
#[must_use]
pub fn sanitize_track_ident(raw: &str) -> String {
    let mut out: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        String::from("track")
    } else if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("t_{trimmed}")
    } else {
        String::from(trimmed)
    }
}

fn resolve_declared_track_ident(source: &str, raw: &str, slug: &str) -> Option<String> {
    for item in crate::workspace::ownership::segment_items(source).items {
        match item.kind {
            crate::workspace::ownership::ItemKind::Track { name, .. }
            | crate::workspace::ownership::ItemKind::Binding { name }
                if name.eq_ignore_ascii_case(raw) || name.eq_ignore_ascii_case(slug) =>
            {
                return Some(name);
            }
            _ => {}
        }
    }
    None
}

fn upsert_line_in_source(
    source: &str,
    prepend_when_missing: bool,
    matcher: impl Fn(&str) -> bool,
    new_line: String,
) -> String {
    let mut found = false;
    let mut lines: Vec<String> = source
        .lines()
        .map(|l| {
            if matcher(l) {
                found = true;
                new_line.clone()
            } else {
                String::from(l)
            }
        })
        .collect();
    if !found {
        lines.insert(if prepend_when_missing { 0 } else { lines.len() }, new_line);
    }
    format!("{}\n", lines.join("\n"))
}

/// Updates or inserts `meter: {numerator}/{denominator}` in `source`.
#[must_use]
pub fn update_time_signature_in_source(source: &str, numerator: u8, denominator: u8) -> String {
    let meter_line = format!("meter: {}/{}", numerator.max(1), denominator.max(1));
    let (mut found, mut bpm_line_idx) = (false, None);
    let mut lines: Vec<String> = source
        .lines()
        .enumerate()
        .map(|(idx, line)| {
            let t = line.trim_start();
            if !t.starts_with("//") {
                if ["meter:", "meter =", "time_signature:", "time_sig:"]
                    .iter()
                    .any(|p| t.starts_with(p))
                {
                    found = true;
                    return meter_line.clone();
                }
                if bpm_line_idx.is_none()
                    && ["bpm:", "bpm ", "bpm="].iter().any(|p| t.starts_with(p))
                {
                    bpm_line_idx = Some(idx);
                }
            }
            String::from(line)
        })
        .collect();
    if !found {
        lines.insert(bpm_line_idx.map_or(0, |i| i + 1), meter_line);
    }
    format!("{}\n", lines.join("\n"))
}

/// Removes `track_id` and its cross-track references while preserving sibling tracks,
/// sibling `mix {}` rows (stripping only send pairs to `track_id`), `Bus(...)` groups, and `live {}`.
#[must_use]
pub fn delete_track_in_source(source: &str, track_id: &str) -> String {
    use crate::workspace::lanes::delete_cleanup::{
        line_references_track_ident, strip_deleted_track_from_single_source,
    };

    let clean = track_id
        .trim()
        .trim_start_matches("tracks/")
        .trim_end_matches(".tona");
    if clean.is_empty() {
        return String::from(source);
    }
    let slug = sanitize_track_ident(clean);
    let resolved = resolve_declared_track_ident(source, clean, &slug);
    let target = resolved.as_deref().unwrap_or(clean);

    if let Some(ws) = match crate::workspace::lanes::explode_into_lane_files(source) {
        Ok(ws) => Some(ws),
        Err(err) => {
            tracing::debug!(error = %err, "delete_track_in_source fell back to single-source strip");
            None
        }
    } {
        let deleted = crate::workspace::lanes::delete_lane(&ws, target).or_else(|primary_err| {
            tracing::debug!(error = %primary_err, "Retrying delete_lane with sanitized slug");
            crate::workspace::lanes::delete_lane(&ws, &slug)
        });
        match deleted {
            Ok(updated_ws) => return crate::workspace::lanes::join_lane_files(&updated_ws),
            Err(err) => {
                tracing::debug!(track = %target, error = %err, "delete_lane fell back to single-source strip");
            }
        }
    }

    match strip_deleted_track_from_single_source(source, target) {
        Ok(stripped) if stripped != source => return stripped,
        Ok(_) if !slug.eq_ignore_ascii_case(target) => {
            match strip_deleted_track_from_single_source(source, &slug) {
                Ok(stripped) => return stripped,
                Err(err) => {
                    tracing::debug!(track = %slug, error = %err, "Slug single-source delete fell back to token line filter");
                }
            }
        }
        Ok(unchanged) => return unchanged,
        Err(err) => {
            tracing::debug!(track = %target, error = %err, "Single-source delete fell back to token line filter");
        }
    }

    let filtered: Vec<&str> = source
        .lines()
        .filter(|line| {
            let code_part = line.split("//").next().unwrap_or(line);
            let opens = code_part.chars().filter(|&c| c == '{').count();
            let closes = code_part.chars().filter(|&c| c == '}').count();
            opens != closes
                || !(line_references_track_ident(code_part, target)
                    || line_references_track_ident(code_part, &slug))
        })
        .collect();
    format!("{}\n", filtered.join("\n"))
}

/// Renames lexer-verified identifier references of `track_id` to `new_name` in `source`.
///
/// Never mutates string literals (`"kick.wav"`), non-mix parameter keys (`delay:`), or `.method()`
/// names, and leaves `source` unchanged if `new_name` collides with an existing track/binding.
#[must_use]
pub fn rename_track_in_source(source: &str, track_id: &str, new_name: &str) -> String {
    use crate::workspace::{
        lanes::delete_cleanup::{
            is_rename_target_available_in_source, rewrite_identifier_in_source,
        },
        manifest::DEFAULT_MASTER_SOURCE,
        ownership::LaneWorkspaceError,
    };

    let clean_old = track_id
        .trim()
        .trim_start_matches("tracks/")
        .trim_end_matches(".tona");
    let clean_new = sanitize_track_ident(new_name);
    if clean_old.is_empty() || clean_new.is_empty() || clean_old.eq_ignore_ascii_case(&clean_new) {
        return String::from(source);
    }
    let old_slug = sanitize_track_ident(clean_old);
    let resolved_old = resolve_declared_track_ident(source, clean_old, &old_slug);
    let target_old = resolved_old.as_deref().unwrap_or(clean_old);

    if !is_rename_target_available_in_source(source, target_old, &clean_new) {
        tracing::debug!(
            old = %target_old,
            new = %clean_new,
            "Rejecting rename_track_in_source: target name invalid or collides with existing binding"
        );
        return String::from(source);
    }

    if let Some(ws) = match crate::workspace::lanes::explode_into_lane_files(source) {
        Ok(ws) => Some(ws),
        Err(err) => {
            tracing::debug!(error = %err, "rename_track_in_source fell back to lexer token rewrite");
            None
        }
    } {
        let renamed = crate::workspace::lanes::rename_lane(&ws, target_old, &clean_new).or_else(
            |primary_err| match primary_err {
                LaneWorkspaceError::TrackExists(_) | LaneWorkspaceError::InvalidTrackName(_) => {
                    Err(primary_err)
                }
                other => {
                    tracing::debug!(error = %other, "Retrying rename_lane with sanitized slug");
                    crate::workspace::lanes::rename_lane(&ws, &old_slug, &clean_new)
                }
            },
        );
        match renamed {
            Ok(updated_ws) => return crate::workspace::lanes::join_lane_files(&updated_ws),
            Err(LaneWorkspaceError::TrackExists(_) | LaneWorkspaceError::InvalidTrackName(_)) => {
                return String::from(source);
            }
            Err(err) => {
                tracing::debug!(track = %target_old, error = %err, "rename_lane fell back to lexer token rewrite");
            }
        }
    }

    let was_canonical = crate::formatter::format_script(source) == source;
    match rewrite_identifier_in_source(DEFAULT_MASTER_SOURCE, source, target_old, &clean_new) {
        Ok(step1) => {
            let rewritten = if old_slug == target_old {
                step1
            } else {
                match rewrite_identifier_in_source(
                    DEFAULT_MASTER_SOURCE,
                    &step1,
                    &old_slug,
                    &clean_new,
                ) {
                    Ok(step2) => step2,
                    Err(err) => {
                        tracing::debug!(error = %err, "Slug token rename failed; retaining primary rewrite");
                        step1
                    }
                }
            };
            if was_canonical {
                crate::formatter::format_script(&rewritten)
            } else {
                rewritten
            }
        }
        Err(err) => {
            tracing::debug!(track = %target_old, error = %err, "Lexer token rename failed; retaining source");
            String::from(source)
        }
    }
}

/// Spawns `<track_id>_copy` in `source` using the source track's module type.
///
/// # Errors
/// Returns an error if spawning the duplicate instrument fails.
pub fn duplicate_track_in_source(
    source: &str,
    track_id: &str,
    lens: &TonaDocumentLens,
) -> Result<String, String> {
    let clean = sanitize_track_ident(track_id);
    let inst = lens.instruments.iter().find(|i| {
        i.instrument_id.eq_ignore_ascii_case(track_id.trim())
            || i.instrument_id.eq_ignore_ascii_case(&clean)
    });
    let base_id = inst.map_or(clean.as_str(), |i| i.instrument_id.as_str());
    let module_type = inst
        .map(|i| i.module_type.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("PolySynth");
    let copy_id = format!("{base_id}_copy");
    if let Some(ws) = match crate::workspace::lanes::explode_into_lane_files(source) {
        Ok(ws) => Some(ws),
        Err(err) => {
            tracing::debug!(error = %err, "duplicate_track_in_source fell back to spawn_instrument");
            None
        }
    } && ws
        .lanes
        .iter()
        .any(|l| l.track.eq_ignore_ascii_case(base_id))
    {
        const DEFAULT_DUPLICATED_DRUM_CTOR: &str = "Drum(#kick)";
        let ctor = if module_type.eq_ignore_ascii_case("Drum") {
            String::from(DEFAULT_DUPLICATED_DRUM_CTOR)
        } else {
            format!("{module_type}(waveform: #saw)")
        };
        match crate::workspace::lanes::add_lane(&ws, &copy_id, &ctor) {
            Ok(updated_ws) => return Ok(crate::workspace::lanes::join_lane_files(&updated_ws)),
            Err(err) => {
                tracing::debug!(copy_id = %copy_id, error = %err, "add_lane fell back to spawn_instrument");
            }
        }
    }
    crate::lens::spawn_instrument_in_script(source, &copy_id, module_type).map(|r| r.new_source)
}

/// Reorders top-level track declaration lines in `source`.
#[must_use]
pub fn reorder_track_in_source(
    source: &str,
    track_id: &str,
    new_index: usize,
    direction: Option<i32>,
) -> String {
    let clean = sanitize_track_ident(track_id);
    if let Some(ws) = match crate::workspace::lanes::explode_into_lane_files(source) {
        Ok(ws) => Some(ws),
        Err(err) => {
            tracing::debug!(error = %err, "reorder_track_in_source fell back to declaration slot reorder");
            None
        }
    } && ws.lanes.len() >= 2
        && let Some(from_idx) = ws.lanes.iter().position(|l| {
            l.track.eq_ignore_ascii_case(track_id.trim()) || l.track.eq_ignore_ascii_case(&clean)
        })
    {
        let to_idx = direction.map_or_else(
            || new_index.min(ws.lanes.len() - 1),
            |dir| (from_idx as isize + dir as isize).clamp(0, ws.lanes.len() as isize - 1) as usize,
        );
        if from_idx == to_idx {
            return String::from(source);
        }
        let mut order: Vec<String> = ws.lanes.iter().map(|l| l.track.clone()).collect();
        let moved = order.remove(from_idx);
        order.insert(to_idx, moved);
        match crate::workspace::lanes::reorder_lanes(&ws, &order) {
            Ok(reordered_ws) => return crate::workspace::lanes::join_lane_files(&reordered_ws),
            Err(err) => {
                tracing::debug!(error = %err, "reorder_lanes fell back to declaration slot reorder");
            }
        }
    }
    let mut lines: Vec<String> = source.lines().map(String::from).collect();
    let mut decl_slots: Vec<(usize, String, String)> = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") || trimmed.starts_with('#') {
            continue;
        }
        let body = trimmed
            .strip_prefix("let ")
            .map_or(trimmed, str::trim_start);
        if let Some((lhs, rhs)) = body.split_once('=')
            && !rhs.trim_start().starts_with('=')
            && !rhs.trim_start().starts_with('>')
            && lhs
                .trim()
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            decl_slots.push((idx, lhs.trim().to_string(), line.clone()));
        }
    }
    let Some(from_idx) = (decl_slots.len() >= 2)
        .then(|| {
            decl_slots.iter().position(|(_, id, _)| {
                id.eq_ignore_ascii_case(track_id.trim()) || id.eq_ignore_ascii_case(&clean)
            })
        })
        .flatten()
    else {
        return String::from(source);
    };
    let to_idx = direction.map_or_else(
        || new_index.min(decl_slots.len() - 1),
        |dir| (from_idx as isize + dir as isize).clamp(0, decl_slots.len() as isize - 1) as usize,
    );
    if from_idx == to_idx {
        return String::from(source);
    }
    let mut reordered: Vec<String> = decl_slots.iter().map(|(_, _, l)| l.clone()).collect();
    let moved = reordered.remove(from_idx);
    reordered.insert(to_idx, moved);
    for ((line_idx, _, _), new_line) in decl_slots.iter().zip(reordered) {
        lines[*line_idx] = new_line;
    }
    format!("{}\n", lines.join("\n"))
}

/// Upserts `marker <pos> "<label>"` inside `song { ... }` in `source` (SPEC.md §13.4, §19).
#[must_use]
pub fn upsert_marker_in_source(source: &str, position_beats: f64, label: &str) -> String {
    upsert_marker_with_previous_in_source(source, position_beats, label, None, None)
}

/// Upserts or moves/renames `marker <pos> "<label>"` inside `song { ... }` in `source`, matching
/// `old_position_beats` / `old_label` when provided and threading piecewise `LensMeterMap`.
#[must_use]
pub fn upsert_marker_with_previous_in_source(
    source: &str,
    position_beats: f64,
    label: &str,
    old_position_beats: Option<f64>,
    old_label: Option<&str>,
) -> String {
    let beat = position_beats.max(0.0);
    let default_bpb = super::song_mutations::extract_source_beats_per_bar(source).max(0.25);
    let lens = super::super::extract_document_lens(source);
    let mut working = String::from(source);
    if super::song_mutations::find_song_block_span(&working).is_none() {
        working = super::song_mutations::materialize_default_song_block(&working, &lens);
    }
    if let Some((song_start, song_end)) = super::song_mutations::find_song_block_span(&working) {
        match crate::parse_script(&working) {
            Ok(prog) => {
                if let Some(mut sb) = prog.body.into_iter().find_map(|s| match s {
                    crate::types::ast::Statement::Song(b) => Some(b),
                    _ => None,
                }) {
                    let meter_map =
                        super::song_mutations::LensMeterMap::from_rows(&sb.rows, default_bpb);
                    let pos = meter_map.beats_to_song_time_pos(beat);
                    let clean_label = if label.trim().is_empty() {
                        format!("Cue {}", pos.bar)
                    } else {
                        String::from(label.trim())
                    };
                    let clean_old_lbl = old_label.map(str::trim).filter(|s| !s.is_empty());
                    let old_beat = old_position_beats.map(|b| b.max(0.0));

                    if let Some(crate::ast::SongRow::Marker(existing)) =
                        sb.rows.iter_mut().find(|r| match r {
                            crate::ast::SongRow::Marker(m) => {
                                let m_beats = meter_map.pos_to_beats(&m.pos);
                                if let Some(ob) = old_beat
                                    && (m_beats - ob).abs() < 0.05
                                {
                                    return true;
                                }
                                if let Some(ol) = clean_old_lbl
                                    && m.label.eq_ignore_ascii_case(ol)
                                {
                                    return true;
                                }
                                m.label.eq_ignore_ascii_case(&clean_label)
                                    || (m_beats - beat).abs() < 0.05
                            }
                            _ => false,
                        })
                    {
                        existing.pos = pos;
                        existing.label = clean_label;
                    } else {
                        sb.rows
                            .push(crate::ast::SongRow::Marker(crate::ast::SongMarkerRow {
                                pos,
                                label: clean_label,
                                loc: crate::types::SourceLocation::default(),
                                span: None,
                            }));
                    }
                    working.replace_range(
                        song_start..song_end,
                        &super::song_mutations::format_song_block_content(&sb.rows),
                    );
                    return crate::formatter::format_script(&working);
                }
            }
            Err(diags) => {
                tracing::debug!(
                    diagnostic_count = diags.len(),
                    "Failed parsing working script while upserting song marker"
                );
            }
        }
    }
    crate::formatter::format_script(&working)
}

/// Removes matching `marker <pos> "<label>"` rows inside `song { ... }` from `source`.
#[must_use]
pub fn delete_marker_in_source(
    source: &str,
    position_beats: Option<f64>,
    label: Option<&str>,
) -> String {
    let clean_lbl = label.map(str::trim).filter(|s| !s.is_empty());
    let target_beats = position_beats.map(|b| b.max(0.0));
    let default_bpb = super::song_mutations::extract_source_beats_per_bar(source).max(0.25);
    if let Some((song_start, song_end)) = super::song_mutations::find_song_block_span(source) {
        match crate::parse_script(source) {
            Ok(prog) => {
                if let Some(mut sb) = prog.body.into_iter().find_map(|s| match s {
                    crate::types::ast::Statement::Song(b) => Some(b),
                    _ => None,
                }) {
                    let meter_map =
                        super::song_mutations::LensMeterMap::from_rows(&sb.rows, default_bpb);
                    sb.rows.retain(|r| match r {
                        crate::ast::SongRow::Marker(m) => {
                            let m_beats = meter_map.pos_to_beats(&m.pos);
                            match (clean_lbl, target_beats) {
                                (Some(lbl), Some(b)) => {
                                    !(m.label.eq_ignore_ascii_case(lbl)
                                        || (m_beats - b).abs() < 0.05)
                                }
                                (Some(lbl), None) => !m.label.eq_ignore_ascii_case(lbl),
                                (None, Some(b)) => (m_beats - b).abs() >= 0.05,
                                (None, None) => false,
                            }
                        }
                        _ => true,
                    });
                    let mut working = String::from(source);
                    working.replace_range(
                        song_start..song_end,
                        &super::song_mutations::format_song_block_content(&sb.rows),
                    );
                    return crate::formatter::format_script(&working);
                }
            }
            Err(diags) => {
                tracing::debug!(
                    diagnostic_count = diags.len(),
                    "Failed parsing script while deleting song marker"
                );
            }
        }
    }
    let filtered: Vec<&str> = source
        .lines()
        .filter(|l| !l.trim().starts_with("// marker:"))
        .collect();
    crate::formatter::format_script(&format!("{}\n", filtered.join("\n")))
}

/// Strongly-typed per-track collaborative role lock parsed from `// role_lock: <track_id> <role>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackRoleLockDirective {
    pub track_id: String,
    pub role: String,
}

/// Parses all `// role_lock: <track_id> <role>` directives in `source`, with later directives
/// overriding earlier ones for the same `track_id`.
#[must_use]
pub fn parse_track_role_locks(source: &str) -> Vec<TrackRoleLockDirective> {
    let mut directives: Vec<TrackRoleLockDirective> = Vec::new();
    for line in source.lines() {
        let Some(after_slashes) = line.trim_start().strip_prefix("//") else {
            continue;
        };
        let Some(rest) = after_slashes.trim_start().strip_prefix("role_lock:") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let Some(raw_tid) = parts.next() else {
            continue;
        };
        let Some(raw_role) = parts.next() else {
            continue;
        };
        let clean_tid = raw_tid
            .trim()
            .trim_start_matches("tracks/")
            .trim_end_matches(".tona");
        if clean_tid.is_empty() || raw_role.trim().is_empty() {
            continue;
        }
        let slug = sanitize_track_ident(clean_tid);
        if let Some(existing) = directives.iter_mut().find(|d| {
            d.track_id.eq_ignore_ascii_case(clean_tid)
                || sanitize_track_ident(&d.track_id).eq_ignore_ascii_case(&slug)
        }) {
            existing.track_id = String::from(clean_tid);
            existing.role = String::from(raw_role.trim());
        } else {
            directives.push(TrackRoleLockDirective {
                track_id: String::from(clean_tid),
                role: String::from(raw_role.trim()),
            });
        }
    }
    directives
}

/// Looks up the active role lock string for `track_id` in `locks`.
#[must_use]
pub fn track_role_lock_for<'a>(
    locks: &'a [TrackRoleLockDirective],
    track_id: &str,
) -> Option<&'a str> {
    let clean = track_id
        .trim()
        .trim_start_matches("tracks/")
        .trim_end_matches(".tona");
    if clean.is_empty() {
        return None;
    }
    let slug = sanitize_track_ident(clean);
    locks
        .iter()
        .find(|d| {
            d.track_id.eq_ignore_ascii_case(clean)
                || sanitize_track_ident(&d.track_id).eq_ignore_ascii_case(&slug)
        })
        .map(|d| d.role.as_str())
}

/// Upserts `// role_lock: {track_id} {role}` in `source`.
#[must_use]
pub fn set_track_role_lock_in_source(source: &str, track_id: &str, role: &str) -> String {
    let tid = track_id.trim();
    if tid.is_empty() {
        return String::from(source);
    }
    let r = if role.trim().is_empty() {
        "anyone"
    } else {
        role.trim()
    };
    upsert_line_in_source(
        source,
        false,
        |l| {
            l.trim_start()
                .strip_prefix("// role_lock:")
                .and_then(|rest| rest.split_whitespace().next())
                .is_some_and(|tok| tok.eq_ignore_ascii_case(tid))
        },
        format!("// role_lock: {tid} {r}"),
    )
}

/// Upserts `swing: <0..1>` in `source` (SPEC.md §4).
#[must_use]
pub fn set_project_swing_in_source(source: &str, swing_pct: f64) -> String {
    let norm = if swing_pct > 1.0 {
        (swing_pct / 100.0).clamp(0.0, 1.0)
    } else {
        swing_pct.clamp(0.0, 1.0)
    };
    let clean = super::super::values::format_clean_number((norm * 100.0).round() / 100.0);
    upsert_line_in_source(
        source,
        true,
        |l| l.trim_start().starts_with("swing:"),
        format!("swing: {clean}"),
    )
}

/// Upserts `limiter_ceiling: {ceiling_db:.1}db` in `source`, preserving indentation and any
/// trailing comma when updating a `MasterBus(...)` named argument line.
#[must_use]
pub fn set_master_limiter_in_source(source: &str, ceiling_db: f64) -> String {
    let clean = super::super::values::format_clean_number(ceiling_db.clamp(-24.0, 0.0));
    let mut replaced = false;
    let mut out_lines: Vec<String> = Vec::new();
    for line in source.lines() {
        let trimmed_start = line.trim_start();
        if !replaced
            && trimmed_start
                .to_ascii_lowercase()
                .starts_with("limiter_ceiling:")
        {
            let indent_len = line.len() - trimmed_start.len();
            let indent = &line[..indent_len];
            let has_trailing_comma = trimmed_start.trim_end().ends_with(',');
            let suffix = if has_trailing_comma { "," } else { "" };
            out_lines.push(format!("{indent}limiter_ceiling: {clean}db{suffix}"));
            replaced = true;
        } else {
            out_lines.push(String::from(line));
        }
    }
    if replaced {
        let mut joined = out_lines.join("\n");
        if source.ends_with('\n') {
            joined.push('\n');
        }
        return joined;
    }
    upsert_line_in_source(
        source,
        false,
        |l| {
            l.trim_start()
                .to_ascii_lowercase()
                .starts_with("limiter_ceiling:")
        },
        format!("limiter_ceiling: {clean}db"),
    )
}

/// Strongly-typed sampler loop and fade bounds parsed from
/// `// sampler_bounds: <id> loop=<start>..<end> fade=<in>..<out>`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SamplerBoundsDirective {
    pub loop_start: f64,
    pub loop_end: f64,
    pub fade_in: f64,
    pub fade_out: f64,
}

fn parse_f64_dot_dot_pair(raw: &str) -> Option<(f64, f64)> {
    let (lhs, rhs) = raw.split_once("..")?;
    let a = lhs
        .trim()
        .parse::<f64>()
        .map_or(None, |v| v.is_finite().then_some(v))?;
    let b = rhs
        .trim()
        .parse::<f64>()
        .map_or(None, |v| v.is_finite().then_some(v))?;
    Some((a, b))
}

/// Parses all `// sampler_bounds: <id> loop=<start>..<end> fade=<in>..<out>` directives in `source`,
/// with later directives overriding earlier ones for the same instrument identifier.
#[must_use]
pub fn parse_sampler_bounds_directives(source: &str) -> Vec<(String, SamplerBoundsDirective)> {
    let mut directives: Vec<(String, SamplerBoundsDirective)> = Vec::new();
    for line in source.lines() {
        let Some(after_slashes) = line.trim_start().strip_prefix("//") else {
            continue;
        };
        let Some(rest) = after_slashes.trim_start().strip_prefix("sampler_bounds:") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let Some(raw_id) = parts.next() else {
            continue;
        };
        let id = raw_id.trim();
        if id.is_empty() {
            continue;
        }
        let mut loop_pair: Option<(f64, f64)> = None;
        let mut fade_pair: (f64, f64) = (0.0, 0.0);
        for tok in parts {
            if let Some(loop_str) = tok.strip_prefix("loop=") {
                loop_pair = parse_f64_dot_dot_pair(loop_str);
            } else if let Some(fade_str) = tok.strip_prefix("fade=")
                && let Some(parsed_fade) = parse_f64_dot_dot_pair(fade_str)
            {
                fade_pair = parsed_fade;
            }
        }
        let Some((loop_start, loop_end)) = loop_pair else {
            continue;
        };
        let directive = SamplerBoundsDirective {
            loop_start,
            loop_end,
            fade_in: fade_pair.0,
            fade_out: fade_pair.1,
        };
        if let Some(existing) = directives
            .iter_mut()
            .find(|(existing_id, _)| existing_id.eq_ignore_ascii_case(id))
        {
            existing.0 = String::from(id);
            existing.1 = directive;
        } else {
            directives.push((String::from(id), directive));
        }
    }
    directives
}

/// Upserts `// sampler_bounds: {instrument_id} loop={loop_start:.2}..{loop_end:.2} fade={fade_in:.2}..{fade_out:.2}` in `source`.
#[must_use]
pub fn set_sampler_bounds_in_source(
    source: &str,
    instrument_id: &str,
    loop_start: f64,
    loop_end: f64,
    fade_in: f64,
    fade_out: f64,
) -> String {
    let id = instrument_id.trim();
    if id.is_empty() {
        return String::from(source);
    }
    upsert_line_in_source(
        source,
        false,
        |l| {
            l.trim_start()
                .strip_prefix("// sampler_bounds:")
                .and_then(|rest| rest.split_whitespace().next())
                .is_some_and(|tok| tok.eq_ignore_ascii_case(id))
        },
        format!(
            "// sampler_bounds: {id} loop={loop_start:.2}..{loop_end:.2} fade={fade_in:.2}..{fade_out:.2}"
        ),
    )
}

const DEFAULT_VIDEO_OUT_SCENE_TAG: &str = "#cyberpunk_spectrum";
const DEFAULT_SHADER_THEME_TAG: &str = "#cyberpunk";

/// Canonical `VideoOut` shader parameter names ordered by `VideoOutNode` uniform index (`0..20`).
pub const VIDEO_OUT_SHADER_PARAM_NAMES: [&str; 20] = [
    "bloom",
    "kaleidoscope",
    "reactivity",
    "camera_shake",
    "zoom",
    "rotation",
    "spectrum_mode",
    "scope_mode",
    "color_theme",
    "hue_shift",
    "aberration",
    "vignette",
    "mirror_mode",
    "speed",
    "contrast",
    "strobe",
    "morph",
    "target_scene",
    "scene_mix",
    "transition_mode",
];

fn resolve_video_shader_kwarg_name(
    param_name: Option<&str>,
    param_index: usize,
) -> Option<&'static str> {
    if let Some(raw) = param_name.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = raw.to_ascii_lowercase();
        let canonical = match lower.as_str() {
            "bloom" | "bloom_intensity" | "glow" => Some("bloom"),
            "kaleidoscope" | "kaleido" => Some("kaleidoscope"),
            "reactivity" => Some("reactivity"),
            "camera_shake" | "shake" => Some("camera_shake"),
            "zoom" => Some("zoom"),
            "rotation" => Some("rotation"),
            "spectrum_mode" | "spectrum" => Some("spectrum_mode"),
            "scope_mode" | "scope" => Some("scope_mode"),
            "color_theme" | "theme" => Some("color_theme"),
            "hue_shift" | "hue" => Some("hue_shift"),
            "aberration" => Some("aberration"),
            "vignette" => Some("vignette"),
            "mirror_mode" | "mirror" => Some("mirror_mode"),
            "speed" => Some("speed"),
            "contrast" => Some("contrast"),
            "strobe" => Some("strobe"),
            "morph" | "shape_morph" | "geometry_morph" => Some("morph"),
            "target_scene" | "scene_b" | "morph_target" => Some("target_scene"),
            "scene_mix" | "crossfade" => Some("scene_mix"),
            "transition_mode" | "transition" => Some("transition_mode"),
            _ => None,
        };
        if canonical.is_some() {
            return canonical;
        }
    }
    VIDEO_OUT_SHADER_PARAM_NAMES.get(param_index).copied()
}

fn format_video_shader_kwarg_value(param_key: &str, value: f64) -> String {
    let safe = if value.is_finite() { value } else { 0.0 };
    let clamped = match param_key {
        "kaleidoscope" => safe.clamp(1.0, 24.0),
        "hue_shift" => safe.clamp(-1.0, 1.0),
        "rotation" => safe.clamp(-core::f64::consts::TAU, core::f64::consts::TAU),
        "zoom" | "speed" | "contrast" => safe.clamp(0.0, 4.0),
        "bloom" | "reactivity" | "camera_shake" | "aberration" => safe.clamp(0.0, 2.0),
        _ => safe.clamp(0.0, 1.0),
    };
    format!("{clamped:.2}")
}

/// Surgically updates a single shader parameter kwarg on the existing `VideoOut(...)` track.
///
/// Preserves the variable name (`stage` or `video`), `scene:`, spectrum/scope/mirror modes, and
/// all sibling kwargs (`bloom`, `kaleidoscope`, `reactivity`, `zoom`, `aberration`, `strobe`).
/// Inserts a canonical `video = VideoOut(...)` declaration only when none exists yet.
#[must_use]
pub fn set_video_shader_param_in_source(
    source: &str,
    theme: Option<&str>,
    param_index: usize,
    value: f64,
) -> String {
    set_video_shader_named_param_in_source(source, None, None, theme, None, param_index, value)
}

/// Surgically updates a single `VideoOut(...)` shader parameter with optional preferred `var_name`,
/// explicit `param_name`, and optional `scene`/`theme` tags.
#[must_use]
pub fn set_video_shader_named_param_in_source(
    source: &str,
    preferred_var: Option<&str>,
    scene: Option<&str>,
    theme: Option<&str>,
    param_name: Option<&str>,
    param_index: usize,
    value: f64,
) -> String {
    let format_tag = |opt: Option<&str>| -> Option<String> {
        let raw = opt?.trim().trim_start_matches('#');
        (!raw.is_empty()).then(|| format!("#{raw}"))
    };
    let scene_opt = format_tag(scene);
    let theme_opt = format_tag(theme);
    let target_key = resolve_video_shader_kwarg_name(param_name, param_index);

    let mut updates: Vec<(&str, String)> = Vec::new();
    if let Some(ref sc) = scene_opt {
        updates.push(("scene", sc.clone()));
    }
    if let Some(ref th) = theme_opt {
        updates.push(("color_theme", th.clone()));
    }
    if let Some(key) = target_key
        && !matches!(
            key,
            "color_theme"
                | "spectrum_mode"
                | "scope_mode"
                | "mirror_mode"
                | "target_scene"
                | "transition_mode"
        )
    {
        updates.push((key, format_video_shader_kwarg_value(key, value)));
    }

    if let Some(patched) =
        crate::lens::track_stems::params_sample_surgical::upsert_video_out_kwargs_in_source(
            source,
            preferred_var,
            &updates,
        )
    {
        return patched;
    }

    let var_ident = preferred_var
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| String::from("video"), sanitize_track_ident);
    let resolved_scene = scene_opt.unwrap_or_else(|| String::from(DEFAULT_VIDEO_OUT_SCENE_TAG));
    let resolved_theme = theme_opt.unwrap_or_else(|| String::from(DEFAULT_SHADER_THEME_TAG));
    let mut args = alloc::vec![
        format!("scene: {resolved_scene}"),
        format!("color_theme: {resolved_theme}"),
    ];
    if let Some(key) = target_key
        && !matches!(
            key,
            "color_theme"
                | "spectrum_mode"
                | "scope_mode"
                | "mirror_mode"
                | "target_scene"
                | "transition_mode"
        )
    {
        args.push(format!(
            "{key}: {}",
            format_video_shader_kwarg_value(key, value)
        ));
    }
    let stmt = format!("{var_ident} = VideoOut({})", args.join(", "));
    let inserted =
        crate::lens::track_stems::params::insert_top_level_declaration_before_blocks(source, &stmt);
    crate::formatter::format_script(&inserted)
}
