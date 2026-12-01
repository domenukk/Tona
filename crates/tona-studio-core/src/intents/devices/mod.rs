use alloc::{format, string::String};

use tona_studio_protocol::{
    ids::{DeviceId, ParamId, TrackId},
    intent::StudioIntent,
};

use crate::{
    intents::{DomainKind, Reject, StateDelta},
    state::{DeviceState, StudioState, TrackState},
};

mod modulators;
pub mod quantized_launch;

use self::modulators::handle_modulator_or_automation_intent;
pub use self::quantized_launch::{
    apply_quantized_launch_to_state, canonical_live_launch_duration, normalize_quantize_grid,
    upsert_live_launch_in_source,
};

/// Handles device, modulator, and automation-related studio intents.
///
/// # Errors
/// Returns [`Reject`] if device ID, parameter ID, or automation lane index is not found.
pub fn handle_devices_intent(
    state: &mut StudioState,
    intent: StudioIntent,
) -> Result<StateDelta, Reject> {
    match intent {
        StudioIntent::InsertDevice {
            track_id,
            device_id,
            device_type,
            slot_index,
        } => insert_device(state, track_id, device_id, device_type, slot_index),
        StudioIntent::RemoveDevice {
            track_id,
            device_id,
        } => remove_device(state, track_id, device_id),
        StudioIntent::ReorderDevice {
            track_id,
            device_id,
            new_slot_index,
        } => reorder_device(state, track_id, device_id, new_slot_index),
        StudioIntent::ToggleDeviceBypass {
            track_id,
            device_id,
        } => toggle_device_bypass(state, track_id, device_id),
        StudioIntent::SetDeviceParam {
            track_id,
            device_id,
            param_id,
            value,
        } => set_device_param(state, track_id, device_id, param_id, value),
        StudioIntent::ResetDeviceParam {
            track_id,
            device_id,
            param_id,
        } => reset_device_param(state, track_id, device_id, param_id),
        other => handle_modulator_or_automation_intent(state, other),
    }
}

fn find_track_mut(state: &mut StudioState, track_id: TrackId) -> Result<&mut TrackState, Reject> {
    state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))
}

#[cfg(feature = "tonalang")]
fn find_declared_track_chain(
    source: &str,
    track_name: &str,
) -> Option<(String, tonalang::lens::devices::TrackDeviceChainLens)> {
    match tonalang::lens::devices::extract_track_device_chain(source, track_name) {
        Ok(chain) => Some((String::from(track_name), chain)),
        Err(_direct_err) => {
            let sanitized = crate::intents::mixer::sanitize_script_identifier(track_name);
            match tonalang::lens::devices::extract_track_device_chain(source, &sanitized) {
                Ok(chain) => Some((sanitized, chain)),
                Err(_sanitized_err) => None,
            }
        }
    }
}

fn camel_or_ident_to_snake_fx(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches('.');
    let chars: alloc::vec::Vec<char> = trimmed.chars().collect();
    let mut out = String::with_capacity(chars.len() + 4);
    for (idx, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() {
            let prev_is_lower_or_digit =
                idx > 0 && (chars[idx - 1].is_ascii_lowercase() || chars[idx - 1].is_ascii_digit());
            let prev_is_upper_and_next_lower = idx > 0
                && chars[idx - 1].is_ascii_uppercase()
                && chars.get(idx + 1).is_some_and(char::is_ascii_lowercase);
            if (prev_is_lower_or_digit || prev_is_upper_and_next_lower) && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if (ch == '_' || ch == '-' || ch.is_ascii_whitespace())
            && !out.is_empty()
            && !out.ends_with('_')
        {
            out.push('_');
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        String::from("reverb")
    } else {
        out
    }
}

fn map_known_fx_alias(snake_or_lower: &str) -> Option<&'static str> {
    match snake_or_lower {
        "lpf" | "lowpass" | "low_pass" | "filter" | "ladder" | "ladderfilter" | "ladder_filter"
        | "zdf" | "zdffilter" | "zdf_filter" | "svf" => Some("lpf"),
        "hpf" | "highpass" | "high_pass" => Some("hpf"),
        "bpf" | "bandpass" | "band_pass" => Some("bpf"),
        "notch" | "notchfilter" | "notch_filter" | "bandreject" | "band_reject" => Some("notch"),
        "comb" | "combfilter" | "comb_filter" => Some("comb"),
        "formant" | "formantfilter" | "formant_filter" => Some("formant"),
        "compress" | "compressor" => Some("compress"),
        "multiband" | "multibandcompressor" | "multiband_compressor" => Some("multiband"),
        "transient" | "transientshaper" | "transient_shaper" => Some("transient"),
        "de_ess" | "deess" | "deesser" | "de_esser" => Some("de_ess"),
        "limit" | "limiter" => Some("limit"),
        "demask" | "spectraldemask" | "spectral_demask" => Some("demask"),
        "saturate" | "saturator" | "saturation" => Some("saturate"),
        "tape" | "tonband" | "tapeeffect" | "tape_effect" => Some("tape"),
        "bitcrush" | "bitcrusher" | "bit_crusher" => Some("bitcrush"),
        "ping_pong" | "pingpong" | "pingpongdelay" | "ping_pong_delay" => Some("ping_pong"),
        "auto_pan" | "autopan" => Some("auto_pan"),
        "ring_mod" | "ringmod" | "ringmodulator" | "ring_modulator" => Some("ring_mod"),
        "freq_shift" | "freqshift" | "frequencyshifter" | "frequency_shifter" => Some("freq_shift"),
        "pitch_shift" | "pitchshift" | "pitchshifter" | "pitch_shifter" => Some("pitch_shift"),
        "pitch_lock" | "pitchlock" => Some("pitch_lock"),
        "shimmer" | "shimmerreverb" | "shimmer_reverb" => Some("shimmer"),
        "spring" | "springreverb" | "spring_reverb" => Some("spring"),
        "width" | "stereowidener" | "stereo_widener" => Some("width"),
        "gain" | "amplifier" => Some("gain"),
        "reverb" => Some("reverb"),
        "chorus" => Some("chorus"),
        "delay" => Some("delay"),
        "eq" => Some("eq"),
        _ => None,
    }
}

/// Maps an effect `device_type` to its canonical `SPEC.md` §9 `.method()` name.
#[must_use]
pub fn canonical_fx_method_for_device_type(device_type: &str) -> String {
    let raw_snake = camel_or_ident_to_snake_fx(device_type);
    if matches!(
        raw_snake.as_str(),
        "bpf"
            | "band_pass"
            | "bandpass"
            | "notch"
            | "notch_filter"
            | "notchfilter"
            | "band_reject"
            | "bandreject"
    ) && let Some(explicit_mode) = map_known_fx_alias(&raw_snake)
    {
        return String::from(explicit_mode);
    }
    #[cfg(feature = "tonalang")]
    {
        let canonical_fx = tonalang::audio_engine_bridge::resolve_canonical_module(device_type);
        let mapped = match canonical_fx.as_str() {
            "LowPass" | "LadderFilter" | "ZdfFilter" | "Filter" => Some("lpf"),
            "HighPass" => Some("hpf"),
            "BandPass" => Some("bpf"),
            "Notch" | "NotchFilter" => Some("notch"),
            "Compressor" => Some("compress"),
            "Limiter" => Some("limit"),
            "Saturator" | "Saturation" => Some("saturate"),
            "Bitcrusher" => Some("bitcrush"),
            "PingPongDelay" => Some("ping_pong"),
            "AutoPan" => Some("auto_pan"),
            "StereoWidener" => Some("width"),
            "Reverb" => Some("reverb"),
            "Chorus" => Some("chorus"),
            "Delay" => Some("delay"),
            "Eq" => Some("eq"),
            _ => None,
        };
        if let Some(method) = mapped {
            return String::from(method);
        }
        let canon_snake = camel_or_ident_to_snake_fx(&canonical_fx);
        if let Some(alias_method) = map_known_fx_alias(&canon_snake) {
            return String::from(alias_method);
        }
        if !device_type.trim().trim_start_matches('.').is_empty() {
            return canon_snake;
        }
    }
    if let Some(alias_method) = map_known_fx_alias(&raw_snake) {
        return String::from(alias_method);
    }
    raw_snake
}

/// Maps registry and removed parameter names onto canonical `SPEC.md` parameter names.
///
/// Uses `tonalang::evaluator::constants::REMOVED_PARAM_SPELLINGS` plus `room` / `damp` shorthands.
#[cfg(feature = "tonalang")]
#[must_use]
pub fn canonical_spec_param_name(canonical_module: &str, raw_param: &str) -> String {
    let trimmed = raw_param.trim();
    if let Some(&(_, replacement)) = tonalang::evaluator::constants::REMOVED_PARAM_SPELLINGS
        .iter()
        .find(|&&(removed, _)| removed.eq_ignore_ascii_case(trimmed))
    {
        return String::from(replacement);
    }
    let candidate = if trimmed.eq_ignore_ascii_case("room_size")
        || (canonical_module.eq_ignore_ascii_case("Reverb")
            && trimmed.eq_ignore_ascii_case("decay"))
    {
        Some("room")
    } else if trimmed.eq_ignore_ascii_case("damping") {
        Some("damp")
    } else {
        None
    };
    if let Some(canon_alias) = candidate
        && tonalang::audio_engine_bridge::is_valid_param_for_canonical_module(
            canonical_module,
            canon_alias,
        )
    {
        return String::from(canon_alias);
    }
    String::from(trimmed)
}

#[cfg(feature = "tonalang")]
fn chain_contains_device_type(
    chain: &tonalang::lens::devices::TrackDeviceChainLens,
    dev_type: &str,
) -> bool {
    let target_canon = tonalang::audio_engine_bridge::resolve_canonical_module(dev_type);
    let target_fx = canonical_fx_method_for_device_type(dev_type);
    chain.devices.iter().any(|d| {
        d.method_name.eq_ignore_ascii_case(dev_type)
            || d.method_name.eq_ignore_ascii_case(&target_fx)
            || tonalang::audio_engine_bridge::resolve_canonical_module(&d.method_name)
                == target_canon
    })
}

fn insert_device(
    state: &mut StudioState,
    track_id: TrackId,
    device_id: Option<DeviceId>,
    device_type: String,
    slot_index: u32,
) -> Result<StateDelta, Reject> {
    let existing_track = state
        .find_track(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))?;
    if let Some(explicit_id) = device_id
        && existing_track.devices.iter().any(|d| d.id == explicit_id)
    {
        return Err(Reject::conflict(format!(
            "Device {explicit_id} already exists on track {track_id}"
        )));
    }
    #[cfg(feature = "tonalang")]
    let track_name = existing_track.name.clone();

    #[cfg(feature = "tonalang")]
    let candidate_code = if crate::intents::mixer::has_parseable_script(&state.code_text) {
        let canon = tonalang::audio_engine_bridge::resolve_canonical_module(&device_type);
        let is_gen = tonalang::evaluator::routing_graph::is_generator_module(&canon);
        if !is_gen
            && let Some((resolved_track_name, _chain)) =
                find_declared_track_chain(&state.code_text, &track_name)
        {
            let fx_call = format!(".{}()", canonical_fx_method_for_device_type(&device_type));
            let res = tonalang::lens::devices::insert_device_in_chain(
                &state.code_text,
                &resolved_track_name,
                &fx_call,
                slot_index as usize,
            )
            .map_err(|err| Reject::new(422, err))?;
            crate::intents::validate_ui_intent_candidate_source_against(
                &state.code_text,
                &res.new_source,
            )?;
            Some(res.new_source)
        } else {
            None
        }
    } else {
        None
    };

    let id = device_id.unwrap_or_else(|| state.next_device_id());
    let track = find_track_mut(state, track_id)?;
    if track.devices.iter().any(|d| d.id == id) {
        return Err(Reject::conflict(format!(
            "Device {id} already exists on track {track_id}"
        )));
    }
    let dev = DeviceState::new(id, device_type.clone(), slot_index);
    track.devices.push(dev);
    track.devices.sort_by_key(|d| d.slot_index);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Inserted device {id} '{device_type}' at slot {slot_index} on track {track_id}"),
        DomainKind::Devices,
    ))
}

pub(super) fn resolve_device_index(track: &mut TrackState, device_id: DeviceId) -> Option<usize> {
    if let Some(pos) = track.devices.iter().position(|d| d.id == device_id) {
        return Some(pos);
    }
    if device_id.0 >= 100 {
        let slot = (device_id.0 - 1) % 100;
        if let Some(pos) = track.devices.iter().position(|d| d.slot_index == slot) {
            return Some(pos);
        }
        if (slot as usize) < track.devices.len() {
            return Some(slot as usize);
        }
        if track.devices.is_empty() && slot < 32 {
            let dev_type = if track.track_type.is_empty() {
                track.name.clone()
            } else {
                track.track_type.clone()
            };
            track
                .devices
                .push(DeviceState::new(device_id, dev_type, slot));
            return Some(0);
        }
    }
    None
}

fn is_device_generator_type(device_type: &str) -> bool {
    #[cfg(feature = "tonalang")]
    {
        let canon = tonalang::audio_engine_bridge::resolve_canonical_module(device_type);
        tonalang::evaluator::routing_graph::is_generator_module(&canon)
    }
    #[cfg(not(feature = "tonalang"))]
    {
        let low = device_type.trim().to_ascii_lowercase();
        matches!(
            low.as_str(),
            "polysynth"
                | "synth"
                | "saw"
                | "fm"
                | "wavetable"
                | "drum"
                | "drummachine"
                | "drumsynth"
                | "sampler"
                | "sample"
                | "audio"
                | "osc"
                | "oscillator"
                | "bus"
        )
    }
}

fn has_leading_generator_slot(track: &TrackState) -> bool {
    track
        .devices
        .first()
        .is_some_and(|first| first.slot_index == 0 && is_device_generator_type(&first.device_type))
}

fn remove_device(
    state: &mut StudioState,
    track_id: TrackId,
    device_id: DeviceId,
) -> Result<StateDelta, Reject> {
    let (idx, dev_type, track_name, has_leading_gen) = {
        let track = find_track_mut(state, track_id)?;
        let idx = resolve_device_index(track, device_id).ok_or_else(|| {
            Reject::not_found(format!("Device {device_id} not found on track {track_id}"))
        })?;
        let has_gen = has_leading_generator_slot(track);
        if has_gen && (idx == 0 || track.devices[idx].slot_index == 0) {
            return Err(Reject::bad_request(
                "Cannot remove the instrument generator at slot 0",
            ));
        }
        (
            idx,
            track.devices[idx].device_type.clone(),
            track.name.clone(),
            has_gen,
        )
    };
    #[cfg(not(feature = "tonalang"))]
    {
        _ = (&track_name, has_leading_gen);
    }

    #[cfg(feature = "tonalang")]
    let candidate_code = if crate::intents::mixer::has_parseable_script(&state.code_text) {
        if let Some((resolved_track_name, chain)) =
            find_declared_track_chain(&state.code_text, &track_name)
        {
            let chain_slot = if has_leading_gen {
                idx.checked_sub(1)
            } else {
                Some(idx)
            };
            let res_opt = if let Some(slot_idx) = chain_slot
                && slot_idx < chain.devices.len()
            {
                Some(tonalang::lens::devices::remove_device_from_chain(
                    &state.code_text,
                    &resolved_track_name,
                    slot_idx,
                ))
            } else if chain_contains_device_type(&chain, &dev_type) {
                Some(
                    tonalang::lens::devices::remove_device_from_chain(
                        &state.code_text,
                        &resolved_track_name,
                        dev_type.as_str(),
                    )
                    .or_else(|_err| {
                        let canon_fx = canonical_fx_method_for_device_type(&dev_type);
                        tonalang::lens::devices::remove_device_from_chain(
                            &state.code_text,
                            &resolved_track_name,
                            canon_fx.as_str(),
                        )
                    }),
                )
            } else {
                None
            };
            if let Some(res_val) = res_opt {
                let res = res_val.map_err(|err| Reject::new(422, err))?;
                crate::intents::validate_ui_intent_candidate_source_against(
                    &state.code_text,
                    &res.new_source,
                )?;
                Some(res.new_source)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let track = find_track_mut(state, track_id)?;
    let dev = track.devices.remove(idx);
    for (slot_pos, remaining) in track.devices.iter_mut().enumerate() {
        remaining.slot_index = slot_pos as u32;
    }
    track
        .modulators
        .retain(|m| m.target_device_id != device_id && m.target_device_id != dev.id);
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!(
            "Removed device {device_id} '{}' from track {track_id}",
            dev_type
        ),
        DomainKind::Devices,
    ))
}

fn reorder_device(
    state: &mut StudioState,
    track_id: TrackId,
    device_id: DeviceId,
    new_slot_index: u32,
) -> Result<StateDelta, Reject> {
    let (old_pos, has_leading_generator, track_name) = {
        let track = find_track_mut(state, track_id)?;
        let old_pos = resolve_device_index(track, device_id).ok_or_else(|| {
            Reject::not_found(format!("Device {device_id} not found on track {track_id}"))
        })?;
        let has_gen = has_leading_generator_slot(track);
        if has_gen && (old_pos == 0 || new_slot_index == 0) {
            return Err(Reject::bad_request(
                "Cannot reorder instrument generator at slot 0",
            ));
        }
        (old_pos, has_gen, track.name.clone())
    };
    #[cfg(not(feature = "tonalang"))]
    {
        _ = (has_leading_generator, &track_name);
    }

    #[cfg(feature = "tonalang")]
    let candidate_code = if crate::intents::mixer::has_parseable_script(&state.code_text) {
        if let Some((resolved_track_name, chain)) =
            find_declared_track_chain(&state.code_text, &track_name)
            && chain.devices.len() >= 2
        {
            let (chain_old, chain_new) = if has_leading_generator && old_pos >= 1 {
                (old_pos - 1, (new_slot_index as usize).saturating_sub(1))
            } else {
                (old_pos, new_slot_index as usize)
            };
            if chain_old < chain.devices.len() {
                let res = tonalang::lens::devices::reorder_device_in_chain(
                    &state.code_text,
                    &resolved_track_name,
                    chain_old,
                    chain_new,
                )
                .map_err(|err| Reject::new(422, err))?;
                crate::intents::validate_ui_intent_candidate_source_against(
                    &state.code_text,
                    &res.new_source,
                )?;
                Some(res.new_source)
            } else {
                None
            }
        } else {
            let doc_lens = tonalang::lens::extract_document_lens(&state.code_text);
            let sanitized = crate::intents::mixer::sanitize_script_identifier(&track_name);
            if let Some(inst) = doc_lens.instruments.iter().find(|i| {
                i.instrument_id.eq_ignore_ascii_case(&track_name)
                    || i.instrument_id.eq_ignore_ascii_case(&sanitized)
            }) && inst.effects.len() >= 2
            {
                let (pipe_old, pipe_new) = if has_leading_generator && old_pos >= 1 {
                    (old_pos - 1, (new_slot_index as usize).saturating_sub(1))
                } else {
                    (old_pos, new_slot_index as usize)
                };
                if pipe_old < inst.effects.len() {
                    let res = tonalang::lens::devices::reorder_device_in_chain(
                        &state.code_text,
                        &inst.instrument_id,
                        pipe_old,
                        pipe_new,
                    )
                    .map_err(|err| Reject::new(422, err))?;
                    crate::intents::validate_ui_intent_candidate_source_against(
                        &state.code_text,
                        &res.new_source,
                    )?;
                    Some(res.new_source)
                } else {
                    None
                }
            } else {
                None
            }
        }
    } else {
        None
    };

    let track = find_track_mut(state, track_id)?;
    let clamped_target = (new_slot_index as usize).min(track.devices.len().saturating_sub(1));
    let moved = track.devices.remove(old_pos);
    track.devices.insert(clamped_target, moved);
    for (slot_pos, dev) in track.devices.iter_mut().enumerate() {
        dev.slot_index = slot_pos as u32;
    }
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Reordered device {device_id} to slot {new_slot_index} on track {track_id}"),
        DomainKind::Devices,
    ))
}

fn find_device_mut(
    state: &mut StudioState,
    track_id: TrackId,
    device_id: DeviceId,
) -> Result<&mut DeviceState, Reject> {
    let track = find_track_mut(state, track_id)?;
    let idx = resolve_device_index(track, device_id).ok_or_else(|| {
        Reject::not_found(format!("Device {device_id} not found on track {track_id}"))
    })?;
    Ok(&mut track.devices[idx])
}

fn toggle_device_bypass(
    state: &mut StudioState,
    track_id: TrackId,
    device_id: DeviceId,
) -> Result<StateDelta, Reject> {
    let (idx, bypassed, dev_type, track_name, has_leading_gen) = {
        let track = find_track_mut(state, track_id)?;
        let idx = resolve_device_index(track, device_id).ok_or_else(|| {
            Reject::not_found(format!("Device {device_id} not found on track {track_id}"))
        })?;
        (
            idx,
            !track.devices[idx].bypassed,
            track.devices[idx].device_type.clone(),
            track.name.clone(),
            has_leading_generator_slot(track),
        )
    };
    #[cfg(not(feature = "tonalang"))]
    {
        _ = (idx, &dev_type, &track_name, has_leading_gen);
    }

    #[cfg(feature = "tonalang")]
    let candidate_code = if crate::intents::mixer::has_parseable_script(&state.code_text) {
        if let Some((resolved_track_name, chain)) =
            find_declared_track_chain(&state.code_text, &track_name)
        {
            let res_opt = if has_leading_gen && idx == 0 {
                Some(tonalang::lens::devices::toggle_device_bypass(
                    &state.code_text,
                    &resolved_track_name,
                    tonalang::lens::DeviceTarget::Base,
                    bypassed,
                ))
            } else {
                let chain_slot = if has_leading_gen {
                    idx.checked_sub(1)
                } else {
                    Some(idx)
                };
                if let Some(slot_idx) = chain_slot
                    && slot_idx < chain.devices.len()
                {
                    Some(tonalang::lens::devices::toggle_device_bypass(
                        &state.code_text,
                        &resolved_track_name,
                        slot_idx,
                        bypassed,
                    ))
                } else if chain_contains_device_type(&chain, &dev_type) {
                    Some(
                        tonalang::lens::devices::toggle_device_bypass(
                            &state.code_text,
                            &resolved_track_name,
                            dev_type.as_str(),
                            bypassed,
                        )
                        .or_else(|_err| {
                            let canon_fx = canonical_fx_method_for_device_type(&dev_type);
                            tonalang::lens::devices::toggle_device_bypass(
                                &state.code_text,
                                &resolved_track_name,
                                canon_fx.as_str(),
                                bypassed,
                            )
                        }),
                    )
                } else {
                    None
                }
            };
            if let Some(res_val) = res_opt {
                let res = res_val.map_err(|err| Reject::new(422, err))?;
                crate::intents::validate_ui_intent_candidate_source_against(
                    &state.code_text,
                    &res.new_source,
                )?;
                Some(res.new_source)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let dev = find_device_mut(state, track_id, device_id)?;
    dev.bypassed = bypassed;
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = candidate_code {
        state.code_text = new_code;
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Toggled bypass for device {device_id} (bypassed: {bypassed})"),
        DomainKind::Devices,
    ))
}

fn set_device_param(
    state: &mut StudioState,
    track_id: TrackId,
    device_id: DeviceId,
    param_id: ParamId,
    value: f32,
) -> Result<StateDelta, Reject> {
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = param_code::lower_device_param(
        state,
        param_code::DeviceParamTarget {
            track_id,
            device_id,
            param_id,
        },
        param_code::DeviceParamEdit::Set(value),
    )? {
        state.code_text = new_code;
    }
    let dev = find_device_mut(state, track_id, device_id)?;
    dev.params.insert(param_id, value);
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Set param {param_id} on device {device_id} to {value}"),
        DomainKind::Devices,
    ))
}

fn reset_device_param(
    state: &mut StudioState,
    track_id: TrackId,
    device_id: DeviceId,
    param_id: ParamId,
) -> Result<StateDelta, Reject> {
    #[cfg(feature = "tonalang")]
    if let Some(new_code) = param_code::lower_device_param(
        state,
        param_code::DeviceParamTarget {
            track_id,
            device_id,
            param_id,
        },
        param_code::DeviceParamEdit::Reset,
    )? {
        state.code_text = new_code;
    }
    let dev = find_device_mut(state, track_id, device_id)?;
    if let Some(&default_val) = dev.default_params.get(&param_id) {
        dev.params.insert(param_id, default_val);
    } else {
        dev.params.remove(&param_id);
    }
    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Reset param {param_id} on device {device_id}"),
        DomainKind::Devices,
    ))
}

#[cfg(feature = "tonalang")]
mod param_code;

#[cfg(test)]
mod tests;
