//! Domain event router (`execute_dispatch_studio_event`) delegating to typed domain submodules.

mod clips_and_automation;
mod collab_and_vcs;
mod event_payloads;
mod selection_and_sections;
mod sequencer_events;
mod stem_and_mod_events;
mod transport_and_mix;

use event_payloads::{EventKindHeader, parse_event_payload};

pub(super) use super::{
    consolidate_selected_clips_in_source, ev_bool, ev_f64, ev_str, normalize_curve_tag,
    resolve_first_or_named_track_ident, resolve_script_track_ident,
};
use crate::{bridge_commands::BridgeCommandRequest, worker::WasmStudioWorker};

impl WasmStudioWorker {
    /// Executes `dispatch_studio_event` against `.tona` source code and [`StudioCore`].
    pub(crate) fn execute_dispatch_studio_event(
        &mut self,
        req: &BridgeCommandRequest,
    ) -> (serde_json::Value, bool) {
        let Some(ref ev) = req.event else {
            let empty_ev = serde_json::Value::Object(serde_json::Map::new());
            return (
                crate::wasm_dtos::to_json_val(&crate::wasm_dtos::OkEventDto {
                    status: "ok",
                    event: &empty_ev,
                }),
                false,
            );
        };
        let header: EventKindHeader = parse_event_payload(ev, "dispatch_studio_event");
        let event_kind = header.kind();
        if event_kind == "note_off" {
            return self.handle_lightweight_note_off(Some(ev), req);
        }
        let code = self.core.state().code_text.clone();
        let lens = tonalang::lens::extract_document_lens_arc_with_virtual_files(
            &code,
            &self.core.state().workspace_files,
        );

        if let Some(res) = self.execute_transport_and_mix_event(event_kind, ev, &code, &lens) {
            return res;
        }
        if let Some(res) = self.execute_sequencer_domain_event(event_kind, ev, &code, &lens) {
            return res;
        }
        if let Some(res) = self.execute_clips_and_automation_event(event_kind, ev, &code, &lens) {
            return res;
        }
        if let Some(res) = self.execute_collab_and_vcs_event(event_kind, ev, &code, &lens, req) {
            return res;
        }
        if let Some(res) = self.execute_stem_and_mod_studio_event(event_kind, ev, &code, &lens, req)
        {
            return res;
        }
        if let Some(res) = self.execute_audio_timeline_or_cas_command(event_kind, Some(ev), req) {
            return res;
        }
        if let Some(res) = self.execute_extended_studio_action(event_kind, Some(ev), req) {
            return res;
        }

        match serde_json::from_value::<tona_studio_protocol::intent::StudioIntent>(ev.clone()) {
            Ok(intent) => {
                let prev_code = self.core.state().code_text.clone();
                match self.core.apply_intent(intent) {
                    Ok(_delta) => {
                        let next_code = self.core.state().code_text.clone();
                        if next_code != prev_code {
                            self.selective_undo
                                .record_local_edit(&prev_code, &next_code);
                        }
                        self.build_document_updated_response(true)
                    }
                    Err(err) => {
                        tracing::warn!("execute_dispatch_studio_event StudioIntent error: {err:?}");
                        (
                            crate::wasm_dtos::to_json_val(&crate::wasm_dtos::OkEventDto {
                                status: "ok",
                                event: ev,
                            }),
                            false,
                        )
                    }
                }
            }
            Err(err) => {
                tracing::debug!(
                    "execute_dispatch_studio_event unhandled event '{event_kind}': {err}"
                );
                (
                    crate::wasm_dtos::to_json_val(&crate::wasm_dtos::OkEventDto {
                        status: "ok",
                        event: ev,
                    }),
                    false,
                )
            }
        }
    }
}
