//! Lowers `SetDeviceParam` / `ResetDeviceParam` to argument edits on the owning device call
//! (SPEC §19 "Turn a knob"): `ParamId` -> registry parameter name -> set, insert or remove that
//! argument via `tonalang::lens::device_args`.

use alloc::{
    format,
    string::{String, ToString},
};

use tona_studio_protocol::ids::{DeviceId, ParamId, TrackId};
use tonalang::{
    audio_engine_bridge::resolve_canonical_module,
    lens::{
        ArgValue, DeviceArgError, ModuleParamKind, list_device_calls, module_param_for_id,
        reset_device_arg, set_device_arg,
    },
};

use super::{find_track_mut, resolve_device_index};
use crate::{intents::Reject, state::StudioState};

/// Engine values at or above this threshold switch a boolean parameter on.
const SWITCH_ON_THRESHOLD: f32 = 0.5;
/// Reject code for an edit that would leave the code invalid or non-canonical.
const UNPROCESSABLE_EDIT: u32 = 422;

/// The device parameter an intent addresses.
#[derive(Debug, Clone, Copy)]
pub(super) struct DeviceParamTarget {
    pub(super) track_id: TrackId,
    pub(super) device_id: DeviceId,
    pub(super) param_id: ParamId,
}

/// What to do with the addressed argument.
#[derive(Debug, Clone, Copy)]
pub(super) enum DeviceParamEdit {
    /// Set to this engine value (in the parameter's declared unit).
    Set(f32),
    /// Remove the argument.
    Reset,
}

/// The text call a studio device maps to.
struct DeviceCallTarget {
    track_name: String,
    slot: usize,
    canonical_module: String,
}

/// Returns the new code text for the edit, or `None` when the studio has no code or the
/// reset argument is not written.
pub(super) fn lower_device_param(
    state: &mut StudioState,
    target: DeviceParamTarget,
    edit: DeviceParamEdit,
) -> Result<Option<String>, Reject> {
    if !crate::intents::mixer::has_parseable_script(&state.code_text) {
        return Ok(None);
    }
    let Some(call) = locate_device_call(state, target)? else {
        return Ok(None);
    };
    let param = module_param_for_id(&call.canonical_module, target.param_id)
        .map_err(|err| Reject::bad_request(err.to_string()))?;
    let canon_param_name = super::canonical_spec_param_name(&call.canonical_module, &param.name);
    let result = match edit {
        DeviceParamEdit::Set(value) => {
            let arg = arg_value_for(&param.kind, value)?;
            set_device_arg(
                &state.code_text,
                &call.track_name,
                call.slot,
                &canon_param_name,
                &arg,
            )
        }
        DeviceParamEdit::Reset => {
            match reset_device_arg(
                &state.code_text,
                &call.track_name,
                call.slot,
                &canon_param_name,
            ) {
                Err(DeviceArgError::ArgumentAbsent { .. }) if canon_param_name != param.name => {
                    reset_device_arg(&state.code_text, &call.track_name, call.slot, &param.name)
                }
                other => other,
            }
        }
    };
    match result {
        Ok(applied) => Ok(Some(applied.new_source)),
        // Resetting a parameter whose argument is not written leaves the code unchanged:
        // the engine already uses the default.
        Err(DeviceArgError::ArgumentAbsent { .. }) => Ok(None),
        Err(err) => Err(reject_for(&err)),
    }
}

/// Maps the studio device to its call in the code: the n-th device of a module on the
/// track is the n-th call (constructor or chained device) resolving to that module.
fn locate_device_call(
    state: &mut StudioState,
    target: DeviceParamTarget,
) -> Result<Option<DeviceCallTarget>, Reject> {
    let track = find_track_mut(state, target.track_id)?;
    let index = resolve_device_index(track, target.device_id).ok_or_else(|| {
        Reject::not_found(format!(
            "Device {} not found on track {}",
            target.device_id, target.track_id
        ))
    })?;
    let dev_type = track.devices[index].device_type.clone();
    let has_leading_gen = super::has_leading_generator_slot(track);
    let expected_call_slot = if has_leading_gen { index } else { index + 1 };
    let module = resolve_canonical_module(&dev_type);
    let fx_method = super::canonical_fx_method_for_device_type(&dev_type);
    let occurrence = track.devices[..index]
        .iter()
        .filter(|device| resolve_canonical_module(&device.device_type) == module)
        .count();
    let fx_occurrence = track.devices[..index]
        .iter()
        .filter(|device| {
            super::canonical_fx_method_for_device_type(&device.device_type) == fx_method
        })
        .count();
    let track_name = track.name.clone();
    let (resolved_track_name, calls) = match list_device_calls(&state.code_text, &track_name) {
        Ok(calls) => (track_name, calls),
        Err(DeviceArgError::TrackNotFound(_)) => {
            let sanitized = crate::intents::mixer::sanitize_script_identifier(&track_name);
            match list_device_calls(&state.code_text, &sanitized) {
                Ok(calls) => (sanitized, calls),
                Err(_err) => return Ok(None),
            }
        }
        Err(_err) => return Ok(None),
    };
    let matched_call = calls
        .iter()
        .find(|call| {
            call.slot == expected_call_slot
                && (call.canonical_module == module
                    || super::canonical_fx_method_for_device_type(&call.callee) == fx_method)
        })
        .cloned()
        .or_else(|| {
            calls
                .iter()
                .filter(|call| call.canonical_module == module)
                .nth(occurrence)
                .cloned()
        })
        .or_else(|| {
            calls
                .into_iter()
                .filter(|call| {
                    call.slot > 0
                        && super::canonical_fx_method_for_device_type(&call.callee) == fx_method
                })
                .nth(fx_occurrence)
        });
    let Some(call) = matched_call else {
        return Ok(None);
    };
    Ok(Some(DeviceCallTarget {
        track_name: resolved_track_name,
        slot: call.slot,
        canonical_module: call.canonical_module,
    }))
}

/// Converts an intent's engine value into the argument value the parameter kind takes.
fn arg_value_for(kind: &ModuleParamKind, value: f32) -> Result<ArgValue, Reject> {
    match kind {
        ModuleParamKind::Number(number) => Ok(ArgValue::Number {
            value: f64::from(value),
            unit: number.unit,
        }),
        ModuleParamKind::Bool { .. } => Ok(ArgValue::Bool(value >= SWITCH_ON_THRESHOLD)),
        ModuleParamKind::Enum { .. } => kind
            .enum_tag_at(value)
            .map(|tag| ArgValue::Tag(tag.to_string()))
            .ok_or_else(|| Reject::bad_request(format!("{value} selects no tag"))),
        ModuleParamKind::Path { .. } => Err(Reject::bad_request(
            "a path parameter cannot be set from a numeric value",
        )),
    }
}

fn reject_for(err: &DeviceArgError) -> Reject {
    match err {
        DeviceArgError::TrackNotFound(_) | DeviceArgError::SlotOutOfRange { .. } => {
            Reject::not_found(err.to_string())
        }
        DeviceArgError::CompileError { .. }
        | DeviceArgError::NotCanonical
        | DeviceArgError::PositionalShift { .. } => {
            Reject::new(UNPROCESSABLE_EDIT, err.to_string())
        }
        _ => Reject::bad_request(err.to_string()),
    }
}
