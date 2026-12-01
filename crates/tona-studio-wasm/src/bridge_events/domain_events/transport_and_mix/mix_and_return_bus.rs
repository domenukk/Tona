//! Track mixer fader/pan/mute/solo/send/color mutations and return-bus auto-declaration.

use alloc::{format, string::String, vec::Vec};

use super::{DEFAULT_U64_INDEX, TrackMixEvent, parse_event_payload, resolve_script_track_ident};
use crate::worker::WasmStudioWorker;

impl WasmStudioWorker {
    pub(super) fn apply_track_mix_event(
        &mut self,
        event_kind: &str,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> (serde_json::Value, bool) {
        let p: TrackMixEvent = parse_event_payload(ev, event_kind);
        let raw_tid = if event_kind == "set_master_volume" {
            "master"
        } else {
            p.track_id.as_deref().unwrap_or("master")
        };
        let ident = resolve_script_track_ident(raw_tid, lens, &self.core.state().tracks);
        let is_send_event =
            event_kind == "set_track_send" || p.send_index.is_some() || p.send_target.is_some();
        let volume_db = p
            .volume_db
            .or_else(|| (!is_send_event).then_some(p.level_db).flatten())
            .or(p.gain_db)
            .or(p.volume)
            .or_else(|| {
                (event_kind == "set_track_volume" || event_kind == "set_master_volume")
                    .then_some(p.value)
                    .flatten()
            });
        let pan = p
            .pan
            .or_else(|| (event_kind == "set_track_pan").then_some(p.value).flatten());
        let muted = if event_kind == "toggle_track_mute" {
            p.muted.or_else(|| {
                Some(
                    !lens
                        .mix_rows
                        .iter()
                        .find(|r| r.target.eq_ignore_ascii_case(&ident))
                        .is_some_and(tonalang::ast::MixRow::is_muted),
                )
            })
        } else {
            p.muted
        };
        let color = p.color_hex.or(p.color_tag).or(p.color);
        let mut sends = Vec::new();
        if let Some(sa) = p.send_a_db.or(p.send_reverb) {
            let db = if p.send_a_db.is_some() || sa < 0.0 {
                sa.clamp(-60.0, 6.0)
            } else {
                (sa.clamp(0.0, 1.0) * 60.0 - 60.0).clamp(-60.0, 6.0)
            };
            sends.push((String::from("send_1"), db));
        }
        if let Some(sb) = p.send_b_db.or(p.send_delay) {
            let db = if p.send_b_db.is_some() || sb < 0.0 {
                sb.clamp(-60.0, 6.0)
            } else {
                (sb.clamp(0.0, 1.0) * 60.0 - 60.0).clamp(-60.0, 6.0)
            };
            sends.push((String::from("send_2"), db));
        }
        if let Some(send_lvl) = p
            .send_db
            .or_else(|| is_send_event.then_some(p.level_db).flatten())
            .or_else(|| {
                (event_kind == "set_track_send")
                    .then_some(p.value)
                    .flatten()
            })
        {
            let send_target = p.send_target.unwrap_or_else(|| {
                format!("send_{}", p.send_index.unwrap_or(DEFAULT_U64_INDEX) + 1)
            });
            sends.push((send_target, send_lvl));
        }
        let solo_val = if event_kind == "toggle_track_solo" {
            p.soloed.or(p.solo).or_else(|| {
                Some(
                    !self
                        .core
                        .state()
                        .tracks
                        .iter()
                        .find(|t| t.name.eq_ignore_ascii_case(&ident))
                        .is_some_and(|t| t.soloed),
                )
            })
        } else {
            p.soloed.or(p.solo)
        };
        if let Some(solo) = solo_val {
            for trk in &mut self.core.state_mut().tracks {
                if trk.name.eq_ignore_ascii_case(&ident) {
                    trk.soloed = solo;
                }
            }
            self.post_worklet_cmd(&crate::wasm_dtos::WorkletSetTrackSoloCmd {
                msg_type: "set_track_solo",
                track_name: &ident,
                solo,
            });
        }
        if let Some(arm) = p.armed.or(p.arm) {
            for trk in &mut self.core.state_mut().tracks {
                if trk.name.eq_ignore_ascii_case(&ident) {
                    trk.armed = arm;
                }
            }
        }
        let has_mix_mutation = volume_db.is_some()
            || pan.is_some()
            || muted.is_some()
            || !sends.is_empty()
            || color.is_some();
        if !has_mix_mutation {
            self.core.state_mut().bump_revision();
            return self.build_document_updated_response(true);
        }
        let mutation = tonalang::lens::TrackMixMutation {
            volume_db,
            pan,
            muted,
            sends,
            color,
        };
        let mut working_code = String::from(code);
        for (bus_name, _) in &mutation.sends {
            let clean = bus_name.trim();
            if !clean.is_empty() {
                working_code = ensure_wasm_return_bus_in_script(&working_code, clean);
            }
        }
        let refreshed_lens;
        let effective_lens = if working_code == code {
            lens
        } else {
            refreshed_lens = tonalang::lens::extract_document_lens(&working_code);
            &refreshed_lens
        };
        match tonalang::lens::mix::materialize_and_update_mix(
            &working_code,
            &ident,
            &mutation,
            effective_lens,
        ) {
            Ok(mutated) => self.apply_mutated_code(mutated),
            Err(message) => (crate::wasm_dtos::error_response_val(message), false),
        }
    }
}

fn ensure_wasm_return_bus_in_script(source: &str, bus_name: &str) -> String {
    let lens = tonalang::lens::extract_document_lens(source);
    let already_declared = lens
        .instruments
        .iter()
        .any(|i| i.instrument_id.eq_ignore_ascii_case(bus_name))
        || source.lines().any(|line| {
            let t = line.trim_start();
            !t.starts_with("//")
                && t.strip_prefix("let ")
                    .map_or(t, str::trim_start)
                    .split_once('=')
                    .is_some_and(|(lhs, rhs)| {
                        !rhs.starts_with('=') && lhs.trim().eq_ignore_ascii_case(bus_name)
                    })
        });
    if already_declared {
        return String::from(source);
    }
    let lower = bus_name.to_ascii_lowercase();
    let is_delay = lower == "send_2" || lower == "send_b" || lower.contains("delay");
    let decl_line = if is_delay {
        format!("{bus_name} = Delay(time: 0.25, feedback: 0.45, mix: 1.0)")
    } else {
        format!("{bus_name} = Reverb(decay: 0.85, mix: 1.0)")
    };
    let insert_pos = [
        tonalang::lens::find_mix_block_span(source).map(|(ms, _)| ms),
        lens.sections.first().map(|s| s.statement_span.start_byte),
    ]
    .into_iter()
    .flatten()
    .min()
    .unwrap_or(source.len());
    let mut out = String::with_capacity(source.len() + decl_line.len() + 3);
    out.push_str(&source[..insert_pos]);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&decl_line);
    out.push('\n');
    if insert_pos < source.len() && !source[insert_pos..].starts_with('\n') {
        out.push('\n');
    }
    out.push_str(&source[insert_pos..]);
    out
}
