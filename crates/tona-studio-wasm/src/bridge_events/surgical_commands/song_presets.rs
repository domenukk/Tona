//! Global durable user song/template preset persistence commands for `WasmStudioWorker`.

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use tona_studio_protocol::server::SaveStatus;

use super::super::ev_str;
use crate::{bridge_commands::BridgeCommandRequest, worker::WasmStudioWorker};

const DEFAULT_USER_SONG_GENRE: &str = "User Saved";
const DEFAULT_USER_SONG_DESCRIPTION: &str = "Saved studio song preset";
const MIN_VALID_BPM: f64 = 20.0;
const MAX_VALID_BPM: f64 = 320.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PersistedUserSongPreset {
    id: String,
    name: String,
    #[serde(default)]
    genre: String,
    #[serde(default = "default_bpm")]
    bpm: f64,
    #[serde(default)]
    description: String,
    code: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    workspace_files: BTreeMap<String, String>,
}

const fn default_bpm() -> f64 {
    120.0
}

#[derive(Debug, Serialize)]
struct UserSongPresetsResponseDto<'a> {
    status: &'a str,
    presets: Vec<PersistedUserSongPreset>,
    saved: bool,
}

fn sanitize_song_preset_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        String::from("custom")
    } else {
        String::from(trimmed)
    }
}

impl WasmStudioWorker {
    pub(crate) fn handle_user_song_preset_command(
        &mut self,
        cmd: &str,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let existing_json = self.load_user_song_presets_json();
        let mut presets: Vec<PersistedUserSongPreset> = match serde_json::from_str(&existing_json) {
            Ok(list) => list,
            Err(err) => {
                tracing::warn!("Failed parsing stored user_song_presets: {err}");
                Vec::new()
            }
        };
        if cmd == "list_user_song_presets" {
            return (
                crate::wasm_dtos::to_json_val(&UserSongPresetsResponseDto {
                    status: "user_song_presets",
                    presets,
                    saved: false,
                }),
                false,
            );
        }

        let ev = req.event.as_ref();
        let raw_id = ev.and_then(|e| ev_str(e, "id")).unwrap_or("").trim();
        let raw_name = req
            .preset
            .as_deref()
            .or(req.title.as_deref())
            .or(req.new_name.as_deref())
            .or_else(|| ev.and_then(|e| ev_str(e, "name")))
            .unwrap_or("")
            .trim();

        if cmd == "save_user_song_preset" {
            if raw_name.is_empty() {
                return (
                    crate::wasm_dtos::error_response_val("Song preset name is required"),
                    false,
                );
            }
            let raw_code = req
                .code
                .as_deref()
                .or(req.source.as_deref())
                .or_else(|| ev.and_then(|e| ev_str(e, "code")))
                .unwrap_or("");
            let code = if raw_code.trim().is_empty() {
                self.core.state().code_text.clone()
            } else {
                String::from(raw_code)
            };
            let raw_files = req
                .workspace_files
                .clone()
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| self.core.state().workspace_files.clone());
            let workspace_files: BTreeMap<String, String> = raw_files
                .into_iter()
                .filter(|(k, _)| {
                    tonalang::evaluator::modules::virtual_files::is_virtual_import_file_key(k)
                        || tonalang::lens::is_workspace_sidecar_asset_key(k)
                })
                .collect();
            let genre = ev
                .and_then(|e| ev_str(e, "genre"))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_USER_SONG_GENRE);
            let description = req
                .description
                .as_deref()
                .or_else(|| ev.and_then(|e| ev_str(e, "description")))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_USER_SONG_DESCRIPTION);
            let bpm = req
                .bpm
                .or_else(|| ev.and_then(|e| crate::bridge_events::ev_f64(e, "bpm")))
                .filter(|b| b.is_finite() && (MIN_VALID_BPM..=MAX_VALID_BPM).contains(b))
                .unwrap_or_else(|| {
                    self.core
                        .state()
                        .transport
                        .bpm
                        .clamp(MIN_VALID_BPM, MAX_VALID_BPM)
                });
            let resolved_id = if raw_id.is_empty() {
                format!("user_song_{}", sanitize_song_preset_slug(raw_name))
            } else {
                String::from(raw_id)
            };
            presets.retain(|p| {
                !p.id.eq_ignore_ascii_case(&resolved_id) && !p.name.eq_ignore_ascii_case(raw_name)
            });
            presets.insert(
                0,
                PersistedUserSongPreset {
                    id: resolved_id,
                    name: String::from(raw_name),
                    genre: String::from(genre),
                    bpm,
                    description: String::from(description),
                    code,
                    workspace_files,
                },
            );
        } else {
            if raw_id.is_empty() && raw_name.is_empty() {
                return (
                    crate::wasm_dtos::error_response_val("Song preset id or name is required"),
                    false,
                );
            }
            presets.retain(|p| {
                (raw_id.is_empty() || !p.id.eq_ignore_ascii_case(raw_id))
                    && (raw_name.is_empty() || !p.name.eq_ignore_ascii_case(raw_name))
            });
        }

        let serialized = match serde_json::to_string(&presets) {
            Ok(s) => s,
            Err(err) => {
                return (
                    crate::wasm_dtos::error_response_val(format!(
                        "Failed to serialize user song presets: {err}"
                    )),
                    false,
                );
            }
        };
        match self.persist_user_song_presets_json(&serialized) {
            SaveStatus::Error { message } => (crate::wasm_dtos::error_response_val(message), false),
            _ => (
                crate::wasm_dtos::to_json_val(&UserSongPresetsResponseDto {
                    status: "user_song_presets",
                    presets,
                    saved: true,
                }),
                true,
            ),
        }
    }
}
