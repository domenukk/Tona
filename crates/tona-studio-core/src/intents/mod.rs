use alloc::string::String;
use core::fmt;

use serde::{Deserialize, Serialize};
use tona_studio_protocol::intent::StudioIntent;
pub use tona_studio_protocol::server::{DomainKind, StateDelta, StudioSlice};

use crate::{
    slices::{
        extract_arrangement_slice, extract_devices_slice, extract_live_slice,
        extract_pattern_editor_slice, extract_tracks_mixer_slice, extract_transport_slice,
        extract_workspace_slice,
    },
    state::StudioState,
};

pub mod automation;
pub(crate) mod code_sync;
pub mod devices;
pub mod live;
pub mod mixer;

pub use code_sync::sync_state_from_code_lens;
#[cfg(feature = "tonalang")]
pub use code_sync::sync_state_with_document_lens;
pub use live::{
    GoTarget, LiveConsoleCommand, LoopTarget, execute_live_command, execute_live_command_str,
    parse_live_command,
};
pub mod patterns;
pub mod sections;
pub mod timeline;
pub mod transport;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reject {
    pub code: u32,
    pub reason: String,
}

impl Reject {
    #[must_use]
    pub fn new(code: u32, reason: impl Into<String>) -> Self {
        Self {
            code,
            reason: reason.into(),
        }
    }

    #[must_use]
    pub fn not_found(reason: impl Into<String>) -> Self {
        Self::new(404, reason)
    }

    #[must_use]
    pub fn bad_request(reason: impl Into<String>) -> Self {
        Self::new(400, reason)
    }

    #[must_use]
    pub fn conflict(reason: impl Into<String>) -> Self {
        Self::new(409, reason)
    }
}

impl fmt::Display for Reject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Reject({}): {}", self.code, self.reason)
    }
}

/// Validates a candidate `.tona` source produced by a UI `StudioIntent` against the
/// `tonalang` lexer, parser, and evaluator (`SPEC.md` §19.1).
///
/// # Errors
/// Returns [`Reject`] (`422`) if `candidate_source` contains lexical, syntactic, or compile errors.
#[cfg(feature = "tonalang")]
pub fn validate_ui_intent_candidate_source(candidate_source: &str) -> Result<(), Reject> {
    let compile_res = tonalang::lens::compile_cached_arc(candidate_source);
    if let Some(diag) = compile_res
        .diagnostics
        .iter()
        .find(|d| d.severity == tonalang::types::constants::SEVERITY_ERROR)
    {
        return Err(Reject::new(
            422,
            alloc::format!(
                "UI intent rejected (compile error at {}:{}): {}",
                diag.line,
                diag.column,
                diag.message
            ),
        ));
    }
    if compile_res.graph.is_none() {
        return Err(Reject::new(
            422,
            "UI intent rejected: candidate source failed to produce a valid compiled graph",
        ));
    }
    Ok(())
}

/// Joins `candidate_source` with `workspace_files` (`tracks/*.tona`) when `candidate_source` carries
/// `use "tracks/..."` imports so multi-file `main.tona` validation resolves imported lanes (`[P0-7]`).
#[cfg(feature = "tonalang")]
#[must_use]
pub(crate) fn effective_validation_source(
    candidate_source: &str,
    workspace_files: &alloc::collections::BTreeMap<String, String>,
) -> String {
    if workspace_files.is_empty() || !candidate_source.contains("use \"tracks/") {
        return String::from(candidate_source);
    }
    let mut lanes = alloc::vec::Vec::new();
    for (path, src) in workspace_files {
        if let Some(stem) = path
            .strip_prefix("tracks/")
            .and_then(|s| s.strip_suffix(".tona"))
        {
            lanes.push(tonalang::workspace::lanes::LaneFile {
                track: String::from(stem),
                path: path.clone(),
                source: src.clone(),
            });
        }
    }
    if lanes.is_empty() {
        return String::from(candidate_source);
    }
    let ws = tonalang::workspace::lanes::LaneWorkspace {
        main_source: String::from(candidate_source),
        lanes,
    };
    tonalang::workspace::lanes::join_lane_files(&ws)
}

/// Validates a candidate `.tona` source against `previous_source`, ensuring any parseable script
/// remains parseable and any cleanly compiling script continues to compile without errors.
#[cfg(feature = "tonalang")]
pub(crate) fn validate_ui_intent_candidate_source_against(
    previous_source: &str,
    candidate_source: &str,
) -> Result<(), Reject> {
    let empty_ws = alloc::collections::BTreeMap::new();
    validate_ui_intent_candidate_source_against_with_workspace(
        previous_source,
        candidate_source,
        &empty_ws,
    )
}

#[cfg(feature = "tonalang")]
pub(crate) fn validate_ui_intent_candidate_source_against_with_workspace(
    previous_source: &str,
    candidate_source: &str,
    workspace_files: &alloc::collections::BTreeMap<String, String>,
) -> Result<(), Reject> {
    let prev_eff = effective_validation_source(previous_source, workspace_files);
    let cand_eff = effective_validation_source(candidate_source, workspace_files);
    if prev_eff.trim().is_empty() {
        if cand_eff.trim().is_empty() {
            return Ok(());
        }
        return validate_ui_intent_candidate_source(&cand_eff);
    }
    if validate_ui_intent_candidate_source(&prev_eff).is_ok() {
        return validate_ui_intent_candidate_source(&cand_eff);
    }
    if !mixer::has_parseable_script(&prev_eff) {
        return Ok(());
    }
    tonalang::parse_script(&cand_eff)
        .map(|_prog| ())
        .map_err(|err| {
            Reject::new(
                422,
                alloc::format!("UI intent rejected (parse error): {err}"),
            )
        })
}

/// Dispatches and applies a [`StudioIntent`] against [`StudioState`], atomically rolling back
/// [`StudioState`] if intent lowering or candidate source validation fails.
///
/// # Errors
/// Returns [`Reject`] if intent validation fails.
pub fn reduce_intent(state: &mut StudioState, intent: StudioIntent) -> Result<StateDelta, Reject> {
    let snapshot = state.clone();
    match reduce_intent_inner(state, intent) {
        Ok(delta) => Ok(delta),
        Err(reject) => {
            *state = snapshot;
            Err(reject)
        }
    }
}

pub(crate) fn reduce_intent_in_place(
    state: &mut StudioState,
    intent: StudioIntent,
) -> Result<StateDelta, Reject> {
    reduce_intent_inner(state, intent)
}

fn reduce_intent_inner(
    state: &mut StudioState,
    intent: StudioIntent,
) -> Result<StateDelta, Reject> {
    #[cfg(feature = "tonalang")]
    enforce_locked_track_directives(state, &intent)?;

    let is_code = matches!(&intent, StudioIntent::EditCodeText { .. });
    let is_device_param = matches!(&intent, StudioIntent::SetDeviceParam { .. });
    let is_devices = matches!(
        &intent,
        StudioIntent::InsertDevice { .. }
            | StudioIntent::RemoveDevice { .. }
            | StudioIntent::ReorderDevice { .. }
            | StudioIntent::ToggleDeviceBypass { .. }
            | StudioIntent::SetDeviceParam { .. }
            | StudioIntent::ResetDeviceParam { .. }
            | StudioIntent::AddModulator { .. }
            | StudioIntent::SetModulationDepth { .. }
            | StudioIntent::RemoveModulator { .. }
            | StudioIntent::UpsertAutomationPoint { .. }
            | StudioIntent::MoveAutomationPoint { .. }
            | StudioIntent::DeleteAutomationPoint { .. }
            | StudioIntent::SetAutomationCurve { .. }
    );
    let is_arrangement = matches!(
        &intent,
        StudioIntent::MoveClip { .. }
            | StudioIntent::TrimClipStart { .. }
            | StudioIntent::TrimClipEnd { .. }
            | StudioIntent::SlipClipContent { .. }
            | StudioIntent::SplitClip { .. }
            | StudioIntent::DuplicateClip { .. }
            | StudioIntent::PasteClips { .. }
            | StudioIntent::DeleteClips { .. }
            | StudioIntent::SetClipGainDb { .. }
            | StudioIntent::SetClipFade { .. }
            | StudioIntent::ToggleClipMute { .. }
            | StudioIntent::RenameClip { .. }
            | StudioIntent::SetClipColor { .. }
            | StudioIntent::UpsertMarker { .. }
            | StudioIntent::DeleteMarker { .. }
            | StudioIntent::AddSection { .. }
            | StudioIntent::ResizeSection { .. }
            | StudioIntent::RenameSection { .. }
            | StudioIntent::DuplicateSection { .. }
            | StudioIntent::DeleteSection { .. }
    );
    let is_track_topology_change = matches!(
        &intent,
        StudioIntent::AddTrack { .. }
            | StudioIntent::DuplicateTrack { .. }
            | StudioIntent::DeleteTrack { .. }
            | StudioIntent::ReorderTrack { .. }
    );
    let is_mixer = matches!(
        &intent,
        StudioIntent::AddTrack { .. }
            | StudioIntent::DuplicateTrack { .. }
            | StudioIntent::DeleteTrack { .. }
            | StudioIntent::RenameTrack { .. }
            | StudioIntent::ReorderTrack { .. }
            | StudioIntent::SetTrackColor { .. }
            | StudioIntent::SetTrackVolumeDb { .. }
            | StudioIntent::SetTrackPan { .. }
            | StudioIntent::ToggleTrackMute { .. }
            | StudioIntent::ToggleTrackSolo { .. }
            | StudioIntent::ToggleTrackArm { .. }
            | StudioIntent::SetTrackSendLevel { .. }
    );
    let is_pattern = matches!(
        &intent,
        StudioIntent::ToggleDrumStep { .. }
            | StudioIntent::SetDrumStepVelocity { .. }
            | StudioIntent::SetDrumEuclid { .. }
            | StudioIntent::AddNote { .. }
            | StudioIntent::MoveNotes { .. }
            | StudioIntent::ResizeNotes { .. }
            | StudioIntent::DeleteNotes { .. }
            | StudioIntent::SetNoteVelocity { .. }
            | StudioIntent::SetNoteExpression { .. }
            | StudioIntent::QuantizeNotes { .. }
    );
    let is_live = matches!(
        &intent,
        StudioIntent::LaunchScene { .. }
            | StudioIntent::LaunchClipSlot { .. }
            | StudioIntent::StopClipTrack { .. }
            | StudioIntent::ReturnToArrangement { .. }
            | StudioIntent::SetSceneFollowAction { .. }
    );
    let is_transport = matches!(
        &intent,
        StudioIntent::SetLoopRegion { .. }
            | StudioIntent::ToggleLoop { .. }
            | StudioIntent::SetTempoBpm { .. }
            | StudioIntent::SetTimeSignature { .. }
    );

    #[cfg(feature = "tonalang")]
    let is_reorder_track = matches!(&intent, StudioIntent::ReorderTrack { .. });
    #[cfg(feature = "tonalang")]
    let single_lane_name = single_lane_target_track_id(&intent)
        .and_then(|tid| state.find_track(tid).map(|t| t.name.clone()));
    let prev_had_entities = state
        .tracks
        .iter()
        .any(|t| !t.name.eq_ignore_ascii_case("master"))
        || !state.sections.is_empty();
    let prev_code = state.code_text.clone();
    #[cfg(feature = "tonalang")]
    let prev_ws_rev = state.workspace_rev;
    #[cfg(feature = "tonalang")]
    let prev_files = if is_code {
        alloc::collections::BTreeMap::new()
    } else {
        state.workspace_files()
    };
    let mut code_synced_song_only = false;
    let mut delta = match intent {
        StudioIntent::EditCodeText { new_text } => {
            state.code_text = new_text;
            #[cfg(feature = "tonalang")]
            let synced_fast = code_sync::sync_state_after_song_edit(state, &prev_code, true, None);
            #[cfg(not(feature = "tonalang"))]
            let synced_fast = false;
            if synced_fast {
                code_synced_song_only = true;
            } else {
                sync_state_from_code_lens(state);
            }
            let op_id = state.next_op_id();
            state.bump_revision();
            StateDelta::new(op_id, "Edit code text", DomainKind::Code)
        }
        StudioIntent::MoveClip { .. }
        | StudioIntent::TrimClipStart { .. }
        | StudioIntent::TrimClipEnd { .. }
        | StudioIntent::SlipClipContent { .. }
        | StudioIntent::SplitClip { .. }
        | StudioIntent::DuplicateClip { .. }
        | StudioIntent::PasteClips { .. }
        | StudioIntent::DeleteClips { .. }
        | StudioIntent::SetClipGainDb { .. }
        | StudioIntent::SetClipFade { .. }
        | StudioIntent::ToggleClipMute { .. }
        | StudioIntent::RenameClip { .. }
        | StudioIntent::SetClipColor { .. }
        | StudioIntent::UpsertMarker { .. }
        | StudioIntent::DeleteMarker { .. } => timeline::handle_timeline_intent(state, intent)?,

        StudioIntent::AddTrack { .. }
        | StudioIntent::DuplicateTrack { .. }
        | StudioIntent::DeleteTrack { .. }
        | StudioIntent::RenameTrack { .. }
        | StudioIntent::ReorderTrack { .. }
        | StudioIntent::SetTrackColor { .. }
        | StudioIntent::SetTrackVolumeDb { .. }
        | StudioIntent::SetTrackPan { .. }
        | StudioIntent::ToggleTrackMute { .. }
        | StudioIntent::ToggleTrackSolo { .. }
        | StudioIntent::ToggleTrackArm { .. }
        | StudioIntent::SetTrackSendLevel { .. } => mixer::handle_mixer_intent(state, intent)?,

        StudioIntent::InsertDevice { .. }
        | StudioIntent::RemoveDevice { .. }
        | StudioIntent::ReorderDevice { .. }
        | StudioIntent::ToggleDeviceBypass { .. }
        | StudioIntent::SetDeviceParam { .. }
        | StudioIntent::ResetDeviceParam { .. }
        | StudioIntent::AddModulator { .. }
        | StudioIntent::SetModulationDepth { .. }
        | StudioIntent::RemoveModulator { .. }
        | StudioIntent::UpsertAutomationPoint { .. }
        | StudioIntent::MoveAutomationPoint { .. }
        | StudioIntent::DeleteAutomationPoint { .. }
        | StudioIntent::SetAutomationCurve { .. } => devices::handle_devices_intent(state, intent)?,

        StudioIntent::ToggleDrumStep { .. }
        | StudioIntent::SetDrumStepVelocity { .. }
        | StudioIntent::SetDrumEuclid { .. }
        | StudioIntent::AddNote { .. }
        | StudioIntent::MoveNotes { .. }
        | StudioIntent::ResizeNotes { .. }
        | StudioIntent::DeleteNotes { .. }
        | StudioIntent::SetNoteVelocity { .. }
        | StudioIntent::SetNoteExpression { .. }
        | StudioIntent::QuantizeNotes { .. } => patterns::handle_patterns_intent(state, intent)?,

        StudioIntent::AddSection { .. }
        | StudioIntent::ResizeSection { .. }
        | StudioIntent::RenameSection { .. }
        | StudioIntent::DuplicateSection { .. }
        | StudioIntent::DeleteSection { .. } => sections::handle_sections_intent(state, intent)?,

        StudioIntent::LaunchScene { .. }
        | StudioIntent::LaunchClipSlot { .. }
        | StudioIntent::StopClipTrack { .. }
        | StudioIntent::ReturnToArrangement { .. }
        | StudioIntent::SetSceneFollowAction { .. } => live::handle_live_intent(state, intent)?,

        StudioIntent::ExecuteLiveCommand { command } => {
            let mut delta = live::execute_live_command_str(state, &command)?;
            state.slice_versions.bump_transport();
            state.slice_versions.bump_live();
            let mut changed_slices = alloc::vec![
                StudioSlice::Transport(extract_transport_slice(state)),
                StudioSlice::Live(extract_live_slice(state)),
            ];
            if state.code_text != prev_code {
                #[cfg(feature = "tonalang")]
                reconcile_workspace_files_after_intent(state, &prev_files, None);
                state.slice_versions.bump_workspace();
                changed_slices.push(StudioSlice::Workspace(extract_workspace_slice(state)));
            }
            delta.rev = state.revision;
            delta.changed_slices = changed_slices;
            return Ok(delta);
        }

        StudioIntent::SetLoopRegion { .. }
        | StudioIntent::ToggleLoop { .. }
        | StudioIntent::SetTempoBpm { .. }
        | StudioIntent::SetTimeSignature { .. } => {
            transport::handle_transport_intent(state, intent)?
        }
    };

    #[cfg(feature = "tonalang")]
    if !is_code && state.code_text != prev_code {
        validate_ui_intent_candidate_source_against_with_workspace(
            &prev_code,
            &state.code_text,
            &prev_files,
        )?;
    }

    #[cfg(feature = "tonalang")]
    if !is_code
        && state.code_text != prev_code
        && !(is_reorder_track && state.workspace_rev > prev_ws_rev)
    {
        reconcile_workspace_files_after_intent(state, &prev_files, single_lane_name.as_deref());
    }

    let mut changed_slices = alloc::vec::Vec::new();
    if is_device_param {
        state.slice_versions.bump_devices();
        state.slice_versions.bump_workspace();
        changed_slices.push(StudioSlice::Devices(extract_devices_slice(state)));
        changed_slices.push(StudioSlice::Workspace(extract_workspace_slice(state)));
    } else if is_devices {
        state.slice_versions.bump_devices();
        changed_slices.push(StudioSlice::Devices(extract_devices_slice(state)));
    } else if is_arrangement {
        state.slice_versions.bump_arrangement();
        changed_slices.push(StudioSlice::Arrangement(extract_arrangement_slice(state)));
    } else if is_mixer {
        state.slice_versions.bump_tracks_mixer();
        changed_slices.push(StudioSlice::TracksMixer(extract_tracks_mixer_slice(state)));
        if is_track_topology_change {
            state.slice_versions.bump_arrangement();
            changed_slices.push(StudioSlice::Arrangement(extract_arrangement_slice(state)));
        }
    } else if is_pattern {
        state.slice_versions.bump_pattern_editor();
        changed_slices.push(StudioSlice::PatternEditor(extract_pattern_editor_slice(
            state,
        )));
    } else if is_live {
        state.slice_versions.bump_live();
        changed_slices.push(StudioSlice::Live(extract_live_slice(state)));
    } else if is_transport {
        state.slice_versions.bump_transport();
        changed_slices.push(StudioSlice::Transport(extract_transport_slice(state)));
    } else if is_code {
        let next_has_entities = state
            .tracks
            .iter()
            .any(|t| !t.name.eq_ignore_ascii_case("master"))
            || !state.sections.is_empty();
        let emit_all_code_slices = prev_had_entities || next_has_entities;

        state.slice_versions.bump_workspace();
        state.slice_versions.bump_transport();
        changed_slices.push(StudioSlice::Workspace(extract_workspace_slice(state)));
        changed_slices.push(StudioSlice::Transport(extract_transport_slice(state)));
        if code_synced_song_only {
            state.slice_versions.bump_arrangement();
            changed_slices.push(StudioSlice::Arrangement(extract_arrangement_slice(state)));
        } else if emit_all_code_slices {
            state.slice_versions.bump_tracks_mixer();
            state.slice_versions.bump_arrangement();
            state.slice_versions.bump_devices();
            state.slice_versions.bump_pattern_editor();
            state.slice_versions.bump_live();
            changed_slices.push(StudioSlice::TracksMixer(extract_tracks_mixer_slice(state)));
            changed_slices.push(StudioSlice::Arrangement(extract_arrangement_slice(state)));
            changed_slices.push(StudioSlice::Devices(extract_devices_slice(state)));
            changed_slices.push(StudioSlice::PatternEditor(extract_pattern_editor_slice(
                state,
            )));
            changed_slices.push(StudioSlice::Live(extract_live_slice(state)));
        }
    }

    if state.code_text != prev_code && !is_code && !is_device_param {
        state.slice_versions.bump_workspace();
        changed_slices.push(StudioSlice::Workspace(extract_workspace_slice(state)));
    }

    delta.rev = state.revision;
    delta.changed_slices = changed_slices;
    Ok(delta)
}

#[cfg(feature = "tonalang")]
fn enforce_locked_track_directives(
    state: &StudioState,
    intent: &StudioIntent,
) -> Result<(), Reject> {
    const ROLE_LOCKED: &str = "locked";

    let mut target_ids: alloc::vec::Vec<tona_studio_protocol::ids::TrackId> =
        alloc::vec::Vec::new();
    if let Some(tid) = single_lane_target_track_id(intent) {
        target_ids.push(tid);
    }
    match intent {
        StudioIntent::DeleteTrack { track_id }
        | StudioIntent::RenameTrack { track_id, .. }
        | StudioIntent::ReorderTrack { track_id, .. }
        | StudioIntent::ToggleTrackArm { track_id } => {
            if !target_ids.contains(track_id) {
                target_ids.push(*track_id);
            }
        }
        StudioIntent::MoveClip {
            track_id,
            target_track_id,
            ..
        } => {
            if !target_ids.contains(track_id) {
                target_ids.push(*track_id);
            }
            if let Some(dst_tid) = target_track_id
                && !target_ids.contains(dst_tid)
            {
                target_ids.push(*dst_tid);
            }
        }
        _ => {}
    }
    if target_ids.is_empty() {
        return Ok(());
    }
    let locks = tonalang::lens::workspace::parse_track_role_locks(&state.code_text);
    if locks.is_empty() {
        return Ok(());
    }
    for tid in target_ids {
        if let Some(track) = state.find_track(tid)
            && let Some(role) = tonalang::lens::workspace::track_role_lock_for(&locks, &track.name)
            && role.trim().eq_ignore_ascii_case(ROLE_LOCKED)
        {
            tracing::warn!(
                track = %track.name,
                "Rejected StudioIntent targeting locked track"
            );
            return Err(Reject::conflict(alloc::format!(
                "Track '{}' is locked ('// role_lock: {} locked')",
                track.name,
                track.name
            )));
        }
    }
    Ok(())
}

#[cfg(feature = "tonalang")]
fn single_lane_target_track_id(
    intent: &StudioIntent,
) -> Option<tona_studio_protocol::ids::TrackId> {
    match intent {
        StudioIntent::SetTrackColor { track_id, .. }
        | StudioIntent::SetTrackVolumeDb { track_id, .. }
        | StudioIntent::SetTrackPan { track_id, .. }
        | StudioIntent::ToggleTrackMute { track_id }
        | StudioIntent::SetTrackSendLevel { track_id, .. }
        | StudioIntent::InsertDevice { track_id, .. }
        | StudioIntent::RemoveDevice { track_id, .. }
        | StudioIntent::ReorderDevice { track_id, .. }
        | StudioIntent::ToggleDeviceBypass { track_id, .. }
        | StudioIntent::SetDeviceParam { track_id, .. }
        | StudioIntent::ResetDeviceParam { track_id, .. }
        | StudioIntent::AddModulator { track_id, .. }
        | StudioIntent::SetModulationDepth { track_id, .. }
        | StudioIntent::RemoveModulator { track_id, .. }
        | StudioIntent::UpsertAutomationPoint { track_id, .. }
        | StudioIntent::MoveAutomationPoint { track_id, .. }
        | StudioIntent::DeleteAutomationPoint { track_id, .. }
        | StudioIntent::SetAutomationCurve { track_id, .. }
        | StudioIntent::TrimClipStart { track_id, .. }
        | StudioIntent::TrimClipEnd { track_id, .. }
        | StudioIntent::SlipClipContent { track_id, .. }
        | StudioIntent::SplitClip { track_id, .. }
        | StudioIntent::DuplicateClip { track_id, .. }
        | StudioIntent::DeleteClips { track_id, .. }
        | StudioIntent::SetClipGainDb { track_id, .. }
        | StudioIntent::SetClipFade { track_id, .. }
        | StudioIntent::ToggleClipMute { track_id, .. }
        | StudioIntent::RenameClip { track_id, .. }
        | StudioIntent::SetClipColor { track_id, .. }
        | StudioIntent::ToggleDrumStep { track_id, .. }
        | StudioIntent::SetDrumStepVelocity { track_id, .. }
        | StudioIntent::SetDrumEuclid { track_id, .. }
        | StudioIntent::AddNote { track_id, .. }
        | StudioIntent::MoveNotes { track_id, .. }
        | StudioIntent::ResizeNotes { track_id, .. }
        | StudioIntent::DeleteNotes { track_id, .. }
        | StudioIntent::SetNoteVelocity { track_id, .. }
        | StudioIntent::SetNoteExpression { track_id, .. }
        | StudioIntent::QuantizeNotes { track_id, .. } => Some(*track_id),
        StudioIntent::PasteClips {
            target_track_id, ..
        } => Some(*target_track_id),
        StudioIntent::MoveClip {
            track_id,
            target_track_id,
            ..
        } if target_track_id.is_none() || target_track_id == &Some(*track_id) => Some(*track_id),
        _ => None,
    }
}

#[cfg(feature = "tonalang")]
fn reconcile_workspace_files_after_intent(
    state: &mut StudioState,
    prev_files: &alloc::collections::BTreeMap<String, String>,
    single_lane_name: Option<&str>,
) {
    let mut next_files = tonalang::lens::workspace_files_from_source(&state.code_text);
    tonalang::lens::preserve_workspace_companion_files(prev_files, &mut next_files);
    if let Some(raw_lane) = single_lane_name
        && !raw_lane.eq_ignore_ascii_case("master")
    {
        let slug = tonalang::lens::workspace::sanitize_track_ident(raw_lane);
        let raw_path = alloc::format!("tracks/{}.tona", raw_lane.trim());
        let slug_path = alloc::format!("tracks/{slug}.tona");
        if let Some(target_key) = prev_files
            .keys()
            .find(|k| k.eq_ignore_ascii_case(&raw_path) || k.eq_ignore_ascii_case(&slug_path))
            .cloned()
        {
            let prev_lane_src = prev_files
                .get(&target_key)
                .map_or_else(String::new, Clone::clone);
            let cand_lane_src = next_files
                .get(&target_key)
                .cloned()
                .unwrap_or_else(|| prev_lane_src.clone());
            let mut isolated = prev_files.clone();
            isolated.insert(target_key, cand_lane_src);
            if let Some(main_src) = next_files.get("main.tona").cloned() {
                isolated.insert(String::from("main.tona"), main_src);
            }
            next_files = isolated;
        }
    }
    let changed = tonalang::lens::diff_workspace_files(prev_files, &next_files);
    if !changed.is_empty() {
        state.workspace_rev = state.workspace_rev.saturating_add(1);
    }
    state.workspace_files = next_files;
    state.last_changed_files = changed;
}

#[cfg(all(test, feature = "tonalang"))]
mod tests {
    use tona_studio_protocol::ids::{DeviceId, ParamId};

    use super::*;

    #[test]
    fn test_set_tempo_bpm_emits_transport_and_workspace_slices_and_preserves_comments() {
        let mut state = StudioState::new();
        let initial_code = r#"// bpm: 128 in comment must not be touched
bpm: 128
kick = Drum(#kick)
"#;
        reduce_intent(
            &mut state,
            StudioIntent::EditCodeText {
                new_text: String::from(initial_code),
            },
        )
        .expect("EditCodeText should succeed");

        assert_eq!(state.transport.bpm, 128.0);

        let delta = reduce_intent(&mut state, StudioIntent::SetTempoBpm { bpm: 140.0 })
            .expect("SetTempoBpm should succeed");

        assert_eq!(state.transport.bpm, 140.0);
        assert!(
            state
                .code_text
                .contains("// bpm: 128 in comment must not be touched")
        );
        assert!(state.code_text.contains("bpm: 140"));

        let has_transport = delta.changed_slices.iter().any(|s| {
            matches!(
                s,
                StudioSlice::Transport(tr) if (tr.bpm - 140.0).abs() < 1e-6
            )
        });
        let has_workspace = delta.changed_slices.iter().any(|s| {
            matches!(
                s,
                StudioSlice::Workspace(ws)
                    if ws.code_text.contains("// bpm: 128 in comment must not be touched")
                        && ws.code_text.contains("bpm: 140")
            )
        });
        assert!(
            has_transport,
            "SetTempoBpm must emit StudioSlice::Transport"
        );
        assert!(
            has_workspace,
            "SetTempoBpm must emit StudioSlice::Workspace when code_text changes"
        );
    }

    #[test]
    fn test_duplicate_track_emits_tracks_mixer_and_workspace_slices() {
        let mut state = StudioState::new();
        reduce_intent(
            &mut state,
            StudioIntent::EditCodeText {
                new_text: String::from(
                    r#"bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 1200hz)
"#,
                ),
            },
        )
        .expect("EditCodeText should succeed");

        let lead_id = state
            .tracks
            .iter()
            .find(|t| t.name == "lead")
            .expect("lead track should exist")
            .id;
        let prev_len = state.tracks.len();

        let delta = reduce_intent(
            &mut state,
            StudioIntent::DuplicateTrack { track_id: lead_id },
        )
        .expect("DuplicateTrack should succeed");

        assert_eq!(state.tracks.len(), prev_len + 1);
        let has_mixer = delta
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::TracksMixer(tm) if tm.tracks.len() == prev_len + 1));
        let has_workspace = delta.changed_slices.iter().any(|s| {
            matches!(
                s,
                StudioSlice::Workspace(ws)
                    if ws.code_text.contains("lead_2 = PolySynth(waveform: #saw, cutoff: 1200hz)")
            )
        });
        assert!(
            has_mixer,
            "DuplicateTrack must emit StudioSlice::TracksMixer"
        );
        assert!(
            has_workspace,
            "DuplicateTrack must emit StudioSlice::Workspace when code_text is updated"
        );
    }

    #[test]
    fn test_execute_live_command_emits_transport_and_live_slices() {
        let mut state = StudioState::new();
        let delta = reduce_intent(
            &mut state,
            StudioIntent::ExecuteLiveCommand {
                command: String::from("loop 1..5"),
            },
        )
        .expect("ExecuteLiveCommand should succeed");

        assert!(state.transport.loop_enabled);
        let has_transport = delta
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::Transport(tr) if tr.loop_enabled));
        let has_live = delta
            .changed_slices
            .iter()
            .any(|s| matches!(s, StudioSlice::Live(_)));
        assert!(
            has_transport,
            "ExecuteLiveCommand must emit StudioSlice::Transport"
        );
        assert!(has_live, "ExecuteLiveCommand must emit StudioSlice::Live");
    }

    /// 1-based registry `ParamId` of `param` on `module`, derived from the engine registry.
    fn registry_param_id(module: &str, param: &str) -> ParamId {
        let schema = tonalang::lens::module_param_schema(module).expect("registered module");
        let index = schema
            .iter()
            .position(|entry| entry.name == param)
            .unwrap_or_else(|| panic!("'{param}' in {module} schema: {schema:?}"));
        ParamId(u16::try_from(index + 1).expect("small schema"))
    }

    #[test]
    fn test_ui_device_id_101_and_registry_param_id_edits_named_args() {
        let mut state = StudioState::new();
        reduce_intent(
            &mut state,
            StudioIntent::EditCodeText {
                new_text: String::from(
                    r#"bpm: 120
kick = Drum(#kick, tune: 55hz, decay: 0.32)
"#,
                ),
            },
        )
        .expect("EditCodeText should succeed");

        let kick_track = state
            .tracks
            .iter()
            .find(|t| t.name == "kick")
            .expect("kick track should exist");
        assert_ne!(kick_track.devices.len(), 0);
        let kick_id = kick_track.id;

        reduce_intent(
            &mut state,
            StudioIntent::SetDeviceParam {
                track_id: kick_id,
                device_id: DeviceId(101),
                param_id: registry_param_id("Drum", "decay"),
                value: 0.4,
            },
        )
        .expect("SetDeviceParam decay with UI DeviceId(101) should succeed");
        assert_eq!(
            state.code_text,
            r#"bpm: 120
kick = Drum(#kick, tune: 55hz, decay: 0.4)
"#
        );

        reduce_intent(
            &mut state,
            StudioIntent::SetDeviceParam {
                track_id: kick_id,
                device_id: DeviceId(101),
                param_id: registry_param_id("Drum", "punch"),
                value: 0.9,
            },
        )
        .expect("SetDeviceParam punch with UI DeviceId(101) should succeed");
        assert_eq!(
            state.code_text,
            r#"bpm: 120
kick = Drum(#kick, tune: 55hz, decay: 0.4, punch: 0.9)
"#
        );
    }

    #[test]
    fn test_m38_2_locked_track_role_lock_directive_rejects_mutations_until_unlocked() {
        use tona_studio_protocol::ids::Db;

        let mut core = crate::StudioCore::new();
        let initial = "\
bpm: 128
kick = Drum(#kick)
lead = PolySynth(waveform: #saw, cutoff: 1000hz)
mix {
    kick 0db
    lead -3db pan: 0.0
}
// role_lock: lead locked
";
        core.apply_intent(StudioIntent::EditCodeText {
            new_text: String::from(initial),
        })
        .expect("EditCodeText should succeed");

        let lead_id = core
            .state()
            .tracks
            .iter()
            .find(|t| t.name == "lead")
            .expect("lead track")
            .id;
        let kick_id = core
            .state()
            .tracks
            .iter()
            .find(|t| t.name == "kick")
            .expect("kick track")
            .id;

        let reject = core
            .apply_intent(StudioIntent::SetTrackVolumeDb {
                track_id: lead_id,
                volume: Db(-9.0),
            })
            .expect_err("SetTrackVolumeDb on locked track must fail");
        assert_eq!(reject.code, 409);
        assert!(!core.state().code_text.contains("-9db"));

        let del_reject = core
            .apply_intent(StudioIntent::DeleteTrack { track_id: lead_id })
            .expect_err("DeleteTrack on locked track must fail");
        assert_eq!(del_reject.code, 409);

        core.apply_intent(StudioIntent::SetTrackVolumeDb {
            track_id: kick_id,
            volume: Db(-4.0),
        })
        .expect("Unlocked sibling track mutation must succeed");
        core.apply_intent(StudioIntent::SetTempoBpm { bpm: 136.0 })
            .expect("Project-wide SetTempoBpm must succeed while lead is locked");

        let unlocked = tonalang::lens::workspace::set_track_role_lock_in_source(
            &core.state().code_text,
            "lead",
            "unlocked",
        );
        core.apply_intent(StudioIntent::EditCodeText { new_text: unlocked })
            .expect("Unlocking via EditCodeText must succeed");

        core.apply_intent(StudioIntent::SetTrackVolumeDb {
            track_id: lead_id,
            volume: Db(-9.0),
        })
        .expect("SetTrackVolumeDb must succeed once lead is unlocked");
        assert!(core.state().code_text.contains("-9db"));
    }
}
