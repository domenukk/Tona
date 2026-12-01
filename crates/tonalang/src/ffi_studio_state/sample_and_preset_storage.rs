//! User device preset and rendered WAV/CAS storage helpers for native FFI studio state.

use std::path::PathBuf;

use crate::{ffi::StudioInnerState, ffi_studio_state::PersistedUserDevicePreset};

const USER_PRESETS_FILE_NAME: &str = "user_device_presets.json";

fn user_presets_file_path(state: &StudioInnerState) -> PathBuf {
    state.storage_dir.join(USER_PRESETS_FILE_NAME)
}

pub(crate) fn load_user_device_presets(state: &StudioInnerState) -> Vec<PersistedUserDevicePreset> {
    let path = user_presets_file_path(state);
    let raw = match std::fs::read_to_string(&path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed reading user_device_presets.json");
            return Vec::new();
        }
    };
    match serde_json::from_str(&raw) {
        Ok(list) => list,
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed parsing user_device_presets.json");
            Vec::new()
        }
    }
}

pub(crate) fn persist_user_device_presets(
    state: &StudioInnerState,
    presets: &[PersistedUserDevicePreset],
) -> Result<(), String> {
    std::fs::create_dir_all(&state.storage_dir)
        .map_err(|err| format!("Failed creating storage_dir for user presets: {err}"))?;
    let serialized = serde_json::to_string_pretty(presets)
        .map_err(|err| format!("Failed serializing user device presets: {err}"))?;
    let path = user_presets_file_path(state);
    std::fs::write(&path, serialized)
        .map_err(|err| format!("Failed writing {}: {err}", path.display()))
}

pub(crate) fn persist_rendered_wav_into_state(
    state: &mut StudioInnerState,
    cas_path: &str,
    wav_path: &str,
    sha256_hex: &str,
    wav_bytes: &[u8],
) -> Result<(), String> {
    crate::ffi_studio_events::write_wav_to_cas_and_alias(
        &state.storage_dir,
        cas_path,
        wav_path,
        wav_bytes,
    )
    .map_err(|err| format!("Failed persisting rendered WAV '{wav_path}': {err}"))?;
    let decoded = crate::ffi_offline_render::decode_wav_bytes_to_sample_buffer(wav_bytes)?;
    crate::evaluator::bounce::insert_sample_with_aliases(
        &mut |k, b| {
            state.runtime.sample_bank.insert(k, b);
        },
        wav_path,
        &decoded,
    );
    state
        .metadata
        .sample_cas_refs
        .insert(String::from(wav_path), String::from(sha256_hex));
    Ok(())
}

pub(crate) fn purge_retired_wav_from_state(state: &mut StudioInnerState, retired_wav: &str) {
    let trimmed = retired_wav.trim();
    let norm = trimmed.replace('\\', "/");
    let lower = norm.to_lowercase();
    if lower.is_empty() {
        return;
    }
    state.runtime.sample_bank.remove(retired_wav);
    state.runtime.sample_bank.remove(trimmed);
    state.runtime.sample_bank.remove(&lower);
    if let Some(low_stem) = lower.strip_suffix(".wav").filter(|s| !s.is_empty()) {
        state.runtime.sample_bank.remove(low_stem);
    }
    if !crate::evaluator::bounce::is_internal_freeze_sample_path(&lower) {
        let short = lower.trim_start_matches("samples/").trim_start_matches('@');
        let base = short.rsplit('/').next().unwrap_or(short);
        let stem = base.rsplit_once('.').map_or(base, |(s, _)| s);
        state.runtime.sample_bank.remove(short);
        if let Some(short_stem) = short.strip_suffix(".wav").filter(|s| !s.is_empty()) {
            state.runtime.sample_bank.remove(short_stem);
        }
        state.runtime.sample_bank.remove(base);
        state.runtime.sample_bank.remove(stem);
    }

    let removed_shas: Vec<String> = state
        .metadata
        .sample_cas_refs
        .iter()
        .filter(|(k, _)| k.trim().replace('\\', "/").eq_ignore_ascii_case(&lower))
        .map(|(_, v)| v.clone())
        .collect();
    state
        .metadata
        .sample_cas_refs
        .retain(|k, _| !k.trim().replace('\\', "/").eq_ignore_ascii_case(&lower));

    let alias_file = state.storage_dir.join(trimmed);
    if let Err(err) = std::fs::remove_file(&alias_file)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %alias_file.display(), error = %err, "Failed deleting retired frozen WAV alias");
    }
    for sha in removed_shas {
        if sha.len() >= 2 && !state.metadata.sample_cas_refs.values().any(|v| *v == sha) {
            let cas_file = state.storage_dir.join(format!(
                "{}/{}/{sha}.wav",
                audio_engine::engine::input_capture::SAMPLES_CAS_PREFIX,
                &sha[..2]
            ));
            if let Err(err) = std::fs::remove_file(&cas_file)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(path = %cas_file.display(), error = %err, "Failed deleting unreferenced frozen CAS WAV");
            }
        }
    }

    repopulate_surviving_runtime_sample_aliases(state);
}

fn repopulate_surviving_runtime_sample_aliases(state: &mut StudioInnerState) {
    let mut surviving: Vec<(String, crate::runtime::SampleBuffer)> = state
        .runtime
        .sample_bank
        .iter()
        .filter(|(k, _)| {
            k.contains('/') && !crate::evaluator::bounce::is_internal_freeze_sample_path(k)
        })
        .map(|(k, b)| (k.clone(), b.clone()))
        .collect();
    let cas_refs: Vec<(String, String)> = state
        .metadata
        .sample_cas_refs
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (alias, sha) in cas_refs {
        let low = alias.trim().replace('\\', "/").to_lowercase();
        let maybe_buf = state
            .runtime
            .sample_bank
            .get(&alias)
            .or_else(|| state.runtime.sample_bank.get(&low))
            .cloned()
            .or_else(|| {
                let bytes = crate::ffi_studio_events::read_cas_sample_bytes_from_storage(
                    &state.storage_dir,
                    &alias,
                    &sha,
                )?;
                match crate::ffi_offline_render::decode_wav_bytes_to_sample_buffer(&bytes) {
                    Ok(buf) => Some(buf),
                    Err(err) => {
                        tracing::debug!(alias = %alias, error = %err, "Skipping undecodable surviving CAS sample");
                        None
                    }
                }
            });
        if let Some(buf) = maybe_buf {
            surviving.push((alias, buf));
        }
    }
    for (alias, buf) in surviving {
        crate::evaluator::bounce::insert_sample_with_aliases(
            &mut |k, b| {
                state.runtime.sample_bank.insert(k, b);
            },
            &alias,
            &buf,
        );
    }
}
