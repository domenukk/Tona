//! Extended native worker command handlers (`UpdatePreferences`, `BindShortcut`,
//! `ExportFile`, and `AgentChat` / `AcceptDiff`) for `tona_studio_native` (`M25.3`).

use std::{collections::BTreeMap, sync::Arc};

use audio_engine::RealtimeAudioDriver;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize, de::IgnoredAny};
use tona_studio_core::{
    StudioCore, extract_agent_chat_slice, extract_arrangement_slice, extract_live_slice,
    extract_preferences_slice, extract_transport_slice, extract_workspace_slice,
    intents::devices::{apply_quantized_launch_to_state, normalize_quantize_grid},
};
use tona_studio_protocol::{
    command::{AgentCommand, ClientEnvelope, StudioCommand},
    ids::{ClientSeq, Rev, TrackId},
    intent::StudioIntent,
    server::{DiagnosticSeverity, SaveStatus, ServerEnvelope, StateDelta, StudioSlice},
};
use tracing::{debug, warn};

use super::{
    EventCallback, REJECT_CODE_BAD_REQUEST,
    audio_sync::{apply_preferences_update, sync_compiled_graph_to_driver},
    calibration_tone::CalibrationTestToneControl,
    push_server_envelope,
};
use crate::{
    export::{apply_shortcut_binding_json, resolve_accepted_diff_source},
    persistence::{WorkerPersistence, collect_workspace_diagnostics},
};

#[derive(Debug, Default, Deserialize)]
struct MissingPolicyPrefsFields {
    #[serde(default, alias = "policy")]
    missing_policy: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawMissingPolicyEnvelope {
    #[serde(default)]
    client_seq: Option<u64>,
    #[serde(default)]
    base_rev: Option<u64>,
    #[serde(default)]
    cmd: Option<String>,
    #[serde(default, alias = "missing_policy")]
    policy: Option<String>,
}

#[derive(Debug, Serialize)]
struct NormalizedMissingPolicyPrefs<'a> {
    missing_policy: &'a str,
}

#[derive(Debug, Default, Deserialize)]
struct QuantizedLaunchProjectPrefs {
    #[serde(default)]
    default_quantize_grid: Option<String>,
    #[serde(default)]
    quantize_grid: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct QuantizedLaunchFields {
    #[serde(default)]
    event_kind: Option<String>,
    #[serde(default, rename = "type")]
    event_type: Option<String>,
    #[serde(default)]
    quantization: Option<String>,
    #[serde(default)]
    quantize: Option<String>,
    #[serde(default)]
    default_quantize_grid: Option<String>,
    #[serde(default)]
    quantize_grid: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    grid: Option<String>,
    #[serde(default)]
    quantize_beats: Option<f64>,
    #[serde(default)]
    project: Option<QuantizedLaunchProjectPrefs>,
}

impl QuantizedLaunchFields {
    fn is_explicit_set_quantized_launch(&self) -> bool {
        self.event_kind
            .as_deref()
            .or(self.event_type.as_deref())
            .is_some_and(|k| k.eq_ignore_ascii_case("set_quantized_launch"))
    }

    fn resolve(&self) -> Option<(String, bool)> {
        let is_explicit_event = self.is_explicit_set_quantized_launch();

        for (candidate, upsert) in [
            (self.quantization.as_deref(), true),
            (self.quantize.as_deref(), true),
            (self.default_quantize_grid.as_deref(), is_explicit_event),
            (self.quantize_grid.as_deref(), is_explicit_event),
        ] {
            if let Some(val) = candidate
                && !val.trim().is_empty()
            {
                return Some((String::from(val), upsert));
            }
        }

        if is_explicit_event {
            for candidate in [self.value.as_deref(), self.grid.as_deref()] {
                if let Some(val) = candidate
                    && !val.trim().is_empty()
                {
                    return Some((String::from(val), true));
                }
            }
            if let Some(beats) = self.quantize_beats
                && beats.is_finite()
                && beats >= 0.0
            {
                return Some((format!("{beats}beats"), true));
            }
        }

        if let Some(ref proj) = self.project {
            for candidate in [
                proj.default_quantize_grid.as_deref(),
                proj.quantize_grid.as_deref(),
            ] {
                if let Some(val) = candidate
                    && !val.trim().is_empty()
                {
                    return Some((String::from(val), is_explicit_event));
                }
            }
        }

        None
    }
}

#[derive(Debug, Default, Deserialize)]
struct RawQuantizedLaunchEnvelope {
    #[serde(default)]
    client_seq: Option<u64>,
    #[serde(default)]
    base_rev: Option<u64>,
    #[serde(default)]
    cmd: Option<String>,
    #[serde(default)]
    event: Option<QuantizedLaunchFields>,
    #[serde(flatten)]
    inline_fields: QuantizedLaunchFields,
}

#[derive(Debug, Serialize)]
struct TranslatedQuantizedLaunchPrefs<'a> {
    event_kind: &'static str,
    quantization: &'a str,
    default_quantize_grid: &'a str,
}

#[derive(Debug, Default, Deserialize)]
struct RichExportEnvelopeFields {
    #[serde(default)]
    event_kind: Option<String>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default, alias = "path")]
    output_path: Option<String>,
    #[serde(default)]
    sample_rate: Option<u32>,
    #[serde(default)]
    bit_depth: Option<u16>,
    #[serde(default)]
    dither: Option<String>,
    #[serde(default)]
    normalize: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    track_id: Option<String>,
    #[serde(default)]
    start_beat: Option<f64>,
    #[serde(default)]
    end_beat: Option<f64>,
    #[serde(default)]
    section_name: Option<String>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    #[serde(default)]
    fps: Option<f32>,
    #[serde(default)]
    preset: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawRichExportEnvelope {
    #[serde(default)]
    client_seq: Option<u64>,
    #[serde(default)]
    base_rev: Option<u64>,
    #[serde(default)]
    cmd: Option<String>,
    #[serde(default)]
    event: Option<RichExportEnvelopeFields>,
    #[serde(flatten)]
    inline: RichExportEnvelopeFields,
}

fn try_translate_rich_export_envelope(json_bytes: &[u8]) -> Option<ClientEnvelope> {
    let parsed = match serde_json::from_slice::<RawRichExportEnvelope>(json_bytes) {
        Ok(env) => env,
        Err(err) => {
            debug!("Command JSON is not a rich export envelope: {err}");
            return None;
        }
    };
    let cmd_low = match parsed.cmd.as_deref() {
        Some(raw_cmd) => raw_cmd.to_ascii_lowercase(),
        None => String::new(),
    };
    let fields = if cmd_low == "dispatch_studio_event" {
        parsed.event.as_ref().unwrap_or(&parsed.inline)
    } else {
        &parsed.inline
    };
    let is_export = cmd_low == "export_file"
        || fields
            .event_kind
            .as_deref()
            .is_some_and(|k| k.eq_ignore_ascii_case("export_file"));
    if !is_export {
        return None;
    }
    let output_path = fields
        .output_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let base_fmt = fields
        .format
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("wav");
    let mut spec_parts = vec![String::from(base_fmt)];
    if let Some(bits) = fields.bit_depth {
        spec_parts.push(format!("bit_depth={bits}"));
    }
    if let Some(d) = fields
        .dither
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        spec_parts.push(format!("dither={d}"));
    }
    if let Some(n) = fields
        .normalize
        .as_deref()
        .or(fields.mode.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        spec_parts.push(format!("normalize={n}"));
    }
    if let Some(sc) = fields
        .scope
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        spec_parts.push(format!("scope={sc}"));
    }
    if let Some(tid) = fields
        .track_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        spec_parts.push(format!("track_id={tid}"));
    }
    if let Some(sb) = fields.start_beat {
        spec_parts.push(format!("start_beat={sb}"));
    }
    if let Some(eb) = fields.end_beat {
        spec_parts.push(format!("end_beat={eb}"));
    }
    if let Some(sec) = fields
        .section_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        spec_parts.push(format!("section_name={sec}"));
    }
    if let Some(w) = fields.width {
        spec_parts.push(format!("width={w}"));
    }
    if let Some(h) = fields.height {
        spec_parts.push(format!("height={h}"));
    }
    if let Some(f) = fields.fps {
        spec_parts.push(format!("fps={f}"));
    }
    if let Some(p) = fields
        .preset
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        spec_parts.push(format!("preset={p}"));
    }
    let client_seq = parsed.client_seq.map_or(ClientSeq(0), ClientSeq);
    let base_rev = parsed.base_rev.map_or(Rev(0), Rev);
    let sample_rate = fields.sample_rate.unwrap_or(48_000);
    Some(ClientEnvelope::new(
        client_seq,
        base_rev,
        StudioCommand::ExportFile {
            format: spec_parts.join(";"),
            output_path,
            sample_rate,
        },
    ))
}

/// Translates raw `set_quantized_launch` or rich `export_file` JSON payloads into a `ClientEnvelope`.
pub(super) fn try_translate_quantized_launch_event_envelope(
    json_bytes: &[u8],
) -> Option<ClientEnvelope> {
    if let Some(export_env) = try_translate_rich_export_envelope(json_bytes) {
        return Some(export_env);
    }
    match serde_json::from_slice::<RawMissingPolicyEnvelope>(json_bytes) {
        Ok(mp)
            if mp
                .cmd
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case("set_missing_policy")) =>
        {
            if let Some(ref raw_pol) = mp.policy {
                match tonalang::capabilities::MissingPolicy::parse(raw_pol) {
                    Ok(parsed) => match serde_json::to_string(&NormalizedMissingPolicyPrefs {
                        missing_policy: parsed.as_str(),
                    }) {
                        Ok(prefs_json) => {
                            return Some(ClientEnvelope::new(
                                mp.client_seq.map_or(ClientSeq(0), ClientSeq),
                                mp.base_rev.map_or(Rev(0), Rev),
                                StudioCommand::UpdatePreferences {
                                    preferences_json: prefs_json,
                                },
                            ));
                        }
                        Err(err) => warn!("Failed serializing missing_policy prefs: {err}"),
                    },
                    Err(err) => warn!("Ignoring invalid set_missing_policy '{raw_pol}': {err}"),
                }
            }
        }
        Ok(_) => {}
        Err(err) => debug!("Command JSON is not a set_missing_policy envelope: {err}"),
    }
    let parsed = match serde_json::from_slice::<RawQuantizedLaunchEnvelope>(json_bytes) {
        Ok(env) => env,
        Err(err) => {
            debug!("Command JSON is not a quantized-launch event envelope: {err}");
            return None;
        }
    };

    let client_seq = parsed.client_seq.map_or(ClientSeq(0), ClientSeq);
    let base_rev = parsed.base_rev.map_or(Rev(0), Rev);

    let event_fields = if parsed
        .cmd
        .as_deref()
        .is_some_and(|c| c.eq_ignore_ascii_case("dispatch_studio_event"))
    {
        parsed.event.as_ref().unwrap_or(&parsed.inline_fields)
    } else {
        &parsed.inline_fields
    };

    if !event_fields.is_explicit_set_quantized_launch() {
        return None;
    }

    let (raw_q, _) = event_fields.resolve()?;
    let normalized = normalize_quantize_grid(&raw_q);
    let payload = TranslatedQuantizedLaunchPrefs {
        event_kind: "set_quantized_launch",
        quantization: &raw_q,
        default_quantize_grid: &normalized,
    };
    let preferences_json = match serde_json::to_string(&payload) {
        Ok(encoded) => encoded,
        Err(err) => {
            warn!("Failed to serialize translated set_quantized_launch payload: {err}");
            return None;
        }
    };
    Some(ClientEnvelope::new(
        client_seq,
        base_rev,
        StudioCommand::UpdatePreferences { preferences_json },
    ))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum PersistedPreferenceField {
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    Text(String),
    Seq(Vec<Self>),
    Map(BTreeMap<String, Self>),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoredProjectQuantizePrefs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_quantize_grid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quantize_grid: Option<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, PersistedPreferenceField>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoredQuantizedPreferencesEnvelope {
    #[serde(default, skip_serializing)]
    event_kind: Option<IgnoredAny>,
    #[serde(default, skip_serializing)]
    quantization: Option<IgnoredAny>,
    #[serde(default, skip_serializing)]
    quantize: Option<IgnoredAny>,
    #[serde(default)]
    default_quantize_grid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quantize_grid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project: Option<StoredProjectQuantizePrefs>,
    #[serde(flatten)]
    extra: BTreeMap<String, PersistedPreferenceField>,
}

fn rewrite_preferences_json_quantize_grid(existing_json: &str, normalized_grid: &str) -> String {
    let mut doc = match serde_json::from_str::<StoredQuantizedPreferencesEnvelope>(existing_json) {
        Ok(parsed) => parsed,
        Err(err) => {
            debug!("Initializing StoredQuantizedPreferencesEnvelope from defaults ({err})");
            StoredQuantizedPreferencesEnvelope::default()
        }
    };
    doc.event_kind = None;
    doc.quantization = None;
    doc.quantize = None;
    doc.default_quantize_grid = String::from(normalized_grid);
    if doc.quantize_grid.is_some() {
        doc.quantize_grid = Some(String::from(normalized_grid));
    }
    if let Some(ref mut proj) = doc.project {
        proj.default_quantize_grid = Some(String::from(normalized_grid));
        if proj.quantize_grid.is_some() {
            proj.quantize_grid = Some(String::from(normalized_grid));
        }
    }
    match serde_json::to_string(&doc) {
        Ok(serialized) => serialized,
        Err(err) => {
            warn!("Failed to serialize normalized preferences_json: {err}");
            String::from(existing_json)
        }
    }
}

/// Applies canonical quantized-launch normalization and `live { launch: ... }` sync on native.
pub fn apply_native_quantized_launch(
    studio_core: &mut StudioCore,
    raw_quantize: &str,
    upsert_live_block_when_absent: bool,
) -> (String, bool) {
    let (normalized_grid, code_mutated) = apply_quantized_launch_to_state(
        studio_core.state_mut(),
        raw_quantize,
        upsert_live_block_when_absent,
    );
    let updated_prefs_json = rewrite_preferences_json_quantize_grid(
        &studio_core.state().preferences_json,
        &normalized_grid,
    );
    studio_core.state_mut().preferences_json = updated_prefs_json;
    (normalized_grid, code_mutated)
}

#[derive(Debug, Default, Deserialize)]
struct UiViewportPreferencesFields {
    #[serde(default)]
    scroll_start_beat: Option<f64>,
    #[serde(default)]
    px_per_beat: Option<f64>,
    #[serde(default)]
    open_panels: Option<Vec<String>>,
    #[serde(default)]
    active_track: Option<u32>,
}

fn apply_ui_viewport_preferences(studio_core: &mut StudioCore, preferences_json: &str) {
    let Ok(fields) = serde_json::from_str::<UiViewportPreferencesFields>(preferences_json) else {
        return;
    };
    let state = studio_core.state_mut();
    if let Some(scroll) = fields.scroll_start_beat
        && scroll.is_finite()
    {
        state.scroll_start_beat = scroll;
    }
    if let Some(px) = fields.px_per_beat
        && px.is_finite()
        && px > 0.0
    {
        state.px_per_beat = px;
    }
    if let Some(panels) = fields.open_panels {
        state.open_panels = panels;
    }
    if let Some(tid) = fields.active_track {
        state.active_track = Some(TrackId(tid));
    }
}

/// Handles `StudioCommand::UpdatePreferences` for audio, metronome, quantized launch, and tone.
pub(super) fn handle_update_preferences(
    studio_core: &mut StudioCore,
    persistence: &mut WorkerPersistence,
    client_seq: ClientSeq,
    preferences_json: &str,
    callback_slot: &Arc<RwLock<Option<EventCallback>>>,
    audio_driver: &mut RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    let prev_metro_enabled = studio_core.state().transport.metronome_enabled;
    let prev_metro_vol = studio_core.state().transport.metronome_volume_db;

    let quantized_launch_req = match serde_json::from_str::<QuantizedLaunchFields>(preferences_json)
    {
        Ok(fields) => fields.resolve(),
        Err(err) => {
            debug!("UpdatePreferences JSON did not match QuantizedLaunchFields: {err}");
            None
        }
    };

    apply_preferences_update(
        studio_core,
        persistence.project_root(),
        preferences_json,
        audio_driver,
        calibration_control,
    );
    apply_ui_viewport_preferences(studio_core, preferences_json);
    let mut policy_changed = false;
    match serde_json::from_str::<MissingPolicyPrefsFields>(preferences_json) {
        Ok(policy_dto) => {
            if let Some(raw_policy) = policy_dto.missing_policy.as_deref() {
                match tonalang::capabilities::MissingPolicy::parse(raw_policy) {
                    Ok(parsed) => {
                        super::missing_policy::set_native_missing_policy(parsed);
                        policy_changed = true;
                    }
                    Err(err) => {
                        warn!("Ignoring invalid missing_policy preference '{raw_policy}': {err}");
                    }
                }
            }
        }
        Err(err) => debug!("UpdatePreferences JSON did not match MissingPolicyPrefsFields: {err}"),
    }

    let mut code_mutated = false;
    if policy_changed {
        sync_compiled_graph_to_driver(
            studio_core,
            persistence.project_root(),
            audio_driver,
            true,
            calibration_control,
        );
    }
    if let Some((raw_q, upsert_when_absent)) = quantized_launch_req {
        let pre_state = studio_core.state().clone();
        let (_norm_grid, mutated) =
            apply_native_quantized_launch(studio_core, &raw_q, upsert_when_absent);
        if mutated {
            code_mutated = true;
            let post_state = studio_core.state().clone();
            let code_intent = StudioIntent::EditCodeText {
                new_text: post_state.code_text.clone(),
            };
            let intent_status =
                persistence.record_applied_intent(&pre_state, &post_state, &code_intent);
            if matches!(intent_status, SaveStatus::Error { .. }) {
                push_server_envelope(
                    &ServerEnvelope::SaveStatusChanged {
                        status: intent_status,
                    },
                    callback_slot,
                );
            }
            sync_compiled_graph_to_driver(
                studio_core,
                persistence.project_root(),
                audio_driver,
                false,
                calibration_control,
            );
        }
    }

    studio_core.state_mut().bump_revision();
    studio_core.state_mut().slice_versions.bump_preferences();
    let mut slices = vec![StudioSlice::Preferences(extract_preferences_slice(
        studio_core.state(),
    ))];
    if code_mutated {
        slices.push(StudioSlice::Workspace(extract_workspace_slice(
            studio_core.state(),
        )));
        slices.push(StudioSlice::Live(extract_live_slice(studio_core.state())));
    }
    if studio_core.state().transport.metronome_enabled != prev_metro_enabled
        || (studio_core.state().transport.metronome_volume_db - prev_metro_vol).abs() > f32::EPSILON
    {
        studio_core.state_mut().slice_versions.bump_transport();
        slices.push(StudioSlice::Transport(extract_transport_slice(
            studio_core.state(),
        )));
    }
    let pref_status = persistence.persist_preferences_update(studio_core);
    if matches!(pref_status, SaveStatus::Error { .. }) {
        push_server_envelope(
            &ServerEnvelope::SaveStatusChanged {
                status: pref_status,
            },
            callback_slot,
        );
    }

    let delta = StateDelta::new_slices(studio_core.state().revision, Some(client_seq), slices);
    push_server_envelope(&ServerEnvelope::StateDelta(delta), callback_slot);
}

/// Handles `StudioCommand::BindShortcut`, updating keymap bindings in `preferences_json`,
/// persisting to the project store, and pushing the updated `Preferences` slice delta.
pub(super) fn handle_bind_shortcut(
    studio_core: &mut StudioCore,
    persistence: &mut WorkerPersistence,
    client_seq: ClientSeq,
    action: &str,
    key_combination: &str,
    callback_slot: &Arc<RwLock<Option<EventCallback>>>,
) {
    if action.trim().is_empty() {
        let reject_env = ServerEnvelope::Reject {
            client_seq,
            code: REJECT_CODE_BAD_REQUEST,
            reason: String::from("Shortcut action identifier must not be empty"),
        };
        push_server_envelope(&reject_env, callback_slot);
        return;
    }

    let clean_action = action.trim();
    let clean_chord = key_combination.trim();
    {
        let bindings = &mut studio_core.state_mut().preferences.user.key_bindings;
        if clean_chord.is_empty() {
            bindings.remove(clean_action);
        } else {
            bindings.retain(|k, v| k == clean_action || v != clean_chord);
            bindings.insert(String::from(clean_action), String::from(clean_chord));
        }
    }
    let updated_prefs = apply_shortcut_binding_json(
        &studio_core.state().preferences_json,
        action,
        key_combination,
    );
    studio_core.state_mut().preferences_json = updated_prefs;
    studio_core.state_mut().bump_revision();
    studio_core.state_mut().slice_versions.bump_preferences();
    let pref_status = persistence.persist_preferences_update(studio_core);
    if matches!(pref_status, SaveStatus::Error { .. }) {
        push_server_envelope(
            &ServerEnvelope::SaveStatusChanged {
                status: pref_status,
            },
            callback_slot,
        );
    }

    let prefs = extract_preferences_slice(studio_core.state());
    let delta = StateDelta::new_slices(
        studio_core.state().revision,
        Some(client_seq),
        vec![StudioSlice::Preferences(prefs)],
    );
    push_server_envelope(&ServerEnvelope::StateDelta(delta), callback_slot);
}

/// Handles `StudioCommand::ExportFile`, rendering and atomically writing the requested export
/// format (`WAV`, `stems`, `.mid`, `.als`, `.tona` V3, `.tona`, or `mp4`/`gif` video) to disk.
pub(super) fn handle_export_file(
    studio_core: &mut StudioCore,
    persistence: &WorkerPersistence,
    client_seq: ClientSeq,
    format: &str,
    output_path: &str,
    sample_rate: u32,
    callback_slot: &Arc<RwLock<Option<EventCallback>>>,
) {
    let diagnostics_list = persistence.export_file(studio_core, format, output_path, sample_rate);
    let error_messages: Vec<&str> = diagnostics_list
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| d.message.as_str())
        .collect();

    if error_messages.is_empty() {
        studio_core.state_mut().bump_revision();
        studio_core.state_mut().slice_versions.bump_workspace();
        let workspace_slice = extract_workspace_slice(studio_core.state());
        let delta = StateDelta::new_slices(
            studio_core.state().revision,
            Some(client_seq),
            vec![StudioSlice::Workspace(workspace_slice)],
        );
        push_server_envelope(&ServerEnvelope::StateDelta(delta), callback_slot);
        let diagnostics_env = ServerEnvelope::CompileDiagnostics {
            rev: studio_core.state().revision,
            diagnostics: diagnostics_list,
        };
        push_server_envelope(&diagnostics_env, callback_slot);
    } else {
        let reason = error_messages.join("; ");
        let diagnostics_env = ServerEnvelope::CompileDiagnostics {
            rev: studio_core.state().revision,
            diagnostics: diagnostics_list,
        };
        push_server_envelope(&diagnostics_env, callback_slot);
        let reject_env = ServerEnvelope::Reject {
            client_seq,
            code: REJECT_CODE_BAD_REQUEST,
            reason,
        };
        push_server_envelope(&reject_env, callback_slot);
    }
}

/// Handles `StudioCommand::AgentChat`, applying staged Co-Producer patches via
/// `StudioIntent::EditCodeText` on `AgentCommand::AcceptDiff`, syncing the live DSP graph,
/// persisting WAL/journal updates, and emitting `StudioSlice::AgentChat` + changed slices.
pub(super) fn handle_agent_chat_command(
    studio_core: &mut StudioCore,
    persistence: &mut WorkerPersistence,
    client_seq: ClientSeq,
    agent_cmd: &AgentCommand,
    callback_slot: &Arc<RwLock<Option<EventCallback>>>,
    audio_driver: &RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    if let AgentCommand::AcceptDiff { request_id } = agent_cmd {
        let current_code = studio_core.state().code_text.clone();
        let pending_diff = studio_core.state().agent_pending_diff.clone();
        match resolve_accepted_diff_source(&current_code, pending_diff.as_deref(), request_id) {
            Ok(Some(resolved_source)) => {
                let pre_state = studio_core.state().clone();
                let edit_intent = StudioIntent::EditCodeText {
                    new_text: resolved_source,
                };
                match studio_core.apply_intent(edit_intent.clone()) {
                    Ok(edit_delta) => {
                        let post_state = studio_core.state().clone();
                        if (pre_state.transport.bpm - post_state.transport.bpm).abs() > f64::EPSILON
                            && let Err(err) = audio_driver.set_bpm(post_state.transport.bpm)
                        {
                            warn!("Failed to sync BPM to audio driver after AcceptDiff: {err}");
                        }
                        let intent_status = persistence.record_applied_intent(
                            &pre_state,
                            &post_state,
                            &edit_intent,
                        );
                        if matches!(intent_status, SaveStatus::Error { .. }) {
                            push_server_envelope(
                                &ServerEnvelope::SaveStatusChanged {
                                    status: intent_status,
                                },
                                callback_slot,
                            );
                        }
                        sync_compiled_graph_to_driver(
                            studio_core,
                            persistence.project_root(),
                            audio_driver,
                            false,
                            calibration_control,
                        );
                        persistence.handle_agent_chat(studio_core, agent_cmd);

                        studio_core.state_mut().bump_revision();
                        studio_core.state_mut().slice_versions.bump_agent_chat();

                        let mut slices: Vec<StudioSlice> = edit_delta
                            .changed_slices
                            .into_iter()
                            .filter(|s| !matches!(s, StudioSlice::AgentChat(_)))
                            .collect();
                        if !slices
                            .iter()
                            .any(|s| matches!(s, StudioSlice::Workspace(_)))
                        {
                            studio_core.state_mut().slice_versions.bump_workspace();
                            slices.push(StudioSlice::Workspace(extract_workspace_slice(
                                studio_core.state(),
                            )));
                        }
                        if !slices
                            .iter()
                            .any(|s| matches!(s, StudioSlice::Arrangement(_)))
                        {
                            studio_core.state_mut().slice_versions.bump_arrangement();
                            slices.push(StudioSlice::Arrangement(extract_arrangement_slice(
                                studio_core.state(),
                            )));
                        }
                        slices.push(StudioSlice::AgentChat(extract_agent_chat_slice(
                            studio_core.state(),
                        )));

                        let delta = StateDelta::new_slices(
                            studio_core.state().revision,
                            Some(client_seq),
                            slices,
                        );
                        push_server_envelope(&ServerEnvelope::StateDelta(delta), callback_slot);

                        let diagnostics = ServerEnvelope::CompileDiagnostics {
                            rev: studio_core.state().revision,
                            diagnostics: collect_workspace_diagnostics(studio_core),
                        };
                        push_server_envelope(&diagnostics, callback_slot);
                    }
                    Err(reject) => {
                        let reject_env = ServerEnvelope::Reject {
                            client_seq,
                            code: reject.code,
                            reason: reject.reason,
                        };
                        push_server_envelope(&reject_env, callback_slot);
                    }
                }
                return;
            }
            Ok(None) => {}
            Err(reason) => {
                let reject_env = ServerEnvelope::Reject {
                    client_seq,
                    code: REJECT_CODE_BAD_REQUEST,
                    reason,
                };
                push_server_envelope(&reject_env, callback_slot);
                return;
            }
        }
    }

    let diag_reply = persistence.handle_agent_chat(studio_core, agent_cmd);
    studio_core.state_mut().bump_revision();
    studio_core.state_mut().slice_versions.bump_agent_chat();
    let slice = extract_agent_chat_slice(studio_core.state());
    let delta = StateDelta::new_slices(
        studio_core.state().revision,
        Some(client_seq),
        vec![StudioSlice::AgentChat(slice)],
    );
    push_server_envelope(&ServerEnvelope::StateDelta(delta), callback_slot);

    if let Some(diag_msg) = diag_reply {
        let stream_env = ServerEnvelope::AgentStream {
            request_id: format!("req_{}", client_seq.0),
            chunk: String::new(),
            is_done: true,
            error: Some(diag_msg),
        };
        push_server_envelope(&stream_env, callback_slot);
    } else if let AgentCommand::Cancel { request_id } = agent_cmd {
        let stream_env = ServerEnvelope::AgentStream {
            request_id: request_id.clone(),
            chunk: String::new(),
            is_done: true,
            error: Some(String::from("Cancelled by user")),
        };
        push_server_envelope(&stream_env, callback_slot);
    }
}

#[cfg(test)]
mod tests {
    use std::{
        ffi::c_char,
        sync::{Arc, Condvar, Mutex},
        time::{Duration, Instant},
    };

    use super::*;
    use crate::{ffi::tona_studio_native_free_string, worker::StudioWorkerHandle};

    static NATIVE_QUANT_COLLECTOR: parking_lot::Mutex<Option<Arc<QuantCollector>>> =
        parking_lot::Mutex::new(None);

    struct QuantCollector {
        deltas: parking_lot::Mutex<Vec<StateDelta>>,
        cv: Condvar,
        mu: Mutex<()>,
    }

    impl QuantCollector {
        const fn new() -> Self {
            Self {
                deltas: parking_lot::Mutex::new(Vec::new()),
                cv: Condvar::new(),
                mu: Mutex::new(()),
            }
        }

        fn wait_for_deltas(&self, count: usize, timeout: Duration) -> bool {
            let start = Instant::now();
            let mut guard = self.mu.lock().expect("collector lock");
            while self.deltas.lock().len() < count {
                let Some(rem) = timeout.checked_sub(start.elapsed()) else {
                    return false;
                };
                let (next, _) = self.cv.wait_timeout(guard, rem).expect("condvar wait");
                guard = next;
            }
            drop(guard);
            true
        }
    }

    extern "C" fn quant_test_callback(data_ptr: *const u8, data_len: usize) {
        if data_ptr.is_null() {
            return;
        }
        if data_len > 0 {
            // SAFETY: `data_ptr` is non-null and valid for `data_len` bytes allocated by `push_server_envelope`.
            let bytes = unsafe { std::slice::from_raw_parts(data_ptr, data_len) };
            let envelope = serde_json::from_slice::<ServerEnvelope>(bytes)
                .expect("Pushed C-ABI payload must be valid ServerEnvelope JSON");
            if let ServerEnvelope::StateDelta(delta) = envelope
                && let Some(c) = NATIVE_QUANT_COLLECTOR.lock().clone()
            {
                c.deltas.lock().push(delta);
                {
                    let _g = c.mu.lock().expect("collector lock");
                }
                c.cv.notify_all();
            }
        }
        // SAFETY: `data_ptr` was allocated via `CString::into_raw` and ownership was transferred to this callback.
        unsafe {
            tona_studio_native_free_string(data_ptr.cast_mut().cast::<c_char>());
        }
    }

    #[derive(Debug, Deserialize)]
    struct QuantizePrefsReadback {
        default_quantize_grid: String,
        #[serde(default)]
        sample_rate: Option<u32>,
        #[serde(default)]
        project: Option<QuantizedLaunchProjectPrefs>,
    }

    #[test]
    fn test_m35_1_native_set_quantized_launch_dotless_grid_and_live_block_parity() {
        let mut core = StudioCore::new();
        core.state_mut().preferences_json = String::from(
            r#"{"sample_rate":48000,"project":{"default_quantize_grid":"1.bar","bpm":128.0}}"#,
        );
        core.apply_intent(StudioIntent::EditCodeText {
            new_text: String::from(
                r#"bpm: 128

lead = Saw(cutoff: 1.4khz)

#intro 4bars {
    lead [C4 _ E4 _]
}
"#,
            ),
        })
        .expect("seed script");

        for (raw, expected_grid, expected_dur) in [
            ("1.bar", "1bar", "1bar"),
            ("2.bars", "2bars", "2bars"),
            ("0.beats", "0beats", "0beats"),
            ("1bar", "1bar", "1bar"),
            ("2bars", "2bars", "2bars"),
            ("0beats", "0beats", "0beats"),
            ("1/16", "1/16", "0.25beats"),
        ] {
            let (grid, _mutated) = apply_native_quantized_launch(&mut core, raw, true);
            assert_eq!(grid, expected_grid);
            assert_eq!(
                core.state().preferences.project.default_quantize_grid,
                expected_grid
            );
            let prefs_val: QuantizePrefsReadback =
                serde_json::from_str(&core.state().preferences_json).expect("valid prefs json");
            assert_eq!(prefs_val.default_quantize_grid, expected_grid);
            assert_eq!(prefs_val.sample_rate, Some(48000));
            assert_eq!(
                prefs_val
                    .project
                    .and_then(|p| p.default_quantize_grid)
                    .as_deref(),
                Some(expected_grid)
            );
            assert!(
                core.state()
                    .code_text
                    .contains(&format!("launch: {expected_dur}")),
                "expected launch: {expected_dur} in:\n{}",
                core.state().code_text
            );
            assert!(
                !core.state().code_text.contains(".bar")
                    && !core.state().code_text.contains(".beat")
            );
            assert_eq!(
                tonalang::compile(&core.state().code_text).diagnostics.len(),
                0
            );
        }

        // Verify end-to-end async StudioWorkerHandle round-trip via raw set_quantized_launch JSON
        let collector = Arc::new(QuantCollector::new());
        *NATIVE_QUANT_COLLECTOR.lock() = Some(Arc::clone(&collector));
        let mut worker = StudioWorkerHandle::with_core(core);
        worker.register_callback(Some(quant_test_callback));

        assert!(worker.post_command_str(
            r#"{"client_seq":7,"cmd":"dispatch_studio_event","event":{"event_kind":"set_quantized_launch","quantization":"2.bars"}}"#
        ));
        assert!(collector.wait_for_deltas(1, Duration::from_secs(5)));

        let deltas = collector.deltas.lock().clone();
        let delta = deltas
            .iter()
            .find(|d| d.last_applied_client_seq == Some(ClientSeq(7)))
            .expect("delta for client_seq 7");
        let prefs_json = delta
            .changed_slices
            .iter()
            .find_map(|s| match s {
                StudioSlice::Preferences(p) => Some(p.preferences_json.as_str()),
                _ => None,
            })
            .expect("Preferences slice emitted");
        let parsed_prefs: QuantizePrefsReadback =
            serde_json::from_str(prefs_json).expect("parse prefs");
        assert_eq!(parsed_prefs.default_quantize_grid, "2bars");
        assert_eq!(parsed_prefs.sample_rate, Some(48000));
        let ws_code = delta
            .changed_slices
            .iter()
            .find_map(|s| match s {
                StudioSlice::Workspace(w) => Some(w.code_text.as_str()),
                _ => None,
            })
            .expect("Workspace slice emitted when live block updates");
        assert!(ws_code.contains("launch: 2bars") && !ws_code.contains("2.bars"));

        worker.register_callback(None);
        worker.shutdown();
        *NATIVE_QUANT_COLLECTOR.lock() = None;
    }
}
