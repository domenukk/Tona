//! Transport, global scale/swing/loop, auditioning, sidechain, Live Session launcher,
//! and track mixer domain event handlers.

mod mix_and_return_bus;
#[cfg(test)]
mod tests;
use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::{
    event_payloads::{
        AuditionSampleSliceEvent, LoopRegionEvent, MetronomeEvent, ProjectSwingEvent,
        QuantizedLaunchEvent, ScaleEvent, SetBpmEvent, SidechainEvent, TimeSignatureEvent,
        TrackArmEvent, TrackMixEvent, parse_event_payload,
    },
    resolve_first_or_named_track_ident, resolve_script_track_ident,
};
use crate::{wasm_dtos::WorkletSetSessionRecordingArmedCmd, worker::WasmStudioWorker};

const DEFAULT_U64_INDEX: u64 = 0;
const DEFAULT_U32_INDEX: u32 = 0;
const DEFAULT_LOOP_ENABLED: bool = true;
const DEFAULT_BACK_NOW: bool = true;

#[derive(Debug, Default, Deserialize)]
struct LiveClipSlotEvent {
    track_id: Option<String>,
    slot_index: Option<u32>,
    scene_index: Option<u32>,
    section_name: Option<String>,
    now: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct LiveSceneEvent {
    scene_index: Option<u32>,
    section_name: Option<String>,
    now: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct LiveFollowActionEvent {
    scene_index: Option<u32>,
    section_name: Option<String>,
    track_id: Option<String>,
    action: Option<String>,
    repeats: Option<u32>,
    duration_beats: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
struct LiveMorphSectionEvent {
    section_name: Option<String>,
    section: Option<String>,
    morph_bars: Option<f64>,
    bars: Option<f64>,
    curve: Option<String>,
    #[serde(
        default,
        alias = "quantize_beats",
        alias = "quantizedBeats",
        alias = "quantizeBeats"
    )]
    quantized_beats: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
struct LiveBackToArrangementEvent {
    now: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct LivePunchInPadEvent {
    fx: Option<String>,
    fx_slug: Option<String>,
    pad_id: Option<String>,
    active: Option<bool>,
    intensity: Option<f32>,
}

#[derive(Debug, Default, Deserialize)]
struct LiveSessionRecordSpanInput {
    track_name: Option<String>,
    track_id: Option<String>,
    section_name: Option<String>,
    start_beat: Option<f64>,
    duration_beats: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
struct LiveSessionRecordCommitEvent {
    spans: Option<Vec<LiveSessionRecordSpanInput>>,
}

#[derive(Debug, Default, Deserialize)]
struct LiveBakePunchInAtBeatEvent {
    fx: Option<String>,
    fx_slug: Option<String>,
    live_beat: Option<f64>,
    beat: Option<f64>,
    duration_beats: Option<f64>,
    intensity: Option<f32>,
}

#[derive(Serialize)]
struct WorkletLaunchClipSlotCmd<'a> {
    #[serde(rename = "type")]
    msg_type: &'static str,
    #[serde(rename = "trackId")]
    track_id: &'a str,
    #[serde(rename = "sectionName")]
    section_name: &'a str,
    #[serde(rename = "slotIndex")]
    slot_index: u32,
    now: bool,
}

#[derive(Serialize)]
struct WorkletLaunchSceneCmd<'a> {
    #[serde(rename = "type")]
    msg_type: &'static str,
    #[serde(rename = "sceneIndex")]
    scene_index: u32,
    #[serde(rename = "sectionName")]
    section_name: &'a str,
    now: bool,
}

#[derive(Serialize)]
struct WorkletStopClipTrackCmd<'a> {
    #[serde(rename = "type")]
    msg_type: &'static str,
    #[serde(rename = "trackId")]
    track_id: &'a str,
    now: bool,
}

#[derive(Serialize)]
struct WorkletSetLaunchQuantizeCmd {
    #[serde(rename = "type")]
    msg_type: &'static str,
    #[serde(rename = "quantizeBeats")]
    quantize_beats: f64,
}

#[derive(Serialize)]
struct WorkletSetFollowActionCmd<'a> {
    #[serde(rename = "type")]
    msg_type: &'static str,
    #[serde(rename = "sceneIndex")]
    scene_index: u32,
    #[serde(rename = "sectionName")]
    section_name: &'a str,
    #[serde(rename = "trackId", skip_serializing_if = "Option::is_none")]
    track_id: Option<&'a str>,
    action: &'a str,
    repeats: u32,
}

#[derive(Serialize)]
struct WorkletMorphSectionCmd<'a> {
    #[serde(rename = "type")]
    msg_type: &'static str,
    #[serde(rename = "sectionName")]
    section_name: &'a str,
    #[serde(rename = "morphBars")]
    morph_bars: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    curve: Option<&'a str>,
    #[serde(rename = "quantizedBeats", skip_serializing_if = "Option::is_none")]
    quantized_beats: Option<f64>,
}

#[derive(Serialize)]
struct WorkletBackToArrangementCmd {
    #[serde(rename = "type")]
    msg_type: &'static str,
    now: bool,
}

#[derive(Debug, Default, Deserialize)]
struct LiveSessionRecordArmEvent {
    armed: Option<bool>,
    current_beat: Option<f64>,
    commit_spans: Option<bool>,
    spans: Option<Vec<LiveSessionRecordSpanInput>>,
}

#[derive(Serialize)]
struct WorkletSetPunchInPadCmd<'a> {
    #[serde(rename = "type")]
    msg_type: &'static str,
    #[serde(rename = "fxSlug")]
    fx_slug: &'a str,
    active: bool,
    intensity: f32,
}

impl WasmStudioWorker {
    fn apply_intent_and_record_selective_undo(
        &mut self,
        intent: tona_studio_protocol::intent::StudioIntent,
        context: &str,
    ) {
        let prev_code = self.core.state().code_text.clone();
        match self.core.apply_intent(intent) {
            Ok(_delta) => {
                let next_code = self.core.state().code_text.clone();
                if next_code != prev_code {
                    self.selective_undo
                        .record_local_edit(&prev_code, &next_code);
                }
            }
            Err(err) => {
                tracing::warn!("{context} error: {err}");
            }
        }
    }

    pub(super) fn execute_transport_and_mix_event(
        &mut self,
        event_kind: &str,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> Option<(serde_json::Value, bool)> {
        match event_kind {
            "audition_sample_slice" => {
                let p: AuditionSampleSliceEvent = parse_event_payload(ev, event_kind);
                let sample_name = p
                    .sample_name
                    .as_deref()
                    .or(p.sample_path.as_deref())
                    .or(p.instrument_id.as_deref())
                    .unwrap_or("chop_1");
                let slice_index = p.slice_index.unwrap_or(DEFAULT_U64_INDEX);
                let slice_count = p.slice_count.unwrap_or(16).max(1);
                self.post_worklet_cmd(&crate::wasm_dtos::WorkletPlaySampleSliceCmd {
                    msg_type: "play_sample_slice",
                    sample_name,
                    slice_index,
                    slice_count,
                    start_ratio: p.start_ratio.unwrap_or(0.0),
                    end_ratio: p.end_ratio.unwrap_or(1.0),
                    duration_sec: p.duration_sec.unwrap_or(0.25),
                    pitch_semitones: p.pitch_semitones.unwrap_or(0.0),
                    cutoff_hz: p.cutoff_hz.unwrap_or(6500.0),
                    resonance_q: p.resonance_q.unwrap_or(1.5),
                    velocity: p.velocity.unwrap_or(0.9),
                    repeat_count: p.repeat_count.unwrap_or(1).max(1),
                    is_reversed: p.is_reversed.is_some_and(|flag| flag),
                    filter_type: p.filter_type.as_deref().unwrap_or("lowpass"),
                });
                Some((crate::wasm_dtos::ok_response_val(), false))
            }
            "set_bpm" => {
                let p: SetBpmEvent = parse_event_payload(ev, event_kind);
                let bpm = p.bpm.or(p.value).unwrap_or(120.0).clamp(20.0, 300.0);
                self.apply_intent_and_record_selective_undo(
                    tona_studio_protocol::intent::StudioIntent::SetTempoBpm { bpm },
                    "execute_dispatch_studio_event SetTempoBpm",
                );
                Some(self.build_document_updated_response(true))
            }
            "set_time_signature" => {
                let p: TimeSignatureEvent = parse_event_payload(ev, event_kind);
                let numerator = p.numerator.map_or(4, |n| (n as u8).max(1));
                let denominator = p.denominator.map_or(4, |n| (n as u8).max(1));
                self.apply_intent_and_record_selective_undo(
                    tona_studio_protocol::intent::StudioIntent::SetTimeSignature {
                        numerator,
                        denominator,
                    },
                    "execute_dispatch_studio_event SetTimeSignature",
                );
                Some(self.build_document_updated_response(true))
            }
            "set_quantized_launch" | "set_launch_quantize" => {
                let p: QuantizedLaunchEvent = parse_event_payload(ev, event_kind);
                let ts = self.core.state().transport.time_signature;
                let bpb = if ts.0 == 0 || ts.1 == 0 {
                    4.0
                } else {
                    f64::from(ts.0) * 4.0 / f64::from(ts.1)
                };
                if let Some(q) = p.resolved_quantization() {
                    let quant_beats = tonalang::runtime::live_control::LaunchQuantization::parse(q)
                        .beats_for_meter(bpb);
                    self.post_worklet_cmd(&WorkletSetLaunchQuantizeCmd {
                        msg_type: "set_launch_quantize",
                        quantize_beats: quant_beats,
                    });
                    let normalized = tona_studio_core::intents::devices::normalize_quantize_grid(q);
                    self.core
                        .state_mut()
                        .preferences
                        .project
                        .default_quantize_grid = normalized;
                    if !code.trim().is_empty()
                        && let Some(updated) =
                            tona_studio_core::intents::devices::upsert_live_launch_in_source(
                                code, q, true,
                            )
                    {
                        return Some(self.apply_mutated_code(updated));
                    }
                } else if let Some(raw_beats) =
                    ev.get("quantize_beats").and_then(serde_json::Value::as_f64)
                {
                    self.post_worklet_cmd(&WorkletSetLaunchQuantizeCmd {
                        msg_type: "set_launch_quantize",
                        quantize_beats: raw_beats.max(0.0),
                    });
                }
                Some(self.build_document_updated_response(true))
            }
            "launch_clip_slot" => {
                let p: LiveClipSlotEvent = parse_event_payload(ev, event_kind);
                let ident = resolve_script_track_ident(
                    p.track_id.as_deref().unwrap_or(""),
                    lens,
                    &self.core.state().tracks,
                );
                let slot_idx = p.slot_index.or(p.scene_index).unwrap_or(DEFAULT_U32_INDEX);
                let sec_name = p
                    .section_name
                    .as_deref()
                    .map(|s| s.trim().trim_start_matches('#').to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        lens.sections
                            .get(slot_idx as usize)
                            .map(|s| s.name.trim_start_matches('#').to_string())
                    })
                    .unwrap_or_else(|| format!("{slot_idx}"));
                let resolved_tid = self
                    .core
                    .state()
                    .tracks
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case(&ident))
                    .map(|t| t.id);
                if let Some(track_id) = resolved_tid {
                    self.apply_intent_and_record_selective_undo(
                        tona_studio_protocol::intent::StudioIntent::LaunchClipSlot {
                            track_id,
                            slot_index: slot_idx,
                        },
                        "launch_clip_slot",
                    );
                }
                self.post_worklet_cmd(&WorkletLaunchClipSlotCmd {
                    msg_type: "launch_clip_slot",
                    track_id: &ident,
                    section_name: &sec_name,
                    slot_index: slot_idx,
                    now: p.now.is_some_and(|flag| flag),
                });
                if self.session_recording_armed {
                    let dur = lens
                        .sections
                        .get(slot_idx as usize)
                        .map_or(16.0, |s| s.duration_beats.max(0.25));
                    self.session_recorded_spans.push(
                        tonalang::runtime::live_control::SessionRecordingSpan {
                            track_name: ident,
                            section_name: sec_name,
                            start_beat: self.core.state().transport.playhead.0.max(0.0),
                            duration_beats: dur,
                        },
                    );
                }
                Some(self.build_document_updated_response(true))
            }
            "launch_scene" => {
                let p: LiveSceneEvent = parse_event_payload(ev, event_kind);
                let scene_idx = p.scene_index.unwrap_or(DEFAULT_U32_INDEX);
                let sec_name = p
                    .section_name
                    .as_deref()
                    .map(|s| s.trim().trim_start_matches('#').to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        lens.sections
                            .get(scene_idx as usize)
                            .map(|s| s.name.trim_start_matches('#').to_string())
                    })
                    .unwrap_or_else(|| format!("{scene_idx}"));
                self.apply_intent_and_record_selective_undo(
                    tona_studio_protocol::intent::StudioIntent::LaunchScene {
                        scene_index: scene_idx,
                    },
                    "launch_scene",
                );
                self.post_worklet_cmd(&WorkletLaunchSceneCmd {
                    msg_type: "launch_scene",
                    scene_index: scene_idx,
                    section_name: &sec_name,
                    now: p.now.is_some_and(|flag| flag),
                });
                if self.session_recording_armed {
                    let dur = lens
                        .sections
                        .get(scene_idx as usize)
                        .map_or(16.0, |s| s.duration_beats.max(0.25));
                    let start = self.core.state().transport.playhead.0.max(0.0);
                    for inst in &lens.instruments {
                        if !inst.instrument_id.eq_ignore_ascii_case("master") {
                            self.session_recorded_spans.push(
                                tonalang::runtime::live_control::SessionRecordingSpan {
                                    track_name: inst.instrument_id.clone(),
                                    section_name: sec_name.clone(),
                                    start_beat: start,
                                    duration_beats: dur,
                                },
                            );
                        }
                    }
                }
                Some(self.build_document_updated_response(true))
            }
            "stop_clip_track" => {
                let p: LiveClipSlotEvent = parse_event_payload(ev, event_kind);
                let ident = resolve_script_track_ident(
                    p.track_id.as_deref().unwrap_or(""),
                    lens,
                    &self.core.state().tracks,
                );
                let resolved_tid = self
                    .core
                    .state()
                    .tracks
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case(&ident))
                    .map(|t| t.id);
                if let Some(track_id) = resolved_tid {
                    self.apply_intent_and_record_selective_undo(
                        tona_studio_protocol::intent::StudioIntent::StopClipTrack { track_id },
                        "stop_clip_track",
                    );
                }
                self.post_worklet_cmd(&WorkletStopClipTrackCmd {
                    msg_type: "stop_clip_track",
                    track_id: &ident,
                    now: p.now.is_some_and(|flag| flag),
                });
                Some(self.build_document_updated_response(true))
            }
            "set_follow_action" | "set_scene_follow_action" => {
                let p: LiveFollowActionEvent = parse_event_payload(ev, event_kind);
                let scene_idx = p.scene_index.unwrap_or(DEFAULT_U32_INDEX);
                let sec_name = p
                    .section_name
                    .as_deref()
                    .map(|s| s.trim().trim_start_matches('#').to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        lens.sections
                            .get(scene_idx as usize)
                            .map(|s| s.name.trim_start_matches('#').to_string())
                    })
                    .unwrap_or_else(|| format!("{scene_idx}"));
                let action_str = p.action.as_deref().unwrap_or("repeat").trim();
                let repeats = p.repeats.unwrap_or(1).max(1);
                let dur = p.duration_beats.unwrap_or(16.0).max(0.25);
                self.post_worklet_cmd(&WorkletSetFollowActionCmd {
                    msg_type: "set_follow_action",
                    scene_index: scene_idx,
                    section_name: &sec_name,
                    track_id: None,
                    action: action_str,
                    repeats,
                });
                let effective_repeats = p.repeats.filter(|&r| r > 0);
                let mutated_opt = (!code.trim().is_empty()).then(|| {
                    tonalang::runtime::live_control::upsert_distinct_follow_action_with_repeats_in_source(
                        code,
                        &sec_name,
                        action_str,
                        effective_repeats,
                    )
                });
                Some(self.apply_scene_follow_action_single_step(
                    code,
                    scene_idx,
                    mutated_opt,
                    action_str,
                    dur,
                ))
            }
            "set_session_recording_armed" => {
                let p: LiveSessionRecordArmEvent = parse_event_payload(ev, event_kind);
                let armed = p.armed.is_some_and(|flag| flag);
                let current_beat = p
                    .current_beat
                    .unwrap_or_else(|| self.core.state().transport.playhead.0)
                    .max(0.0);
                self.session_recording_armed = armed;
                if armed {
                    self.session_recording_start_beat = current_beat;
                    self.session_recorded_spans.clear();
                }
                self.post_worklet_cmd(&WorkletSetSessionRecordingArmedCmd {
                    msg_type: "set_session_recording_armed",
                    armed,
                    current_beat,
                });
                if !armed && p.commit_spans.is_some_and(|flag| flag) {
                    let mut spans = core::mem::take(&mut self.session_recorded_spans);
                    if let Some(raw_spans) = p.spans {
                        for s in raw_spans {
                            let Some(track_name) = s
                                .track_name
                                .or(s.track_id)
                                .map(|v| v.trim().to_string())
                                .filter(|v| !v.is_empty())
                            else {
                                continue;
                            };
                            let Some(section_name) = s
                                .section_name
                                .map(|v| v.trim().to_string())
                                .filter(|v| !v.is_empty())
                            else {
                                continue;
                            };
                            spans.push(tonalang::runtime::live_control::SessionRecordingSpan {
                                track_name,
                                section_name,
                                start_beat: s.start_beat.unwrap_or(0.0).max(0.0),
                                duration_beats: s.duration_beats.unwrap_or(4.0).max(0.25),
                            });
                        }
                    }
                    if !spans.is_empty() {
                        let ts = self.core.state().transport.time_signature;
                        let updated =
                            tona_studio_core::intents::sections::commit_session_recording_spans_to_source(
                                code, &spans, ts,
                            );
                        return Some(self.apply_mutated_code(updated));
                    }
                }
                Some(self.build_document_updated_response(false))
            }
            "set_cell_follow_action" => {
                let p: LiveFollowActionEvent = parse_event_payload(ev, event_kind);
                let scene_idx = p.scene_index.unwrap_or(DEFAULT_U32_INDEX);
                let sec_name = p
                    .section_name
                    .as_deref()
                    .map(|s| s.trim().trim_start_matches('#').to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        lens.sections
                            .get(scene_idx as usize)
                            .map(|s| s.name.trim_start_matches('#').to_string())
                    })
                    .unwrap_or_else(|| format!("{scene_idx}"));
                let ident = self.resolve_track_ident(p.track_id.as_deref().unwrap_or(""), lens);
                if ident.trim().is_empty() {
                    return Some((
                        crate::wasm_dtos::error_response_val(
                            "Missing track_id in set_cell_follow_action",
                        ),
                        false,
                    ));
                }
                let action_str = p.action.as_deref().unwrap_or("repeat").trim();
                let repeats = p.repeats.unwrap_or(1).max(1);
                self.post_worklet_cmd(&WorkletSetFollowActionCmd {
                    msg_type: "set_follow_action",
                    scene_index: scene_idx,
                    section_name: &sec_name,
                    track_id: Some(&ident),
                    action: action_str,
                    repeats,
                });
                if !code.trim().is_empty() {
                    let mutated = tonalang::runtime::live_control::session_launcher::upsert_cell_follow_action_in_source(
                        code,
                        &sec_name,
                        &ident,
                        action_str,
                        Some(repeats),
                    );
                    return Some(self.apply_mutated_code(mutated));
                }
                Some(self.build_document_updated_response(true))
            }
            "morph_to_section" => {
                let p: LiveMorphSectionEvent = parse_event_payload(ev, event_kind);
                let sec_name = p
                    .section_name
                    .as_deref()
                    .or(p.section.as_deref())
                    .map_or("", |s| s.trim().trim_start_matches('#'));
                let morph_bars = p.morph_bars.or(p.bars).unwrap_or(4.0).clamp(0.25, 32.0);
                let curve = p
                    .curve
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(crate::bridge_events::normalize_curve_tag);
                let quantized_beats = p
                    .quantized_beats
                    .filter(|v| v.is_finite())
                    .map(|v| v.clamp(0.0, 64.0));
                if let Some(qb) = quantized_beats {
                    self.post_worklet_cmd(&WorkletSetLaunchQuantizeCmd {
                        msg_type: "set_launch_quantize",
                        quantize_beats: qb,
                    });
                }
                if !sec_name.is_empty() {
                    self.post_worklet_cmd(&WorkletMorphSectionCmd {
                        msg_type: "morph_to_section",
                        section_name: sec_name,
                        morph_bars,
                        curve,
                        quantized_beats,
                    });
                }
                Some(self.build_document_updated_response(true))
            }
            "back_to_arrangement" | "return_to_arrangement" => {
                let p: LiveBackToArrangementEvent = parse_event_payload(ev, event_kind);
                self.apply_intent_and_record_selective_undo(
                    tona_studio_protocol::intent::StudioIntent::ReturnToArrangement {
                        track_id: None,
                    },
                    "back_to_arrangement",
                );
                self.post_worklet_cmd(&WorkletBackToArrangementCmd {
                    msg_type: "back_to_arrangement",
                    now: p.now.unwrap_or(DEFAULT_BACK_NOW),
                });
                Some(self.build_document_updated_response(true))
            }
            "set_punch_in_pad" => {
                let p: LivePunchInPadEvent = parse_event_payload(ev, event_kind);
                let slug = p
                    .fx_slug
                    .as_deref()
                    .or(p.fx.as_deref())
                    .or(p.pad_id.as_deref())
                    .unwrap_or("stutter16");
                self.post_worklet_cmd(&WorkletSetPunchInPadCmd {
                    msg_type: "set_punch_in_pad",
                    fx_slug: slug,
                    active: p.active.is_some_and(|flag| flag),
                    intensity: p.intensity.unwrap_or(0.85).clamp(0.05, 1.0),
                });
                Some((crate::wasm_dtos::ok_response_val(), false))
            }
            "commit_session_recording" => {
                let p: LiveSessionRecordCommitEvent = parse_event_payload(ev, event_kind);
                let Some(raw_spans) = p.spans else {
                    return Some(self.build_document_updated_response(false));
                };
                let spans: Vec<tonalang::runtime::live_control::SessionRecordingSpan> = raw_spans
                    .into_iter()
                    .filter_map(|s| {
                        let track_name = s.track_name.or(s.track_id)?.trim().to_string();
                        let section_name = s.section_name?.trim().to_string();
                        if track_name.is_empty() || section_name.is_empty() {
                            return None;
                        }
                        Some(tonalang::runtime::live_control::SessionRecordingSpan {
                            track_name,
                            section_name,
                            start_beat: s.start_beat.unwrap_or(0.0).max(0.0),
                            duration_beats: s.duration_beats.unwrap_or(4.0).max(0.25),
                        })
                    })
                    .collect();
                if spans.is_empty() {
                    return Some(self.build_document_updated_response(false));
                }
                let ts = self.core.state().transport.time_signature;
                let updated =
                    tona_studio_core::intents::sections::commit_session_recording_spans_to_source(
                        code, &spans, ts,
                    );
                Some(self.apply_mutated_code(updated))
            }
            "bake_punch_in_fx_at_beat" => {
                let p: LiveBakePunchInAtBeatEvent = parse_event_payload(ev, event_kind);
                let slug = p
                    .fx_slug
                    .as_deref()
                    .or(p.fx.as_deref())
                    .unwrap_or("stutter16");
                let live_beat = p
                    .live_beat
                    .or(p.beat)
                    .unwrap_or_else(|| self.core.state().transport.playhead.0)
                    .max(0.0);
                let dur_beats = p.duration_beats.unwrap_or(2.0).clamp(0.5, 32.0);
                let intensity = p.intensity.unwrap_or(0.85).clamp(0.05, 1.0);
                let ts = self.core.state().transport.time_signature;
                match tona_studio_core::intents::sections::bake_punch_in_fx_at_beat_in_source(
                    code, slug, live_beat, ts, dur_beats, intensity,
                ) {
                    Ok(updated) => Some(self.apply_mutated_code(updated)),
                    Err(reject) => {
                        Some((crate::wasm_dtos::error_response_val(reject.reason), false))
                    }
                }
            }
            "set_loop_region" => {
                let p: LoopRegionEvent = parse_event_payload(ev, event_kind);
                let bpb = tonalang::lens::workspace::extract_source_beats_per_bar(code).max(0.25);
                let start_beats = p
                    .start_beats
                    .or(p.start)
                    .or_else(|| p.start_bar.map(|b| (b - 1.0).max(0.0) * bpb))
                    .unwrap_or(0.0)
                    .max(0.0);
                let end_beats = p
                    .end_beats
                    .or(p.end)
                    .or_else(|| p.end_bar.map(|b| (b - 1.0).max(0.25) * bpb))
                    .unwrap_or(start_beats + 4.0 * bpb)
                    .max(start_beats);
                let desired_enabled = p.enabled.or(p.loop_enabled).unwrap_or(DEFAULT_LOOP_ENABLED);
                let prev_code = self.core.state().code_text.clone();
                if let Err(err) = self.core.apply_intent(
                    tona_studio_protocol::intent::StudioIntent::SetLoopRegion {
                        start: tona_studio_protocol::ids::Beat(start_beats),
                        end: tona_studio_protocol::ids::Beat(end_beats),
                    },
                ) {
                    tracing::warn!("execute_dispatch_studio_event SetLoopRegion error: {err}");
                } else {
                    self.core.state.transport.loop_enabled = desired_enabled;
                    if !desired_enabled
                        && !self.core.state.code_text.is_empty()
                        && end_beats > start_beats
                    {
                        let cur_code = self.core.state.code_text.clone();
                        let cur_lens = tonalang::lens::extract_document_lens(&cur_code);
                        if let Some(updated_off) =
                            tonalang::lens::workspace::update_song_loop_region_in_source(
                                &cur_code,
                                &cur_lens,
                                start_beats,
                                end_beats,
                                false,
                            )
                        {
                            let next_ws = tonalang::lens::workspace_files_from_source(&updated_off);
                            let changed = tonalang::lens::diff_workspace_files(
                                &self.core.state.workspace_files,
                                &next_ws,
                            );
                            if !changed.is_empty() {
                                self.core.state.workspace_rev =
                                    self.core.state.workspace_rev.saturating_add(1);
                                self.core.state.last_changed_files = changed;
                            }
                            self.core.state.workspace_files = next_ws;
                            self.core.state.code_text = updated_off;
                        }
                    }
                    let final_code = self.core.state().code_text.clone();
                    if final_code != prev_code {
                        self.selective_undo
                            .record_local_edit(&prev_code, &final_code);
                    }
                    self.sync_working_copy_to_jj_repo("Set loop region");
                }
                self.sync_transport_to_audio_worklet();
                Some(self.build_document_updated_response(true))
            }
            "set_Scale" | "set_scale" => {
                let p: ScaleEvent = parse_event_payload(ev, event_kind);
                let root = p.root.as_deref().unwrap_or("C");
                let scale = p.scale.as_deref().unwrap_or("minor");
                Some(
                    self.apply_mutated_code(tonalang::lens::update_scale_in_source(
                        code, root, scale,
                    )),
                )
            }
            "set_sidechain_source" => {
                let p: SidechainEvent = parse_event_payload(ev, event_kind);
                let Some(tt) = resolve_first_or_named_track_ident(
                    p.target_track.as_deref(),
                    lens,
                    &self.core.state().tracks,
                ) else {
                    return Some((
                        crate::wasm_dtos::error_response_val(
                            "No target track available for set_sidechain_source",
                        ),
                        false,
                    ));
                };
                let td = p.target_device.as_deref().unwrap_or("compress");
                let st = p.source_track.as_deref().unwrap_or("").trim();
                let sc = (!st.is_empty() && !st.eq_ignore_ascii_case("none")).then_some(st);
                Some(
                    self.apply_surgical_result(tonalang::lens::set_sidechain_source(
                        code, &tt, td, sc,
                    )),
                )
            }
            "set_track_arm" | "toggle_track_arm" => {
                let p: TrackArmEvent = parse_event_payload(ev, event_kind);
                let ident = resolve_script_track_ident(
                    p.track_id.as_deref().unwrap_or(""),
                    lens,
                    &self.core.state().tracks,
                );
                let cur = self
                    .core
                    .state()
                    .tracks
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case(&ident))
                    .is_some_and(|t| t.armed);
                let flag = p.armed.or(p.arm).unwrap_or(!cur);
                for trk in &mut self.core.state_mut().tracks {
                    if trk.name.eq_ignore_ascii_case(&ident) {
                        trk.armed = flag;
                    }
                }
                self.post_worklet_cmd(&crate::wasm_dtos::WorkletArmInputCmd {
                    msg_type: "arm_input",
                    track_id: &ident,
                    armed: flag,
                });
                self.core.state_mut().bump_revision();
                Some(self.build_document_updated_response(true))
            }
            "toggle_metronome" | "set_metronome" => {
                let p: MetronomeEvent = parse_event_payload(ev, event_kind);
                let cur_enabled = self.core.state().transport.metronome_enabled;
                let enabled = p.enabled.or(p.active).unwrap_or(!cur_enabled);
                let volume_db = p.volume_db.or(p.gain_db).map_or_else(
                    || self.core.state().transport.metronome_volume_db,
                    |v| v as f32,
                );
                self.core.state_mut().transport.metronome_enabled = enabled;
                self.core.state_mut().transport.metronome_volume_db = volume_db;
                self.core.state_mut().bump_revision();
                self.post_worklet_cmd(&crate::wasm_dtos::WorkletSetMetronomeCmd {
                    msg_type: "set_metronome",
                    enabled,
                    volume_db,
                });
                let (mut resp, _) = self.build_document_updated_response(true);
                if let Some(obj) = resp.as_object_mut() {
                    obj.insert(
                        String::from("metronome_enabled"),
                        serde_json::Value::Bool(enabled),
                    );
                    obj.insert(
                        String::from("metronome_volume_db"),
                        serde_json::Value::from(volume_db),
                    );
                }
                Some((resp, true))
            }
            "set_project_swing" => {
                let p: ProjectSwingEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_mutated_code(
                    tonalang::lens::workspace::set_project_swing_in_source(
                        code,
                        p.swing_pct.or(p.swing).or(p.value).unwrap_or(0.0),
                    ),
                ))
            }
            "set_track_mix"
            | "toggle_track_mute"
            | "toggle_track_solo"
            | "set_track_color"
            | "set_track_volume"
            | "set_track_pan"
            | "set_track_send"
            | "set_track_output_bus"
            | "set_master_volume" => Some(self.apply_track_mix_event(event_kind, ev, code, lens)),
            _ => None,
        }
    }
}
