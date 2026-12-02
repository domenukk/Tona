//! Workspace surgical edit, collaboration session lifecycle, and Co-Producer turn helpers.

use alloc::collections::BTreeMap;

use super::{sync_arrangement_clips_from_source, sync_workspace_track_stems_from_source};
use crate::{
    agent_tools::execute_developer_agent_streaming_with_mode,
    collab::{CollabClientMessage, CollabServerEvent, compute_sha256_hex, current_unix_ms},
    compile,
    ffi::{DEFAULT_STEP_FRAMES, StudioBridgeResponse, StudioInnerState},
    ffi_clip_derivation::derive_project_metadata_from_workspace,
    ffi_studio_state::{
        HybridSyncChannelKind, persist_studio_state_to_disk, record_mutation_and_persist,
    },
    lens::{ByteSpan, FileSpanRef, TonaWorkspaceLens, extract_document_lens},
    prompts::{AgentTaskMode, render_coproducer_user_turn_prompt},
    workspace::TonaWorkspace,
};

pub(crate) fn apply_workspace_surgical_edit_inner(
    workspace: &mut crate::workspace::TonaWorkspace,
    namespaced_node_id: &str,
    param_name: &str,
    replacement_text: String,
) -> Result<crate::lens::SurgicalEditResult, String> {
    let ws_lens = TonaWorkspaceLens::extract(
        &workspace.manifest,
        &workspace.master_source,
        &workspace.track_sources,
    );
    let file_ref = ws_lens
        .resolve_namespaced_param_span(namespaced_node_id, param_name)
        .ok_or_else(|| {
            format!(
                "Parameter '{param_name}' on node '{namespaced_node_id}' not found in workspace lens"
            )
        })?;
    TonaWorkspaceLens::apply_file_surgical_edit(
        &mut workspace.master_source,
        &mut workspace.track_sources,
        &file_ref,
        replacement_text,
    )
}

pub(crate) fn snapshot_workspace_response(state: &StudioInnerState) -> StudioBridgeResponse {
    let mut track_sources = state.workspace.track_sources.clone();
    for file_path in &state.metadata.workspace_track_files {
        let stem_key = file_path
            .trim()
            .trim_start_matches("tracks/")
            .trim_end_matches(".tona")
            .trim_end_matches(".vs")
            .to_string();
        if !stem_key.is_empty() && stem_key != "main" {
            track_sources.entry(stem_key).or_insert_with(|| {
                crate::lens::extract_lane_source_from_main(file_path, &state.source)
            });
        }
    }
    let ws_lens = TonaWorkspaceLens::extract(
        &state.workspace.manifest,
        &state.workspace.master_source,
        &track_sources,
    );
    let telemetry = state
        .runtime
        .capture_telemetry_frame(&state.last_left, &state.last_right);
    StudioBridgeResponse::WorkspaceUpdated {
        workspace_lens: Box::new(ws_lens),
        master_source: state.workspace.master_source.clone(),
        track_sources,
        workspace_files: state.workspace_files.clone(),
        workspace_rev: state.workspace_rev,
        changed_files: state.last_changed_files.clone(),
        changed_slices: state.last_changed_slices.clone(),
        revision: state.revision,
        telemetry,
    }
}

pub(crate) fn handle_load_workspace_files(
    guard: &mut StudioInnerState,
    master_source: String,
    track_sources: BTreeMap<String, String>,
) -> StudioBridgeResponse {
    guard.workspace = TonaWorkspace::from_bare_sources(master_source, track_sources);
    guard.source.clone_from(&guard.workspace.master_source);
    guard.revision += 1;
    guard.sha256_hex = compute_sha256_hex(&guard.source);
    guard.lens = extract_document_lens(&guard.source);
    guard.metadata = derive_project_metadata_from_workspace(
        &guard.source,
        &guard.workspace,
        Some(&guard.metadata),
    );
    sync_workspace_track_stems_from_source(
        &mut guard.workspace,
        &mut guard.metadata,
        &guard.source,
        &guard.lens,
    );
    let mut next_ws_files = crate::lens::workspace_files_from_source(&guard.source);
    crate::lens::preserve_workspace_patch_files(&guard.workspace_files, &mut next_ws_files);
    let changed_files = crate::lens::diff_workspace_files(&guard.workspace_files, &next_ws_files);
    if !changed_files.is_empty() {
        guard.workspace_rev = guard.workspace_rev.saturating_add(1);
    }
    guard.workspace_files = next_ws_files;
    guard.last_changed_files = changed_files;
    guard.last_changed_slices = vec![
        String::from("code"),
        String::from("tracks"),
        String::from("clips"),
        String::from("workspace"),
    ];
    if let Some(graph) = guard.workspace.compile_full_workspace().graph {
        guard.runtime.load_graph(graph, true);
        let (l, r) = guard.runtime.render_live_block(DEFAULT_STEP_FRAMES);
        guard.last_left = l;
        guard.last_right = r;
    }
    record_mutation_and_persist(
        guard,
        "Load workspace files",
        HybridSyncChannelKind::JjTreeAndCasKeyframe,
    );
    snapshot_workspace_response(guard)
}

pub(crate) fn handle_apply_workspace_surgical_edit(
    guard: &mut StudioInnerState,
    relative_path: String,
    start_byte: usize,
    end_byte: usize,
    replacement_text: String,
) -> StudioBridgeResponse {
    let file_ref = FileSpanRef {
        relative_path: relative_path.clone(),
        span: ByteSpan {
            start_byte,
            end_byte,
            line: 1,
            column: 1,
        },
    };
    match TonaWorkspaceLens::apply_file_surgical_edit(
        &mut guard.workspace.master_source,
        &mut guard.workspace.track_sources,
        &file_ref,
        replacement_text,
    ) {
        Ok(_) => {
            let stem_key = relative_path
                .trim()
                .trim_start_matches("tracks/")
                .trim_end_matches(".tona")
                .trim_end_matches(".vs");
            if relative_path != "main.tona"
                && !stem_key.starts_with(|c: char| c.is_ascii_digit())
                && let Some(updated_stem) = guard.workspace.track_sources.get(stem_key).cloned()
            {
                match crate::lens::apply_workspace_file_edit_to_source(
                    &guard.workspace.master_source,
                    &relative_path,
                    &updated_stem,
                ) {
                    Ok((joined, _, _)) => {
                        guard.workspace.master_source = joined;
                    }
                    Err(err) => {
                        tracing::debug!(
                            relative_path = %relative_path,
                            error = %err,
                            "Skipped master_source join after stem edit"
                        );
                    }
                }
            }
            guard.source.clone_from(&guard.workspace.master_source);
            guard.revision += 1;
            guard.sha256_hex = compute_sha256_hex(&guard.source);
            guard.lens = extract_document_lens(&guard.source);
            guard.metadata = derive_project_metadata_from_workspace(
                &guard.source,
                &guard.workspace,
                Some(&guard.metadata),
            );
            if relative_path == "main.tona" || !stem_key.starts_with(|c: char| c.is_ascii_digit()) {
                sync_workspace_track_stems_from_source(
                    &mut guard.workspace,
                    &mut guard.metadata,
                    &guard.source,
                    &guard.lens,
                );
            }
            let mut next_ws_files = crate::lens::workspace_files_from_source(&guard.source);
            crate::lens::preserve_workspace_patch_files(&guard.workspace_files, &mut next_ws_files);
            let mut changed_files =
                crate::lens::diff_workspace_files(&guard.workspace_files, &next_ws_files);
            if changed_files.is_empty() && !relative_path.trim().is_empty() {
                changed_files.push(relative_path.clone());
            }
            guard.workspace_rev = guard.workspace_rev.saturating_add(1);
            guard.workspace_files = next_ws_files;
            guard.last_changed_files = changed_files;
            guard.last_changed_slices = vec![
                String::from("code"),
                String::from("tracks"),
                String::from("clips"),
                String::from("workspace"),
            ];
            if let Some(graph) = guard.workspace.compile_full_workspace().graph {
                guard.runtime.load_graph(graph, true);
                let (l, r) = guard.runtime.render_live_block(DEFAULT_STEP_FRAMES);
                guard.last_left = l;
                guard.last_right = r;
            }
            record_mutation_and_persist(
                guard,
                &format!("Workspace surgical edit on {relative_path}"),
                HybridSyncChannelKind::LiveWebSocketEphemeral,
            );
            snapshot_workspace_response(guard)
        }
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub(crate) fn handle_collab_create_or_join(
    guard: &mut StudioInnerState,
    session_hash: Option<&str>,
    title: Option<&str>,
    peer_id: String,
    display_name: String,
    color_hex: String,
) -> StudioBridgeResponse {
    let current_code = guard.source.clone();
    match guard
        .collab_manager
        .create_or_get_session(session_hash, title, Some(&current_code))
    {
        Ok(view) => {
            let hash = view.session_hash.clone();
            guard.active_session_hash = Some(hash.clone());
            guard.source.clone_from(&view.source);
            guard.workspace.master_source.clone_from(&guard.source);
            guard.revision = guard.revision.max(view.revision);
            guard.sha256_hex.clone_from(&view.sha256_hex);
            guard.lens = view.lens;
            sync_arrangement_clips_from_source(&mut guard.metadata, &guard.source, &guard.lens);
            sync_workspace_track_stems_from_source(
                &mut guard.workspace,
                &mut guard.metadata,
                &guard.source,
                &guard.lens,
            );
            match guard.collab_manager.handle_client_message(
                &hash,
                CollabClientMessage::Join {
                    peer_id,
                    display_name,
                    color_hex,
                    title: title.map(str::to_string),
                },
            ) {
                Ok(event) => StudioBridgeResponse::CollabEvent {
                    event: Box::new(event),
                },
                Err(message) => StudioBridgeResponse::Error { message },
            }
        }
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub(crate) fn handle_collab_surgical_edit(
    guard: &mut StudioInnerState,
    session_hash: &str,
    op: crate::collab::SurgicalSpanEditOp,
) -> StudioBridgeResponse {
    let desc = op.description.clone();
    match guard.collab_manager.apply_surgical_edit(session_hash, op) {
        Ok(ev) => {
            if let CollabServerEvent::EditApplied {
                revision,
                ref sha256_hex,
                ref source,
                ref lens,
                ..
            } = ev
            {
                guard.source.clone_from(source);
                guard.workspace.master_source.clone_from(source);
                guard.revision = revision;
                guard.sha256_hex.clone_from(sha256_hex);
                guard.lens = (**lens).clone();
                sync_arrangement_clips_from_source(&mut guard.metadata, &guard.source, &guard.lens);
                sync_workspace_track_stems_from_source(
                    &mut guard.workspace,
                    &mut guard.metadata,
                    &guard.source,
                    &guard.lens,
                );
                if let Some(graph) = compile(&guard.source).graph {
                    guard.runtime.load_graph(graph, true);
                }
                record_mutation_and_persist(
                    guard,
                    &desc,
                    HybridSyncChannelKind::LiveWebSocketEphemeral,
                );
            }
            StudioBridgeResponse::CollabEvent {
                event: Box::new(ev),
            }
        }
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub(crate) fn handle_collab_create_snapshot(
    guard: &mut StudioInnerState,
    session_hash: &str,
    peer_id: String,
    label: String,
) -> StudioBridgeResponse {
    let now = current_unix_ms();
    let _snapshot_commit_id =
        guard
            .jj_repo
            .create_named_snapshot(&label, &format!("Snapshot: {label}"), now);
    guard.last_keyframe_revision = guard.revision;
    persist_studio_state_to_disk(guard);

    match guard.collab_manager.handle_client_message(
        session_hash,
        CollabClientMessage::CreateSnapshot {
            peer_id,
            label: label.clone(),
        },
    ) {
        Ok(event) => StudioBridgeResponse::CollabEvent {
            event: Box::new(event),
        },
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub(crate) fn handle_collab_restore_revision(
    guard: &mut StudioInnerState,
    session_hash: &str,
    peer_id: String,
    target_revision: u64,
) -> StudioBridgeResponse {
    match guard.collab_manager.handle_client_message(
        session_hash,
        CollabClientMessage::RestoreRevision {
            peer_id,
            target_revision,
        },
    ) {
        Ok(event) => {
            if let CollabServerEvent::SessionState { ref session } = event {
                guard.source.clone_from(&session.source);
                guard.workspace.master_source.clone_from(&session.source);
                guard.revision = session.revision;
                guard.sha256_hex.clone_from(&session.sha256_hex);
                guard.lens = session.lens.clone();
                sync_arrangement_clips_from_source(&mut guard.metadata, &guard.source, &guard.lens);
                sync_workspace_track_stems_from_source(
                    &mut guard.workspace,
                    &mut guard.metadata,
                    &guard.source,
                    &guard.lens,
                );
                if let Some(graph) = compile(&guard.source).graph {
                    guard.runtime.load_graph(graph, true);
                }
                record_mutation_and_persist(
                    guard,
                    &format!("Restore collab revision {target_revision}"),
                    HybridSyncChannelKind::JjTreeAndCasKeyframe,
                );
            }
            StudioBridgeResponse::CollabEvent {
                event: Box::new(event),
            }
        }
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub(crate) fn prepare_coproducer_turn(
    guard: &StudioInnerState,
    prompt: &str,
) -> (String, String, f64, String, String) {
    let session_env = crate::ffi_studio_state::extract_session_env_from_state(guard);
    let active_section = session_env
        .active_section
        .clone()
        .unwrap_or_else(|| "Global".to_string());
    let enriched_section_context = format!(
        "{active_section} ({})",
        session_env.format_agent_context_line()
    );
    let turn = render_coproducer_user_turn_prompt(
        prompt,
        &enriched_section_context,
        &guard.lens.diagnostics,
    )
    .unwrap_or_else(|err| {
        tracing::warn!(error = %err, "Failed rendering coproducer prompt template; using raw prompt");
        prompt.to_string()
    });
    (
        turn,
        guard.source.clone(),
        guard.lens.bpm,
        guard.lens.root.clone(),
        guard.lens.scale.clone(),
    )
}

pub(crate) fn finish_coproducer_turn(
    mode: AgentTaskMode,
    formatted_turn: &str,
    source_snapshot: &str,
    bpm: f64,
    root: &str,
    scale: &str,
) -> StudioBridgeResponse {
    let resp = execute_developer_agent_streaming_with_mode(
        formatted_turn,
        source_snapshot,
        bpm,
        root,
        scale,
        mode,
        |_| {},
    );
    StudioBridgeResponse::AgentReply {
        mode: mode.as_str().to_string(),
        agent_status: resp.status,
        reply: resp.text,
        proposed_code: Some(resp.code),
        proposed_patches: resp.proposed_patches,
        tool_trace: resp.tools_called,
        model: resp.backend,
    }
}
