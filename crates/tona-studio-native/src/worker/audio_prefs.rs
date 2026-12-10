//! Audio device, metronome (including nested `"warp"` section), VST plugin host discovery,
//! and calibration test-tone preferences parsing and synchronization for `tona_studio_native`.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use audio_engine::{
    AudioDeviceInfo, RealtimeAudioConfig, RealtimeAudioDriver,
    engine::input_capture::{AudioInputChannel, InputMonitorMode},
    modules::plugin_host_common::is_valid_plugin_binary_path,
    realtime::{DEFAULT_INPUT_TRACK_ID, list_audio_devices},
};
use serde::{Deserialize, Serialize};
use tona_studio_core::{StudioCore, merge_preferences_json};
use tracing::warn;

use super::{
    audio_sync::{
        DEFAULT_DEVICE_ID, HEADLESS_VIRTUAL_SINK_NAME, SCHEDULED_SEQUENCE,
        ensure_calibration_node_mounted, sync_compiled_graph_to_driver,
    },
    calibration_tone::CalibrationTestToneControl,
};

/// Parsed audio device, metronome, and calibration test tone fields from `preferences_json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct AudioPreferencesPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) buffer_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) output_device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) input_device_id: Option<String>,
    #[serde(
        default,
        alias = "input_channels",
        alias = "inputChannelCount",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) input_channel_count: Option<u16>,
    #[serde(default, alias = "inputRoute", skip_serializing_if = "Option::is_none")]
    pub(super) input_route: Option<String>,
    #[serde(
        default,
        alias = "trackInputRoutes",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub(super) track_input_routes: std::collections::BTreeMap<String, String>,
    #[serde(
        default,
        alias = "metronomeEnabled",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) metronome_enabled: Option<bool>,
    #[serde(
        default,
        alias = "metronomeVolumeDb",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) metronome_volume_db: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(
        alias = "test_tone_enabled",
        alias = "testToneEnabled",
        alias = "calibrationTestToneActive",
        alias = "calibrationTestToneEnabled",
        alias = "calibration_test_tone"
    )]
    pub(super) calibration_test_tone_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(
        alias = "test_tone_frequency_hz",
        alias = "testToneFrequencyHz",
        alias = "calibrationTestToneFrequencyHz",
        alias = "frequency_hz"
    )]
    pub(super) calibration_test_tone_frequency_hz: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(
        alias = "test_tone_level_db",
        alias = "testToneLevelDb",
        alias = "calibrationTestToneLevelDb",
        alias = "level_db"
    )]
    pub(super) calibration_test_tone_level_db: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) available_devices: Vec<AudioDeviceInfo>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct NestedAudioPreferencesEnvelope {
    #[serde(default)]
    audio: Option<AudioPreferencesPayload>,
    #[serde(default)]
    device: Option<AudioPreferencesPayload>,
    #[serde(default)]
    calibration: Option<AudioPreferencesPayload>,
    #[serde(default)]
    warp: Option<AudioPreferencesPayload>,
}

/// Strongly-typed VST3/plugin host preferences parsed from top-level, `"vst"`, `"device"`, or `"plugins"`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct VstPreferencesPayload {
    #[serde(
        default,
        alias = "vst3SearchPath",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) vst3_search_path: Option<String>,
    #[serde(
        default,
        alias = "sandboxCrashIsolation",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) sandbox_crash_isolation: Option<bool>,
    #[serde(
        default,
        alias = "enableRemoteVstBridge",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) enable_remote_vst_bridge: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct NestedVstPreferencesEnvelope {
    #[serde(flatten)]
    top: VstPreferencesPayload,
    #[serde(default)]
    vst: Option<VstPreferencesPayload>,
    #[serde(default)]
    device: Option<VstPreferencesPayload>,
    #[serde(default)]
    plugins: Option<VstPreferencesPayload>,
}

fn parse_vst_preferences_payload(preferences_json: &str) -> Option<VstPreferencesPayload> {
    if preferences_json.trim().is_empty() {
        return None;
    }
    let env = match serde_json::from_str::<NestedVstPreferencesEnvelope>(preferences_json) {
        Ok(parsed) => parsed,
        Err(err) => {
            tracing::debug!("Preferences JSON did not match NestedVstPreferencesEnvelope: {err}");
            return None;
        }
    };
    let mut resolved = env.top;
    for section in [env.vst, env.device, env.plugins].into_iter().flatten() {
        if resolved.vst3_search_path.is_none() {
            resolved.vst3_search_path = section.vst3_search_path;
        }
        if resolved.sandbox_crash_isolation.is_none() {
            resolved.sandbox_crash_isolation = section.sandbox_crash_isolation;
        }
        if resolved.enable_remote_vst_bridge.is_none() {
            resolved.enable_remote_vst_bridge = section.enable_remote_vst_bridge;
        }
    }
    Some(resolved)
}

/// Applies any VST3 search path, crash isolation, and remote bridge flags present in `preferences_json`
/// onto `studio_core.state_mut().preferences.device`, returning `true` when any setting changed.
fn apply_vst_preferences_json_to_core(
    studio_core: &mut StudioCore,
    preferences_json: &str,
) -> bool {
    let Some(vst) = parse_vst_preferences_payload(preferences_json) else {
        return false;
    };
    let dev = &mut studio_core.state_mut().preferences.device;
    let mut changed = false;
    if let Some(search_path) = vst.vst3_search_path {
        let trimmed = search_path.trim().to_string();
        if dev.vst3_search_path != trimmed {
            dev.vst3_search_path = trimmed;
            changed = true;
        }
    }
    if let Some(sandbox_iso) = vst.sandbox_crash_isolation
        && dev.sandbox_crash_isolation != sandbox_iso
    {
        dev.sandbox_crash_isolation = sandbox_iso;
        changed = true;
    }
    if let Some(remote_bridge) = vst.enable_remote_vst_bridge
        && dev.enable_remote_vst_bridge != remote_bridge
    {
        dev.enable_remote_vst_bridge = remote_bridge;
        changed = true;
    }
    changed
}

/// Synchronizes `studio_core.state_mut().preferences.device` VST settings from `state.preferences_json`.
pub fn sync_vst_preferences_from_state_json(studio_core: &mut StudioCore) {
    let raw_json = studio_core.state().preferences_json.clone();
    let _changed = apply_vst_preferences_json_to_core(studio_core, &raw_json);
}

fn expand_tilde_dir(raw_dir: &str) -> PathBuf {
    let trimmed = raw_dir.trim();
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    if trimmed == "~"
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home);
    }
    PathBuf::from(trimmed)
}

fn split_vst_search_dirs(vst3_search_path: &str) -> Vec<PathBuf> {
    let sep = if cfg!(windows) { ';' } else { ':' };
    vst3_search_path
        .split([sep, ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(expand_tilde_dir)
        .collect()
}

/// Enumerates valid `.vst3` / `.clap` plugin bundles and binaries inside `vst3_search_path`.
#[must_use]
pub fn discover_vst3_plugins_in_search_path(vst3_search_path: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in split_vst_search_dirs(vst3_search_path) {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                tracing::debug!(
                    "Skipping unreadable VST3 search directory '{}': {err}",
                    dir.display()
                );
                continue;
            }
        };
        for entry_res in entries {
            let entry = match entry_res {
                Ok(entry) => entry,
                Err(err) => {
                    warn!(
                        "Skipping unreadable plugin entry in '{}': {err}",
                        dir.display()
                    );
                    continue;
                }
            };
            let path = entry.path();
            if is_valid_plugin_binary_path(&path) && !found.contains(&path) {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Resolves a plugin identifier or filename against `vst3_search_path` when no explicit directory is given.
#[must_use]
pub(super) fn resolve_plugin_path_with_search_dirs(
    raw_plugin_path: Option<&str>,
    vst3_search_path: &str,
) -> Option<String> {
    let trimmed = raw_plugin_path?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains('/') || trimmed.contains('\\') {
        return Some(String::from(trimmed));
    }
    let stem = Path::new(trimmed)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(trimmed);
    let stem_lower = stem.to_ascii_lowercase();

    for dir in split_vst_search_dirs(vst3_search_path) {
        for candidate_name in [
            String::from(trimmed),
            format!("{stem}.vst3"),
            format!("{stem_lower}.vst3"),
            format!("{stem}.clap"),
            format!("{stem_lower}.clap"),
        ] {
            let candidate = dir.join(&candidate_name);
            if candidate.exists() && is_valid_plugin_binary_path(&candidate) {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    Some(String::from(trimmed))
}

/// Parses top-level and nested (`"audio"`, `"device"`, `"calibration"`, `"warp"`) preference fields.
pub(super) fn parse_audio_preferences_payload(
    preferences_json: &str,
) -> Option<AudioPreferencesPayload> {
    let mut parsed = match serde_json::from_str::<AudioPreferencesPayload>(preferences_json) {
        Ok(p) => p,
        Err(err) => {
            warn!("Failed to parse preferences_json as AudioPreferencesPayload: {err}");
            return None;
        }
    };
    if parsed.calibration_test_tone_enabled.is_none()
        || parsed.metronome_enabled.is_none()
        || parsed.metronome_volume_db.is_none()
        || parsed.input_channel_count.is_none()
        || parsed.input_route.is_none()
        || parsed.track_input_routes.is_empty()
    {
        match serde_json::from_str::<NestedAudioPreferencesEnvelope>(preferences_json) {
            Ok(nested) => {
                for sub in [nested.audio, nested.device, nested.calibration, nested.warp]
                    .into_iter()
                    .flatten()
                {
                    parsed.calibration_test_tone_enabled = parsed
                        .calibration_test_tone_enabled
                        .or(sub.calibration_test_tone_enabled);
                    parsed.calibration_test_tone_frequency_hz = parsed
                        .calibration_test_tone_frequency_hz
                        .or(sub.calibration_test_tone_frequency_hz);
                    parsed.calibration_test_tone_level_db = parsed
                        .calibration_test_tone_level_db
                        .or(sub.calibration_test_tone_level_db);
                    parsed.metronome_enabled = parsed.metronome_enabled.or(sub.metronome_enabled);
                    parsed.metronome_volume_db =
                        parsed.metronome_volume_db.or(sub.metronome_volume_db);
                    parsed.input_channel_count =
                        parsed.input_channel_count.or(sub.input_channel_count);
                    parsed.input_route = parsed.input_route.or(sub.input_route);
                    for (track_id, route_spec) in sub.track_input_routes {
                        parsed
                            .track_input_routes
                            .entry(track_id)
                            .or_insert(route_spec);
                    }
                }
            }
            Err(err) => tracing::debug!("Preferences nested section parse notice: {err}"),
        }
    }
    Some(parsed)
}

/// Seconds without a single hardware audio callback before falling back to the headless pump.
#[cfg(target_os = "android")]
pub(super) const HW_CALLBACK_STALL_TIMEOUT_SECS: f64 = 2.0;
#[cfg(not(target_os = "android"))]
pub(super) const HW_CALLBACK_STALL_TIMEOUT_SECS: f64 = 0.25;

/// Applies asynchronously discovered hardware audio devices and driver once probing completes.
/// Returns `true` when `audio_driver` was replaced with an OS hardware backend.
pub(super) fn apply_discovered_hardware_audio(
    studio_core: &mut StudioCore,
    project_root: Option<&Path>,
    audio_driver: &mut RealtimeAudioDriver,
    discovered_devices: Vec<AudioDeviceInfo>,
    calibration_control: &Arc<CalibrationTestToneControl>,
) -> bool {
    let mut switched_to_hw = false;
    let default_output_name = discovered_devices
        .iter()
        .find(|d| d.is_default_output)
        .or_else(|| {
            discovered_devices
                .iter()
                .find(|d| d.name != HEADLESS_VIRTUAL_SINK_NAME)
        })
        .map(|d| d.name.clone());
    let default_input_name = discovered_devices
        .iter()
        .find(|d| d.is_default_input)
        .map(|d| d.name.clone());

    let has_hardware_output = default_output_name
        .as_deref()
        .is_some_and(|name| name != HEADLESS_VIRTUAL_SINK_NAME);

    if has_hardware_output {
        match RealtimeAudioDriver::new(RealtimeAudioConfig::default()) {
            Ok(hw_driver) => {
                if let Err(err) = hw_driver.set_bpm(studio_core.state().transport.bpm) {
                    tracing::debug!("Failed to sync BPM with hardware audio driver: {err}");
                }
                SCHEDULED_SEQUENCE.with(|cell| {
                    cell.borrow_mut().calibration_node_spawned = false;
                });
                sync_compiled_graph_to_driver(
                    studio_core,
                    project_root,
                    &hw_driver,
                    true,
                    calibration_control,
                );
                if calibration_control.is_enabled() {
                    ensure_calibration_node_mounted(&hw_driver, calibration_control);
                }
                if (studio_core.state().transport.is_playing || calibration_control.is_enabled())
                    && let Err(err) = hw_driver.play()
                {
                    tracing::debug!("Failed to start playback on hardware audio driver: {err}");
                }
                audio_driver.shutdown();
                *audio_driver = hw_driver;
                switched_to_hw = true;
            }
            Err(err) => {
                tracing::debug!("Hardware audio driver unavailable ({err}); keeping headless");
            }
        }
    }

    let mut prefs = match serde_json::from_str::<AudioPreferencesPayload>(
        &studio_core.state().preferences_json,
    ) {
        Ok(parsed) => parsed,
        Err(err) => {
            tracing::debug!("Using default AudioPreferencesPayload during hw init: {err}");
            AudioPreferencesPayload::default()
        }
    };
    prefs
        .sample_rate
        .get_or_insert_with(|| audio_driver.sample_rate());
    prefs
        .buffer_size
        .get_or_insert_with(|| audio_driver.buffer_size());
    if prefs.output_device_id.is_none() {
        prefs.output_device_id = default_output_name;
    }
    if prefs.input_device_id.is_none() {
        prefs.input_device_id = default_input_name;
    }
    prefs.available_devices = discovered_devices;
    match serde_json::to_string(&prefs) {
        Ok(serialized) => {
            let merged = merge_preferences_json(&studio_core.state().preferences_json, &serialized);
            studio_core.state_mut().preferences_json = merged;
        }
        Err(err) => warn!("Failed to serialize discovered audio preferences: {err}"),
    }
    switched_to_hw
}

/// Replaces a stalled OS hardware driver (e.g. a suspended headless `PipeWire` or ALSA `null`
/// sink that never invokes its audio callback) with a live headless pump, preserving graph,
/// BPM, transport, and active calibration tone state.
pub(super) fn fallback_stalled_hw_to_headless(
    studio_core: &StudioCore,
    project_root: Option<&Path>,
    audio_driver: &mut RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    let cfg = audio_driver.config().clone();
    let should_play = studio_core.state().transport.is_playing
        || audio_driver.is_playing()
        || calibration_control.is_enabled();
    let fallback = RealtimeAudioDriver::new_headless(cfg);
    if let Err(err) = fallback.set_bpm(studio_core.state().transport.bpm) {
        tracing::debug!("Failed to sync BPM on headless fallback driver: {err}");
    }
    SCHEDULED_SEQUENCE.with(|cell| {
        cell.borrow_mut().calibration_node_spawned = false;
    });
    sync_compiled_graph_to_driver(
        studio_core,
        project_root,
        &fallback,
        true,
        calibration_control,
    );
    if calibration_control.is_enabled() {
        ensure_calibration_node_mounted(&fallback, calibration_control);
    }
    if should_play && let Err(err) = fallback.play() {
        tracing::debug!("Failed to resume playback on headless fallback driver: {err}");
    }
    audio_driver.shutdown();
    *audio_driver = fallback;
}

/// Parses device settings, metronome volume, VST plugin host preferences, and calibration test tone
/// controls from `preferences_json` and reconfigures `audio_driver` when needed.
pub(super) fn apply_preferences_update(
    studio_core: &mut StudioCore,
    project_root: Option<&Path>,
    preferences_json: &str,
    audio_driver: &mut RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    let merged = merge_preferences_json(&studio_core.state().preferences_json, preferences_json);
    studio_core.state_mut().preferences_json = merged;
    let vst_changed = apply_vst_preferences_json_to_core(studio_core, preferences_json);

    let Some(parsed) = parse_audio_preferences_payload(preferences_json) else {
        if vst_changed && !studio_core.state().code_text.trim().is_empty() {
            sync_compiled_graph_to_driver(
                studio_core,
                project_root,
                audio_driver,
                true,
                calibration_control,
            );
        }
        return;
    };

    if parsed.calibration_test_tone_enabled.is_some()
        || parsed.calibration_test_tone_frequency_hz.is_some()
        || parsed.calibration_test_tone_level_db.is_some()
    {
        let enabled = parsed
            .calibration_test_tone_enabled
            .unwrap_or_else(|| calibration_control.is_enabled());
        calibration_control.configure(
            enabled,
            parsed.calibration_test_tone_frequency_hz,
            parsed.calibration_test_tone_level_db,
        );
    }
    if let Some(tone_enabled) = parsed.calibration_test_tone_enabled {
        ensure_calibration_node_mounted(audio_driver, calibration_control);
        if tone_enabled && !audio_driver.is_playing() {
            if let Err(err) = audio_driver.play() {
                warn!("Failed to activate audio driver for calibration test tone: {err}");
            }
        } else if !tone_enabled
            && !studio_core.state().transport.is_playing
            && audio_driver.is_playing()
            && let Err(err) = audio_driver.stop()
        {
            warn!("Failed to stop idle audio driver after disabling calibration test tone: {err}");
        }
    }

    if let Some(metro_enabled) = parsed.metronome_enabled {
        studio_core.state_mut().transport.metronome_enabled = metro_enabled;
    }
    if let Some(metro_vol_db) = parsed.metronome_volume_db {
        studio_core.state_mut().transport.metronome_volume_db = metro_vol_db;
    }
    if parsed.metronome_enabled.is_some() || parsed.metronome_volume_db.is_some() {
        SCHEDULED_SEQUENCE.with(|cell| {
            let seq = cell.borrow();
            super::sequence_playback::sync_metronome_to_driver(
                studio_core,
                seq.last_compiled_graph.as_ref(),
                audio_driver,
            );
        });
    }

    if let Some(in_channels) = parsed.input_channel_count
        && in_channels > 0
    {
        audio_driver.set_hardware_input_channels(usize::from(in_channels));
    }

    for (track_id, route_spec) in &parsed.track_input_routes {
        let trimmed_track = track_id.trim();
        if trimmed_track.is_empty() {
            continue;
        }
        match tonalang::audio_engine_bridge::AudioInputRoute::parse(route_spec) {
            Ok(route) => {
                audio_driver.arm_input_track(
                    trimmed_track,
                    route.to_engine_channel(),
                    InputMonitorMode::Auto,
                );
            }
            Err(err) => {
                warn!(
                    "Rejected invalid input route '{route_spec}' for track '{trimmed_track}': {err}"
                );
            }
        }
    }

    let parsed_default_route = parsed.input_route.as_deref().and_then(|spec| {
        match tonalang::audio_engine_bridge::AudioInputRoute::parse(spec) {
            Ok(route) => Some(route.to_engine_channel()),
            Err(err) => {
                warn!("Rejected invalid default input_route '{spec}': {err}");
                None
            }
        }
    });
    if let Some(default_route) = parsed_default_route {
        let mut updated_armed_track = false;
        for track in &studio_core.state().tracks {
            if track.armed && !parsed.track_input_routes.contains_key(&track.name) {
                audio_driver.arm_input_track(&track.name, default_route, InputMonitorMode::Auto);
                updated_armed_track = true;
            }
        }
        if !updated_armed_track && parsed.track_input_routes.is_empty() {
            audio_driver.arm_input_track(
                DEFAULT_INPUT_TRACK_ID,
                default_route,
                InputMonitorMode::Auto,
            );
        }
    }

    let has_audio_config_change = parsed.sample_rate.is_some()
        || parsed.buffer_size.is_some()
        || parsed.output_device_id.is_some()
        || parsed.input_device_id.is_some();

    if !has_audio_config_change {
        if vst_changed && !studio_core.state().code_text.trim().is_empty() {
            sync_compiled_graph_to_driver(
                studio_core,
                project_root,
                audio_driver,
                true,
                calibration_control,
            );
        }
        return;
    }

    let available_devices: Vec<AudioDeviceInfo> = list_audio_devices();
    let target_device_name = parsed.output_device_id.and_then(|req_name| {
        let trimmed = req_name.trim();
        if trimmed.is_empty() || trimmed == DEFAULT_DEVICE_ID {
            None
        } else if available_devices.iter().any(|d| d.name == trimmed) {
            Some(trimmed.to_string())
        } else {
            warn!(
                "Requested output device '{trimmed}' not in enumerated devices; using system default"
            );
            None
        }
    });

    let input_device_name = if let Some(in_dev) = &parsed.input_device_id {
        let trimmed_in = in_dev.trim();
        if !trimmed_in.is_empty() && trimmed_in != DEFAULT_DEVICE_ID {
            Some(trimmed_in.to_string())
        } else {
            None
        }
    } else {
        audio_driver.config().input_device_name.clone()
    };

    let new_config = RealtimeAudioConfig {
        sample_rate: parsed
            .sample_rate
            .unwrap_or_else(|| audio_driver.sample_rate()),
        buffer_size: parsed
            .buffer_size
            .unwrap_or_else(|| audio_driver.buffer_size()),
        device_name: target_device_name.or_else(|| audio_driver.config().device_name.clone()),
        input_device_name,
        ..audio_driver.config().clone()
    };

    if &new_config.validated() != audio_driver.config() {
        match audio_driver.reconfigure(new_config) {
            Ok(()) => {
                SCHEDULED_SEQUENCE.with(|cell| {
                    cell.borrow_mut().calibration_node_spawned = false;
                });
                sync_compiled_graph_to_driver(
                    studio_core,
                    project_root,
                    audio_driver,
                    true,
                    calibration_control,
                );
                if calibration_control.is_enabled() {
                    ensure_calibration_node_mounted(audio_driver, calibration_control);
                    if !audio_driver.is_playing()
                        && let Err(err) = audio_driver.play()
                    {
                        warn!(
                            "Failed to resume calibration test tone after driver reconfigure: {err}"
                        );
                    }
                }
            }
            Err(err) => {
                warn!("Failed to reconfigure RealtimeAudioDriver: {err}");
            }
        }
    }
}

/// Resolves the 1-based primary hardware input channel index for `Audio(in: <ch>)` declarations.
#[must_use]
pub fn resolve_preferred_input_index_for_track(preferences_json: &str, track_id: &str) -> u16 {
    match resolve_track_input_channel(preferences_json, track_id, None) {
        AudioInputChannel::Mono(ch) => ch.max(1),
        AudioInputChannel::Stereo(left, _) => left.max(1),
    }
}

/// Resolves the physical [`AudioInputChannel`] route for `track_id` in priority order:
/// `track_input_routes[track_id]` -> `input_route` -> `existing` -> `Stereo(1, 2)`.
pub(super) fn resolve_track_input_channel(
    preferences_json: &str,
    track_id: &str,
    existing: Option<AudioInputChannel>,
) -> AudioInputChannel {
    let parsed = if preferences_json.trim().is_empty() {
        None
    } else {
        parse_audio_preferences_payload(preferences_json)
    };
    resolve_channel_from_payload(parsed.as_ref(), track_id, existing)
}

fn resolve_channel_from_payload(
    parsed: Option<&AudioPreferencesPayload>,
    track_id: &str,
    existing: Option<AudioInputChannel>,
) -> AudioInputChannel {
    if let Some(payload) = parsed {
        if let Some(track_spec) = payload.track_input_routes.get(track_id) {
            match tonalang::audio_engine_bridge::AudioInputRoute::parse(track_spec) {
                Ok(route) => return route.to_engine_channel(),
                Err(err) => {
                    warn!(
                        "Ignoring invalid track input route '{track_spec}' on '{track_id}': {err}"
                    );
                }
            }
        }
        if let Some(default_spec) = payload.input_route.as_deref() {
            match tonalang::audio_engine_bridge::AudioInputRoute::parse(default_spec) {
                Ok(route) => return route.to_engine_channel(),
                Err(err) => {
                    warn!("Ignoring invalid default input_route '{default_spec}': {err}");
                }
            }
        }
    }
    existing.unwrap_or(AudioInputChannel::Stereo(1, 2))
}

/// Synchronizes all armed track input channel assignments on `audio_driver` from `studio_core`
/// immediately before punching into live input recording (never overwriting configured routes).
pub(super) fn sync_recording_input_routes(
    studio_core: &StudioCore,
    audio_driver: &RealtimeAudioDriver,
) {
    let prefs_json = &studio_core.state().preferences_json;
    let parsed = if prefs_json.trim().is_empty() {
        None
    } else {
        parse_audio_preferences_payload(prefs_json)
    };
    if let Some(in_channels) = parsed.as_ref().and_then(|p| p.input_channel_count)
        && in_channels > 0
    {
        audio_driver.set_hardware_input_channels(usize::from(in_channels));
    }

    let mut armed_any_studio_track = false;
    for track in &studio_core.state().tracks {
        if track.armed {
            let existing = audio_driver
                .input_capture()
                .lock()
                .track_input_channel(&track.name);
            let channel = resolve_channel_from_payload(parsed.as_ref(), &track.name, existing);
            audio_driver.arm_input_track(&track.name, channel, InputMonitorMode::Auto);
            armed_any_studio_track = true;
        } else if audio_driver.is_input_track_armed(&track.name)
            && !parsed
                .as_ref()
                .is_some_and(|p| p.track_input_routes.contains_key(&track.name))
        {
            audio_driver.disarm_input_track(&track.name);
        }
    }

    if armed_any_studio_track {
        let default_explicit = parsed
            .as_ref()
            .is_some_and(|p| p.track_input_routes.contains_key(DEFAULT_INPUT_TRACK_ID));
        if !default_explicit {
            audio_driver.disarm_input_track(DEFAULT_INPUT_TRACK_ID);
        }
        return;
    }

    let has_routed_track = audio_driver.input_capture().lock().has_any_armed_track()
        && !audio_driver.is_input_track_armed(DEFAULT_INPUT_TRACK_ID);
    if !has_routed_track {
        let existing_default = audio_driver
            .input_capture()
            .lock()
            .track_input_channel(DEFAULT_INPUT_TRACK_ID);
        let default_channel =
            resolve_track_input_channel(prefs_json, DEFAULT_INPUT_TRACK_ID, existing_default);
        audio_driver.arm_input_track(
            DEFAULT_INPUT_TRACK_ID,
            default_channel,
            InputMonitorMode::Auto,
        );
    }
}

#[cfg(test)]
mod tests {
    use audio_engine::engine::input_capture::decode_wav_pcm;
    use tona_studio_protocol::{ids::TrackId, intent::StudioIntent};

    use super::*;

    #[test]
    fn multi_channel_record_arm_preserves_routes_and_demuxes_4ch_ring() {
        let mut core = StudioCore::new();
        core.apply_intent(StudioIntent::AddTrack {
            name: String::from("vox"),
            track_type: String::from("audio"),
        })
        .expect("add vox");
        core.apply_intent(StudioIntent::AddTrack {
            name: String::from("synth"),
            track_type: String::from("audio"),
        })
        .expect("add synth");
        let vox_id: TrackId = core
            .state()
            .tracks
            .iter()
            .find(|t| t.name == "vox")
            .expect("vox track")
            .id;
        let synth_id: TrackId = core
            .state()
            .tracks
            .iter()
            .find(|t| t.name == "synth")
            .expect("synth track")
            .id;
        core.apply_intent(StudioIntent::ToggleTrackArm { track_id: vox_id })
            .expect("arm vox");
        core.apply_intent(StudioIntent::ToggleTrackArm { track_id: synth_id })
            .expect("arm synth");

        let mut driver = RealtimeAudioDriver::new_manual(RealtimeAudioConfig::default());
        let cal = Arc::new(CalibrationTestToneControl::new());

        // Configure nested `device` preferences with a 4-channel interface, `Mono 2` on `vox`,
        // `Stereo 3/4` on `synth`, and a named hardware input device (must NEVER be armed as a track).
        let prefs_json = r#"{
            "device": {
                "input_device_id": "Studio USB 4x4",
                "input_channels": 4,
                "input_route": "Stereo 3/4",
                "track_input_routes": {
                    "vox": "Mono 2",
                    "synth": "Stereo 3/4"
                }
            }
        }"#;
        apply_preferences_update(&mut core, None, prefs_json, &mut driver, &cal);
        assert_eq!(driver.hardware_input_channels(), 4);
        assert!(
            !driver.is_input_track_armed("Studio USB 4x4"),
            "hardware input device name must never be armed as a recording track"
        );

        // Simulate TransportCommand::SetRecording { enabled: true } -> must keep Mono 2 & Stereo 3/4.
        sync_recording_input_routes(&core, &driver);
        driver.start_input_recording(0.0);
        assert_eq!(
            driver.input_capture().lock().track_input_channel("vox"),
            Some(AudioInputChannel::Mono(2))
        );
        assert_eq!(
            driver.input_capture().lock().track_input_channel("synth"),
            Some(AudioInputChannel::Stereo(3, 4))
        );
        assert!(!driver.is_input_track_armed(DEFAULT_INPUT_TRACK_ID));

        // Feed 64 frames of distinct 4-channel interleaved hardware input through the real SPSC ring.
        let frames = 64usize;
        let mut hw_in = Vec::with_capacity(frames * 4);
        for _ in 0..frames {
            hw_in.extend_from_slice(&[0.125_f32, -0.25_f32, 0.5_f32, -0.75_f32]);
        }
        let mut out = vec![0.0_f32; frames * 2];
        assert!(driver.process_manual_duplex_block(&hw_in, 4, &mut out));

        let takes = driver.stop_input_recording(4.0, 120.0);
        assert_eq!(takes.len(), 2);

        let vox_take = takes
            .iter()
            .find(|t| t.track_id == "vox")
            .expect("vox take");
        assert_eq!(vox_take.channels, 1);
        let (vox_pcm, _, vox_ch) = decode_wav_pcm(&vox_take.wav_bytes).expect("decode vox wav");
        assert_eq!(vox_ch, 1);
        assert_eq!(vox_pcm.len(), frames);
        assert!(vox_pcm.iter().all(|s| (*s - (-0.25)).abs() < 1e-3));

        let synth_take = takes
            .iter()
            .find(|t| t.track_id == "synth")
            .expect("synth take");
        assert_eq!(synth_take.channels, 2);
        let (synth_pcm, _, synth_ch) =
            decode_wav_pcm(&synth_take.wav_bytes).expect("decode synth wav");
        assert_eq!(synth_ch, 2);
        assert_eq!(synth_pcm.len(), frames * 2);
        for &[l, r] in synth_pcm.as_chunks::<2>().0 {
            assert!((l - 0.5).abs() < 1e-3, "expected ch3=0.5, got {l}");
            assert!((r - (-0.75)).abs() < 1e-3, "expected ch4=-0.75, got {r}");
        }
    }
}
