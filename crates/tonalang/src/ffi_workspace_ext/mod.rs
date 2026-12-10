pub mod collab_and_surgical;
pub mod diagnostics_and_links;

pub(crate) use collab_and_surgical::*;
pub(crate) use diagnostics_and_links::*;

use crate::{
    collab::compute_sha256_hex,
    compile,
    ffi::{DEFAULT_STEP_FRAMES, StudioInnerState},
    ffi_clip_derivation::{
        derive_project_metadata_from_workspace, extract_clips_from_source_for_track,
    },
    lens::extract_document_lens,
    workspace::{DEFAULT_MASTER_BUS, TonaWorkspace, TrackManifestEntry},
};

const STARTER_SUB_BASS_CUTOFF_HZ: u32 = 420;
const TRACK_MANIFEST_PALETTE: [&str; 6] = [
    "#00E5FF", "#8E7CC3", "#FF007F", "#FFD600", "#10B981", "#F43F5E",
];

fn humanize_manifest_track_name(track_id: &str) -> String {
    let mut out = String::with_capacity(track_id.len());
    for (idx, part) in track_id.split('_').filter(|s| !s.is_empty()).enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
        }
    }
    if out.is_empty() {
        String::from(track_id)
    } else {
        out
    }
}

pub(crate) fn default_studio_workspace() -> TonaWorkspace {
    let mut ws = TonaWorkspace::new_starter("Live Studio Session", 128.0);
    ws.master_source = String::from(crate::collab::DEFAULT_INITIAL_SCRIPT);
    ws.upsert_track_with_path(
        "01_drums",
        "Drums",
        "#00E5FF",
        "tracks/01_drums.tona",
        r#"// 909 Drums
kick = Drum(#kick)

#main 2bars {
    kick [X _ _ _  X _ _ _]
}
"#,
    );
    let bass_src = format!(
        r#"// Sub Bass
sub = PolySynth(waveform: #saw, cutoff: {STARTER_SUB_BASS_CUTOFF_HZ}.hz)

#main 2bars {{
    sub [C2:4 Eb2:4 G2:4 Bb2:4]
}}
"#
    );
    ws.upsert_track_with_path(
        "02_bass",
        "Sub Bass",
        "#8E7CC3",
        "tracks/02_bass.tona",
        &bass_src,
    );
    match crate::workspace::lanes::explode_into_lane_files(crate::collab::DEFAULT_INITIAL_SCRIPT) {
        Ok(lane_ws) => {
            for lane in lane_ws.lanes {
                ws.track_sources.insert(lane.track, lane.source);
            }
        }
        Err(err) => {
            tracing::warn!(error = %err, "Failed to explode DEFAULT_INITIAL_SCRIPT into lanes");
        }
    }
    ws
}

pub(crate) fn sync_workspace_track_stems_from_source(
    workspace: &mut TonaWorkspace,
    metadata: &mut crate::ffi_studio_state::StudioProjectMetadata,
    source: &str,
    lens: &crate::lens::TonaDocumentLens,
) {
    let derived_lanes: Vec<(String, String, String)> =
        match crate::workspace::lanes::explode_into_lane_files(source) {
            Ok(lane_ws) => lane_ws
                .lanes
                .into_iter()
                .map(|l| (l.track, l.path, l.source))
                .collect(),
            Err(err) => {
                tracing::debug!(error = %err, "Lane explosion fell back to lens instrument extraction");
                lens.instruments
                    .iter()
                    .map(|inst| {
                        let path = format!("tracks/{}.tona", inst.instrument_id);
                        let src = crate::lens::extract_lane_source_from_main(&path, source);
                        (inst.instrument_id.clone(), path, src)
                    })
                    .collect()
            }
        };

    let lane_ids: alloc::collections::BTreeSet<String> =
        derived_lanes.iter().map(|(id, _, _)| id.clone()).collect();
    let active_insts: alloc::collections::BTreeSet<&str> = lens
        .instruments
        .iter()
        .map(|i| i.instrument_id.as_str())
        .collect();
    let imported = crate::workspace::discover_tracks_from_main_imports(source);
    let is_starter_source = source.trim() == crate::collab::DEFAULT_INITIAL_SCRIPT.trim();

    let manifest_ids: alloc::collections::BTreeSet<String> = workspace
        .manifest
        .tracks
        .iter()
        .filter(|t| {
            let is_starter_stub = matches!(t.id.as_str(), "01_drums" | "02_bass");
            lane_ids.contains(&t.id)
                || imported
                    .iter()
                    .any(|(p, id)| p == &t.source_file || id == &t.id)
                || (is_starter_stub && is_starter_source)
                || (!is_starter_stub
                    && workspace.track_sources.get(&t.id).is_some_and(|src| {
                        metadata.workspace_track_files.contains(&t.source_file)
                            || extract_document_lens(src)
                                .instruments
                                .iter()
                                .any(|i| active_insts.contains(i.instrument_id.as_str()))
                    }))
        })
        .map(|t| t.id.clone())
        .collect();

    workspace
        .manifest
        .tracks
        .retain(|t| manifest_ids.contains(&t.id));
    workspace
        .track_sources
        .retain(|k, _| manifest_ids.contains(k) || lane_ids.contains(k));
    metadata.workspace_track_files.retain(|path| {
        let key = path
            .trim()
            .trim_start_matches("tracks/")
            .trim_end_matches(".tona");
        manifest_ids.contains(key) || lane_ids.contains(key)
    });
    for t in &workspace.manifest.tracks {
        if !metadata.workspace_track_files.contains(&t.source_file) {
            metadata.workspace_track_files.push(t.source_file.clone());
        }
    }
    for (track_id, path, lane_src) in derived_lanes {
        if !metadata.workspace_track_files.contains(&path) {
            metadata.workspace_track_files.push(path.clone());
        }
        workspace.track_sources.insert(track_id.clone(), lane_src);
        if workspace.manifest.find_track(&track_id).is_none() {
            let index = workspace.manifest.tracks.len();
            let color_hex =
                String::from(TRACK_MANIFEST_PALETTE[index % TRACK_MANIFEST_PALETTE.len()]);
            workspace.manifest.tracks.push(TrackManifestEntry {
                name: humanize_manifest_track_name(&track_id),
                id: track_id,
                index,
                color_hex,
                source_file: path,
                is_muted: false,
                is_soloed: false,
                is_armed: false,
                volume_db: 0.0,
                pan: 0.0,
                output_routing: String::from(DEFAULT_MASTER_BUS),
            });
        }
    }
    for (idx, entry) in workspace.manifest.tracks.iter_mut().enumerate() {
        entry.index = idx;
    }
}

/// Synchronizes `state.workspace` from `state.source` and returns an export-ready [`TonaWorkspace`]
/// without legacy `"01_drums"` / `"02_bass"` starter duplicate stubs on single-file projects.
pub(crate) fn prepare_workspace_for_export(state: &mut StudioInnerState) -> TonaWorkspace {
    state.workspace.master_source.clone_from(&state.source);
    state.workspace.manifest.metadata.bpm = state.lens.bpm;
    state
        .workspace
        .manifest
        .metadata
        .root_key
        .clone_from(&state.lens.root);
    state
        .workspace
        .manifest
        .metadata
        .scale
        .clone_from(&state.lens.scale);
    sync_workspace_track_stems_from_source(
        &mut state.workspace,
        &mut state.metadata,
        &state.source,
        &state.lens,
    );
    let mut export_ws = state.workspace.clone();
    if crate::workspace::discover_tracks_from_main_imports(&state.source).is_empty() {
        match crate::workspace::lanes::explode_into_lane_files(&state.source) {
            Ok(lane_ws) if !lane_ws.lanes.is_empty() => {
                let mut exploded_ws = lane_ws.to_tona_workspace();
                exploded_ws.manifest.metadata = export_ws.manifest.metadata.clone();
                exploded_ws.manifest.master = export_ws.manifest.master.clone();
                exploded_ws.manifest.audio_lock = export_ws.manifest.audio_lock.clone();
                export_ws = exploded_ws;
            }
            Ok(_) => {}
            Err(err) => {
                tracing::debug!(
                    error = %err,
                    "prepare_workspace_for_export keeping single-file master_source"
                );
            }
        }
        let has_real_lanes = export_ws
            .manifest
            .tracks
            .iter()
            .any(|t| !matches!(t.id.as_str(), "01_drums" | "02_bass"));
        if has_real_lanes {
            export_ws
                .manifest
                .tracks
                .retain(|t| !matches!(t.id.as_str(), "01_drums" | "02_bass"));
            for (idx, entry) in export_ws.manifest.tracks.iter_mut().enumerate() {
                entry.index = idx;
            }
        }
    }
    export_ws
}

/// Track key of a `tracks/<key>.tona` stem path inside the `jj` working-copy tree, or `None` for
/// any other tree entry.
pub(crate) fn track_stem_key(tree_path: &str) -> Option<&str> {
    tree_path
        .strip_prefix(crate::ffi_studio_state::JJ_TRACKS_TREE_PREFIX)?
        .strip_suffix(crate::workspace::VS_FILE_EXTENSION_WITH_DOT)
}

/// `jj` operation description recorded when derived `tracks/*.tona` stems are rewritten to match
/// the restored `main.tona`.
const REDERIVE_TRACK_STEMS_DESCRIPTION: &str = "Re-derive track stems from main.tona";

/// Writes the re-derived `tracks/*.tona` stems into the `jj` working copy when they differ from
/// (or conflict in) the tree, so stems never carry merge conflicts of their own. No-op while
/// `main.tona` itself is conflicted: stems follow `main.tona` once it is resolved.
pub(crate) fn reconcile_derived_track_stems(state: &mut StudioInnerState, timestamp_ms: u64) {
    let Some(wc) = state.jj_repo.working_copy_commit() else {
        return;
    };
    if wc
        .tree
        .files
        .get(crate::ffi_studio_state::JJ_MAIN_TREE_PATH)
        .is_some_and(crate::workspace::JjMerge::is_conflicted)
    {
        return;
    }
    let stale_stems: Vec<(String, String)> = state
        .workspace
        .track_sources
        .iter()
        .map(|(track_key, source)| {
            (
                alloc::format!(
                    "{}{track_key}{}",
                    crate::ffi_studio_state::JJ_TRACKS_TREE_PREFIX,
                    crate::workspace::VS_FILE_EXTENSION_WITH_DOT
                ),
                source,
            )
        })
        .filter(|(tree_path, source)| {
            wc.tree
                .files
                .get(tree_path)
                .is_none_or(|merge| merge.is_conflicted() || merge.active_value() != *source)
        })
        .map(|(tree_path, source)| (tree_path, source.clone()))
        .collect();
    if stale_stems.is_empty() {
        return;
    }
    state.jj_repo.snapshot_working_copy_multi(
        stale_stems,
        None,
        REDERIVE_TRACK_STEMS_DESCRIPTION,
        timestamp_ms,
    );
}

/// Resolves a `jj` merge conflict on `file_path` by keeping side `side_index`, resolves the
/// project metadata with the same side when it is conflicted too, restores the working copy,
/// and re-derives the `tracks/*.tona` stems from the resolved `main.tona`.
///
/// # Errors
///
/// Returns the `jj` error when `file_path` (or the conflicted metadata) cannot be resolved.
pub(crate) fn resolve_jj_conflict_and_rederive(
    state: &mut StudioInnerState,
    file_path: &str,
    side_index: usize,
    timestamp_ms: u64,
) -> Result<(), String> {
    state
        .jj_repo
        .resolve_conflict_choose_side(file_path, side_index, timestamp_ms)?;
    let meta_path = crate::ffi_studio_state::JJ_PROJECT_META_TREE_PATH;
    if file_path != meta_path
        && state
            .jj_repo
            .get_file_merge(meta_path)
            .is_some_and(crate::workspace::JjMerge::is_conflicted)
    {
        state
            .jj_repo
            .resolve_conflict_choose_side(meta_path, side_index, timestamp_ms)?;
    }
    restore_working_copy_from_jj(state);
    reconcile_derived_track_stems(state, timestamp_ms);
    Ok(())
}

/// Resolves every conflicted non-stem file in the `jj` working copy by keeping side
/// `side_index`, then restores the working copy and re-derives the `tracks/*.tona` stems.
///
/// # Errors
///
/// Returns the first `jj` resolution error.
pub(crate) fn resolve_all_jj_conflicts_and_rederive(
    state: &mut StudioInnerState,
    side_index: usize,
    timestamp_ms: u64,
) -> Result<(), String> {
    let conflicted_paths: Vec<String> =
        state
            .jj_repo
            .working_copy_commit()
            .map_or_else(Vec::new, |wc| {
                wc.tree
                    .files
                    .iter()
                    .filter(|(path, merge)| merge.is_conflicted() && track_stem_key(path).is_none())
                    .map(|(path, _)| path.clone())
                    .collect()
            });
    for path in &conflicted_paths {
        state
            .jj_repo
            .resolve_conflict_choose_side(path, side_index, timestamp_ms)?;
    }
    restore_working_copy_from_jj(state);
    reconcile_derived_track_stems(state, timestamp_ms);
    Ok(())
}

pub(crate) fn restore_working_copy_from_jj(state: &mut StudioInnerState) {
    let Some(wc) = state.jj_repo.working_copy_commit().cloned() else {
        return;
    };
    if let Some(main_merge) = wc
        .tree
        .files
        .get(crate::ffi_studio_state::JJ_MAIN_TREE_PATH)
    {
        state.source.clone_from(main_merge.active_value());
    }
    if let Some(meta_merge) = wc
        .tree
        .files
        .get(crate::ffi_studio_state::JJ_PROJECT_META_TREE_PATH)
    {
        match serde_json::from_str::<crate::ffi_studio_state::StudioProjectMetadata>(
            meta_merge.active_value(),
        ) {
            Ok(restored_meta) => {
                state.metadata = restored_meta;
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "Failed parsing project_meta.json from jj working copy"
                );
            }
        }
    }
    for (path, merge_val) in &wc.tree.files {
        if let Some(track_key) = track_stem_key(path) {
            state
                .workspace
                .track_sources
                .insert(String::from(track_key), merge_val.active_value().clone());
        }
    }
    state.workspace.master_source.clone_from(&state.source);
    state.revision += 1;
    state.sha256_hex = compute_sha256_hex(&state.source);
    state.lens = extract_document_lens(&state.source);
    let main_is_resolved = wc
        .tree
        .files
        .get(crate::ffi_studio_state::JJ_MAIN_TREE_PATH)
        .is_none_or(|merge| !merge.is_conflicted());
    if main_is_resolved {
        // `tracks/*.tona` stems are projections of `main.tona`: re-derive them from the restored
        // source so a checkout, undo, merge, or resolution can never leave them stale or
        // conflicted on their own.
        sync_workspace_track_stems_from_source(
            &mut state.workspace,
            &mut state.metadata,
            &state.source,
            &state.lens,
        );
    }
    if let Some(graph) = compile(&state.source).graph {
        state.runtime.load_graph(graph, true);
        let (l, r) = state.runtime.render_live_block(DEFAULT_STEP_FRAMES);
        state.last_left = l;
        state.last_right = r;
    }
    let mut next_ws_files = crate::lens::workspace_files_from_source(&state.source);
    crate::lens::preserve_workspace_patch_files(&state.workspace_files, &mut next_ws_files);
    let changed_files = crate::lens::diff_workspace_files(&state.workspace_files, &next_ws_files);
    if !changed_files.is_empty() {
        state.workspace_rev = state.workspace_rev.saturating_add(1);
    }
    state.workspace_files = next_ws_files;
    state.last_changed_files = changed_files;
    state.last_changed_slices = vec![
        String::from("code"),
        String::from("tracks"),
        String::from("clips"),
        String::from("workspace"),
    ];
    if let Some(ref hash) = state.active_session_hash {
        state.collab_manager.sync_authoritative_source(
            hash,
            &state.source,
            "Restore working copy from jj",
        );
    }
}

pub(crate) use crate::ffi_clip_derivation::resolve_script_track_ident;

#[derive(Debug, PartialEq, Eq)]
enum AstStatementKey {
    Automate {
        target: String,
        clip: String,
        pt: usize,
    },
    TempoRamp {
        bar_tenths: i64,
    },
    MethodCall {
        target: String,
        method: String,
    },
    Declaration {
        name: String,
    },
    Assignment {
        target: String,
    },
}

impl AstStatementKey {
    fn from_statement(stmt: &crate::types::ast::Statement) -> Option<Self> {
        match stmt {
            crate::types::ast::Statement::ExpressionStatement {
                expression:
                    crate::types::ast::Expression::MethodCall {
                        object,
                        method,
                        named_args,
                        ..
                    },
                ..
            } => {
                let target = match object.as_ref() {
                    crate::types::ast::Expression::Identifier { name, .. } => name.to_string(),
                    _ => String::new(),
                };
                if method == "automate" {
                    let clip = named_args.as_ref().and_then(|m| m.get("clip")).map_or(
                        String::new(),
                        |e| match e {
                            crate::types::ast::Expression::SymbolTag { tag, .. } => tag.clone(),
                            _ => String::new(),
                        },
                    );
                    let pt = named_args
                        .as_ref()
                        .and_then(|m| m.get("pt"))
                        .map_or(0, |e| match e {
                            crate::types::ast::Expression::NumberLiteral { value, .. } => {
                                *value as usize
                            }
                            _ => 0,
                        });
                    Some(Self::Automate { target, clip, pt })
                } else if method == "tempo_ramp" {
                    let bar_tenths =
                        named_args
                            .as_ref()
                            .and_then(|m| m.get("bar"))
                            .map_or(0, |e| match e {
                                crate::types::ast::Expression::NumberLiteral { value, .. } => {
                                    (value * 10.0).round() as i64
                                }
                                _ => 0,
                            });
                    Some(Self::TempoRamp { bar_tenths })
                } else {
                    Some(Self::MethodCall {
                        target,
                        method: method.clone(),
                    })
                }
            }
            crate::types::ast::Statement::Declaration { name, .. } => {
                Some(Self::Declaration { name: name.clone() })
            }
            crate::types::ast::Statement::Assignment {
                target: crate::types::ast::Expression::Identifier { name, .. },
                ..
            } => Some(Self::Assignment {
                target: name.to_string(),
            }),
            _ => None,
        }
    }

    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Automate {
                    target: t1,
                    clip: c1,
                    pt: p1,
                },
                Self::Automate {
                    target: t2,
                    clip: c2,
                    pt: p2,
                },
            ) => t1 == t2 && c1 == c2 && p1 == p2,
            (Self::TempoRamp { bar_tenths: b1 }, Self::TempoRamp { bar_tenths: b2 }) => {
                (b1 - b2).abs() <= 2
            }
            (
                Self::MethodCall {
                    target: t1,
                    method: m1,
                },
                Self::MethodCall {
                    target: t2,
                    method: m2,
                },
            ) => t1 == t2 && m1 == m2 && !m1.is_empty(),
            (Self::Declaration { name: n1 }, Self::Declaration { name: n2 }) => n1 == n2,
            (Self::Assignment { target: t1 }, Self::Assignment { target: t2 }) => t1 == t2,
            _ => false,
        }
    }
}

pub(crate) fn clean_insert_statement_into_source(source: &str, statement: &str) -> String {
    let trimmed = statement.trim();
    if trimmed.is_empty() {
        return source.to_string();
    }
    if source.trim().is_empty() {
        return format!("{trimmed}\n");
    }

    let mut lines: Vec<String> = source.lines().map(String::from).collect();
    let parsed_pair = match (crate::parse_script(trimmed), crate::parse_script(source)) {
        (Ok(stmt_prog), Ok(src_prog)) => Some((stmt_prog, src_prog)),
        _ => None,
    };
    if let Some((stmt_prog, src_prog)) = parsed_pair
        && let Some(target_stmt) = stmt_prog.body.first()
        && let Some(target_key) = AstStatementKey::from_statement(target_stmt)
    {
        for existing_stmt in &src_prog.body {
            if let Some(existing_key) = AstStatementKey::from_statement(existing_stmt)
                && existing_key.matches(&target_key)
            {
                let loc = match existing_stmt {
                    crate::types::ast::Statement::ExpressionStatement { loc, .. }
                    | crate::types::ast::Statement::Declaration { loc, .. }
                    | crate::types::ast::Statement::Assignment { loc, .. } => Some(loc),
                    _ => None,
                };
                if let Some(loc) = loc
                    && loc.line > 0
                    && loc.line <= lines.len()
                {
                    lines[loc.line - 1] = trimmed.to_string();
                    return format!("{}\n", lines.join("\n"));
                }
            }
        }
    }

    lines.push(trimmed.to_string());
    format!("{}\n", lines.join("\n"))
}

pub(crate) fn extract_video_clips_from_graph(
    graph: &crate::types::CompiledGraph,
    track_id: &str,
) -> Vec<crate::ffi_studio_state::StudioArrangementClipState> {
    let Some(config) = graph.nodes.get(track_id) else {
        return Vec::new();
    };
    let Some(val) = config.params.get("video_schedule") else {
        return Vec::new();
    };
    let Ok(sched) =
        serde_json::from_value::<crate::video_timeline::VideoTrackSchedule>(val.clone())
    else {
        return Vec::new();
    };
    sched
        .entries
        .iter()
        .enumerate()
        .map(|(i, entry)| {
            let length_bars = (entry.duration_beats / 4.0).max(0.25);
            crate::ffi_studio_state::StudioArrangementClipState {
                clip_id: format!("{track_id}_{i}"),
                track_id: track_id.to_string(),
                label: entry.source.display_name().to_string(),
                start_bar: (entry.start_beat / 4.0) + 1.0,
                length_bars,
                slip_offset_beats: 0.0,
                loop_length_bars: length_bars,
                is_midi: false,
                color_hex: String::from("#06B6D4"),
                polymeter_badge: entry.transition.as_str().to_string(),
                muted: false,
                gain_db: 0.0,
                curve_tension: 0.35,
                fade_in_beats: entry.fade_in_beats,
                fade_out_beats: 0.0,
                automation_points: Vec::new(),
                waveform_peaks: Vec::new(),
                sample_path: None,
                sample_display_name: None,
                warp_mode: None,
                clip_bpm: None,
                pitch_semitones: None,
                is_reversed: false,
                loop_enabled: None,
                fade_in_curve: None,
                fade_out_curve: None,
                waveform_pyramid: None,
            }
        })
        .collect()
}

pub(crate) fn ensure_track_clips_populated_for_source(
    metadata: &mut crate::ffi_studio_state::StudioProjectMetadata,
    track_id: &str,
    source: &str,
    lens: &crate::lens::TonaDocumentLens,
) {
    let needs_populate = metadata
        .arrangement_clips
        .get(track_id)
        .is_none_or(Vec::is_empty);
    if needs_populate {
        let compiled_graph = compile(source).graph;
        let mut clips =
            extract_clips_from_source_for_track(track_id, source, lens, compiled_graph.as_ref());
        if clips.is_empty()
            && let Some(ref graph) = compiled_graph
        {
            clips = extract_video_clips_from_graph(graph, track_id);
        }
        metadata
            .arrangement_clips
            .insert(String::from(track_id), clips);
    }
}

pub(crate) fn sync_arrangement_clips_from_source(
    metadata: &mut crate::ffi_studio_state::StudioProjectMetadata,
    source: &str,
    lens: &crate::lens::TonaDocumentLens,
) {
    sync_arrangement_clips_from_source_with_samples(metadata, source, lens, |_| None);
}

pub(crate) fn sync_arrangement_clips_from_source_with_samples<'a, F>(
    metadata: &mut crate::ffi_studio_state::StudioProjectMetadata,
    source: &str,
    lens: &crate::lens::TonaDocumentLens,
    mut sample_lookup: F,
) where
    F: FnMut(&str) -> Option<&'a crate::runtime::SampleBuffer>,
{
    let compile_res = compile(source);
    let compiled_graph = compile_res.graph;
    let maybe_song_block = compile_res.ast.as_ref().and_then(|prog| {
        prog.body.iter().find_map(|s| match s {
            crate::types::ast::Statement::Song(sb) => Some(sb),
            _ => None,
        })
    });
    for inst in &lens.instruments {
        let clips = crate::ffi_clip_derivation::extract_clips_from_source_for_track_with_samples(
            &inst.instrument_id,
            source,
            lens,
            compiled_graph.as_ref(),
            maybe_song_block,
            &mut sample_lookup,
        );
        metadata
            .arrangement_clips
            .insert(inst.instrument_id.clone(), clips);
    }
    let track_ids: Vec<String> = metadata
        .track_mix_states
        .iter()
        .map(|t| t.track_id.clone())
        .collect();
    for tid in track_ids {
        let clips = crate::ffi_clip_derivation::extract_clips_from_source_for_track_with_samples(
            &tid,
            source,
            lens,
            compiled_graph.as_ref(),
            maybe_song_block,
            &mut sample_lookup,
        );
        if !clips.is_empty() {
            metadata.arrangement_clips.insert(tid, clips);
        }
    }
    if let Some(ref graph) = compiled_graph {
        for (node_id, config) in &graph.nodes {
            let canonical =
                crate::audio_engine_bridge::resolve_canonical_module(&config.module_type);
            if canonical == audio_engine::modules::names::MODULE_VIDEO_OUT
                || config.params.contains_key("video_schedule")
            {
                let vclips = extract_video_clips_from_graph(graph, node_id);
                if !vclips.is_empty() {
                    metadata.arrangement_clips.insert(node_id.clone(), vclips);
                }
            }
        }
    }
}

pub(crate) fn default_studio_project_metadata() -> crate::ffi_studio_state::StudioProjectMetadata {
    let ws = default_studio_workspace();
    derive_project_metadata_from_workspace(crate::collab::DEFAULT_INITIAL_SCRIPT, &ws, None)
}
