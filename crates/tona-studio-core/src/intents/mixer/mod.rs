use alloc::{format, string::String};

use tona_studio_protocol::{
    ids::{Db, Pan, TrackId},
    intent::StudioIntent,
};

use crate::{
    intents::{DomainKind, Reject, StateDelta},
    state::{StudioState, TrackState},
};

/// Returns `true` when `name` refers to an internal return bus (`send_0`, `send_1`, `send_2`, `return_*`).
#[must_use]
pub fn is_internal_return_bus_name(name: &str) -> bool {
    let trimmed = name.trim();
    (trimmed.len() >= 5 && trimmed[..5].eq_ignore_ascii_case("send_"))
        || (trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("return_"))
        || trimmed.eq_ignore_ascii_case("reverb_bus")
        || trimmed.eq_ignore_ascii_case("delay_bus")
}

/// Resolves whether `tracks[track_idx]` is audible under solo-safe return bus semantics (`M39.5`).
///
/// Internal return buses (`send_1`, `send_2`, `return_*`) remain audible when any instrument track
/// is soloed unless the return bus itself is explicitly muted.
#[must_use]
pub fn is_track_audible_with_solo_safe_returns(tracks: &[TrackState], track_idx: usize) -> bool {
    let Some(track) = tracks.get(track_idx) else {
        return false;
    };
    if track.muted {
        return false;
    }
    let any_soloed = tracks.iter().any(|t| t.soloed);
    !any_soloed || track.soloed || is_internal_return_bus_name(&track.name)
}

/// Handles mixer-related studio intents.
///
/// # Errors
/// Returns [`Reject`] if track ID is not found or reorder bounds are exceeded.
pub fn handle_mixer_intent(
    state: &mut StudioState,
    intent: StudioIntent,
) -> Result<StateDelta, Reject> {
    match intent {
        StudioIntent::AddTrack { name, track_type } => {
            #[cfg(feature = "tonalang")]
            let candidate_code = sync_add_track_in_code(state, &name, &track_type)?;
            #[cfg(not(feature = "tonalang"))]
            let candidate_code: Option<String> = None;
            Ok(commit_added_track(state, name, track_type, candidate_code))
        }
        StudioIntent::DuplicateTrack { track_id } => duplicate_track(state, track_id),
        StudioIntent::DeleteTrack { track_id } => delete_track(state, track_id),
        StudioIntent::RenameTrack { track_id, name } => rename_track(state, track_id, name),
        StudioIntent::ReorderTrack {
            track_id,
            new_index,
        } => reorder_track(state, track_id, new_index),
        StudioIntent::SetTrackColor {
            track_id,
            color_hex,
        } => set_track_color(state, track_id, color_hex),
        StudioIntent::SetTrackVolumeDb { track_id, volume } => {
            set_track_volume(state, track_id, volume)
        }
        StudioIntent::SetTrackPan { track_id, pan } => set_track_pan(state, track_id, pan),
        StudioIntent::ToggleTrackMute { track_id } => toggle_track_mute(state, track_id),
        StudioIntent::ToggleTrackSolo { track_id } => toggle_track_solo(state, track_id),
        StudioIntent::ToggleTrackArm { track_id } => toggle_track_arm(state, track_id),
        StudioIntent::SetTrackSendLevel {
            track_id,
            send_index,
            level_db,
        } => set_track_send_level(state, track_id, send_index, level_db),
        _ => Err(Reject::bad_request("Unsupported mixer intent")),
    }
}

#[cfg(feature = "tonalang")]
mod track_module;

#[cfg(feature = "tonalang")]
use self::track_module::{
    duplicate_track_in_script_with_fallback, module_type_for_track_and_name, sync_add_track_in_code,
};
#[cfg(feature = "tonalang")]
pub(crate) use self::track_module::{has_parseable_script, sanitize_script_identifier};

fn commit_added_track(
    state: &mut StudioState,
    name: String,
    track_type: String,
    candidate_code: Option<String>,
) -> StateDelta {
    let track_id = state.next_track_id();
    let track = TrackState::new(track_id, name.clone(), track_type.clone());
    state.tracks.push(track);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    #[cfg(not(feature = "tonalang"))]
    {
        _ = candidate_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    StateDelta::new(
        op_id,
        format!("Added track {track_id} '{name}' of type {track_type}"),
        DomainKind::Mixer,
    )
}

fn duplicate_track(state: &mut StudioState, track_id: TrackId) -> Result<StateDelta, Reject> {
    let source_track = state
        .find_track(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?
        .clone();
    #[cfg(feature = "tonalang")]
    let mut copy_name = format!("{} Copy", source_track.name);
    #[cfg(not(feature = "tonalang"))]
    let copy_name = format!("{} Copy", source_track.name);

    #[cfg(feature = "tonalang")]
    let candidate_code = if has_parseable_script(&state.code_text) {
        let (next_code, dup_ident) = duplicate_track_in_script_with_fallback(
            &state.code_text,
            &source_track.name,
            &source_track.track_type,
            &copy_name,
        )?;
        crate::intents::validate_ui_intent_candidate_source_against(&state.code_text, &next_code)?;
        if let Some(script_ident) = dup_ident {
            copy_name = script_ident;
        }
        Some(next_code)
    } else {
        None
    };

    let new_track_id = state.next_track_id();
    let mut new_track = source_track.clone();
    new_track.id = new_track_id;
    new_track.name.clone_from(&copy_name);

    new_track.clips = source_track
        .clips
        .iter()
        .map(|clip| {
            let fresh_clip_id = state.next_clip_id();
            let mut new_clip = clip.clone();
            new_clip.id = fresh_clip_id;
            new_clip.track_id = new_track_id;
            new_clip
        })
        .collect();

    state.tracks.push(new_track);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Duplicated track {track_id} to {new_track_id} '{copy_name}'"),
        DomainKind::Mixer,
    ))
}

fn delete_track(state: &mut StudioState, track_id: TrackId) -> Result<StateDelta, Reject> {
    if state.tracks.len() <= 1 {
        return Err(Reject::bad_request(
            "Cannot delete the only remaining track",
        ));
    }
    let idx = state
        .tracks
        .iter()
        .position(|t| t.id == track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;

    #[cfg(feature = "tonalang")]
    let candidate_code = if has_parseable_script(&state.code_text) {
        let target = state.tracks[idx].name.trim();
        let slug = sanitize_script_identifier(target);
        let lane_deleted = tonalang::workspace::lanes::explode_into_lane_files(&state.code_text)
            .and_then(|ws| {
                tonalang::workspace::lanes::delete_lane(&ws, target)
                    .or_else(|_err| tonalang::workspace::lanes::delete_lane(&ws, &slug))
            });
        let next_code = match lane_deleted {
            Ok(updated_ws) => tonalang::workspace::lanes::join_lane_files(&updated_ws),
            Err(_lane_err) => {
                let filtered: alloc::vec::Vec<&str> = state
                    .code_text
                    .lines()
                    .filter(|line| {
                        let trimmed = line.trim_start();
                        let body = trimmed
                            .strip_prefix("let ")
                            .map_or(trimmed, str::trim_start);
                        if let Some((lhs, _)) = body.split_once('=') {
                            let ident = lhs.trim();
                            !(ident.eq_ignore_ascii_case(target)
                                || ident.eq_ignore_ascii_case(&slug))
                        } else {
                            true
                        }
                    })
                    .collect();
                let mut updated = filtered.join("\n");
                if state.code_text.ends_with('\n') && !updated.ends_with('\n') {
                    updated.push('\n');
                }
                updated
            }
        };
        crate::intents::validate_ui_intent_candidate_source_against(&state.code_text, &next_code)?;
        Some(next_code)
    } else {
        None
    };

    let removed = state.tracks.remove(idx);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Deleted track {track_id} '{}'", removed.name),
        DomainKind::Mixer,
    ))
}

#[cfg(feature = "tonalang")]
fn replace_word_boundary_in_code_segment(segment: &str, target: &str, replacement: &str) -> String {
    if target.is_empty() {
        return String::from(segment);
    }
    let bytes = segment.as_bytes();
    let t_len = target.len();
    if bytes.len() < t_len {
        return String::from(segment);
    }
    let is_word_char = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut out = String::with_capacity(segment.len());
    let mut i = 0usize;
    while i < segment.len() {
        if i + t_len <= segment.len()
            && segment.is_char_boundary(i)
            && segment.is_char_boundary(i + t_len)
            && segment[i..i + t_len].eq_ignore_ascii_case(target)
        {
            let prev_ok = i == 0 || (!is_word_char(bytes[i - 1]) && bytes[i - 1] != b'#');
            let next_ok = i + t_len == bytes.len() || !is_word_char(bytes[i + t_len]);
            if prev_ok && next_ok {
                out.push_str(replacement);
                i += t_len;
                continue;
            }
        }
        if let Some(ch) = segment[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

#[cfg(feature = "tonalang")]
fn replace_track_ident_in_script(source: &str, old_name: &str, new_slug: &str) -> String {
    let old_trimmed = old_name.trim();
    let old_slug = sanitize_script_identifier(old_trimmed);
    let mut out_lines = alloc::vec::Vec::new();
    for line in source.lines() {
        let (code_part, comment_part) = match line.find("//") {
            Some(idx) => (&line[..idx], Some(&line[idx..])),
            None => (line, None),
        };
        let step1 = replace_word_boundary_in_code_segment(code_part, old_trimmed, new_slug);
        let step2 = if old_slug.eq_ignore_ascii_case(old_trimmed) {
            step1
        } else {
            replace_word_boundary_in_code_segment(&step1, &old_slug, new_slug)
        };
        if let Some(comment) = comment_part {
            out_lines.push(format!("{step2}{comment}"));
        } else {
            out_lines.push(step2);
        }
    }
    let mut joined = out_lines.join("\n");
    if source.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn rename_track(
    state: &mut StudioState,
    track_id: TrackId,
    name: String,
) -> Result<StateDelta, Reject> {
    let existing = state
        .find_track(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    #[cfg(feature = "tonalang")]
    let old_name = existing.name.clone();
    #[cfg(feature = "tonalang")]
    let track_type = existing.track_type.clone();
    #[cfg(not(feature = "tonalang"))]
    {
        _ = existing;
    }

    #[cfg(feature = "tonalang")]
    let candidate_code = if has_parseable_script(&state.code_text) {
        let new_slug = sanitize_script_identifier(&name);
        let old_slug = sanitize_script_identifier(&old_name);
        let lane_renamed = tonalang::workspace::lanes::explode_into_lane_files(&state.code_text)
            .and_then(|ws| {
                tonalang::workspace::lanes::rename_lane(&ws, old_name.trim(), &new_slug).or_else(
                    |_err| tonalang::workspace::lanes::rename_lane(&ws, &old_slug, &new_slug),
                )
            });
        let next_code = match lane_renamed {
            Ok(updated_ws) => tonalang::workspace::lanes::join_lane_files(&updated_ws),
            Err(lane_err) => {
                let updated = replace_track_ident_in_script(&state.code_text, &old_name, &new_slug);
                if updated == state.code_text && !old_slug.eq_ignore_ascii_case(&new_slug) {
                    let module_type = module_type_for_track_and_name(&name, &track_type);
                    match tonalang::lens::spawn_instrument_in_script(
                        &state.code_text,
                        &new_slug,
                        &module_type,
                    ) {
                        Ok(res) => res.new_source,
                        Err(spawn_err) => {
                            return Err(Reject::new(
                                422,
                                format!(
                                    "Failed to rename or spawn track '{name}' in script ({lane_err}; {spawn_err})"
                                ),
                            ));
                        }
                    }
                } else {
                    updated
                }
            }
        };
        crate::intents::validate_ui_intent_candidate_source_against(&state.code_text, &next_code)?;
        Some(next_code)
    } else {
        None
    };

    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    track.name.clone_from(&name);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Renamed track {track_id} to '{name}'"),
        DomainKind::Mixer,
    ))
}

fn reorder_track(
    state: &mut StudioState,
    track_id: TrackId,
    new_index: u32,
) -> Result<StateDelta, Reject> {
    let old_idx = state
        .tracks
        .iter()
        .position(|t| t.id == track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    let new_idx = new_index as usize;
    if new_idx >= state.tracks.len() {
        return Err(Reject::bad_request(format!(
            "Track index {new_index} out of bounds (max {})",
            state.tracks.len().saturating_sub(1)
        )));
    }
    let track = state.tracks.remove(old_idx);
    state.tracks.insert(new_idx, track);
    #[cfg(feature = "tonalang")]
    if has_parseable_script(&state.code_text) {
        sync_track_order_in_code(state)?;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Reordered track {track_id} to index {new_index}"),
        DomainKind::Mixer,
    ))
}

#[cfg(feature = "tonalang")]
fn sync_track_order_in_code(state: &mut StudioState) -> Result<(), Reject> {
    let ordered_slugs: alloc::vec::Vec<String> = state
        .tracks
        .iter()
        .map(|t| sanitize_script_identifier(&t.name))
        .collect();
    let clean_source: String = state
        .code_text
        .lines()
        .filter(|l| !l.trim_start().starts_with("// track_order:"))
        .collect::<alloc::vec::Vec<_>>()
        .join("\n");
    if let Some(ws) = try_explode_multi_lane_workspace(&clean_source) {
        let mut lane_order: alloc::vec::Vec<String> =
            alloc::vec::Vec::with_capacity(ws.lanes.len());
        for slug in &ordered_slugs {
            if let Some(lane) = ws.lanes.iter().find(|l| l.track.eq_ignore_ascii_case(slug))
                && !lane_order.contains(&lane.track)
            {
                lane_order.push(lane.track.clone());
            }
        }
        for lane in &ws.lanes {
            if !lane_order.contains(&lane.track) {
                lane_order.push(lane.track.clone());
            }
        }
        let reordered_ws = tonalang::workspace::lanes::reorder_lanes(&ws, &lane_order)
            .map_err(|err| Reject::new(422, format!("Failed to reorder track lanes: {err}")))?;
        let joined_lanes = tonalang::workspace::lanes::join_lane_files(&reordered_ws);
        crate::intents::validate_ui_intent_candidate_source_against(
            &state.code_text,
            &joined_lanes,
        )?;
        let prev_files = if state.workspace_files.is_empty() {
            tonalang::lens::workspace_files_from_lane_workspace(&ws)
        } else {
            state.workspace_files.clone()
        };
        let pure_files = tonalang::lens::workspace_files_from_lane_workspace(&reordered_ws);
        let changed = tonalang::lens::diff_workspace_files(&prev_files, &pure_files);
        if !changed.is_empty() {
            state.workspace_rev = state.workspace_rev.saturating_add(1);
        }
        state.workspace_files = pure_files;
        state.last_changed_files = changed;
        state.code_text = joined_lanes;
        return Ok(());
    }

    let mut decl_slots = alloc::vec::Vec::new();
    let mut lines: alloc::vec::Vec<String> = state.code_text.lines().map(String::from).collect();
    for (line_idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        let body = trimmed
            .strip_prefix("let ")
            .map_or(trimmed, str::trim_start);
        if let Some((lhs, _)) = body.split_once('=') {
            let ident = sanitize_script_identifier(lhs.trim());
            if let Some(pos) = ordered_slugs.iter().position(|s| s == &ident) {
                decl_slots.push((line_idx, pos, line.clone()));
            }
        }
    }
    if decl_slots.len() >= 2 {
        let mut sorted = decl_slots.clone();
        sorted.sort_by_key(|(_, pos, _)| *pos);
        for ((slot_line_idx, _, _), (_, _, sorted_line)) in decl_slots.iter().zip(sorted.iter()) {
            lines[*slot_line_idx].clone_from(sorted_line);
        }
    }
    let mut joined = lines.join("\n");
    if state.code_text.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    crate::intents::validate_ui_intent_candidate_source_against(&state.code_text, &joined)?;
    state.code_text = joined;
    Ok(())
}

#[cfg(feature = "tonalang")]
fn try_explode_multi_lane_workspace(
    clean_source: &str,
) -> Option<tonalang::workspace::lanes::LaneWorkspace> {
    match tonalang::workspace::lanes::explode_into_lane_files(clean_source) {
        Ok(ws) if ws.lanes.len() >= 2 => Some(ws),
        Ok(_single_lane) => None,
        Err(_single_file_err) => None,
    }
}

fn set_track_color(
    state: &mut StudioState,
    track_id: TrackId,
    color_hex: String,
) -> Result<StateDelta, Reject> {
    let track_name = state
        .find_track(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?
        .name
        .clone();
    #[cfg(not(feature = "tonalang"))]
    {
        _ = &track_name;
    }
    #[cfg(feature = "tonalang")]
    let candidate_code = compute_mix_mutation_candidate(
        state,
        &track_name,
        &tonalang::lens::TrackMixMutation::color(color_hex.clone()),
    )?;
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    track.color_hex.clone_from(&color_hex);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set track {track_id} color to {color_hex}"),
        DomainKind::Mixer,
    ))
}

fn set_track_volume(
    state: &mut StudioState,
    track_id: TrackId,
    volume: Db,
) -> Result<StateDelta, Reject> {
    let track_name = state
        .find_track(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?
        .name
        .clone();
    #[cfg(not(feature = "tonalang"))]
    {
        _ = &track_name;
    }
    #[cfg(feature = "tonalang")]
    let candidate_code = compute_mix_mutation_candidate(
        state,
        &track_name,
        &tonalang::lens::TrackMixMutation::volume(f64::from(volume.0)),
    )?;
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    track.volume = volume;
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set track {track_id} volume to {volume}"),
        DomainKind::Mixer,
    ))
}

fn set_track_pan(
    state: &mut StudioState,
    track_id: TrackId,
    pan: Pan,
) -> Result<StateDelta, Reject> {
    let clamped_pan = Pan(pan.0.clamp(-1.0, 1.0));
    let track_name = state
        .find_track(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?
        .name
        .clone();
    #[cfg(not(feature = "tonalang"))]
    {
        _ = &track_name;
    }
    #[cfg(feature = "tonalang")]
    let candidate_code = compute_mix_mutation_candidate(
        state,
        &track_name,
        &tonalang::lens::TrackMixMutation::pan(f64::from(clamped_pan.0)),
    )?;
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    track.pan = clamped_pan;
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set track {track_id} pan to {clamped_pan}"),
        DomainKind::Mixer,
    ))
}

fn toggle_track_mute(state: &mut StudioState, track_id: TrackId) -> Result<StateDelta, Reject> {
    let (muted, track_name) = {
        let track = state
            .find_track(track_id)
            .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
        (!track.muted, track.name.clone())
    };
    #[cfg(not(feature = "tonalang"))]
    {
        _ = &track_name;
    }
    #[cfg(feature = "tonalang")]
    let candidate_code = compute_mix_mutation_candidate(
        state,
        &track_name,
        &tonalang::lens::TrackMixMutation::mute(muted),
    )?;
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    track.muted = muted;
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Toggled mute for track {track_id} (muted: {muted})"),
        DomainKind::Mixer,
    ))
}

fn toggle_track_solo(state: &mut StudioState, track_id: TrackId) -> Result<StateDelta, Reject> {
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    track.soloed = !track.soloed;
    let soloed = track.soloed;
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Toggled solo for track {track_id} (soloed: {soloed})"),
        DomainKind::Mixer,
    ))
}

fn toggle_track_arm(state: &mut StudioState, track_id: TrackId) -> Result<StateDelta, Reject> {
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    track.armed = !track.armed;
    let armed = track.armed;
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Toggled arm for track {track_id} (armed: {armed})"),
        DomainKind::Mixer,
    ))
}

fn set_track_send_level(
    state: &mut StudioState,
    track_id: TrackId,
    send_index: u32,
    level_db: Db,
) -> Result<StateDelta, Reject> {
    let idx = send_index as usize;
    if idx >= 64 {
        return Err(Reject::bad_request("Send index exceeds maximum of 64"));
    }
    let track_name = state
        .find_track(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?
        .name
        .clone();
    #[cfg(not(feature = "tonalang"))]
    {
        _ = &track_name;
    }
    #[cfg(feature = "tonalang")]
    let candidate_code = if has_parseable_script(&state.code_text) {
        let provisioned = ensure_send_return_bus_in_script(&state.code_text, send_index);
        compute_mix_mutation_candidate_from_source(
            &state.code_text,
            &provisioned,
            &track_name,
            &tonalang::lens::TrackMixMutation::send(
                format!("send_{send_index}"),
                f64::from(level_db.0),
            ),
        )?
    } else {
        None
    };
    let track = state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    if track.sends.len() <= idx {
        track.sends.resize(idx + 1, Db(0.0));
    }
    track.sends[idx] = level_db;
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set send {send_index} level on track {track_id} to {level_db}"),
        DomainKind::Mixer,
    ))
}

#[cfg(feature = "tonalang")]
fn is_bus_declared_in_script(source: &str, bus_name: &str) -> bool {
    let lens = tonalang::lens::extract_document_lens(source);
    if lens
        .instruments
        .iter()
        .any(|i| i.instrument_id.eq_ignore_ascii_case(bus_name))
    {
        return true;
    }
    source.lines().any(|line| {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            return false;
        }
        let body = trimmed
            .strip_prefix("let ")
            .map_or(trimmed, str::trim_start);
        body.split_once('=').is_some_and(|(lhs, rhs)| {
            !rhs.starts_with('=') && lhs.trim().eq_ignore_ascii_case(bus_name)
        })
    })
}

#[cfg(feature = "tonalang")]
fn ensure_send_return_bus_in_script(source: &str, send_index: u32) -> String {
    let bus_name = format!("send_{send_index}");
    if is_bus_declared_in_script(source, &bus_name) {
        return String::from(source);
    }
    let decl_line = if send_index % 2 == 1 {
        format!("{bus_name} = Delay(time: 0.25, feedback: 0.45, mix: 1.0)")
    } else {
        format!("{bus_name} = Reverb(decay: 0.85, mix: 1.0)")
    };
    let lens = tonalang::lens::extract_document_lens(source);
    let block_kw_pos = {
        let mut offset = 0usize;
        let mut found = None;
        for line in source.split_inclusive('\n') {
            let t = line.trim_start();
            if t.starts_with("song ")
                || t.starts_with("song{")
                || t.starts_with("live ")
                || t.starts_with("live{")
            {
                found = Some(offset);
                break;
            }
            offset += line.len();
        }
        found
    };
    let insert_pos = [
        tonalang::lens::find_mix_block_span(source).map(|(ms, _)| ms),
        lens.sections.first().map(|s| s.statement_span.start_byte),
        block_kw_pos,
    ]
    .into_iter()
    .flatten()
    .min()
    .unwrap_or(source.len());

    let mut out = String::with_capacity(source.len() + decl_line.len() + 3);
    out.push_str(&source[..insert_pos]);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&decl_line);
    out.push('\n');
    if insert_pos < source.len() && !source[insert_pos..].starts_with('\n') {
        out.push('\n');
    }
    out.push_str(&source[insert_pos..]);
    out
}

#[cfg(feature = "tonalang")]
fn normalize_return_bus_target(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("return_a") {
        "send_1"
    } else if trimmed.eq_ignore_ascii_case("return_b") {
        "send_2"
    } else {
        trimmed
    }
}

#[cfg(feature = "tonalang")]
fn compute_mix_mutation_candidate(
    state: &StudioState,
    track_name: &str,
    mutation: &tonalang::lens::TrackMixMutation,
) -> Result<Option<String>, Reject> {
    if !has_parseable_script(&state.code_text) {
        return Ok(None);
    }
    let normalized_target = normalize_return_bus_target(track_name);
    let working = if let Some(suffix) = normalized_target
        .strip_prefix("send_")
        .or_else(|| normalized_target.strip_prefix("SEND_"))
    {
        match suffix.parse::<u32>() {
            Ok(send_idx) => ensure_send_return_bus_in_script(&state.code_text, send_idx),
            Err(_parse_err) => state.code_text.clone(),
        }
    } else {
        state.code_text.clone()
    };
    compute_mix_mutation_candidate_from_source(
        &state.code_text,
        &working,
        normalized_target,
        mutation,
    )
}

#[cfg(feature = "tonalang")]
fn compute_mix_mutation_candidate_from_source(
    previous_source: &str,
    working_source: &str,
    track_name: &str,
    mutation: &tonalang::lens::TrackMixMutation,
) -> Result<Option<String>, Reject> {
    let trimmed = track_name.trim();
    if trimmed.eq_ignore_ascii_case("harmony") {
        return Err(Reject::new(
            422,
            "UI intent rejected: `harmony` is a chord timeline, not an audio mixer track",
        ));
    }
    let is_valid_ident = !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !trimmed.starts_with(|c: char| c.is_ascii_digit());
    let target_ident = if is_valid_ident {
        String::from(trimmed)
    } else {
        sanitize_script_identifier(trimmed)
    };
    let updated = tonalang::lens::update_mix_row_fast(working_source, &target_ident, mutation)
        .map_err(|err| Reject::new(422, err))?;
    crate::intents::validate_ui_intent_candidate_source_against(previous_source, &updated)?;
    Ok(Some(updated))
}

#[cfg(all(test, feature = "tonalang"))]
mod tests {
    use super::*;

    #[test]
    fn test_add_track_leading_digit_prefix_and_instrument_constructors() {
        let mut state = StudioState::new();
        state.code_text = String::from(
            r#"bpm: 128
#intro 4bars {
}
"#,
        );
        for (name, track_type) in [
            ("808 Core", "drum"),
            ("Clap", "drum"),
            ("Handclap", "synth"),
            ("TonaRack CLAP", "clap_plugin"),
            ("TonaRack VST3", "synth"),
            ("Wavetable", "synth"),
            ("PolySynth", "synth"),
        ] {
            let delta = handle_mixer_intent(
                &mut state,
                StudioIntent::AddTrack {
                    name: String::from(name),
                    track_type: String::from(track_type),
                },
            )
            .expect("add_track must succeed");
            assert_eq!(delta.affected_domain, Some(DomainKind::Mixer));
        }

        assert!(
            state.code_text.contains("inst_808_core = Drum"),
            "code_text: {}",
            state.code_text
        );
        assert!(
            state.code_text.contains("clap = Drum") && state.code_text.contains("handclap = Drum"),
            "drum clap tracks must resolve to Drum: {}",
            state.code_text
        );
        assert!(
            state
                .code_text
                .contains("tonarack_clap = Clap(\"TonaRack.clap\")"),
            "code_text: {}",
            state.code_text
        );
        assert!(
            state
                .code_text
                .contains("tonarack_vst3 = Vst3(\"TonaRack.vst3\")"),
            "code_text: {}",
            state.code_text
        );
        assert!(
            state.code_text.contains("wavetable = Wavetable()"),
            "code_text: {}",
            state.code_text
        );
        assert!(
            state.code_text.contains("polysynth = PolySynth"),
            "code_text: {}",
            state.code_text
        );
    }
}
