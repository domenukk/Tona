//! Web WASM domain event handlers for `M39.8` Polyphonic Piano Roll, Multi-Bar Drum Matrix,
//! and 16-Pad `DrumRack` editing — 100% Rust SSOT via `tonalang::lens::{piano_roll, drums}`.

use alloc::{string::String, vec::Vec};

use serde::Deserialize;
use tonalang::lens::{
    curves::{EqBandId, parse_eq_band_shape_wire, update_track_eq_band_with_shape},
    drums::{
        DrumStepModifierUpdate, DrumStepState, bind_drum_rack_pad_sample, set_drum_groove_template,
        set_drum_pattern_bars, set_drum_pattern_swing, set_drum_rack_pad_param, set_drum_step_flam,
        set_drum_step_modifiers_with_flam,
    },
    piano_roll::{
        ExpressionCurvePoint, ExpressionLaneKind, HumanizeOptions, LegatoOptions, MidiRecordMode,
        PianoRollNoteEdit, PolyphonicNoteDelete, PolyphonicNoteFieldUpdate, PolyphonicNoteInsert,
        PolyphonicNoteMove, PolyphonicNoteResize, RecordedMidiNote, StrumDirection, StrumOptions,
        apply_expression_curve_to_sequence, delete_polyphonic_notes, humanize_melodic_sequence,
        legato_melodic_sequence, move_polyphonic_notes, paste_polyphonic_notes,
        record_polyphonic_midi_notes, remove_polyphonic_note, resize_polyphonic_notes,
        set_melodic_grid_division, set_step_melodic_ratchet, set_step_micro_timing_nudge,
        strum_melodic_sequence, sync_polyphonic_step, update_polyphonic_note_fields,
        upsert_polyphonic_note,
    },
};

use super::event_payloads::parse_event_payload;
use crate::worker::WasmStudioWorker;

#[derive(Debug, Default, Deserialize)]
struct UpsertPolyphonicNoteEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    step_index: usize,
    #[serde(default)]
    note_name: String,
    #[serde(default)]
    velocity: Option<f32>,
    #[serde(default)]
    duration_steps: Option<f32>,
    #[serde(default)]
    ratchet: Option<u8>,
    #[serde(default)]
    nudge_beats: Option<f32>,
    #[serde(default)]
    param_locks: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct UpdatePolyphonicNoteFieldsEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    step_index: usize,
    #[serde(default)]
    pitch_midi: u8,
    #[serde(default)]
    velocity: Option<f32>,
    #[serde(default)]
    duration_steps: Option<f32>,
    #[serde(default)]
    ratchet: Option<u8>,
    #[serde(default)]
    nudge_beats: Option<f32>,
}

#[derive(Debug, Default, Deserialize)]
struct RemovePolyphonicNoteEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    step_index: usize,
    #[serde(default)]
    pitch_midi: u8,
}

#[derive(Debug, Default, Deserialize)]
struct SyncPolyphonicStepEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    step_index: usize,
    #[serde(default)]
    notes: Vec<PianoRollNoteEdit>,
    #[serde(default)]
    probability: Option<f32>,
}

#[derive(Debug, Default, Deserialize)]
struct SetMelodicGridDivisionEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    grid: String,
}

#[derive(Debug, Default, Deserialize)]
struct SetStepNudgeEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    step_index: usize,
    #[serde(default)]
    pitch_midi: Option<u8>,
    #[serde(default)]
    nudge_beats: f32,
}

#[derive(Debug, Default, Deserialize)]
struct SetStepRatchetEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    step_index: usize,
    #[serde(default)]
    pitch_midi: Option<u8>,
    #[serde(default)]
    ratchet: Option<u8>,
}

#[derive(Debug, Default, Deserialize)]
struct RecordPolyphonicMidiEvent {
    #[serde(default)]
    seq_index: Option<usize>,
    #[serde(default)]
    track_id: Option<String>,
    #[serde(default)]
    notes: Vec<RecordedMidiNote>,
    #[serde(default, alias = "mode")]
    record_mode: Option<String>,
    #[serde(default)]
    quantize: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct SetDrumPatternBarsEvent {
    #[serde(default)]
    pattern_index: usize,
    #[serde(default)]
    bars: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
struct SetExtendedDrumStepEvent {
    #[serde(default)]
    pattern_index: usize,
    #[serde(default)]
    step_index: usize,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    velocity: Option<f32>,
    #[serde(default)]
    probability: Option<f32>,
    #[serde(default)]
    subdivision: Option<u8>,
    #[serde(default)]
    is_flam: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct SetDrumStepFlamEvent {
    #[serde(default)]
    pattern_index: usize,
    #[serde(default)]
    step_index: usize,
    #[serde(default)]
    is_flam: bool,
}

#[derive(Debug, Default, Deserialize)]
struct SetDrumPatternSwingEvent {
    #[serde(default)]
    pattern_index: usize,
    #[serde(default)]
    swing: f32,
}

#[derive(Debug, Default, Deserialize)]
struct SetDrumGrooveTemplateEvent {
    #[serde(default, alias = "groove")]
    groove_tag: String,
}

#[derive(Debug, Default, Deserialize)]
struct BindDrumRackPadSampleEvent {
    #[serde(default)]
    rack_id: String,
    #[serde(default)]
    pad_index: usize,
    #[serde(default)]
    sample_path: String,
    #[serde(default)]
    choke_group: Option<u8>,
}

#[derive(Debug, Default, Deserialize)]
struct SetDrumRackPadParamEvent {
    #[serde(default)]
    rack_id: String,
    #[serde(default)]
    pad_index: usize,
    #[serde(default)]
    gain: Option<f32>,
    #[serde(default)]
    pan: Option<f32>,
    #[serde(default)]
    tune: Option<f32>,
    #[serde(default)]
    choke_group: Option<u8>,
}

#[derive(Debug, Default, Deserialize)]
struct MovePolyphonicNotesEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    moves: Vec<PolyphonicNoteMove>,
}

#[derive(Debug, Default, Deserialize)]
struct DeletePolyphonicNotesEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default, alias = "notes")]
    targets: Vec<PolyphonicNoteDelete>,
}

#[derive(Debug, Default, Deserialize)]
struct ResizePolyphonicNotesEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default, alias = "notes")]
    resizes: Vec<PolyphonicNoteResize>,
}

#[derive(Debug, Default, Deserialize)]
struct PastePolyphonicNotesEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default, alias = "notes")]
    inserts: Vec<PolyphonicNoteInsert>,
}

#[derive(Debug, Default, Deserialize)]
struct HumanizeMelodicSequenceEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    timing_beats: Option<f32>,
    #[serde(default)]
    velocity_amount: Option<f32>,
    #[serde(default)]
    seed: Option<u64>,
    #[serde(default)]
    selected_only: Vec<(usize, u8)>,
}

#[derive(Debug, Default, Deserialize)]
struct StrumMelodicSequenceEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    spread_beats: Option<f32>,
    #[serde(default)]
    direction: Option<StrumDirection>,
    #[serde(default)]
    velocity_ramp: Option<f32>,
    #[serde(default)]
    target_steps: Vec<usize>,
}

#[derive(Debug, Default, Deserialize)]
struct LegatoMelodicSequenceEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    gap_steps: Option<f32>,
    #[serde(default)]
    max_duration_steps: Option<f32>,
    #[serde(default)]
    target_steps: Vec<usize>,
}

#[derive(Debug, Default, Deserialize)]
struct ApplyExpressionCurveToSequenceEvent {
    #[serde(default)]
    seq_index: usize,
    #[serde(default)]
    lane: String,
    #[serde(default)]
    points: Vec<ExpressionCurvePoint>,
}

#[derive(Debug, Default, Deserialize)]
struct UpdateTrackEqBandEvent {
    #[serde(default)]
    track_id: String,
    #[serde(default)]
    band: String,
    #[serde(default)]
    freq_hz: Option<f64>,
    #[serde(default)]
    gain_db: Option<f64>,
    #[serde(default)]
    q: Option<f64>,
    #[serde(default)]
    shape: Option<String>,
}

fn parse_drum_step_state(raw: &str) -> Option<DrumStepState> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "rest" | "_" | "." => Some(DrumStepState::Off),
        "hit" | "x" => Some(DrumStepState::Hit),
        "accent" => Some(DrumStepState::Accent),
        "ghost" | "o" => Some(DrumStepState::Ghost),
        "roll2" | "roll_2" => Some(DrumStepState::Roll2),
        "roll4" | "roll_4" => Some(DrumStepState::Roll4),
        _ => None,
    }
}

impl WasmStudioWorker {
    pub(super) fn execute_sequencer_domain_event(
        &mut self,
        event_kind: &str,
        ev: &serde_json::Value,
        code: &str,
        lens: &tonalang::lens::TonaDocumentLens,
    ) -> Option<(serde_json::Value, bool)> {
        match event_kind {
            "upsert_polyphonic_note" => {
                let p: UpsertPolyphonicNoteEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(upsert_polyphonic_note(
                    code,
                    p.seq_index,
                    p.step_index,
                    PianoRollNoteEdit {
                        note_name: p.note_name,
                        velocity: p.velocity,
                        duration_steps: p.duration_steps,
                        ratchet: p.ratchet,
                        nudge_beats: p.nudge_beats,
                        param_locks: p.param_locks,
                    },
                )))
            }
            "update_polyphonic_note_fields" => {
                let p: UpdatePolyphonicNoteFieldsEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(update_polyphonic_note_fields(
                    code,
                    p.seq_index,
                    p.step_index,
                    p.pitch_midi,
                    PolyphonicNoteFieldUpdate {
                        velocity: p.velocity,
                        duration_steps: p.duration_steps,
                        ratchet: p.ratchet,
                        nudge_beats: p.nudge_beats,
                    },
                )))
            }
            "remove_polyphonic_note" => {
                let p: RemovePolyphonicNoteEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(remove_polyphonic_note(
                    code,
                    p.seq_index,
                    p.step_index,
                    p.pitch_midi,
                )))
            }
            "sync_polyphonic_step" => {
                let p: SyncPolyphonicStepEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(sync_polyphonic_step(
                    code,
                    p.seq_index,
                    p.step_index,
                    &p.notes,
                    p.probability.unwrap_or(1.0),
                )))
            }
            "set_melodic_grid_division" => {
                let p: SetMelodicGridDivisionEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(set_melodic_grid_division(
                    code,
                    p.seq_index,
                    &p.grid,
                )))
            }
            "set_step_micro_timing_nudge" => {
                let p: SetStepNudgeEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(set_step_micro_timing_nudge(
                    code,
                    p.seq_index,
                    p.step_index,
                    p.pitch_midi,
                    p.nudge_beats,
                )))
            }
            "set_step_melodic_ratchet" => {
                let p: SetStepRatchetEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(set_step_melodic_ratchet(
                    code,
                    p.seq_index,
                    p.step_index,
                    p.pitch_midi,
                    p.ratchet.unwrap_or(1),
                )))
            }
            "record_polyphonic_midi_notes" | "commit_timed_retroactive_midi" => {
                let p: RecordPolyphonicMidiEvent = parse_event_payload(ev, event_kind);
                if p.notes.is_empty() {
                    return Some(self.build_document_updated_response(false));
                }
                let Some(seq_idx) = p
                    .seq_index
                    .filter(|&idx| idx < lens.melodic_sequences.len())
                    .or_else(|| {
                        let tid = p.track_id.as_deref().map(str::trim)?;
                        lens.melodic_sequences
                            .iter()
                            .position(|s| s.instrument_id.eq_ignore_ascii_case(tid))
                    })
                    .or_else(|| (!lens.melodic_sequences.is_empty()).then_some(0))
                else {
                    return Some((
                        crate::wasm_dtos::error_response_val(
                            "No melodic sequence available for record_polyphonic_midi_notes",
                        ),
                        false,
                    ));
                };
                let mode = match p
                    .record_mode
                    .as_deref()
                    .map(|s| s.trim().to_ascii_lowercase())
                    .as_deref()
                {
                    Some("replace") => MidiRecordMode::Replace,
                    _ => MidiRecordMode::Overdub,
                };
                let quantize = p.quantize.is_none_or(|flag| flag);
                Some(self.apply_surgical_result(record_polyphonic_midi_notes(
                    code, seq_idx, &p.notes, mode, quantize,
                )))
            }
            "set_drum_pattern_bars" => {
                let p: SetDrumPatternBarsEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(set_drum_pattern_bars(
                    code,
                    p.pattern_index,
                    p.bars.unwrap_or(1),
                )))
            }
            "set_extended_drum_step" => {
                let p: SetExtendedDrumStepEvent = parse_event_payload(ev, event_kind);
                let parsed_state = p.state.as_deref().and_then(parse_drum_step_state);
                Some(
                    self.apply_surgical_result(set_drum_step_modifiers_with_flam(
                        code,
                        p.pattern_index,
                        p.step_index,
                        DrumStepModifierUpdate {
                            state: parsed_state,
                            velocity: p.velocity,
                            probability: p.probability,
                            subdivision: p.subdivision,
                            is_flam: p.is_flam,
                        },
                    )),
                )
            }
            "set_drum_step_flam" => {
                let p: SetDrumStepFlamEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(set_drum_step_flam(
                    code,
                    p.pattern_index,
                    p.step_index,
                    p.is_flam,
                )))
            }
            "set_drum_pattern_swing" => {
                let p: SetDrumPatternSwingEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(set_drum_pattern_swing(
                    code,
                    p.pattern_index,
                    p.swing,
                )))
            }
            "set_drum_groove_template" => {
                let p: SetDrumGrooveTemplateEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(set_drum_groove_template(code, &p.groove_tag)))
            }
            "bind_drum_rack_pad_sample" => {
                let p: BindDrumRackPadSampleEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(bind_drum_rack_pad_sample(
                    code,
                    &p.rack_id,
                    p.pad_index,
                    &p.sample_path,
                    p.choke_group,
                )))
            }
            "set_drum_rack_pad_param" => {
                let p: SetDrumRackPadParamEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(set_drum_rack_pad_param(
                    code,
                    &p.rack_id,
                    p.pad_index,
                    p.gain,
                    p.pan,
                    p.tune,
                    p.choke_group,
                )))
            }
            "move_polyphonic_notes" => {
                let p: MovePolyphonicNotesEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(move_polyphonic_notes(code, p.seq_index, &p.moves)))
            }
            "delete_polyphonic_notes" => {
                let p: DeletePolyphonicNotesEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(delete_polyphonic_notes(
                    code,
                    p.seq_index,
                    &p.targets,
                )))
            }
            "resize_polyphonic_notes" => {
                let p: ResizePolyphonicNotesEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(resize_polyphonic_notes(
                    code,
                    p.seq_index,
                    &p.resizes,
                )))
            }
            "paste_polyphonic_notes" => {
                let p: PastePolyphonicNotesEvent = parse_event_payload(ev, event_kind);
                Some(self.apply_surgical_result(paste_polyphonic_notes(
                    code,
                    p.seq_index,
                    &p.inserts,
                )))
            }
            "humanize_melodic_sequence" => {
                let p: HumanizeMelodicSequenceEvent = parse_event_payload(ev, event_kind);
                let opts = HumanizeOptions {
                    timing_beats: p.timing_beats.unwrap_or(0.025),
                    velocity_amount: p.velocity_amount.unwrap_or(0.08),
                    seed: p.seed.unwrap_or(42),
                    selected_only: p.selected_only,
                };
                Some(self.apply_surgical_result(humanize_melodic_sequence(
                    code,
                    p.seq_index,
                    &opts,
                )))
            }
            "strum_melodic_sequence" => {
                let p: StrumMelodicSequenceEvent = parse_event_payload(ev, event_kind);
                let opts = StrumOptions {
                    spread_beats: p.spread_beats.unwrap_or(0.06),
                    direction: p.direction.unwrap_or(StrumDirection::Up),
                    velocity_ramp: p.velocity_ramp.unwrap_or(-0.08),
                    target_steps: p.target_steps,
                };
                Some(self.apply_surgical_result(strum_melodic_sequence(code, p.seq_index, &opts)))
            }
            "legato_melodic_sequence" => {
                let p: LegatoMelodicSequenceEvent = parse_event_payload(ev, event_kind);
                let opts = LegatoOptions {
                    gap_steps: p.gap_steps.unwrap_or(0.0),
                    max_duration_steps: p.max_duration_steps.unwrap_or(16.0),
                    target_steps: p.target_steps,
                };
                Some(self.apply_surgical_result(legato_melodic_sequence(code, p.seq_index, &opts)))
            }
            "apply_expression_curve_to_sequence" => {
                let p: ApplyExpressionCurveToSequenceEvent = parse_event_payload(ev, event_kind);
                let Some(lane) = ExpressionLaneKind::from_wire_slug(&p.lane) else {
                    return Some((
                        crate::wasm_dtos::error_response_val(
                            "Unknown piano roll expression lane in apply_expression_curve_to_sequence",
                        ),
                        false,
                    ));
                };
                Some(
                    self.apply_surgical_result(apply_expression_curve_to_sequence(
                        code,
                        p.seq_index,
                        lane,
                        &p.points,
                    )),
                )
            }
            "update_track_eq_band" | "set_track_eq_band" => {
                let p: UpdateTrackEqBandEvent = parse_event_payload(ev, event_kind);
                let ident = self.resolve_track_ident(&p.track_id, lens);
                let Some(band) = EqBandId::from_wire_slug(&p.band) else {
                    return Some((
                        crate::wasm_dtos::error_response_val(
                            "Unknown EQ band in update_track_eq_band",
                        ),
                        false,
                    ));
                };
                let shape = match p.shape.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(raw_shape) => match parse_eq_band_shape_wire(raw_shape) {
                        Some(sh) => Some(sh),
                        None => {
                            return Some((
                                crate::wasm_dtos::error_response_val(
                                    "Unknown EQ band shape in update_track_eq_band",
                                ),
                                false,
                            ));
                        }
                    },
                    None => None,
                };
                Some(self.apply_surgical_result(update_track_eq_band_with_shape(
                    code, &ident, band, p.freq_hz, p.gain_db, p.q, shape,
                )))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const M39_8_WASM_SCRIPT: &str = "\
bpm: 120
root: C3
scale: #minor

lead  = PolySynth(waveform: #saw)
kick  = Drum(#kick)
snare = Drum(#snare)
rack  = DrumRack(sample: \"analog_kick_909\")

#main 4bars {
    lead  [C4:4@0.9 _ _ _  G4 _ _ _  _ _ _ _  _ _ _ _]
    kick  [X _ _ _  x _ _ _  X _ _ _  x _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
}
";

    fn dispatch(worker: &mut WasmStudioWorker, event_json: &str) -> serde_json::Value {
        let req = alloc::format!("{{\"cmd\":\"dispatch_studio_event\",\"event\":{event_json}}}");
        let raw = worker.execute_bridge_command_json(&req, "m39_8_wasm_test");
        let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid json response");
        assert_ne!(
            parsed["status"], "error",
            "event failed: {event_json}\nresponse: {raw}"
        );
        parsed
    }

    #[test]
    fn all_14_m39_8_sequencer_and_drum_rack_events_roundtrip_via_wasm_studio_worker() {
        let mut worker = WasmStudioWorker::new();
        let load_req = serde_json::json!({
            "cmd": "load_script",
            "code": M39_8_WASM_SCRIPT,
        })
        .to_string();
        let load_raw = worker.execute_bridge_command_json(&load_req, "m39_8_wasm_test");
        let load_val: serde_json::Value = serde_json::from_str(&load_raw).expect("load json");
        assert_eq!(load_val["status"], "document_updated");
        assert_eq!(
            load_val["lens"]["drum_racks"].as_array().map(Vec::len),
            Some(1),
            "WASM document lens must project extracted DrumRack via extract_drum_racks"
        );

        // 1. upsert_polyphonic_note
        dispatch(
            &mut worker,
            r#"{"event_kind":"upsert_polyphonic_note","seq_index":0,"step_index":0,"note_name":"E4","velocity":0.52,"duration_steps":2.0}"#,
        );
        assert!(worker.core.state().code_text.contains("E4:2@0.52"));
        assert!(worker.core.state().code_text.contains("C4:4@0.9"));

        // 2. update_polyphonic_note_fields
        dispatch(
            &mut worker,
            r#"{"event_kind":"update_polyphonic_note_fields","seq_index":0,"step_index":0,"pitch_midi":64,"velocity":0.65,"duration_steps":3.0}"#,
        );
        assert!(worker.core.state().code_text.contains("E4:3@0.65"));
        assert!(worker.core.state().code_text.contains("C4:4@0.9"));

        // 3. remove_polyphonic_note
        dispatch(
            &mut worker,
            r#"{"event_kind":"remove_polyphonic_note","seq_index":0,"step_index":0,"pitch_midi":64}"#,
        );
        assert!(!worker.core.state().code_text.contains("E4:3@0.65"));
        assert!(worker.core.state().code_text.contains("C4:4@0.9"));

        // 4. set_melodic_grid_division
        dispatch(
            &mut worker,
            r#"{"event_kind":"set_melodic_grid_division","seq_index":0,"grid":"1/8T"}"#,
        );
        assert!(worker.core.state().code_text.contains("]/8t"));
        dispatch(
            &mut worker,
            r#"{"event_kind":"set_melodic_grid_division","seq_index":0,"grid":"1/16"}"#,
        );

        // 5. set_step_micro_timing_nudge
        dispatch(
            &mut worker,
            r#"{"event_kind":"set_step_micro_timing_nudge","seq_index":0,"step_index":4,"nudge_beats":0.04}"#,
        );
        assert!(worker.core.state().code_text.contains("nudge: 0.04"));

        // 6. set_step_melodic_ratchet
        dispatch(
            &mut worker,
            r#"{"event_kind":"set_step_melodic_ratchet","seq_index":0,"step_index":4,"ratchet":3}"#,
        );
        assert!(worker.core.state().code_text.contains("*3"));

        // 7. record_polyphonic_midi_notes & commit_timed_retroactive_midi
        dispatch(
            &mut worker,
            r#"{"event_kind":"record_polyphonic_midi_notes","seq_index":0,"record_mode":"overdub","quantize":false,"notes":[{"midi":67,"start_beat":0.04,"duration_beats":0.75,"velocity":0.72}]}"#,
        );
        assert!(worker.core.state().code_text.contains("G4:3@0.72"));
        assert!(worker.core.state().code_text.contains("C4:4@0.9"));
        dispatch(
            &mut worker,
            r#"{"event_kind":"commit_timed_retroactive_midi","seq_index":0,"record_mode":"replace","quantize":true,"notes":[{"midi":62,"start_beat":0.5,"duration_beats":0.5,"velocity":0.9}]}"#,
        );
        assert!(worker.core.state().code_text.contains("D4:2@0.9"));

        // 8. sync_polyphonic_step
        dispatch(
            &mut worker,
            r#"{"event_kind":"sync_polyphonic_step","seq_index":0,"step_index":0,"notes":[{"note_name":"C4","velocity":0.85,"duration_steps":2.0},{"note_name":"G4","velocity":0.7,"duration_steps":1.0}],"probability":1.0}"#,
        );
        assert!(worker.core.state().code_text.contains("<C4:2@0.85 G4@0.7>"));

        // 9. set_drum_pattern_bars (4 bars -> 64 steps)
        dispatch(
            &mut worker,
            r#"{"event_kind":"set_drum_pattern_bars","pattern_index":0,"bars":4}"#,
        );
        assert!(worker.core.state().code_text.contains('|'));

        // 10. set_extended_drum_step (bar 4 step 48)
        dispatch(
            &mut worker,
            r#"{"event_kind":"set_extended_drum_step","pattern_index":0,"step_index":48,"state":"accent","velocity":1.0}"#,
        );

        // 11. set_drum_step_flam
        dispatch(
            &mut worker,
            r#"{"event_kind":"set_drum_step_flam","pattern_index":1,"step_index":4,"is_flam":true}"#,
        );
        assert!(
            worker.core.state().code_text.contains("[o@0.4 X]"),
            "expected [o@0.4 X], got:\n{}",
            worker.core.state().code_text
        );

        // 12. set_drum_pattern_swing
        dispatch(
            &mut worker,
            r#"{"event_kind":"set_drum_pattern_swing","pattern_index":1,"swing":0.24}"#,
        );
        assert!(worker.core.state().code_text.contains(".swing(0.24)"));

        // 13. set_drum_groove_template
        dispatch(
            &mut worker,
            r##"{"event_kind":"set_drum_groove_template","groove_tag":"#vintage_swing"}"##,
        );
        assert!(
            worker
                .core
                .state()
                .code_text
                .contains("groove: #vintage_swing")
        );

        // 14. bind_drum_rack_pad_sample & set_drum_rack_pad_param
        dispatch(
            &mut worker,
            r#"{"event_kind":"bind_drum_rack_pad_sample","rack_id":"rack","pad_index":10,"sample_path":"drums/hat_open_909.wav","choke_group":2}"#,
        );
        let final_resp = dispatch(
            &mut worker,
            r#"{"event_kind":"set_drum_rack_pad_param","rack_id":"rack","pad_index":2,"gain":0.88,"pan":-0.25,"tune":0.65,"choke_group":2}"#,
        );
        assert!(
            worker
                .core
                .state()
                .code_text
                .contains("drums/hat_open_909.wav")
        );
        assert!(worker.core.state().code_text.contains("snare.gain: 0.88"));
        assert!(worker.core.state().code_text.contains("snare.pan: -0.25"));
        assert!(worker.core.state().code_text.contains("snare.pitch: 0.65"));
        assert_eq!(
            final_resp["lens"]["drum_racks"][0]["pads"][10]["sample_path"],
            "drums/hat_open_909.wav"
        );
        assert_eq!(
            final_resp["lens"]["drum_racks"][0]["pads"][10]["choke_group"],
            2
        );
        assert_eq!(
            final_resp["lens"]["drum_racks"][0]["pads"][2]["choke_group"],
            2
        );
    }
}
