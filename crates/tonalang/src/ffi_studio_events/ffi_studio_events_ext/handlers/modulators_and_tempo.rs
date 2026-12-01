//! Modulator (`AssignModulator`, `SetModDepth`, `RemoveModulator`) and song automation / tempo
//! node (`DeleteAutomationPoint`, `SetTempoNodeCurve`, `DeleteTempoNode`) event handlers.

use super::super::{resolve_modulator_target, resolve_numeric_or_named_track};
use crate::{
    ffi::{StudioBridgeResponse, StudioInnerState},
    ffi_studio_state::{StudioDomainEvent, apply_new_source_and_persist},
    lens::track_stems::{
        ModulatorUpsertSpec, delete_song_automation_point_by_target,
        delete_song_automation_point_in_source, remove_modulator_lfo_from_source,
        set_song_automation_curve_by_target, update_modulator_depth_in_source,
        upsert_modulator_in_source,
    },
};

pub(super) fn try_handle_modulator_or_tempo_event(
    state: &mut StudioInnerState,
    event: &StudioDomainEvent,
) -> Option<StudioBridgeResponse> {
    match event {
        StudioDomainEvent::AssignModulator {
            track_id,
            modulator_id,
            modulator_type,
            target_device_id,
            target_param_id,
            param_name,
            depth,
            rate_hz,
            rate_expr,
            shape,
            sidechain_source,
        } => {
            let (ident, param) = resolve_modulator_target(
                track_id,
                *target_param_id,
                param_name.as_deref(),
                &state.lens,
            );
            let mod_id = modulator_id.unwrap_or(1);
            state.metadata.sample_cas_refs.insert(
                format!("__mod_{ident}_{mod_id}"),
                format!("{modulator_type}:{target_device_id}:{target_param_id}:{param}:{depth:.2}"),
            );
            let updated = upsert_modulator_in_source(
                &state.source,
                &ModulatorUpsertSpec {
                    ident: &ident,
                    param: &param,
                    modulator_type,
                    rate_expr: rate_expr.as_deref(),
                    rate_hz: *rate_hz,
                    shape: shape.as_deref(),
                    depth: *depth,
                    sidechain_source: sidechain_source.as_deref(),
                },
            );
            Some(apply_new_source_and_persist(
                state,
                updated,
                true,
                &format!("Assign modulator {modulator_type} on {ident}.{param}"),
            ))
        }
        StudioDomainEvent::SetModDepth {
            track_id,
            modulator_id,
            param_name,
            depth,
        } => {
            let ident = resolve_numeric_or_named_track(track_id, &state.lens);
            let stored_key = format!("__mod_{ident}_{modulator_id}");
            let resolved_param = param_name.clone().or_else(|| {
                state
                    .metadata
                    .sample_cas_refs
                    .get(&stored_key)
                    .and_then(|val| val.split(':').nth(3).map(String::from))
            });
            if let Some(prev) = state.metadata.sample_cas_refs.get(&stored_key).cloned() {
                let parts: Vec<&str> = prev.split(':').collect();
                if parts.len() >= 4 {
                    state.metadata.sample_cas_refs.insert(
                        stored_key,
                        format!(
                            "{}:{}:{}:{}:{depth:.2}",
                            parts[0], parts[1], parts[2], parts[3]
                        ),
                    );
                }
            }
            let updated = update_modulator_depth_in_source(
                &state.source,
                &ident,
                resolved_param.as_deref(),
                *depth,
            );
            Some(apply_new_source_and_persist(
                state,
                updated,
                true,
                &format!("Set modulator depth {depth:.2} on {ident}"),
            ))
        }
        StudioDomainEvent::RemoveModulator {
            track_id,
            modulator_id,
            param_name,
        } => {
            let ident = resolve_numeric_or_named_track(track_id, &state.lens);
            let stored_key = format!("__mod_{ident}_{modulator_id}");
            let resolved_param = param_name.clone().or_else(|| {
                state
                    .metadata
                    .sample_cas_refs
                    .remove(&stored_key)
                    .and_then(|val| val.split(':').nth(3).map(String::from))
            });
            let updated =
                remove_modulator_lfo_from_source(&state.source, &ident, resolved_param.as_deref());
            Some(apply_new_source_and_persist(
                state,
                updated,
                true,
                &format!("Remove modulator {modulator_id} on {ident}"),
            ))
        }
        StudioDomainEvent::DeleteAutomationPoint {
            track_id,
            target,
            lane_id,
            point_index,
        } => {
            let ident = resolve_numeric_or_named_track(track_id, &state.lens);
            if let Some(clips) = state.metadata.arrangement_clips.get_mut(&ident) {
                for clip in clips {
                    if *point_index < clip.automation_points.len() {
                        clip.automation_points.remove(*point_index);
                    }
                }
            }
            let updated = if let Some(explicit) =
                target.as_deref().map(str::trim).filter(|s| !s.is_empty())
            {
                delete_song_automation_point_by_target(&state.source, explicit, *point_index)
            } else if *lane_id == 6 || ident.eq_ignore_ascii_case("bpm") {
                delete_song_automation_point_by_target(&state.source, "bpm", *point_index)
            } else {
                const DEFAULT_LANE_PARAMS: [&str; 6] =
                    ["cutoff", "res", "gain", "pan", "drive", "mix"];
                if let Some(&param) = DEFAULT_LANE_PARAMS.get(*lane_id) {
                    let lane_target = format!("{ident}.{param}");
                    let by_lane = delete_song_automation_point_by_target(
                        &state.source,
                        &lane_target,
                        *point_index,
                    );
                    if by_lane == state.source {
                        delete_song_automation_point_in_source(&state.source, &ident, *point_index)
                    } else {
                        by_lane
                    }
                } else {
                    delete_song_automation_point_in_source(&state.source, &ident, *point_index)
                }
            };
            Some(apply_new_source_and_persist(
                state,
                updated,
                true,
                &format!("Delete automation point {point_index} on {ident}"),
            ))
        }
        StudioDomainEvent::SetTempoNodeCurve {
            segment_index,
            curve_type,
        } => {
            let curve = curve_type
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("#smooth");
            let updated =
                set_song_automation_curve_by_target(&state.source, "bpm", *segment_index, curve);
            Some(apply_new_source_and_persist(
                state,
                updated,
                true,
                &format!("Set tempo node {segment_index} curve {curve}"),
            ))
        }
        StudioDomainEvent::DeleteTempoNode { point_index } => {
            let updated =
                delete_song_automation_point_by_target(&state.source, "bpm", *point_index);
            Some(apply_new_source_and_persist(
                state,
                updated,
                true,
                &format!("Delete tempo node {point_index}"),
            ))
        }
        _ => None,
    }
}
