//! Workspace lane recomposition, candidate compilation, AST summarization, and diff helpers.

use std::collections::BTreeMap;

use super::{ProposedEditRejection, WorkspaceFileAstSummary};
use crate::{
    ast::{SongRow, Statement},
    compile,
    lens::extract_document_lens,
    parse_script,
    types::{Diagnostic, constants::SEVERITY_ERROR},
    workspace::TonaWorkspace,
};

/// Recomposes `main.tona` across `files` (with an optional `(patched_path, patched_source)` override)
/// via [`crate::workspace::lanes::join_lane_files`].
#[must_use]
pub fn recompose_main_vs_from_workspace_files(
    files: &BTreeMap<String, String>,
    patched_override: Option<(&str, &str)>,
) -> String {
    let mut effective = files.clone();
    if let Some((p, s)) = patched_override {
        effective.insert(p.to_string(), s.to_string());
    }
    let main_source = effective
        .get("main.tona")
        .cloned()
        .unwrap_or_else(String::new);
    let track_entries: Vec<(String, String, String)> = effective
        .iter()
        .filter(|(k, _)| k.as_str() != "main.tona")
        .map(|(k, v)| {
            let track = k
                .trim_start_matches("tracks/")
                .trim_end_matches(".tona")
                .to_string();
            let path = if k.starts_with("tracks/") {
                k.clone()
            } else {
                format!("tracks/{track}.tona")
            };
            (track, path, v.clone())
        })
        .collect();

    if track_entries.is_empty() {
        return main_source;
    }

    let discovered = crate::workspace::discover_tracks_from_main_imports(&main_source);
    if !discovered.is_empty() {
        let mut lanes: Vec<crate::workspace::lanes::LaneFile> =
            Vec::with_capacity(track_entries.len());
        let mut used: Vec<String> = Vec::new();
        for (imp_path, imp_id) in &discovered {
            let imp_stem = imp_path
                .trim_start_matches("tracks/")
                .trim_end_matches(".tona");
            if let Some((track, path, src)) = track_entries
                .iter()
                .find(|(t, p, _)| p == imp_path || t == imp_id || t == imp_stem)
            {
                used.push(path.clone());
                lanes.push(crate::workspace::lanes::LaneFile {
                    track: track.clone(),
                    path: path.clone(),
                    source: src.clone(),
                });
            }
        }
        for (track, path, src) in &track_entries {
            if !used.contains(path) {
                lanes.push(crate::workspace::lanes::LaneFile {
                    track: track.clone(),
                    path: path.clone(),
                    source: src.clone(),
                });
            }
        }
        let lane_ws = crate::workspace::lanes::LaneWorkspace { main_source, lanes };
        return crate::workspace::lanes::join_lane_files(&lane_ws);
    }

    if let Some(("main.tona", main_override)) = patched_override {
        return main_override.to_string();
    }

    if !extract_document_lens(&main_source).instruments.is_empty() {
        return match crate::workspace::lanes::explode_into_lane_files(&main_source) {
            Ok(mut lane_ws) => {
                if let Some((patched_path, patched_src)) = patched_override {
                    let target_track = patched_path
                        .trim_start_matches("tracks/")
                        .trim_end_matches(".tona");
                    if let Some(existing) =
                        lane_ws.lanes.iter_mut().find(|l| l.track == target_track)
                    {
                        existing.source = patched_src.to_string();
                    } else {
                        lane_ws.lanes.push(crate::workspace::lanes::LaneFile {
                            track: target_track.to_string(),
                            path: format!("tracks/{target_track}.tona"),
                            source: patched_src.to_string(),
                        });
                    }
                } else {
                    for (track, path, src) in &track_entries {
                        if let Some(existing) = lane_ws.lanes.iter_mut().find(|l| &l.track == track)
                        {
                            existing.source.clone_from(src);
                        } else {
                            lane_ws.lanes.push(crate::workspace::lanes::LaneFile {
                                track: track.clone(),
                                path: path.clone(),
                                source: src.clone(),
                            });
                        }
                    }
                }
                crate::workspace::lanes::join_lane_files(&lane_ws)
            }
            Err(err) => {
                tracing::debug!(error = %err, "Failed to explode main.tona into lanes; keeping main.tona");
                main_source
            }
        };
    }

    let lanes = track_entries
        .into_iter()
        .map(|(track, path, source)| crate::workspace::lanes::LaneFile {
            track,
            path,
            source,
        })
        .collect();
    let lane_ws = crate::workspace::lanes::LaneWorkspace { main_source, lanes };
    crate::workspace::lanes::join_lane_files(&lane_ws)
}

pub(super) fn compile_workspace_candidate(
    candidate_files: &BTreeMap<String, String>,
) -> crate::types::CompileResult {
    let main_source = candidate_files
        .get("main.tona")
        .cloned()
        .unwrap_or_else(String::new);
    let track_files: BTreeMap<String, String> = candidate_files
        .iter()
        .filter(|(k, _)| k.as_str() != "main.tona")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if track_files.is_empty() {
        compile(&main_source)
    } else if crate::workspace::discover_tracks_from_main_imports(&main_source).is_empty()
        && !extract_document_lens(&main_source).instruments.is_empty()
    {
        let joined = recompose_main_vs_from_workspace_files(candidate_files, None);
        compile(&joined)
    } else {
        TonaWorkspace::from_bare_sources(main_source, track_files).compile_full_workspace()
    }
}

pub(super) fn merge_error_diagnostics(
    primary: &[Diagnostic],
    secondary: &[Diagnostic],
) -> Vec<Diagnostic> {
    let mut out: Vec<Diagnostic> = primary
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .cloned()
        .collect();
    for d in secondary.iter().filter(|d| d.severity == SEVERITY_ERROR) {
        if !out
            .iter()
            .any(|e| e.line == d.line && e.message == d.message)
        {
            out.push(d.clone());
        }
    }
    out
}

pub(super) fn build_rejection(
    path: &str,
    base_rev: u64,
    current_rev: u64,
    diagnostics: Vec<Diagnostic>,
) -> ProposedEditRejection {
    let formatted: Vec<String> = diagnostics
        .iter()
        .map(|d| format!("line {}:{}: {}", d.line, d.column, d.message))
        .collect();
    ProposedEditRejection {
        path: path.to_string(),
        base_rev,
        current_rev,
        message: format!(
            "Compile check failed ({} error(s)): {}",
            diagnostics.len(),
            formatted.join("; ")
        ),
        diagnostics,
    }
}

pub(super) fn summarize_file_ast(source: &str) -> WorkspaceFileAstSummary {
    let lens = extract_document_lens(source);
    let tracks: Vec<String> = lens
        .instruments
        .iter()
        .map(|i| i.instrument_id.clone())
        .collect();
    let sections: Vec<String> = lens
        .sections
        .iter()
        .map(|s| {
            if s.name.starts_with('#') {
                s.name.clone()
            } else {
                format!("#{}", s.name)
            }
        })
        .collect();
    let mut blocks: Vec<String> = sections.iter().map(|s| format!("section {s}")).collect();
    let (mut has_song_block, mut has_mix_block, mut has_live_block) = (false, false, false);
    match parse_script(source) {
        Ok(program) => {
            for stmt in &program.body {
                match stmt {
                    Statement::Mix(_) => {
                        has_mix_block = true;
                        blocks.push("mix".to_string());
                    }
                    Statement::Song(_) => {
                        has_song_block = true;
                        blocks.push("song".to_string());
                    }
                    Statement::Live(_) => {
                        has_live_block = true;
                        blocks.push("live".to_string());
                    }
                    _ => {}
                }
            }
        }
        Err(diags) => {
            tracing::debug!(
                error_count = diags.len(),
                "Skipping block flags for unparseable file"
            );
        }
    }
    WorkspaceFileAstSummary {
        tracks,
        sections,
        blocks,
        has_song_block,
        has_mix_block,
        has_live_block,
    }
}

pub(super) fn format_song_row(source: &str, row: &SongRow) -> String {
    if let Some((start, end)) = row.span()
        && start < end
        && end <= source.len()
        && source.is_char_boundary(start)
        && source.is_char_boundary(end)
    {
        return source[start..end].trim().to_string();
    }
    match row {
        SongRow::Section(s) => {
            let pos = s.pos.as_ref().map_or_else(String::new, |p| format!("{p} "));
            let rep = if s.repeats > 1 {
                format!(" x{}", s.repeats)
            } else {
                String::new()
            };
            format!("{pos}#{}{rep}", s.section_name.trim_start_matches('#'))
        }
        SongRow::Track(t) => format!("{} {} {}", t.track, t.pos, t.content.display_str()),
        SongRow::Rest(r) => format!("{} {} _", r.track, r.pos),
        SongRow::Marker(m) => format!("marker {} \"{}\"", m.pos, m.label),
        SongRow::Loop(l) => format!("loop {}..{}", l.start, l.end),
        SongRow::Automation(a) => format!("{} ({} points)", a.target, a.points.len()),
    }
}

pub(super) fn apply_line_range_replacement(
    original: &str,
    start_line: usize,
    end_line: usize,
    replacement: &str,
) -> Result<String, String> {
    let orig_lines: Vec<&str> = original.lines().collect();
    let total = orig_lines.len();
    let max_existing = total.max(1);
    let valid_range = start_line >= 1
        && end_line >= start_line
        && ((start_line <= max_existing && end_line <= max_existing)
            || (start_line == total + 1 && end_line == total + 1));
    if !valid_range {
        return Err(format!(
            "start_line={start_line}, end_line={end_line} out of bounds for {total} lines"
        ));
    }
    if orig_lines.is_empty() {
        return Ok(replacement.to_string());
    }
    let s_idx = start_line - 1;
    let e_idx = end_line.min(total);
    let mut out_lines: Vec<&str> = Vec::with_capacity(total);
    out_lines.extend_from_slice(&orig_lines[..s_idx]);
    if !replacement.is_empty() {
        out_lines.extend(replacement.lines());
    }
    if e_idx < total {
        out_lines.extend_from_slice(&orig_lines[e_idx..]);
    }
    let mut joined = out_lines.join("\n");
    if original.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    Ok(joined)
}

pub(super) fn build_unified_diff(path: &str, before: &str, after: &str) -> String {
    let (b_lines, a_lines): (Vec<&str>, Vec<&str>) =
        (before.lines().collect(), after.lines().collect());
    let mut diff = format!(
        "--- a/{path}\n+++ b/{path}\n@@ -1,{} +1,{} @@\n",
        b_lines.len(),
        a_lines.len()
    );
    for idx in 0..b_lines.len().max(a_lines.len()) {
        match (b_lines.get(idx), a_lines.get(idx)) {
            (Some(&b), Some(&a)) if b == a => {
                diff.push(' ');
                diff.push_str(b);
                diff.push('\n');
            }
            (Some(&b), Some(&a)) => {
                diff.push('-');
                diff.push_str(b);
                diff.push_str("\n+");
                diff.push_str(a);
                diff.push('\n');
            }
            (Some(&b), None) => {
                diff.push('-');
                diff.push_str(b);
                diff.push('\n');
            }
            (None, Some(&a)) => {
                diff.push('+');
                diff.push_str(a);
                diff.push('\n');
            }
            (None, None) => {}
        }
    }
    diff
}
