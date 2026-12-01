//! Native FFI handlers for surgical `apply_device_preset`, `toggle_device_bypass`, and
//! `set_sidechain_source` `StudioDomainEvent`s (`M41.11` Step-4 Rust SSOT).

use crate::{
    ffi::{StudioBridgeResponse, StudioInnerState},
    ffi_studio_events::ffi_studio_events_ext::resolve_numeric_or_named_track,
    ffi_studio_state::{
        apply_new_source_and_persist, apply_ui_intent_source_and_persist,
        domain_events::{ApplyDevicePresetEventPayload, ToggleDeviceBypassEventPayload},
        snapshot_document_and_studio_response,
    },
};

pub(super) fn handle_set_sidechain_source_event(
    state: &mut StudioInnerState,
    target_track: &str,
    source_track: &str,
    target_device: Option<&str>,
) -> StudioBridgeResponse {
    let dev = target_device.unwrap_or("compress");
    let sc = (!source_track.trim().is_empty() && !source_track.eq_ignore_ascii_case("none"))
        .then_some(source_track.trim());
    match crate::lens::set_sidechain_source(&state.source, target_track, dev, sc) {
        Ok(res) => apply_new_source_and_persist(
            state,
            res.new_source,
            true,
            &format!("Set sidechain {target_track}.{dev} <- {source_track}"),
        ),
        Err(err) => {
            tracing::debug!(
                target_track = %target_track,
                device = %dev,
                error = %err,
                "SetSidechainSource skipped"
            );
            snapshot_document_and_studio_response(state)
        }
    }
}

pub(super) fn handle_apply_device_preset_event(
    state: &mut StudioInnerState,
    payload: &ApplyDevicePresetEventPayload,
) -> StudioBridgeResponse {
    let raw_track = payload
        .track_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            payload
                .instrument_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| payload.track_id.as_deref().filter(|s| !s.trim().is_empty()))
        .unwrap_or("");
    let resolved_track = resolve_numeric_or_named_track(raw_track, &state.lens);
    let device_type = payload
        .device_type
        .as_deref()
        .or(payload.module_type.as_deref())
        .or(payload.effect_module.as_deref())
        .unwrap_or("");
    let preset_args = payload
        .preset_args
        .as_deref()
        .or(payload.args.as_deref())
        .or(payload.args_code.as_deref())
        .unwrap_or("");
    match crate::lens::presets::apply_device_preset_at_studio_slot(
        &state.source,
        &resolved_track,
        payload.slot_index,
        device_type,
        preset_args,
    ) {
        Ok(edit) => apply_ui_intent_source_and_persist(
            state,
            edit.new_source,
            true,
            &format!("Apply preset {resolved_track}[{}]", payload.slot_index),
        ),
        Err(message) => StudioBridgeResponse::Error { message },
    }
}

pub(super) fn handle_toggle_device_bypass_event(
    state: &mut StudioInnerState,
    payload: &ToggleDeviceBypassEventPayload,
) -> StudioBridgeResponse {
    let inferred_track = payload
        .device_id
        .filter(|&did| did >= 100)
        .map(|did| format!("{}", did / 100));
    let raw_track = payload
        .track_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            payload
                .instrument_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| payload.track_id.as_deref().filter(|s| !s.trim().is_empty()))
        .or(inferred_track.as_deref())
        .or_else(|| {
            state
                .lens
                .instruments
                .first()
                .map(|i| i.instrument_id.as_str())
        })
        .unwrap_or("");
    let resolved_track = resolve_numeric_or_named_track(raw_track, &state.lens);
    let slot_index = payload.slot_index.unwrap_or_else(|| {
        payload
            .device_id
            .map_or(0, |did| ((did % 100).saturating_sub(1)) as usize)
    });
    match crate::lens::devices::toggle_device_bypass_at_studio_slot(
        &state.source,
        &resolved_track,
        slot_index,
        payload.effect_id.as_deref(),
        payload.bypassed,
    ) {
        Ok(edit) => apply_ui_intent_source_and_persist(
            state,
            edit.new_source,
            true,
            &format!("Bypass {resolved_track}[{slot_index}]={}", payload.bypassed),
        ),
        Err(message) => StudioBridgeResponse::Error { message },
    }
}
