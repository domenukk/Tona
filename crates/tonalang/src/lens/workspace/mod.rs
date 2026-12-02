//! Multi-File Direct-AST Workspace Lens & Surgical Patching (`TonaWorkspaceLens`).

pub mod batched_clip_ops;
pub mod song_mutations;
pub mod song_track_overlap;
pub mod track_directives;

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

pub use batched_clip_ops::{
    BatchedClipMutationOutcome, BatchedClipMutationSpec,
    apply_batched_song_clip_mutations_to_source,
};
use serde::{Deserialize, Serialize};
pub use song_mutations::*;
pub use track_directives::*;

use super::{
    ByteSpan, SurgicalEditResult, TonaDocumentLens, apply_surgical_replacement,
    extract_document_lens, values::format_clean_number,
};
use crate::{
    lexer::Lexer,
    types::{Diagnostic, Token, TokenType},
    workspace::ProjectManifest,
};

/// Reference to a specific byte span inside a project's track or master file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSpanRef {
    pub relative_path: String, // e.g. "tracks/01_drums.tona" or "main.tona"
    pub span: ByteSpan,
}

/// Unified multi-file workspace lens projecting all tracks and master bus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TonaWorkspaceLens {
    pub manifest: ProjectManifest,
    pub master_lens: TonaDocumentLens,
    pub track_lenses: BTreeMap<String, TonaDocumentLens>, // Keyed by track_id
    pub diagnostics: Vec<Diagnostic>,
}

impl TonaWorkspaceLens {
    /// Extracts a complete [`TonaWorkspaceLens`] from manifest and in-memory source buffers.
    #[must_use]
    pub fn extract(
        manifest: &ProjectManifest,
        master_source: &str,
        track_sources: &BTreeMap<String, String>,
    ) -> Self {
        let master_lens = extract_document_lens(master_source);
        let mut track_lenses = BTreeMap::new();
        let mut diagnostics = master_lens.diagnostics.clone();

        for track in &manifest.tracks {
            let src = track_sources.get(&track.id).map_or("", String::as_str);
            let lens = extract_document_lens(src);
            diagnostics.extend(lens.diagnostics.clone());
            track_lenses.insert(track.id.clone(), lens);
        }

        for (track_id, src) in track_sources {
            if !track_lenses.contains_key(track_id) {
                let lens = extract_document_lens(src);
                diagnostics.extend(lens.diagnostics.clone());
                track_lenses.insert(track_id.clone(), lens);
            }
        }

        Self {
            manifest: manifest.clone(),
            master_lens,
            track_lenses,
            diagnostics,
        }
    }

    /// Resolves a namespaced node identifier (e.g. `"bass__sub"` or `"sub"` in track `"bass"`) and
    /// `param_name` (e.g. `"cutoff"`) to its exact [`FileSpanRef`] (`Track S.2`).
    #[must_use]
    pub fn resolve_namespaced_param_span(
        &self,
        namespaced_node_id: &str,
        param_name: &str,
    ) -> Option<FileSpanRef> {
        let split_pair = namespaced_node_id
            .split_once("__")
            .or_else(|| namespaced_node_id.split_once('.'));

        if let Some((track_prefix, local_node_id)) = split_pair {
            let matched_track_id = self
                .track_lenses
                .keys()
                .find(|id| {
                    *id == track_prefix
                        || id.ends_with(track_prefix)
                        || track_prefix.ends_with(id.as_str())
                })
                .or_else(|| {
                    self.manifest
                        .tracks
                        .iter()
                        .find(|t| {
                            t.id == track_prefix
                                || t.source_file.contains(track_prefix)
                                || t.id.ends_with(track_prefix)
                        })
                        .map(|t| &t.id)
                })?;

            let lens = self.track_lenses.get(matched_track_id)?;
            let val_lens = lens
                .in_code_values
                .iter()
                .find(|v| {
                    v.param_name.eq_ignore_ascii_case(param_name)
                        && (v.owner_id == local_node_id || v.owner_id == namespaced_node_id)
                })
                .or_else(|| {
                    lens.in_code_values
                        .iter()
                        .find(|v| v.param_name.eq_ignore_ascii_case(param_name))
                })?;

            let relative_path = self
                .manifest
                .tracks
                .iter()
                .find(|t| &t.id == matched_track_id)
                .map_or_else(
                    || format!("tracks/{matched_track_id}.tona"),
                    |t| t.source_file.clone(),
                );

            return Some(FileSpanRef {
                relative_path,
                span: val_lens.span.clone(),
            });
        }

        // Check if `namespaced_node_id` matches a node owner inside any track
        for (track_id, lens) in &self.track_lenses {
            if let Some(val_lens) = lens.in_code_values.iter().find(|v| {
                v.param_name.eq_ignore_ascii_case(param_name)
                    && (v.owner_id == namespaced_node_id || track_id == namespaced_node_id)
            }) {
                let relative_path = self
                    .manifest
                    .tracks
                    .iter()
                    .find(|t| &t.id == track_id)
                    .map_or_else(
                        || format!("tracks/{track_id}.tona"),
                        |t| t.source_file.clone(),
                    );
                return Some(FileSpanRef {
                    relative_path,
                    span: val_lens.span.clone(),
                });
            }
        }

        // Fallback to master.tona lens
        self.master_lens
            .in_code_values
            .iter()
            .find(|v| {
                v.param_name.eq_ignore_ascii_case(param_name)
                    && (v.owner_id == namespaced_node_id || namespaced_node_id == "master")
            })
            .map(|val_lens| FileSpanRef {
                relative_path: String::from("main.tona"),
                span: val_lens.span.clone(),
            })
    }

    /// Surgically edits a parameter or sequence within a specific file of the workspace.
    ///
    /// # Errors
    /// Returns an error string if the target file is not found or byte span is invalid.
    pub fn apply_file_surgical_edit(
        master_source: &mut String,
        track_sources: &mut BTreeMap<String, String>,
        file_ref: &FileSpanRef,
        replacement_text: String,
    ) -> Result<SurgicalEditResult, String> {
        if file_ref.relative_path == "main.tona" {
            let res = apply_surgical_replacement(
                master_source,
                file_ref.span.start_byte,
                file_ref.span.end_byte,
                replacement_text,
            )?;
            master_source.clone_from(&res.new_source);
            Ok(res)
        } else {
            // Find track whose source_file matches relative_path or track_id
            let Some(src) = track_sources.iter_mut().find_map(|(id, src)| {
                (file_ref.relative_path.ends_with(&format!("{id}.tona"))
                    || file_ref.relative_path == *id
                    || file_ref.relative_path.contains(id.as_str()))
                .then_some(src)
            }) else {
                return Err(format!(
                    "Target file '{}' not found in workspace track sources",
                    file_ref.relative_path
                ));
            };
            let res = apply_surgical_replacement(
                src,
                file_ref.span.start_byte,
                file_ref.span.end_byte,
                replacement_text,
            )?;
            src.clone_from(&res.new_source);
            Ok(res)
        }
    }

    /// Surgically swaps the order of two DSP devices (`device_a` and `device_b`) in a track's
    /// signal pipe chain (`a > b > c > out` -> `a > c > b > out`, `Track AJ.1` / `AH.2`)
    /// using lexer token byte spans so comments, string literals, and other identifiers are never touched.
    ///
    /// # Errors
    ///
    /// Returns an error if either device identifier is not present in a pipe chain statement.
    pub fn reorder_device_in_pipe_chain(
        track_source: &str,
        device_a: &str,
        device_b: &str,
    ) -> Result<String, String> {
        let mut lexer = Lexer::new(track_source);
        let tokens = lexer.tokenize()?;
        let statements = split_tokens_into_statements(&tokens);

        let mut span_pairs_to_swap: Vec<((usize, usize), (usize, usize))> = Vec::new();
        for stmt in statements {
            let has_pipe = stmt.iter().any(|t| t.token_type == TokenType::Pipe);
            if !has_pipe {
                continue;
            }
            let tok_a = stmt.iter().find(|t| is_pipe_device_token(t, device_a));
            let tok_b = stmt.iter().find(|t| is_pipe_device_token(t, device_b));
            if let (Some(a), Some(b)) = (tok_a, tok_b) {
                span_pairs_to_swap.push((
                    (a.start.offset, a.end.offset),
                    (b.start.offset, b.end.offset),
                ));
            }
        }

        if span_pairs_to_swap.is_empty() {
            return Err(format!(
                "Pipe chain containing both '{device_a}' and '{device_b}' not found"
            ));
        }

        let mut updated = String::from(track_source);
        // Apply from last statement to first so earlier byte offsets remain exact
        for ((a_start, a_end), (b_start, b_end)) in span_pairs_to_swap.into_iter().rev() {
            let ((first_start, first_end, first_new), (second_start, second_end, second_new)) =
                if a_start <= b_start {
                    ((a_start, a_end, device_b), (b_start, b_end, device_a))
                } else {
                    ((b_start, b_end, device_a), (a_start, a_end, device_b))
                };
            let mut next = String::with_capacity(updated.len());
            next.push_str(&updated[..first_start]);
            next.push_str(first_new);
            next.push_str(&updated[first_end..second_start]);
            next.push_str(second_new);
            next.push_str(&updated[second_end..]);
            updated = next;
        }

        Ok(updated)
    }

    /// Razor-splits an audio clip statement on `clip_var` at `split_beat` into two contiguous clip
    /// statements (`Track AH.2`).
    ///
    /// # Errors
    ///
    /// Returns an error if no clip on `clip_var` spans across `split_beat`.
    pub fn split_audio_clip_at_beat(
        track_source: &str,
        clip_var: &str,
        split_beat: f64,
    ) -> Result<String, String> {
        split_audio_clip_at_beat(track_source, clip_var, split_beat)
    }

    /// Slips the internal sample `offset` of an audio clip on `clip_var` to `new_offset_beats`
    /// while keeping its timeline start `at` and `dur` unchanged (`Track AH.2`).
    ///
    /// # Errors
    ///
    /// Returns an error if `clip_var` clip invocation is not found.
    pub fn slip_audio_clip_offset(
        track_source: &str,
        clip_var: &str,
        new_offset_beats: f64,
    ) -> Result<String, String> {
        slip_audio_clip_offset(track_source, clip_var, new_offset_beats)
    }

    /// Moves the timeline start beat (`at`) of an audio clip on `clip_var` to `new_start_beat`
    /// while preserving its duration and internal sample offset (`Track AH.2`).
    ///
    /// # Errors
    ///
    /// Returns an error if `clip_var` clip invocation is not found.
    pub fn move_audio_clip_start(
        track_source: &str,
        clip_var: &str,
        new_start_beat: f64,
    ) -> Result<String, String> {
        move_audio_clip_start(track_source, clip_var, new_start_beat)
    }
}

fn is_pipe_device_token(t: &Token, device_name: &str) -> bool {
    !matches!(
        t.token_type,
        TokenType::String | TokenType::Number | TokenType::Pipe | TokenType::Eof
    ) && t.value.as_str() == device_name
}

const fn is_statement_start_keyword(tt: &TokenType) -> bool {
    matches!(
        tt,
        TokenType::Let
            | TokenType::Const
            | TokenType::Synth
            | TokenType::Filter
            | TokenType::Effect
            | TokenType::Sample
            | TokenType::Plugin
            | TokenType::Section
            | TokenType::Loop
            | TokenType::Every
            | TokenType::Fn
            | TokenType::Return
    )
}

fn split_tokens_into_statements(tokens: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for i in 0..tokens.len() {
        let tok = &tokens[i];
        if tok.token_type == TokenType::Eof {
            if start < i {
                out.push(&tokens[start..i]);
            }
            break;
        }
        if matches!(
            tok.token_type,
            TokenType::Semicolon | TokenType::LBrace | TokenType::RBrace
        ) {
            if start <= i {
                out.push(&tokens[start..=i]);
            }
            start = i + 1;
            continue;
        }
        if i > start {
            let prev = &tokens[i - 1];
            let line_changed = tok.start.line > prev.end.line;
            let pipe_continuation =
                prev.token_type == TokenType::Pipe || tok.token_type == TokenType::Pipe;
            if !pipe_continuation && (is_statement_start_keyword(&tok.token_type) || line_changed) {
                out.push(&tokens[start..i]);
                start = i;
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedClipSpan {
    pub(crate) stmt_start_byte: usize,
    pub(crate) stmt_end_byte: usize,
    pub(crate) at_beats: f64,
    pub(crate) at_val_span: Option<(usize, usize)>,
    pub(crate) dur_beats: f64,
    pub(crate) dur_val_span: Option<(usize, usize)>,
    pub(crate) offset_beats: f64,
    pub(crate) offset_val_span: Option<(usize, usize)>,
    pub(crate) close_delim_byte: usize,
}

type ClipArgEdit<'a> = (Option<(usize, usize)>, &'a str, String);

fn parse_beat_value_at(tokens: &[Token], val_idx: usize) -> Option<(f64, usize, usize)> {
    let tok = tokens.get(val_idx)?;
    let (sign, num_idx) = if tok.token_type == TokenType::Minus {
        (-1.0, val_idx + 1)
    } else {
        (1.0, val_idx)
    };
    let num_tok = tokens.get(num_idx)?;
    let raw_val = num_tok.num_value? * sign;
    let start_byte = tok.start.offset;
    if tokens
        .get(num_idx + 1)
        .is_some_and(|t| t.token_type == TokenType::Dot)
        && let Some(unit_tok) = tokens.get(num_idx + 2)
        && unit_tok.token_type == TokenType::Ident
    {
        let mult = if unit_tok.value.as_str().eq_ignore_ascii_case("bars")
            || unit_tok.value.as_str().eq_ignore_ascii_case("bar")
        {
            4.0
        } else {
            1.0
        };
        return Some((raw_val * mult, start_byte, unit_tok.end.offset));
    }
    let mult = if num_tok.unit.as_ref().is_some_and(|u| {
        u.as_str().eq_ignore_ascii_case("bars") || u.as_str().eq_ignore_ascii_case("bar")
    }) {
        4.0
    } else {
        1.0
    };
    Some((raw_val * mult, start_byte, num_tok.end.offset))
}

pub(crate) fn extract_clip_spans_for_var(
    track_source: &str,
    clip_var: &str,
) -> Result<Vec<ParsedClipSpan>, String> {
    let mut lexer = Lexer::new(track_source);
    let tokens = lexer.tokenize()?;
    let mut clips = Vec::new();
    let mut i = 0usize;

    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.token_type == TokenType::Eof {
            break;
        }
        // Match `<clip_var>.clip(...)` or `<clip_var>.play(...)`
        if tok.token_type == TokenType::Ident
            && tok.value.as_str() == clip_var
            && tokens
                .get(i + 1)
                .is_some_and(|t| t.token_type == TokenType::Dot)
            && let Some(method_tok) = tokens.get(i + 2)
            && matches!(method_tok.value.as_str(), "clip" | "play")
            && tokens
                .get(i + 3)
                .is_some_and(|t| t.token_type == TokenType::LParen)
        {
            let stmt_start_byte = tok.start.offset;
            let mut depth = 0usize;
            let mut close_idx = i + 3;
            for (idx, t) in tokens.iter().enumerate().skip(i + 3) {
                if t.token_type == TokenType::LParen {
                    depth += 1;
                } else if t.token_type == TokenType::RParen {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        close_idx = idx;
                        break;
                    }
                }
            }
            let close_delim_byte = tokens[close_idx].start.offset;
            let stmt_end_byte = if let Some(semi) = tokens.get(close_idx + 1)
                && semi.token_type == TokenType::Semicolon
            {
                semi.end.offset
            } else {
                tokens[close_idx].end.offset
            };

            let mut at_beats = 0.0;
            let mut at_val_span = None;
            let mut dur_beats = 4.0;
            let mut dur_val_span = None;
            let mut offset_beats = 0.0;
            let mut offset_val_span = None;

            let mut k = i + 4;
            while k < close_idx {
                if tokens
                    .get(k + 1)
                    .is_some_and(|t| t.token_type == TokenType::Colon)
                {
                    let key = tokens[k].value.as_str();
                    if let Some((beats, s_byte, e_byte)) = parse_beat_value_at(&tokens, k + 2) {
                        match key {
                            "at" | "start_beat" | "start" => {
                                at_beats = beats;
                                at_val_span = Some((s_byte, e_byte));
                            }
                            "dur" | "duration" | "length_beats" | "length" | "len" => {
                                dur_beats = beats;
                                dur_val_span = Some((s_byte, e_byte));
                            }
                            "offset" | "sample_offset" => {
                                offset_beats = beats;
                                offset_val_span = Some((s_byte, e_byte));
                            }
                            _ => {}
                        }
                    }
                }
                k += 1;
            }

            clips.push(ParsedClipSpan {
                stmt_start_byte,
                stmt_end_byte,
                at_beats,
                at_val_span,
                dur_beats,
                dur_val_span,
                offset_beats,
                offset_val_span,
                close_delim_byte,
            });
            i = close_idx + 1;
            continue;
        }
        i += 1;
    }

    if clips.is_empty() {
        return Err(format!(
            "No timeline audio clip statement found for '{clip_var}'"
        ));
    }
    Ok(clips)
}

fn replace_or_insert_clip_arg(
    stmt_text: &str,
    stmt_base_offset: usize,
    close_delim_byte: usize,
    existing_span: Option<(usize, usize)>,
    arg_name: &str,
    formatted_val: &str,
) -> String {
    if let Some((abs_start, abs_end)) = existing_span {
        let rel_start = abs_start - stmt_base_offset;
        let rel_end = abs_end - stmt_base_offset;
        let mut out = String::with_capacity(stmt_text.len() + formatted_val.len());
        out.push_str(&stmt_text[..rel_start]);
        out.push_str(formatted_val);
        out.push_str(&stmt_text[rel_end..]);
        out
    } else {
        let rel_close = close_delim_byte - stmt_base_offset;
        let prefix = stmt_text[..rel_close].trim_end();
        let sep = if prefix.ends_with('(') { "" } else { ", " };
        let mut out =
            String::with_capacity(stmt_text.len() + arg_name.len() + formatted_val.len() + 4);
        out.push_str(&stmt_text[..rel_close]);
        out.push_str(sep);
        out.push_str(arg_name);
        out.push_str(": ");
        out.push_str(formatted_val);
        out.push_str(&stmt_text[rel_close..]);
        out
    }
}

/// Razor-splits an audio clip statement on `clip_var` at `split_beat` into two contiguous clips (`Track AH.2`).
///
/// # Errors
///
/// Returns an error if no clip on `clip_var` spans across `split_beat`.
pub fn split_audio_clip_at_beat(
    track_source: &str,
    clip_var: &str,
    split_beat: f64,
) -> Result<String, String> {
    let clips = extract_clip_spans_for_var(track_source, clip_var)?;
    let target = clips
        .iter()
        .find(|c| split_beat > c.at_beats + 1e-6 && split_beat < c.at_beats + c.dur_beats - 1e-6)
        .ok_or_else(|| {
            format!("No audio clip on '{clip_var}' spans strictly across beat {split_beat}")
        })?;

    let first_dur = split_beat - target.at_beats;
    let second_at = split_beat;
    let second_dur = (target.at_beats + target.dur_beats) - split_beat;
    let second_offset = target.offset_beats + first_dur;

    let orig_stmt = &track_source[target.stmt_start_byte..target.stmt_end_byte];
    let first_dur_str = format!("{}beats", format_clean_number(first_dur));
    let clip1_stmt = replace_or_insert_clip_arg(
        orig_stmt,
        target.stmt_start_byte,
        target.close_delim_byte,
        target.dur_val_span,
        "dur",
        &first_dur_str,
    );

    // Build second clip by updating at, dur, and offset in descending byte order on orig_stmt
    let mut edits: Vec<ClipArgEdit<'_>> = alloc::vec![
        (
            target.at_val_span,
            "at",
            format!("{}beats", format_clean_number(second_at))
        ),
        (
            target.dur_val_span,
            "dur",
            format!("{}beats", format_clean_number(second_dur))
        ),
        (
            target.offset_val_span,
            "offset",
            format!("{}beats", format_clean_number(second_offset))
        ),
    ];
    edits.sort_by_key(|(span, _, _)| core::cmp::Reverse(span.map_or(0, |(s, _)| s)));

    let mut clip2_stmt = String::from(orig_stmt);
    let mut cur_close = target.close_delim_byte;
    for (span, name, val_str) in edits {
        let prev_len = clip2_stmt.len();
        clip2_stmt = replace_or_insert_clip_arg(
            &clip2_stmt,
            target.stmt_start_byte,
            cur_close,
            span,
            name,
            &val_str,
        );
        if span.is_none() {
            cur_close += clip2_stmt.len() - prev_len;
        }
    }

    // Preserve line indentation for the second split clip
    let line_start = track_source[..target.stmt_start_byte]
        .rfind('\n')
        .map_or(0, |idx| idx + 1);
    let indent: String = track_source[line_start..target.stmt_start_byte]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();

    let replacement = format!("{clip1_stmt}\n{indent}{clip2_stmt}");
    let res = apply_surgical_replacement(
        track_source,
        target.stmt_start_byte,
        target.stmt_end_byte,
        replacement,
    )?;
    Ok(res.new_source)
}

/// Slips the internal sample `offset` of an audio clip on `clip_var` to `new_offset_beats` (`Track AH.2`).
///
/// # Errors
///
/// Returns an error if `clip_var` clip invocation is not found.
pub fn slip_audio_clip_offset(
    track_source: &str,
    clip_var: &str,
    new_offset_beats: f64,
) -> Result<String, String> {
    let clips = extract_clip_spans_for_var(track_source, clip_var)?;
    let target = &clips[0];
    let orig_stmt = &track_source[target.stmt_start_byte..target.stmt_end_byte];
    let formatted = format!("{}beats", format_clean_number(new_offset_beats.max(0.0)));
    let updated_stmt = replace_or_insert_clip_arg(
        orig_stmt,
        target.stmt_start_byte,
        target.close_delim_byte,
        target.offset_val_span,
        "offset",
        &formatted,
    );
    let res = apply_surgical_replacement(
        track_source,
        target.stmt_start_byte,
        target.stmt_end_byte,
        updated_stmt,
    )?;
    Ok(res.new_source)
}

/// Moves the timeline start beat (`at`) of an audio clip on `clip_var` to `new_start_beat` (`Track AH.2`).
///
/// # Errors
///
/// Returns an error if `clip_var` clip invocation is not found.
pub fn move_audio_clip_start(
    track_source: &str,
    clip_var: &str,
    new_start_beat: f64,
) -> Result<String, String> {
    let clips = extract_clip_spans_for_var(track_source, clip_var)?;
    let target = &clips[0];
    let orig_stmt = &track_source[target.stmt_start_byte..target.stmt_end_byte];
    let formatted = format!("{}beats", format_clean_number(new_start_beat.max(0.0)));
    let updated_stmt = replace_or_insert_clip_arg(
        orig_stmt,
        target.stmt_start_byte,
        target.close_delim_byte,
        target.at_val_span,
        "at",
        &formatted,
    );
    let res = apply_surgical_replacement(
        track_source,
        target.stmt_start_byte,
        target.stmt_end_byte,
        updated_stmt,
    )?;
    Ok(res.new_source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_workspace_lens_extraction_and_surgical_patching() {
        let manifest = ProjectManifest::new_starter("Modular Track Demo", 128.0);
        let mut master_src = String::from(
            r#"let master_eq = Eq { high_gain: 0.0 }
master_eq > out;
"#,
        );
        let mut track_sources = BTreeMap::new();
        track_sources.insert(
            String::from("bass"),
            String::from(
                r#"let sub = Synth { cutoff: 400hz }
sub > out;
"#,
            ),
        );

        let lens = TonaWorkspaceLens::extract(&manifest, &master_src, &track_sources);
        assert_eq!(lens.manifest.metadata.bpm, 128.0);
        assert!(lens.track_lenses.contains_key("bass"));

        let bass_lens = &lens.track_lenses["bass"];
        let cutoff_val = bass_lens
            .in_code_values
            .iter()
            .find(|v| v.param_name == "cutoff")
            .expect("Found cutoff value lens");

        let file_ref = FileSpanRef {
            relative_path: String::from("tracks/01_bass.tona"),
            span: cutoff_val.span.clone(),
        };

        let edit_res = TonaWorkspaceLens::apply_file_surgical_edit(
            &mut master_src,
            &mut track_sources,
            &file_ref,
            String::from("800hz"),
        )
        .expect("Surgical edit succeeded");

        assert_eq!(
            track_sources["bass"],
            r#"let sub = Synth { cutoff: 800hz }
sub > out;
"#
        );
        assert_eq!(edit_res.replacement_text, "800hz");
    }

    #[test]
    fn test_drag_and_drop_device_reordering_ast_surgery() {
        let src = r#"// filter and delay in comment
let filter_extra = Eq
s > filter > delay > out;
"#;
        let reordered = TonaWorkspaceLens::reorder_device_in_pipe_chain(src, "filter", "delay")
            .expect("Reordered pipe chain");
        assert_eq!(
            reordered,
            r#"// filter and delay in comment
let filter_extra = Eq
s > delay > filter > out;
"#
        );
    }

    #[test]
    fn test_timeline_clip_razor_split_slip_shuffle_and_ast_roundtrip() {
        let src = r#"// Vocal Chop Track
let vox = AudioClip { sample: "vox.wav" }
vox > out;
vox.clip(at: 0beats, dur: 8beats, offset: 0beats);
"#;

        let slipped = slip_audio_clip_offset(src, "vox", 2.5).expect("Slip clip offset");
        assert!(slipped.contains("vox.clip(at: 0beats, dur: 8beats, offset: 2.5beats);"));

        let moved = move_audio_clip_start(&slipped, "vox", 4.0).expect("Move clip start");
        assert!(moved.contains("vox.clip(at: 4beats, dur: 8beats, offset: 2.5beats);"));

        let split_src =
            split_audio_clip_at_beat(&moved, "vox", 6.0).expect("Razor split clip at beat 6.0");
        assert!(
            split_src.contains("vox.clip(at: 4beats, dur: 2beats, offset: 2.5beats);"),
            "Expected first half of split clip in:\n{split_src}"
        );
        assert!(
            split_src.contains("vox.clip(at: 6beats, dur: 6beats, offset: 4.5beats);"),
            "Expected second half of split clip with advanced offset in:\n{split_src}"
        );
    }

    #[test]
    fn test_workspace_lens_namespaced_node_to_track_file_span_roundtrip() {
        let master_src = String::from(
            r#"// Master Bus
bpm: 128
root: F
scale: #minor

import "tracks/01_drums.tona" as drums
import "tracks/02_bass.tona" as bass

let master_lim: Limiter { ceiling: -1.0, release: 50.ms }
master_lim > out;
"#,
        );
        let drums_src = String::from(
            r#"// Drum Track Comment
let kick: DrumMachine
kick.four() > out;
"#,
        );
        let bass_src = String::from(
            r#"// Bass Track Comment — keep byte-exact
let sub = Synth { waveform: #saw }
let sub_filter = LadderFilter { cutoff: 420.hz, resonance: 0.45 }
sub > sub_filter > out;
"#,
        );

        let track_files = BTreeMap::from([
            (String::from("tracks/01_drums.tona"), drums_src.clone()),
            (String::from("tracks/02_bass.tona"), bass_src),
        ]);

        let mut ws =
            crate::workspace::TonaWorkspace::from_bare_sources(master_src.clone(), track_files);
        let ws_lens =
            TonaWorkspaceLens::extract(&ws.manifest, &ws.master_source, &ws.track_sources);

        let span_ref = ws_lens
            .resolve_namespaced_param_span("bass__sub_filter", "cutoff")
            .expect("Resolved bass__sub_filter.cutoff span");
        assert_eq!(span_ref.relative_path, "tracks/02_bass.tona");

        let edit_res = TonaWorkspaceLens::apply_file_surgical_edit(
            &mut ws.master_source,
            &mut ws.track_sources,
            &span_ref,
            String::from("840.hz"),
        )
        .expect("Surgical edit on tracks/02_bass.tona");
        assert_eq!(edit_res.replacement_text, "840.hz");

        assert_eq!(ws.master_source, master_src);
        assert_eq!(ws.track_sources["drums"], drums_src);
        assert_eq!(
            ws.track_sources["bass"],
            r#"// Bass Track Comment — keep byte-exact
let sub = Synth { waveform: #saw }
let sub_filter = LadderFilter { cutoff: 840.hz, resonance: 0.45 }
sub > sub_filter > out;
"#
        );
    }

    #[test]
    fn fuzz_workspace_multi_file_surgical_lens_mutations() {
        let master_src = String::from(
            r#"// Master Bus
bpm: 128
root: F
scale: #minor
use "tracks/01_drums.tona" as drums
use "tracks/02_bass.tona" as bass
use "tracks/03_chords.tona" as chords
use "tracks/04_lead.tona" as lead
lim = Limiter(ceiling: -1.0, release: 50ms)
lim > out
#main 2bars {}
"#,
        );
        let track_files = BTreeMap::from([
            (
                String::from("tracks/01_drums.tona"),
                String::from(
                    r#"kick = Drum(#kick, punch: 0.80)
kick > out
kick.four()
"#,
                ),
            ),
            (
                String::from("tracks/02_bass.tona"),
                String::from(
                    r#"sub = Synth(waveform: #saw)
flt = LadderFilter(cutoff: 360hz, res: 0.40)
sub > flt > out
#main {
    sub [F1:4 Ab1:4 C2:4 Eb2:4]
}
"#,
                ),
            ),
            (
                String::from("tracks/03_chords.tona"),
                String::from(
                    r#"pad = PolySynth(waveform: #saw)
ch = Chorus(rate: 0.7hz, mix: 0.35)
rev = Reverb(size: 0.75, mix: 0.25)
pad > ch > rev > out
#main {
    pad [F3:2beats Ab3:2beats C4:2beats Eb4:2beats]
}
"#,
                ),
            ),
            (
                String::from("tracks/04_lead.tona"),
                String::from(
                    r#"arp = PolySynth(waveform: #square)
dly = Delay(time: 250ms, mix: 0.30)
eq = Eq(high: 1.5)
arp > dly > eq > out
#main {
    arp [C4:4 Eb4:4 F4:4 G4:4]
}
"#,
                ),
            ),
        ]);

        let mut ws = crate::workspace::TonaWorkspace::from_bare_sources(master_src, track_files);
        assert_eq!(ws.manifest.tracks.len(), 4);

        for round in 1..=8_usize {
            let ws_lens =
                TonaWorkspaceLens::extract(&ws.manifest, &ws.master_source, &ws.track_sources);
            let span_ref = ws_lens
                .resolve_namespaced_param_span("bass__flt", "cutoff")
                .expect("cutoff span");
            let edited = TonaWorkspaceLens::apply_file_surgical_edit(
                &mut ws.master_source,
                &mut ws.track_sources,
                &span_ref,
                format!("{}hz", 240 + round * 110),
            )
            .expect("scrub");
            assert_ne!(edited.new_source, "");
            let drums_edited =
                crate::lens::set_drum_euclidean(&ws.track_sources["drums"], 0, (round % 7) + 3, 16)
                    .expect("Drum euclid");
            ws.track_sources
                .insert(String::from("drums"), drums_edited.new_source);
            let vel = 0.55 + ((round % 4) as f32) * 0.10;
            let bass_edited = crate::lens::update_piano_roll_step(
                &ws.track_sources["bass"],
                0,
                round % 4,
                alloc::vec![String::from("F2")],
                vel,
                1.0,
                1.0,
            )
            .expect("piano edit");
            ws.track_sources
                .insert(String::from("bass"), bass_edited.new_source);
            let chords_reordered = TonaWorkspaceLens::reorder_device_in_pipe_chain(
                &ws.track_sources["chords"],
                "ch",
                "rev",
            )
            .expect("reorder chords");
            ws.track_sources
                .insert(String::from("chords"), chords_reordered);
            let lead_reordered = TonaWorkspaceLens::reorder_device_in_pipe_chain(
                &ws.track_sources["lead"],
                "dly",
                "eq",
            )
            .expect("reorder lead");
            ws.track_sources
                .insert(String::from("lead"), lead_reordered);
            let compile_res = ws.compile_full_workspace();
            assert!(
                compile_res.graph.is_some()
                    && compile_res
                        .diagnostics
                        .iter()
                        .all(|d| d.severity != crate::types::constants::SEVERITY_ERROR),
                "Round {round} diagnostics: {:?}",
                compile_res.diagnostics
            );
        }
    }

    #[test]
    fn test_fractional_beat_automation_lane_parse_and_in_place_update() {
        let src = r#"bpm: 128
sub = Sine()
#intro 4bars {
    sub [C2:4bars]
}
song {
    1 #intro dur: 4bars
    sub.gain 1: 0.00 #exp  1 + 0.72beats: 1.00 #lin
}
"#;
        let lens = crate::lens::extract_document_lens(src);
        assert!(
            lens.diagnostics.is_empty(),
            "expected empty: {:?}",
            lens.diagnostics
        );

        let moved =
            update_song_automation_lane_at_index(src, &lens, "sub.gain", Some(0), 1.18, 0.85, None)
                .expect("in-place move should succeed");
        let moved_lens = crate::lens::extract_document_lens(&moved);
        assert!(
            moved_lens.diagnostics.is_empty(),
            "expected empty: {:?}",
            moved_lens.diagnostics
        );
        assert!(moved.contains("1 + 0.72beats: 0.85 #exp"));
    }
}
