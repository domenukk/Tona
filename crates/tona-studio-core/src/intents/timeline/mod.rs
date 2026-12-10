use alloc::{format, string::String, vec::Vec};

use tona_studio_protocol::{
    ids::{Beat, ClipId, MarkerId, TrackId},
    intent::StudioIntent,
};

use crate::{
    intents::{DomainKind, Reject, StateDelta},
    state::{ClipState, MarkerState, StudioState},
};

mod clips;

use self::clips::{
    move_clip, resolve_clip_overlaps, slip_clip_content, split_clip, trim_clip_end, trim_clip_start,
};

#[cfg(feature = "tonalang")]
#[must_use]
pub(super) fn effective_source_clip_id(clip: &ClipState) -> String {
    if clip.source_clip_id.trim().is_empty() {
        clip.name.clone()
    } else {
        clip.source_clip_id.clone()
    }
}

/// Handles timeline-related studio intents.
///
/// # Errors
/// Returns [`Reject`] if clip, track, or marker bounds are invalid.
pub fn handle_timeline_intent(
    state: &mut StudioState,
    intent: StudioIntent,
) -> Result<StateDelta, Reject> {
    match intent {
        StudioIntent::MoveClip {
            track_id,
            clip_id,
            new_start,
            target_track_id,
        } => move_clip(state, track_id, clip_id, new_start, target_track_id),
        StudioIntent::TrimClipStart {
            track_id,
            clip_id,
            new_start,
        } => trim_clip_start(state, track_id, clip_id, new_start),
        StudioIntent::TrimClipEnd {
            track_id,
            clip_id,
            new_end,
        } => trim_clip_end(state, track_id, clip_id, new_end),
        StudioIntent::SlipClipContent {
            track_id,
            clip_id,
            offset,
        } => slip_clip_content(state, track_id, clip_id, offset),
        StudioIntent::SplitClip {
            track_id,
            clip_id,
            split_at,
        } => split_clip(state, track_id, clip_id, split_at),
        StudioIntent::DuplicateClip {
            track_id,
            clip_id,
            target_start,
        } => duplicate_clip(state, track_id, clip_id, target_start),
        StudioIntent::PasteClips {
            target_track_id,
            paste_at,
            clip_ids,
        } => paste_clips(state, target_track_id, paste_at, &clip_ids),
        StudioIntent::DeleteClips { track_id, clip_ids } => {
            delete_clips(state, track_id, &clip_ids)
        }
        StudioIntent::SetClipGainDb {
            track_id,
            clip_id,
            gain,
        } => set_clip_gain(state, track_id, clip_id, gain),
        StudioIntent::SetClipFade {
            track_id,
            clip_id,
            fade_in,
            fade_out,
        } => set_clip_fade(state, track_id, clip_id, fade_in, fade_out),
        StudioIntent::ToggleClipMute { track_id, clip_id } => {
            toggle_clip_mute(state, track_id, clip_id)
        }
        StudioIntent::RenameClip {
            track_id,
            clip_id,
            name,
        } => rename_clip(state, track_id, clip_id, name),
        StudioIntent::SetClipColor {
            track_id,
            clip_id,
            color_hex,
        } => set_clip_color(state, track_id, clip_id, color_hex),
        StudioIntent::UpsertMarker {
            marker_id,
            position,
            label,
            color_hex,
        } => upsert_marker(state, marker_id, position, label, color_hex),
        StudioIntent::DeleteMarker { marker_id } => delete_marker(state, marker_id),
        _ => Err(Reject::bad_request("Unsupported timeline intent")),
    }
}

fn set_clip_gain(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    gain: tona_studio_protocol::ids::Db,
) -> Result<StateDelta, Reject> {
    let clip = find_clip_mut(state, track_id, clip_id)?;
    #[cfg(feature = "tonalang")]
    let src_cid = effective_source_clip_id(clip);
    clip.gain = gain;
    #[cfg(feature = "tonalang")]
    apply_song_clip_edit_if_tracked(
        state,
        track_id,
        &src_cid,
        &tonalang::lens::workspace::SongClipMutation::Gain {
            gain_db: f64::from(gain.0),
        },
    )?;
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set clip {clip_id} gain to {gain}"),
        DomainKind::Timeline,
    ))
}

fn set_clip_fade(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    fade_in: Beat,
    fade_out: Beat,
) -> Result<StateDelta, Reject> {
    if fade_in.0 < 0.0 || fade_out.0 < 0.0 {
        return Err(Reject::bad_request("Clip fade values cannot be negative"));
    }
    let clip = find_clip_mut(state, track_id, clip_id)?;
    #[cfg(feature = "tonalang")]
    let src_cid = effective_source_clip_id(clip);
    clip.fade_in = fade_in;
    clip.fade_out = fade_out;
    #[cfg(feature = "tonalang")]
    apply_song_clip_edit_if_tracked(
        state,
        track_id,
        &src_cid,
        &tonalang::lens::workspace::SongClipMutation::Fade {
            fade_in_beats: fade_in.0,
            fade_out_beats: fade_out.0,
        },
    )?;
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set clip {clip_id} fades"),
        DomainKind::Timeline,
    ))
}

fn toggle_clip_mute(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
) -> Result<StateDelta, Reject> {
    let clip = find_clip_mut(state, track_id, clip_id)?;
    #[cfg(feature = "tonalang")]
    let src_cid = effective_source_clip_id(clip);
    clip.muted = !clip.muted;
    #[cfg(feature = "tonalang")]
    let muted = clip.muted;
    #[cfg(feature = "tonalang")]
    apply_song_clip_edit_if_tracked(
        state,
        track_id,
        &src_cid,
        &tonalang::lens::workspace::SongClipMutation::Mute { muted },
    )?;
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Toggled mute for clip {clip_id}"),
        DomainKind::Timeline,
    ))
}

#[cfg(feature = "tonalang")]
pub(super) fn apply_song_clip_edit_if_tracked(
    state: &mut StudioState,
    track_id: TrackId,
    source_clip_id: &str,
    mutation: &tonalang::lens::workspace::SongClipMutation,
) -> Result<(), Reject> {
    if !crate::intents::mixer::has_parseable_script(&state.code_text) {
        return Ok(());
    }
    let Some(track_name) = state.find_track(track_id).map(|t| t.name.clone()) else {
        return Ok(());
    };
    let lens = tonalang::lens::extract_document_lens_arc(&state.code_text);
    let slug = crate::intents::mixer::sanitize_script_identifier(&track_name);
    let is_tracked_in_script = lens.instruments.iter().any(|i| {
        i.instrument_id.eq_ignore_ascii_case(&track_name)
            || i.instrument_id.eq_ignore_ascii_case(&slug)
    }) || !lens.sections.is_empty();
    if !is_tracked_in_script {
        return Ok(());
    }
    let (updated, _) = tonalang::lens::workspace::apply_song_clip_mutation_to_source(
        &state.code_text,
        &track_name,
        source_clip_id,
        mutation,
        &lens,
    )
    .map_err(|err| Reject::new(422, err))?;
    crate::intents::validate_ui_intent_candidate_source_against_with_workspace(
        &state.code_text,
        &updated,
        &state.workspace_files,
    )?;
    let prev_code = core::mem::replace(&mut state.code_text, updated);
    let mut dirty = alloc::vec![track_name, slug];
    match mutation {
        tonalang::lens::workspace::SongClipMutation::Move {
            target_track_id: Some(dst),
            ..
        }
        | tonalang::lens::workspace::SongClipMutation::Paste {
            target_track_id: Some(dst),
            ..
        } if !dst.trim().is_empty() => {
            dirty.push(dst.clone());
        }
        _ => {}
    }
    if !crate::intents::code_sync::sync_state_after_song_edit(
        state,
        &prev_code,
        false,
        Some(&dirty),
    ) {
        crate::intents::sync_state_from_code_lens(state);
    }
    Ok(())
}

#[cfg(feature = "tonalang")]
fn apply_batched_song_clip_edits_if_tracked(
    state: &mut StudioState,
    specs: &[tonalang::lens::workspace::BatchedClipMutationSpec],
) -> Result<(), Reject> {
    if specs.is_empty() || !crate::intents::mixer::has_parseable_script(&state.code_text) {
        return Ok(());
    }
    let lens = tonalang::lens::extract_document_lens_arc(&state.code_text);
    let has_tracked_target = !lens.sections.is_empty()
        || specs.iter().any(|spec| {
            let slug = crate::intents::mixer::sanitize_script_identifier(&spec.track_id);
            lens.instruments.iter().any(|i| {
                i.instrument_id.eq_ignore_ascii_case(&spec.track_id)
                    || i.instrument_id.eq_ignore_ascii_case(&slug)
            })
        });
    if !has_tracked_target {
        return Ok(());
    }
    let outcome = tonalang::lens::workspace::apply_batched_song_clip_mutations_to_source(
        &state.code_text,
        specs,
        &lens,
        false,
    )
    .map_err(|err| Reject::new(422, err))?;
    if outcome.applied_count == 0 {
        return Ok(());
    }
    crate::intents::validate_ui_intent_candidate_source_against_with_workspace(
        &state.code_text,
        &outcome.new_source,
        &state.workspace_files,
    )?;
    let mut dirty = alloc::vec::Vec::with_capacity(specs.len() * 2);
    for spec in specs {
        let slug = crate::intents::mixer::sanitize_script_identifier(&spec.track_id);
        if !dirty
            .iter()
            .any(|d: &String| d.eq_ignore_ascii_case(&spec.track_id))
        {
            dirty.push(spec.track_id.clone());
        }
        if !dirty.iter().any(|d| d.eq_ignore_ascii_case(&slug)) {
            dirty.push(slug);
        }
        match &spec.mutation {
            tonalang::lens::workspace::SongClipMutation::Move {
                target_track_id: Some(dst),
                ..
            }
            | tonalang::lens::workspace::SongClipMutation::Paste {
                target_track_id: Some(dst),
                ..
            } if !dst.trim().is_empty() && !dirty.iter().any(|d| d.eq_ignore_ascii_case(dst)) => {
                dirty.push(dst.clone());
            }
            _ => {}
        }
    }
    let prev_code = core::mem::replace(&mut state.code_text, outcome.new_source);
    if !crate::intents::code_sync::sync_state_after_song_edit(
        state,
        &prev_code,
        false,
        Some(&dirty),
    ) {
        crate::intents::sync_state_from_code_lens(state);
    }
    Ok(())
}

pub(super) fn ensure_clip_if_code_only(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
) {
    if !state.code_text.is_empty()
        && let Some(track) = state.find_track_mut(track_id)
        && track.clips.is_empty()
    {
        let resolved_tid = track.id;
        let clip_name = format!("{}_clip", track.name);
        track.clips.push(ClipState::new(
            clip_id,
            resolved_tid,
            clip_name,
            Beat(0.0),
            Beat(8.0),
        ));
    }
}

fn rename_clip(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    name: String,
) -> Result<StateDelta, Reject> {
    let clip = find_clip_mut(state, track_id, clip_id)?;
    #[cfg(feature = "tonalang")]
    let src_cid = effective_source_clip_id(clip);
    clip.name.clone_from(&name);
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        apply_song_clip_edit_if_tracked(
            state,
            track_id,
            &src_cid,
            &tonalang::lens::workspace::SongClipMutation::Rename {
                new_name: name.clone(),
            },
        )?;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Renamed clip {clip_id} to '{name}'"),
        DomainKind::Timeline,
    ))
}

fn set_clip_color(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    color_hex: String,
) -> Result<StateDelta, Reject> {
    let clip = find_clip_mut(state, track_id, clip_id)?;
    #[cfg(feature = "tonalang")]
    let src_cid = effective_source_clip_id(clip);
    clip.color_hex.clone_from(&color_hex);
    #[cfg(feature = "tonalang")]
    apply_song_clip_edit_if_tracked(
        state,
        track_id,
        &src_cid,
        &tonalang::lens::workspace::SongClipMutation::Color {
            color_tag: color_hex.clone(),
        },
    )?;
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set clip {clip_id} color to {color_hex}"),
        DomainKind::Timeline,
    ))
}

pub(super) fn find_clip_mut(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
) -> Result<&mut ClipState, Reject> {
    ensure_clip_if_code_only(state, track_id, clip_id);
    state
        .find_clip_mut(track_id, clip_id)
        .ok_or_else(|| Reject::not_found(format!("Clip {clip_id} not found on track {track_id}")))
}

fn upsert_marker(
    state: &mut StudioState,
    marker_id: Option<MarkerId>,
    position: Beat,
    label: String,
    color_hex: Option<String>,
) -> Result<StateDelta, Reject> {
    if position.0 < 0.0 {
        return Err(Reject::bad_request("Marker position cannot be negative"));
    }
    let id = marker_id.unwrap_or_else(|| state.next_marker_id());
    #[cfg(feature = "tonalang")]
    let (old_pos, old_lbl) = state.find_marker(id).map_or((None, None), |m| {
        (Some(m.position.0), Some(m.label.clone()))
    });
    if let Some(m) = state.find_marker_mut(id) {
        m.position = position;
        m.label.clone_from(&label);
        m.color_hex = color_hex;
    } else {
        state.markers.push(MarkerState {
            id,
            position,
            label: label.clone(),
            color_hex,
        });
    }
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        state.code_text = tonalang::lens::workspace::upsert_marker_with_previous_in_source(
            &state.code_text,
            position.0,
            &label,
            old_pos,
            old_lbl.as_deref(),
        );
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Upserted marker {id} '{label}' at {position}"),
        DomainKind::Timeline,
    ))
}

fn duplicate_clip(
    state: &mut StudioState,
    track_id: TrackId,
    clip_id: ClipId,
    target_start: Option<Beat>,
) -> Result<StateDelta, Reject> {
    if let Some(start) = target_start
        && start.0 < 0.0
    {
        return Err(Reject::bad_request(
            "Duplicate target start cannot be negative",
        ));
    }
    ensure_clip_if_code_only(state, track_id, clip_id);
    let resolved_cid = state.find_clip(track_id, clip_id).map_or(clip_id, |c| c.id);
    let next_id = state.next_clip_id();
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    let clip = track
        .clips
        .iter()
        .find(|c| c.id == resolved_cid)
        .ok_or_else(|| {
            Reject::not_found(format!("Clip {clip_id} not found on track {track_id}"))
        })?;
    #[cfg(feature = "tonalang")]
    let src_cid = effective_source_clip_id(clip);
    let default_start = {
        let min_beat = clip.start.0 + clip.duration.0;
        let dur = clip.duration.0;
        let mut intervals: Vec<(f64, f64)> = track
            .clips
            .iter()
            .map(|c| (c.start.0, c.start.0 + c.duration.0))
            .collect();
        intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut candidate = min_beat;
        for (s, e) in intervals {
            if candidate + dur <= s + 1e-6 {
                break;
            }
            if e > candidate + 1e-6 {
                candidate = e;
            }
        }
        Beat(candidate)
    };
    let new_start = target_start.unwrap_or(default_start);
    let mut dup = clip.clone();
    dup.id = next_id;
    dup.start = new_start;
    track.clips.push(dup);
    resolve_clip_overlaps(state, track_id, next_id)?;
    #[cfg(feature = "tonalang")]
    {
        let bpb =
            tonalang::lens::workspace::extract_source_beats_per_bar(&state.code_text).max(0.25);
        let mutation = match target_start {
            Some(ts) => tonalang::lens::workspace::SongClipMutation::Paste {
                new_start_bar: Some(1.0 + (ts.0 / bpb)),
                target_track_id: None,
            },
            None => tonalang::lens::workspace::SongClipMutation::Duplicate,
        };
        apply_song_clip_edit_if_tracked(state, track_id, &src_cid, &mutation)?;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Duplicated clip {clip_id} to new clip {next_id} at {new_start}"),
        DomainKind::Timeline,
    ))
}

fn paste_clips(
    state: &mut StudioState,
    target_track_id: TrackId,
    paste_at: Beat,
    clip_ids: &[ClipId],
) -> Result<StateDelta, Reject> {
    if paste_at.0 < 0.0 {
        return Err(Reject::bad_request("Paste position cannot be negative"));
    }
    #[cfg(feature = "tonalang")]
    let dest_track_name = state
        .find_track(target_track_id)
        .map(|t| t.name.clone())
        .ok_or_else(|| Reject::not_found(format!("Target track {target_track_id} not found")))?;
    #[cfg(not(feature = "tonalang"))]
    if state.find_track(target_track_id).is_none() {
        return Err(Reject::not_found(format!(
            "Target track {target_track_id} not found"
        )));
    }

    let mut matching_clips: Vec<(TrackId, ClipState)> = Vec::new();
    for cid in clip_ids {
        if let Some((owner_track, clip)) = state.find_clip_anywhere(*cid) {
            matching_clips.push((owner_track.id, clip.clone()));
        }
    }
    if matching_clips.is_empty() {
        return Err(Reject::not_found(
            "None of the specified clips were found to paste",
        ));
    }
    matching_clips.sort_by(|a, b| a.1.start.0.total_cmp(&b.1.start.0));
    let min_start = matching_clips
        .iter()
        .map(|(_, c)| c.start.0)
        .fold(f64::INFINITY, f64::min);
    let mut pasted_ids = Vec::new();
    #[cfg(feature = "tonalang")]
    let mut pasted_entries: Vec<(TrackId, String, f64)> = Vec::new();
    for entry in matching_clips {
        #[cfg(feature = "tonalang")]
        let owner_tid = entry.0;
        let clip = entry.1;
        let offset = clip.start.0 - min_start;
        #[cfg(feature = "tonalang")]
        let src_cid = effective_source_clip_id(&clip);
        let new_id = state.next_clip_id();
        let mut pasted = clip;
        pasted.id = new_id;
        pasted.track_id = target_track_id;
        pasted.start = Beat(paste_at.0 + offset);
        #[cfg(feature = "tonalang")]
        pasted_entries.push((owner_tid, src_cid, pasted.start.0));
        let track = state.find_track_mut(target_track_id).ok_or_else(|| {
            Reject::not_found(format!("Target track {target_track_id} not found"))
        })?;
        track.clips.push(pasted);
        resolve_clip_overlaps(state, target_track_id, new_id)?;
        pasted_ids.push(new_id);
    }
    #[cfg(feature = "tonalang")]
    if !state.code_text.trim().is_empty() && !pasted_entries.is_empty() {
        let compiled = tonalang::lens::compile_cached_arc_with_virtual_files(
            &state.code_text,
            &state.workspace_files,
        );
        let maybe_song = compiled.ast.as_ref().and_then(|prog| {
            prog.body.iter().find_map(|s| match s {
                tonalang::types::ast::Statement::Song(sb) => Some(sb),
                _ => None,
            })
        });
        let meter_map = tonalang::lens::workspace::LensMeterMap::from_source_and_song(
            &state.code_text,
            maybe_song,
        );
        let mut specs = Vec::with_capacity(pasted_entries.len());
        for (owner_tid, src_cid, start_beats) in pasted_entries {
            if let Some(owner_name) = state.find_track(owner_tid).map(|t| t.name.clone()) {
                let pos = meter_map.beats_to_song_time_pos(start_beats.max(0.0));
                let start_bar = meter_map.pos_to_bar_f64(&pos);
                specs.push(tonalang::lens::workspace::BatchedClipMutationSpec::new(
                    owner_name,
                    src_cid,
                    tonalang::lens::workspace::SongClipMutation::Paste {
                        new_start_bar: Some(start_bar),
                        target_track_id: Some(dest_track_name.clone()),
                    },
                ));
            }
        }
        apply_batched_song_clip_edits_if_tracked(state, &specs)?;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!(
            "Pasted {} clips onto track {target_track_id}",
            pasted_ids.len()
        ),
        DomainKind::Timeline,
    ))
}

fn delete_clips(
    state: &mut StudioState,
    track_id: TrackId,
    clip_ids: &[ClipId],
) -> Result<StateDelta, Reject> {
    if let Some(&first_cid) = clip_ids.first() {
        ensure_clip_if_code_only(state, track_id, first_cid);
    }
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    #[cfg(feature = "tonalang")]
    let track_name_for_delete = track.name.clone();
    #[cfg(feature = "tonalang")]
    let deleted_clips: Vec<String> = track
        .clips
        .iter()
        .filter(|c| clip_ids.contains(&c.id))
        .map(effective_source_clip_id)
        .collect();
    let before_len = track.clips.len();
    track.clips.retain(|c| !clip_ids.contains(&c.id));
    let deleted_count = before_len - track.clips.len();
    if deleted_count == 0 {
        return Err(Reject::not_found("No clips found to delete"));
    }
    #[cfg(feature = "tonalang")]
    if !deleted_clips.is_empty() {
        let specs: Vec<tonalang::lens::workspace::BatchedClipMutationSpec> = deleted_clips
            .into_iter()
            .map(|src_cid| {
                tonalang::lens::workspace::BatchedClipMutationSpec::new(
                    track_name_for_delete.clone(),
                    src_cid,
                    tonalang::lens::workspace::SongClipMutation::Delete,
                )
            })
            .collect();
        apply_batched_song_clip_edits_if_tracked(state, &specs)?;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Deleted {deleted_count} clips from track {track_id}"),
        DomainKind::Timeline,
    ))
}

fn delete_marker(state: &mut StudioState, marker_id: MarkerId) -> Result<StateDelta, Reject> {
    let idx = state
        .markers
        .iter()
        .position(|m| m.id == marker_id)
        .ok_or_else(|| Reject::not_found(format!("Marker {marker_id} not found")))?;
    let removed = state.markers.remove(idx);
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        state.code_text = tonalang::lens::workspace::delete_marker_in_source(
            &state.code_text,
            Some(removed.position.0),
            Some(&removed.label),
        );
    }
    #[cfg(not(feature = "tonalang"))]
    {
        _ = removed;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Deleted marker {marker_id}"),
        DomainKind::Timeline,
    ))
}
