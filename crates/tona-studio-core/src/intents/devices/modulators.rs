use alloc::{format, string::String};

use tona_studio_protocol::{
    ids::{DeviceId, ParamId, TrackId},
    intent::StudioIntent,
};

use crate::{
    intents::{DomainKind, Reject, StateDelta, automation},
    state::{ModulatorState, StudioState, TrackState},
};

fn find_track_mut(state: &mut StudioState, track_id: TrackId) -> Result<&mut TrackState, Reject> {
    state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))
}

pub(super) fn handle_modulator_or_automation_intent(
    state: &mut StudioState,
    intent: StudioIntent,
) -> Result<StateDelta, Reject> {
    match intent {
        StudioIntent::AddModulator {
            track_id,
            modulator_type,
            target_device_id,
            target_param_id,
        } => add_modulator(
            state,
            track_id,
            modulator_type,
            target_device_id,
            target_param_id,
        ),
        StudioIntent::SetModulationDepth {
            track_id,
            modulator_id,
            depth,
        } => set_modulation_depth(state, track_id, modulator_id, depth),
        StudioIntent::RemoveModulator {
            track_id,
            modulator_id,
        } => remove_modulator(state, track_id, modulator_id),
        StudioIntent::UpsertAutomationPoint { .. }
        | StudioIntent::MoveAutomationPoint { .. }
        | StudioIntent::DeleteAutomationPoint { .. }
        | StudioIntent::SetAutomationCurve { .. } => {
            automation::handle_automation_intent(state, intent)
        }
        _ => Err(Reject::bad_request("Unsupported devices intent")),
    }
}

#[cfg(feature = "tonalang")]
fn fallback_param_name_for_id(param_id: ParamId) -> String {
    match param_id.0 {
        0 | 1 => String::from("cutoff"),
        2 => String::from("res"),
        3 => String::from("drive"),
        4 => String::from("pan"),
        5 => String::from("mix"),
        other => format!("param_{other}"),
    }
}

#[cfg(feature = "tonalang")]
fn resolve_modulator_target_param_path(
    track: &TrackState,
    target_device_id: DeviceId,
    target_param_id: ParamId,
) -> String {
    let dev_idx = track
        .devices
        .iter()
        .position(|d| d.id == target_device_id)
        .or_else(|| {
            if target_device_id.0 >= 100 {
                let slot = (target_device_id.0 - 1) % 100;
                track
                    .devices
                    .iter()
                    .position(|d| d.slot_index == slot)
                    .or_else(|| ((slot as usize) < track.devices.len()).then_some(slot as usize))
            } else {
                None
            }
        });
    if let Some(idx) = dev_idx {
        let dev = &track.devices[idx];
        let canonical = tonalang::audio_engine_bridge::resolve_canonical_module(&dev.device_type);
        let resolved_name =
            match tonalang::lens::module_param_for_id(&canonical, target_param_id) {
                Ok(param) => match param.kind {
                    tonalang::lens::ModuleParamKind::Number(_)
                    | tonalang::lens::ModuleParamKind::Bool { .. } => Some(param.name),
                    tonalang::lens::ModuleParamKind::Enum { .. }
                    | tonalang::lens::ModuleParamKind::Path { .. } => {
                        match tonalang::lens::module_param_schema(&canonical) {
                            Ok(schema) => schema
                                .iter()
                                .find(|p| p.name == "cutoff")
                                .or_else(|| {
                                    schema.iter().find(|p| {
                                        matches!(p.kind, tonalang::lens::ModuleParamKind::Number(_))
                                    })
                                })
                                .map(|p| p.name.clone()),
                            Err(_schema_err) => None,
                        }
                    }
                },
                Err(_err) => match tonalang::lens::module_param_schema(&canonical) {
                    Ok(schema) if target_param_id.0 == 0 => schema
                        .iter()
                        .find(|p| matches!(p.kind, tonalang::lens::ModuleParamKind::Number(_)))
                        .map(|p| p.name.clone()),
                    Ok(_) => None,
                    Err(_schema_err) => None,
                },
            }
            .unwrap_or_else(|| fallback_param_name_for_id(target_param_id));

        let canonical_param = super::canonical_spec_param_name(&canonical, &resolved_name);
        if idx > 0 {
            let stage = super::canonical_fx_method_for_device_type(&dev.device_type);
            if !stage.is_empty()
                && !tonalang::evaluator::routing_graph::is_generator_module(&canonical)
                && (tonalang::is_known_audio_module(&stage)
                    || tonalang::is_known_audio_module(&canonical))
            {
                return format!("{stage}.{canonical_param}");
            }
        }
        return canonical_param;
    }
    fallback_param_name_for_id(target_param_id)
}

/// Canonical initial modulation depth matching Flutter `ModulatorSlotBarConstants.defaultDepth`.
pub const DEFAULT_MODULATOR_DEPTH: f32 = 0.5;

fn add_modulator(
    state: &mut StudioState,
    track_id: TrackId,
    modulator_type: String,
    target_device_id: DeviceId,
    target_param_id: ParamId,
) -> Result<StateDelta, Reject> {
    let mod_id = state.next_modulator_id();
    let track = find_track_mut(state, track_id)?;
    let Some(dev_idx) = super::resolve_device_index(track, target_device_id) else {
        return Err(Reject::not_found(format!(
            "Target device {target_device_id} not found on track {track_id}"
        )));
    };
    let resolved_device_id = track.devices[dev_idx].id;
    #[cfg(feature = "tonalang")]
    let track_name = track.name.clone();
    #[cfg(feature = "tonalang")]
    let target_param_path =
        resolve_modulator_target_param_path(track, resolved_device_id, target_param_id);
    track.modulators.push(ModulatorState {
        id: mod_id,
        modulator_type: modulator_type.clone(),
        target_device_id: resolved_device_id,
        target_param_id,
        depth: DEFAULT_MODULATOR_DEPTH,
    });
    #[cfg(feature = "tonalang")]
    if crate::intents::mixer::has_parseable_script(&state.code_text) {
        let slug = crate::intents::mixer::sanitize_script_identifier(&track_name);
        state.code_text = tonalang::lens::upsert_modulator_lfo_in_source(
            &state.code_text,
            &slug,
            &target_param_path,
            &modulator_type,
            2.0,
            f64::from(DEFAULT_MODULATOR_DEPTH),
        );
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!(
            "Added modulator {mod_id} '{modulator_type}' targeting device {target_device_id} param {target_param_id}"
        ),
        DomainKind::Devices,
    ))
}

fn set_modulation_depth(
    state: &mut StudioState,
    track_id: TrackId,
    modulator_id: u32,
    depth: f32,
) -> Result<StateDelta, Reject> {
    let track = find_track_mut(state, track_id)?;
    #[cfg(feature = "tonalang")]
    let track_name = track.name.clone();
    let mod_idx = track
        .modulators
        .iter()
        .position(|mod_item| mod_item.id == modulator_id)
        .ok_or_else(|| {
            Reject::not_found(format!(
                "Modulator {modulator_id} not found on track {track_id}"
            ))
        })?;
    let clamped_depth = depth.clamp(-1.0, 1.0);
    track.modulators[mod_idx].depth = clamped_depth;
    #[cfg(feature = "tonalang")]
    let target_param_path = {
        let m = &track.modulators[mod_idx];
        resolve_modulator_target_param_path(track, m.target_device_id, m.target_param_id)
    };
    #[cfg(feature = "tonalang")]
    if crate::intents::mixer::has_parseable_script(&state.code_text) {
        let slug = crate::intents::mixer::sanitize_script_identifier(&track_name);
        state.code_text = tonalang::lens::update_modulator_depth_in_source(
            &state.code_text,
            &slug,
            Some(&target_param_path),
            f64::from(clamped_depth),
        );
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set modulation depth for modulator {modulator_id} to {depth}"),
        DomainKind::Devices,
    ))
}

fn remove_modulator(
    state: &mut StudioState,
    track_id: TrackId,
    modulator_id: u32,
) -> Result<StateDelta, Reject> {
    let track = find_track_mut(state, track_id)?;
    #[cfg(feature = "tonalang")]
    let track_name = track.name.clone();
    let idx = track
        .modulators
        .iter()
        .position(|m| m.id == modulator_id)
        .ok_or_else(|| {
            Reject::not_found(format!(
                "Modulator {modulator_id} not found on track {track_id}"
            ))
        })?;
    #[cfg(feature = "tonalang")]
    let target_param_path = {
        let m = &track.modulators[idx];
        resolve_modulator_target_param_path(track, m.target_device_id, m.target_param_id)
    };
    track.modulators.remove(idx);
    #[cfg(feature = "tonalang")]
    if crate::intents::mixer::has_parseable_script(&state.code_text) {
        let slug = crate::intents::mixer::sanitize_script_identifier(&track_name);
        state.code_text = tonalang::lens::remove_modulator_lfo_from_source(
            &state.code_text,
            &slug,
            Some(&target_param_path),
        );
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Removed modulator {modulator_id} from track {track_id}"),
        DomainKind::Devices,
    ))
}
