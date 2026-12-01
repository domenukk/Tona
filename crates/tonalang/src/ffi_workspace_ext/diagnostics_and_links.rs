//! Studio compile diagnostics, UI intent validation, deep links, and conflict audition helpers.

use super::{
    default_studio_workspace, restore_working_copy_from_jj, sync_workspace_track_stems_from_source,
};
use crate::{
    collab::current_unix_ms,
    compile,
    ffi::{DEFAULT_STEP_FRAMES, StudioBridgeResponse, StudioInnerState},
    ffi_clip_derivation::derive_project_metadata_from_workspace,
    ffi_studio_state::persist_studio_state_to_disk,
    lens::extract_document_lens,
};

fn parse_line_col_from_message(msg: &str) -> Option<(usize, usize)> {
    let line_marker = "at line ";
    let idx = msg.find(line_marker)?;
    let after_line = &msg[idx + line_marker.len()..];
    let comma_idx = after_line.find(',')?;
    let line_num = match after_line[..comma_idx].trim().parse::<usize>() {
        Ok(n) => n,
        Err(_err) => return None,
    };
    let after_comma = after_line[comma_idx + 1..].trim_start();
    let col_str = after_comma
        .strip_prefix("col ")
        .or_else(|| after_comma.strip_prefix("column "))?;
    let col_digits: String = col_str.chars().take_while(char::is_ascii_digit).collect();
    let col_num = match col_digits.parse::<usize>() {
        Ok(n) => n,
        Err(_err) => return None,
    };
    Some((line_num.max(1), col_num.max(1)))
}

fn find_unclosed_bracket_line_col(source: &str) -> Option<(usize, usize)> {
    let mut stack: Vec<(char, usize, usize)> = Vec::new();
    let mut line = 1usize;
    let mut col = 1usize;
    let mut in_comment = false;
    let mut in_string = false;
    let mut prev_slash = false;
    for ch in source.chars() {
        if ch == '\n' {
            line += 1;
            col = 1;
            in_comment = false;
            prev_slash = false;
            continue;
        }
        if in_comment {
            col += 1;
            continue;
        }
        if ch == '"' {
            in_string = !in_string;
            prev_slash = false;
            col += 1;
            continue;
        }
        if in_string {
            col += 1;
            continue;
        }
        if ch == '/' {
            if prev_slash {
                in_comment = true;
                prev_slash = false;
                col += 1;
                continue;
            }
            prev_slash = true;
            col += 1;
            continue;
        }
        prev_slash = false;
        match ch {
            '[' | '(' | '{' => stack.push((ch, line, col)),
            ']' => {
                if stack.last().is_some_and(|&(open, _, _)| open == '[') {
                    stack.pop();
                } else if let Some(&(_, open_line, open_col)) = stack.last() {
                    return Some((open_line, open_col));
                } else {
                    return Some((line, col));
                }
            }
            ')' => {
                if stack.last().is_some_and(|&(open, _, _)| open == '(') {
                    stack.pop();
                } else if let Some(&(_, open_line, open_col)) = stack.last() {
                    return Some((open_line, open_col));
                } else {
                    return Some((line, col));
                }
            }
            '}' => {
                if stack.last().is_some_and(|&(open, _, _)| open == '{') {
                    stack.pop();
                } else if let Some(&(_, open_line, open_col)) = stack.last() {
                    return Some((open_line, open_col));
                } else {
                    return Some((line, col));
                }
            }
            _ => {}
        }
        col += 1;
    }
    stack.last().map(|&(_, l, c)| (l, c))
}

fn line_col_to_byte_span(source: &str, line: usize, col: usize) -> (usize, usize, usize, usize) {
    if source.is_empty() {
        return (1, 1, 0, 0);
    }
    let mut line_ranges: Vec<(usize, usize)> = Vec::new();
    let mut line_start = 0usize;
    for (idx, ch) in source.char_indices() {
        if ch == '\n' {
            line_ranges.push((line_start, idx));
            line_start = idx + 1;
        }
    }
    if line_start <= source.len() {
        line_ranges.push((line_start, source.len()));
    }
    let resolved_line = line.clamp(1, line_ranges.len().max(1));
    let (l_start, l_end) = line_ranges[resolved_line - 1];
    let line_slice = &source[l_start..l_end];
    let mut char_offset_bytes = 0usize;
    for (current_col, (rel_b, _)) in (1usize..).zip(line_slice.char_indices()) {
        char_offset_bytes = rel_b;
        if current_col >= col {
            break;
        }
    }
    let mut start_byte = (l_start + char_offset_bytes).min(source.len());
    while start_byte > 0 && !source.is_char_boundary(start_byte) {
        start_byte -= 1;
    }
    let mut end_byte = l_end.max(start_byte.saturating_add(1)).min(source.len());
    while end_byte < source.len() && !source.is_char_boundary(end_byte) {
        end_byte += 1;
    }
    if start_byte >= end_byte && start_byte > 0 {
        start_byte = start_byte.saturating_sub(1);
        while start_byte > 0 && !source.is_char_boundary(start_byte) {
            start_byte -= 1;
        }
    }
    (resolved_line, col.max(1), start_byte, end_byte)
}

pub(crate) fn build_studio_compile_diagnostics(
    source: &str,
    raw_diagnostics: &[crate::types::Diagnostic],
) -> Vec<crate::ffi_studio_state::StudioCompileDiagnostic> {
    let unclosed = find_unclosed_bracket_line_col(source);
    let mut out = Vec::with_capacity(raw_diagnostics.len());
    for d in raw_diagnostics {
        let mut line = d.line;
        let mut col = d.column;
        if (line <= 1 && col <= 1)
            && let Some((parsed_l, parsed_c)) = parse_line_col_from_message(&d.message)
        {
            line = parsed_l;
            col = parsed_c;
        }
        if (line <= 1 && col <= 1)
            && let Some((u_l, u_c)) = unclosed
        {
            line = u_l;
            col = u_c;
        }
        let (res_line, res_col, start_byte, end_byte) = line_col_to_byte_span(source, line, col);
        out.push(crate::ffi_studio_state::StudioCompileDiagnostic {
            line: res_line,
            column: res_col,
            start_byte,
            end_byte,
            severity: d.severity.to_string(),
            message: d.message.to_string(),
        });
    }
    if out
        .iter()
        .all(|d| d.severity != crate::types::constants::SEVERITY_ERROR)
        && let Some((u_l, u_c)) = unclosed
    {
        let (res_line, res_col, start_byte, end_byte) = line_col_to_byte_span(source, u_l, u_c);
        out.push(crate::ffi_studio_state::StudioCompileDiagnostic {
            line: res_line,
            column: res_col,
            start_byte,
            end_byte,
            severity: String::from(crate::types::constants::SEVERITY_ERROR),
            message: format!("Unclosed bracket or delimiter at line {res_line}, col {res_col}"),
        });
    }
    out
}

pub(crate) fn validate_ui_intent_candidate_source(
    candidate_source: &str,
) -> Result<crate::CompileResult, String> {
    validate_ui_intent_candidate_source_with_samples(candidate_source, None, &[])
}

pub(crate) fn validate_ui_intent_candidate_source_with_samples(
    candidate_source: &str,
    base_dir: Option<&std::path::Path>,
    sample_keys: &[String],
) -> Result<crate::CompileResult, String> {
    let mut lexer = crate::lexer::Lexer::new(candidate_source);
    let tokens = lexer
        .tokenize()
        .map_err(|e| format!("UI intent rejected (lexer error): {e}"))?;
    if let Some(d) = lexer
        .diagnostics
        .iter()
        .find(|d| d.severity == crate::types::constants::SEVERITY_ERROR)
    {
        return Err(format!(
            "UI intent rejected (lexer diagnostic): {}",
            d.message
        ));
    }
    let mut parser = crate::parser::Parser::new(tokens);
    let _program = parser.parse();
    if let Some(d) = parser
        .diagnostics
        .iter()
        .find(|d| d.severity == crate::types::constants::SEVERITY_ERROR)
    {
        return Err(format!("UI intent rejected (parse error): {}", d.message));
    }
    let compile_res = if base_dir.is_none() && sample_keys.is_empty() {
        compile(candidate_source)
    } else {
        crate::evaluator::bounce::compile_source_with_sample_keys(
            candidate_source,
            base_dir,
            sample_keys,
        )
    };
    let diags = build_studio_compile_diagnostics(candidate_source, &compile_res.diagnostics);
    if let Some(err_d) = diags
        .iter()
        .find(|d| d.severity == crate::types::constants::SEVERITY_ERROR)
    {
        return Err(format!(
            "UI intent rejected (compile error at {}:{}): {}",
            err_d.line, err_d.column, err_d.message
        ));
    }
    if compile_res.graph.is_none() {
        return Err(String::from(
            "UI intent rejected: candidate source failed to produce a valid compiled graph",
        ));
    }
    let formatted = crate::formatter::format_script(candidate_source);
    if formatted != candidate_source {
        return Err(String::from(
            "UI intent rejected: candidate source failed tona_fmt idempotence check",
        ));
    }
    Ok(compile_res)
}

pub(crate) fn apply_validated_source_for_state(
    state: &mut StudioInnerState,
    candidate_source: String,
    quantized: bool,
    description: &str,
) -> StudioBridgeResponse {
    let formatted = crate::formatter::format_script(&candidate_source);
    let sample_keys: Vec<String> = state.runtime.sample_bank.keys().cloned().collect();
    let compile_res = match validate_ui_intent_candidate_source_with_samples(
        &formatted,
        Some(&state.storage_dir),
        &sample_keys,
    ) {
        Ok(res) => res,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    state.redo_stack.clear();
    crate::ffi_studio_state::apply_new_source_with_compile_result_and_persist(
        state,
        formatted,
        compile_res,
        quantized,
        description,
    )
}

fn first_differing_line(base: &str, side: &str) -> String {
    for (b_line, s_line) in base.lines().zip(side.lines()) {
        if b_line.trim() != s_line.trim() && !s_line.trim().is_empty() {
            return s_line.trim().to_string();
        }
    }
    side.lines()
        .find(|l| !l.trim().is_empty() && !l.trim().starts_with("//"))
        .unwrap_or("")
        .trim()
        .to_string()
}

pub(crate) fn build_musical_conflict_prompt(
    idx: usize,
    file_path: &str,
    base_source: &str,
    side_a_source: &str,
    side_b_source: &str,
) -> crate::ffi_studio_state::MusicalConflictPrompt {
    let track_id = file_path
        .trim_start_matches("tracks/")
        .trim_end_matches(".tona")
        .to_string();
    let local_diff = first_differing_line(base_source, side_a_source);
    let remote_diff = first_differing_line(base_source, side_b_source);
    let section_id = String::from("Intro");
    let peer_name = String::from("Remote Peer");
    let resolution_state = String::from("unresolved");
    crate::ffi_studio_state::MusicalConflictPrompt {
        conflict_id: format!("conflict_{idx}"),
        track_id,
        beat: 0.0,
        local_peer_summary: local_diff.clone(),
        remote_peer_summary: remote_diff.clone(),
        resolved: false,
        section_id: section_id.clone(),
        peer_name: peer_name.clone(),
        local_diff: local_diff.clone(),
        remote_diff: remote_diff.clone(),
        resolution_state: resolution_state.clone(),
        section_id_pascal: section_id,
        peer_name_pascal: peer_name.clone(),
        local_diff_pascal: local_diff.clone(),
        remote_diff_pascal: remote_diff.clone(),
        resolution_state_pascal: resolution_state,
        parameter_name: String::from("cutoff"),
        side_a_label: String::from("Side A (Local)"),
        side_a_expression: local_diff,
        side_b_label: String::from("Side B (Remote)"),
        side_b_expression: remote_diff,
        side_a_peer: String::from("Local Producer"),
        side_b_peer: peer_name,
        file_path: String::from(file_path),
        base_source: String::from(base_source),
        side_a_source: String::from(side_a_source),
        side_b_source: String::from(side_b_source),
    }
}

pub(crate) fn handle_apply_deep_link(
    state: &mut StudioInnerState,
    uri: &str,
) -> StudioBridgeResponse {
    use crate::{
        ffi_studio_state::snapshot_document_and_studio_response,
        workspace::{DeepLinkMode, TonaDeepLink},
    };
    let link = match TonaDeepLink::parse(uri) {
        Ok(l) => l,
        Err(message) => return StudioBridgeResponse::Error { message },
    };
    if !link.session_hash.is_empty() && link.session_hash != "local" {
        state.active_session_hash = Some(link.session_hash.clone());
    }
    if let Some(ref rev) = link.rev {
        match state.jj_repo.checkout_revision(rev, current_unix_ms()) {
            Ok(_) => restore_working_copy_from_jj(state),
            Err(err) => {
                tracing::debug!(rev = %rev, error = %err, "Deep link jj revision not found locally");
            }
        }
    }
    if link.mode == DeepLinkMode::Fork {
        state.jj_repo = state.jj_repo.fork_project(
            "fork_peer",
            "Forked Producer",
            &link.session_hash,
            current_unix_ms(),
        );
    }
    state.deep_link_mode = match link.mode {
        DeepLinkMode::View => String::from("view"),
        DeepLinkMode::Fork => String::from("fork"),
        DeepLinkMode::Embed => String::from("embed"),
    };
    if let Some(ref track) = link.track {
        state.active_track_id = Some(track.clone());
        let resolved_path = state
            .metadata
            .track_mix_states
            .iter()
            .find(|t| t.track_id == *track)
            .map(|t| t.file_path.clone())
            .or_else(|| {
                state
                    .workspace
                    .manifest
                    .tracks
                    .iter()
                    .find(|t| t.id == *track)
                    .map(|t| t.source_file.clone())
            })
            .unwrap_or_else(|| {
                if track == "main" || track == "main.tona" {
                    String::from("main.tona")
                } else if track.starts_with("tracks/") {
                    track.clone()
                } else {
                    format!("tracks/{track}.tona")
                }
            });
        state.active_track_file = resolved_path;
    }
    if let Some(target_beat) = link.resolve_target_beat(state.lens.bpm) {
        state.runtime.seek_to_beat_warm(target_beat, 1.0);
        let (l, r) = state.runtime.render_live_block(DEFAULT_STEP_FRAMES);
        state.last_left = l;
        state.last_right = r;
    }
    persist_studio_state_to_disk(state);
    snapshot_document_and_studio_response(state)
}

pub(crate) fn handle_audition_merge_conflict_side(
    state: &mut StudioInnerState,
    file_path: &str,
    side_index: usize,
) -> StudioBridgeResponse {
    use crate::{ffi_studio_state::snapshot_document_and_studio_response, workspace::JjMerge};
    let Some(JjMerge::Conflicted { sides, .. }) = state.jj_repo.get_file_merge(file_path).cloned()
    else {
        return StudioBridgeResponse::Error {
            message: format!("No active merge conflict on '{file_path}'"),
        };
    };
    let Some(side_src) = sides.get(side_index).cloned() else {
        return StudioBridgeResponse::Error {
            message: format!("Conflict side index {side_index} out of bounds"),
        };
    };
    let saved_master_beat = state.runtime.current_beat;
    let compiled = compile(&side_src).graph;
    let mut cue_rt = crate::runtime::AudioRuntime::new(state.runtime.sample_rate);
    cue_rt.enable_spectrum = false;
    cue_rt.sync_mode = crate::runtime::SyncParticipationMode::FreeCueSolo;
    if let Some(mut graph) = compiled {
        if graph.loop_length_beats < 16.0 {
            graph.loop_length_beats = 16.0;
        }
        let first_inst = graph.nodes.keys().next().cloned();
        let has_events = !graph.events.is_empty();
        cue_rt.load_graph(graph, false);
        cue_rt.ensure_events_cover_duration(16.0);
        cue_rt.play();
        if !has_events && let Some(inst_id) = first_inst {
            cue_rt.inject_midi_event(
                &inst_id,
                audio_engine::MidiEvent::NoteOn {
                    channel: 0,
                    note: 48,
                    velocity: 0.9,
                },
            );
        }
    }
    let (cue_l, cue_r) = cue_rt.process_block(2048);
    let sum_sq: f32 = cue_l.iter().zip(&cue_r).map(|(l, r)| l * l + r * r).sum();
    let denom = (cue_l.len().max(1) * 2) as f32;
    state.cue_audition_rms = (sum_sq / denom).sqrt();
    state.runtime.cue_solo_runtime = Some(Box::new(cue_rt));
    state.last_left = cue_l;
    state.last_right = cue_r;
    state.runtime.current_beat = saved_master_beat;
    snapshot_document_and_studio_response(state)
}

pub(crate) fn handle_reset_project_to_starter(
    state: &mut StudioInnerState,
) -> StudioBridgeResponse {
    use crate::ffi_studio_state::{build_initial_jj_repo, snapshot_document_and_studio_response};
    for dir in [
        &state.storage_dir,
        &state.storage_dir.join("sessions"),
        &state.storage_dir.join("snapshots"),
    ] {
        let entries = match std::fs::read_dir(dir) {
            Ok(iter) => iter,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                tracing::warn!(dir = %dir.display(), error = %err, "[ResetProjectToStarter] read_dir error");
                continue;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && let Err(err) = std::fs::remove_file(&path)
            {
                tracing::warn!("[ResetProjectToStarter] remove_file error: {err}");
            }
        }
    }
    match crate::collab::SessionStorageBackend::new(state.storage_dir.clone(), None) {
        Ok(storage) => {
            state.collab_manager = crate::collab::CollabSessionManager::new(storage);
        }
        Err(err) => {
            tracing::warn!(error = %err, "[ResetProjectToStarter] Failed reinitializing SessionStorageBackend");
        }
    }
    state.active_session_hash = None;
    state.workspace = default_studio_workspace();
    state.source = crate::collab::DEFAULT_INITIAL_SCRIPT.to_string();
    let init_lens = extract_document_lens(&state.source);
    if !init_lens.sections.is_empty()
        && crate::lens::workspace::find_song_block_span(&state.source).is_none()
    {
        state.source =
            crate::lens::workspace::materialize_default_song_block(&state.source, &init_lens);
    }
    state.lens = extract_document_lens(&state.source);
    state.metadata = derive_project_metadata_from_workspace(&state.source, &state.workspace, None);
    sync_workspace_track_stems_from_source(
        &mut state.workspace,
        &mut state.metadata,
        &state.source,
        &state.lens,
    );
    state.jj_repo = build_initial_jj_repo(&state.source, &state.workspace, &state.metadata);
    state.event_log.clear();
    state.last_keyframe_revision = 1;
    state.revision = 1;
    persist_studio_state_to_disk(state);
    snapshot_document_and_studio_response(state)
}
