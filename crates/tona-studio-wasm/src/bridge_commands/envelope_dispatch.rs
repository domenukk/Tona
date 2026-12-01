//! Inbound Web Worker envelope, JSON message, JS `MessageEvent`, and scrub dispatchers.

use alloc::{string::String, vec::Vec};

use serde::Deserialize;
use tona_studio_protocol::{command::ClientEnvelope, ids::ClientSeq, server::ServerEnvelope};
use wasm_bindgen::{JsCast, JsValue};

use super::{BridgeCommandRequest, WorkerDispatchOutcome};
use crate::worker::WasmStudioWorker;

/// Incoming Web Worker message envelope parsed in Rust.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkerInboundEnvelope {
    #[serde(default, rename = "type")]
    msg_type: Option<String>,
    #[serde(default)]
    request_id: Option<String>,
    #[serde(default)]
    request: Option<BridgeCommandRequest>,
    #[serde(default)]
    payload: Option<serde_json::Value>,
    #[serde(default)]
    envelope: Option<serde_json::Value>,
}

impl WasmStudioWorker {
    pub(crate) fn execute_scrub_in_code_value(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let code_snapshot = self.core.state().code_text.clone();
        let resolved_span = req
            .start_byte
            .zip(req.end_byte)
            .and_then(|(start, mut end)| {
                if start == 0 && end == 0 && (req.line.is_some() || req.delta.is_some()) {
                    return None;
                }
                let bytes = code_snapshot.as_bytes();
                if start < bytes.len() {
                    let mut cur = start;
                    if bytes[cur] == b'-' || bytes[cur] == b'+' {
                        cur += 1;
                    }
                    while cur < bytes.len() && (bytes[cur].is_ascii_digit() || bytes[cur] == b'.') {
                        cur += 1;
                    }
                    if cur > start {
                        end = cur;
                    }
                }
                (end > start).then_some((start, end))
            });

        let owner = req
            .target_id
            .as_deref()
            .or(req.instrument_id.as_deref())
            .or(req.track_id.as_deref())
            .filter(|s| !s.is_empty());
        let param = req
            .var_name
            .as_deref()
            .or(req.new_name.as_deref())
            .filter(|s| !s.is_empty());

        if owner.is_none()
            && param.is_none()
            && let (Some((start_byte, end_byte)), Some(new_value)) = (resolved_span, req.new_value)
        {
            match tonalang::lens::apply_value_scrub(
                &code_snapshot,
                start_byte,
                end_byte,
                new_value,
                req.unit.as_deref(),
            ) {
                Ok(edit) => return self.apply_mutated_code(edit.new_source),
                Err(err) => {
                    tracing::debug!("Direct byte-span value scrub fallback to lens: {err}");
                }
            }
        }

        let lens = tonalang::lens::extract_document_lens(&code_snapshot);
        let numeric_vals: Vec<_> = lens
            .in_code_values
            .iter()
            .filter(|v| {
                v.kind == tonalang::lens::InCodeTokenKind::NumberUnit || v.numeric_value.is_some()
            })
            .collect();

        let matches_owner_and_param = |v: &&tonalang::lens::InCodeValueLens| -> bool {
            let owner_ok = owner.is_none_or(|o| v.owner_id.eq_ignore_ascii_case(o));
            let param_ok = param.is_none_or(|p| v.param_name.eq_ignore_ascii_case(p));
            owner_ok && param_ok
        };

        let span_target = resolved_span.and_then(|(s, e)| {
            numeric_vals
                .iter()
                .find(|v| {
                    (v.span.start_byte == s || (v.span.start_byte <= s && v.span.end_byte >= e))
                        && matches_owner_and_param(v)
                })
                .copied()
        });

        let owner_param_target = if let (Some(o), Some(p)) = (owner, param) {
            numeric_vals
                .iter()
                .find(|v| {
                    v.owner_id.eq_ignore_ascii_case(o) && v.param_name.eq_ignore_ascii_case(p)
                })
                .copied()
        } else {
            None
        };

        let line_target = req.line.and_then(|l| {
            let on_line = |target_line: usize| {
                numeric_vals
                    .iter()
                    .filter(|v| v.span.line == target_line && matches_owner_and_param(v))
                    .min_by_key(|v| req.col.map_or(0, |c| v.span.column.abs_diff(c.max(1))))
                    .copied()
            };
            on_line(l).or_else(|| on_line(l.saturating_add(1)))
        });

        let target = span_target.or(owner_param_target).or(line_target);

        if let Some(target_val) = target {
            let old_val = target_val.numeric_value.unwrap_or(target_val.default_value);
            let new_val = req
                .new_value
                .unwrap_or_else(|| old_val + req.delta.unwrap_or(0.0));
            let unit = req.unit.as_deref().or(target_val.unit.as_deref());
            match tonalang::lens::apply_value_scrub(
                &code_snapshot,
                target_val.span.start_byte,
                target_val.span.end_byte,
                new_val,
                unit,
            ) {
                Ok(edit) => return self.apply_mutated_code(edit.new_source),
                Err(err) => {
                    return (crate::wasm_dtos::error_response_val(err), false);
                }
            }
        }

        (
            crate::wasm_dtos::error_response_val(
                "Invalid scrub_in_code_value parameters or byte span",
            ),
            false,
        )
    }

    /// Executes a JSON-encoded [`BridgeCommandRequest`] and returns the JSON response string.
    pub fn execute_bridge_command_json(&mut self, req_json: &str, project_id: &str) -> String {
        let req = match serde_json::from_str::<BridgeCommandRequest>(req_json) {
            Ok(parsed) => parsed,
            Err(err) => {
                tracing::warn!("execute_bridge_command_json invalid request JSON: {err}");
                return crate::wasm_dtos::error_response_val(alloc::format!(
                    "Invalid studio bridge command JSON: {err}"
                ))
                .to_string();
            }
        };
        let (resp, mutated) = self.execute_bridge_command(&req, project_id);
        self.flush_dirty_jj_repo_to_stores();
        if mutated && self.persist_snapshot_and_state_json().is_none() {
            tracing::warn!("execute_bridge_command_json failed to persist snapshot");
        }
        serde_json::to_string(&resp).unwrap_or_else(|err| {
            tracing::error!("execute_bridge_command_json response serialization failed: {err}");
            String::from("{\"status\":\"error\"}")
        })
    }

    /// Dispatches raw [`ClientEnvelope`] bytes (JSON or Postcard) and builds a [`WorkerDispatchOutcome`].
    pub fn dispatch_envelope_bytes(
        &mut self,
        envelope_bytes: &[u8],
        request_id: Option<String>,
    ) -> WorkerDispatchOutcome {
        let resp_bytes = self.handle_envelope_bytes(envelope_bytes);
        let server_envelope_val = serde_json::from_slice::<serde_json::Value>(&resp_bytes)
            .unwrap_or_else(|err| {
                crate::wasm_dtos::to_json_val(&crate::wasm_dtos::ServerEnvelopeFallbackRejectDto {
                    reject: crate::wasm_dtos::ServerEnvelopeFallbackInnerDto {
                        client_seq: ClientSeq(0),
                        code: 500,
                        reason: alloc::format!("Failed to decode ServerEnvelope JSON: {err}"),
                    },
                })
            });

        let is_state_mutation = server_envelope_val.get("state_delta").is_some()
            || server_envelope_val.get("save_status_changed").is_some();

        let persisted_state_json = if is_state_mutation {
            self.persist_snapshot_and_state_json()
        } else {
            None
        };
        let persisted_samples_json = self.take_dirty_samples_manifest_json();

        let broadcast_envelope = if is_state_mutation {
            Some(server_envelope_val.clone())
        } else {
            None
        };

        let resp_obj =
            crate::wasm_dtos::to_json_val(&crate::wasm_dtos::WorkerServerEnvelopeResponseDto {
                msg_type: "server_envelope",
                envelope: server_envelope_val,
                request_id,
            });

        WorkerDispatchOutcome {
            response: Some(resp_obj),
            should_persist: is_state_mutation,
            persisted_state_json,
            persisted_samples_json,
            broadcast_envelope,
            telemetry_action: None,
        }
    }

    /// Dispatches an arbitrary incoming Web Worker message JSON string in pure Rust.
    pub fn dispatch_worker_message_json(
        &mut self,
        msg_json: &str,
        project_id: &str,
    ) -> WorkerDispatchOutcome {
        self.bind_or_switch_project(project_id);
        let raw_val = match serde_json::from_str::<serde_json::Value>(msg_json) {
            Ok(val) => val,
            Err(err) => {
                tracing::debug!("dispatch_worker_message_json invalid JSON: {err}");
                return WorkerDispatchOutcome::default();
            }
        };
        if !raw_val.is_object() {
            return WorkerDispatchOutcome::default();
        }

        let inbound = match serde_json::from_value::<WorkerInboundEnvelope>(raw_val.clone()) {
            Ok(parsed) => parsed,
            Err(err) => {
                tracing::debug!("dispatch_worker_message_json envelope parse fallback: {err}");
                WorkerInboundEnvelope::default()
            }
        };

        match inbound.msg_type.as_deref() {
            Some("client_envelope" | "envelope") => {
                let target_payload = inbound
                    .payload
                    .as_ref()
                    .or(inbound.envelope.as_ref())
                    .unwrap_or(&raw_val);
                let envelope_bytes = extract_payload_bytes(target_payload);
                self.dispatch_envelope_bytes(&envelope_bytes, inbound.request_id)
            }
            Some("bridge_command") => {
                let req = inbound
                    .request
                    .unwrap_or_else(BridgeCommandRequest::default);
                self.dispatch_bridge_request_outcome(&req, inbound.request_id, project_id)
            }
            Some("start_telemetry") => WorkerDispatchOutcome {
                telemetry_action: Some(String::from("start")),
                ..WorkerDispatchOutcome::default()
            },
            Some("stop_telemetry") => WorkerDispatchOutcome {
                telemetry_action: Some(String::from("stop")),
                ..WorkerDispatchOutcome::default()
            },
            Some("get_state") => {
                let state_json = serde_json::to_string(&self.core.state).unwrap_or_else(|err| {
                    tracing::warn!("get_state state serialization failed: {err}");
                    String::from("{}")
                });
                let resp_obj = crate::wasm_dtos::to_json_val(
                    &crate::wasm_dtos::WorkerStateSnapshotResponseDto {
                        msg_type: "state_snapshot",
                        state_json,
                        request_id: inbound.request_id,
                    },
                );
                WorkerDispatchOutcome {
                    response: Some(resp_obj),
                    ..WorkerDispatchOutcome::default()
                }
            }
            Some("save_project") => {
                let persisted_state_json = self.persist_snapshot_and_state_json();
                let persisted_samples_json = if self.sample_wav_blobs.is_empty() {
                    None
                } else {
                    Some(self.save_samples_manifest_json())
                };
                let saved = persisted_state_json.is_some();
                let resp_obj = crate::wasm_dtos::to_json_val(
                    &crate::wasm_dtos::WorkerSaveCompleteResponseDto {
                        msg_type: "save_complete",
                        success: saved,
                        request_id: inbound.request_id,
                    },
                );
                WorkerDispatchOutcome {
                    response: Some(resp_obj),
                    should_persist: saved,
                    persisted_state_json,
                    persisted_samples_json,
                    broadcast_envelope: None,
                    telemetry_action: None,
                }
            }
            _ => {
                if raw_val.get("command").is_some() || raw_val.get("client_seq").is_some() {
                    match serde_json::from_value::<ClientEnvelope>(raw_val) {
                        Ok(env) => {
                            let server_env = self.process_envelope(&env);
                            let is_state_mutation = matches!(
                                server_env,
                                ServerEnvelope::StateDelta(_)
                                    | ServerEnvelope::SaveStatusChanged { .. }
                            );
                            let persisted_state_json = if is_state_mutation {
                                self.persist_snapshot_and_state_json()
                            } else {
                                None
                            };
                            let persisted_samples_json = self.take_dirty_samples_manifest_json();
                            let server_val =
                                serde_json::to_value(&server_env).unwrap_or_else(|err| {
                                    tracing::error!("ServerEnvelope serialization failed: {err}");
                                    serde_json::Value::Object(serde_json::Map::new())
                                });
                            let broadcast_envelope = if is_state_mutation {
                                Some(server_val.clone())
                            } else {
                                None
                            };
                            let resp_obj = crate::wasm_dtos::to_json_val(
                                &crate::wasm_dtos::WorkerServerEnvelopeResponseDto {
                                    msg_type: "server_envelope",
                                    envelope: server_val,
                                    request_id: inbound.request_id,
                                },
                            );
                            return WorkerDispatchOutcome {
                                response: Some(resp_obj),
                                should_persist: is_state_mutation,
                                persisted_state_json,
                                persisted_samples_json,
                                broadcast_envelope,
                                telemetry_action: None,
                            };
                        }
                        Err(err) => {
                            tracing::debug!("ClientEnvelope value fallback to bytes: {err}");
                            return self
                                .dispatch_envelope_bytes(msg_json.as_bytes(), inbound.request_id);
                        }
                    }
                }
                WorkerDispatchOutcome::default()
            }
        }
    }

    pub(crate) fn dispatch_bridge_request_outcome(
        &mut self,
        req: &BridgeCommandRequest,
        request_id: Option<String>,
        project_id: &str,
    ) -> WorkerDispatchOutcome {
        let (resp_val, mutated) = self.execute_bridge_command(req, project_id);
        let persisted_state_json = if mutated {
            self.persist_snapshot_and_state_json()
        } else {
            None
        };
        let persisted_samples_json = self.take_dirty_samples_manifest_json();
        WorkerDispatchOutcome {
            response: Some(crate::wasm_dtos::to_json_val(
                &crate::wasm_dtos::WorkerBridgeResponseDto {
                    msg_type: "bridge_response",
                    response: resp_val,
                    request_id,
                },
            )),
            should_persist: mutated,
            persisted_state_json,
            persisted_samples_json,
            broadcast_envelope: None,
            telemetry_action: None,
        }
    }

    /// Dispatches a raw browser `MessageEvent.data` [`JsValue`] (handling `JSString`,
    /// `Uint8Array`, and structured-cloned `JSObject` payloads directly in Rust).
    pub fn dispatch_js_event(
        &mut self,
        event_data: &JsValue,
        project_id: &str,
    ) -> WorkerDispatchOutcome {
        if let Some(json_str) = event_data.as_string() {
            return self.dispatch_worker_message_json(&json_str, project_id);
        }

        if let Some(u8_arr) = event_data.dyn_ref::<js_sys::Uint8Array>() {
            return self.dispatch_envelope_bytes(&u8_arr.to_vec(), None);
        }

        if event_data.is_object() {
            match js_sys::Reflect::get(event_data, &JsValue::from_str("payload")) {
                Ok(payload_val) => {
                    if let Some(u8_arr) = payload_val.dyn_ref::<js_sys::Uint8Array>() {
                        let req_id =
                            match js_sys::Reflect::get(event_data, &JsValue::from_str("requestId"))
                            {
                                Ok(val) => val.as_string(),
                                Err(err) => {
                                    tracing::debug!(
                                        "dispatch_js_event requestId reflect error: {err:?}"
                                    );
                                    None
                                }
                            };
                        return self.dispatch_envelope_bytes(&u8_arr.to_vec(), req_id);
                    }
                }
                Err(err) => tracing::debug!("dispatch_js_event payload reflect error: {err:?}"),
            }

            match js_sys::JSON::stringify(event_data) {
                Ok(js_str) => {
                    if let Some(json_str) = js_str.as_string() {
                        return self.dispatch_worker_message_json(&json_str, project_id);
                    }
                }
                Err(err) => tracing::debug!("dispatch_js_event JSON.stringify error: {err:?}"),
            }
        }

        WorkerDispatchOutcome::default()
    }
}

fn extract_payload_bytes(payload: &serde_json::Value) -> Vec<u8> {
    if let Some(s) = payload.as_str() {
        return s.as_bytes().to_vec();
    }
    if let Some(arr) = payload.as_array()
        && arr.iter().all(|v| v.as_u64().is_some_and(|n| n <= 255))
    {
        return arr
            .iter()
            .filter_map(|v| {
                v.as_u64().and_then(|n| match u8::try_from(n) {
                    Ok(byte) => Some(byte),
                    Err(err) => {
                        tracing::debug!("extract_payload_bytes byte out of range: {err}");
                        None
                    }
                })
            })
            .collect();
    }
    serde_json::to_vec(payload).unwrap_or_else(|err| {
        tracing::warn!("extract_payload_bytes JSON serialization failed: {err}");
        Vec::new()
    })
}
