//! Trigger event injection, fractional pattern-step span sizing, and parallel comma-polyrhythm
//! scheduling for `resample(..., notes: | melody: | pattern: | chord: | note:)`.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        Environment, Evaluator,
        constants::{
            EVENT_NOTE_ON, EVENT_PLAY_CHORD, PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_VELOCITY,
        },
        routing_graph,
        values::RuntimeValue,
    },
    theory::{parse_note, resolve_chord_notes},
    types::{Expression, ScheduledEvent},
};

const MIN_AUX_CHORD_MIDI: f64 = 48.0;
const SEMITONES_PER_OCTAVE: f64 = 12.0;
const ZERO_BEAT: f64 = 0.0;
const DEFAULT_SPAN: f64 = 1.0;
const MIN_STEP_SPAN: f64 = 1.0e-4;
const MIN_DUR_BEATS: f64 = 0.01;
const DEFAULT_RESAMPLE_VEL: f64 = 0.85;
const AUX_CARRIER_VEL: f64 = 0.88;
const DEFAULT_MIDDLE_C_MIDI: f64 = 60.0;
const FALLBACK_ROOT_MIDI: f64 = 55.0;
const MIN_FALLBACK_ROOT_MIDI: f64 = 36.0;
const MAX_FALLBACK_ROOT_MIDI: f64 = 67.0;
const MINOR_THIRD_SEMITONES: f64 = 3.0;
const PERFECT_FIFTH_SEMITONES: f64 = 7.0;
const MIN_VEL: f64 = 0.0;
const MAX_VEL: f64 = 1.0;

struct ResampleStepInfo {
    pitches: Vec<f64>,
    is_tie: bool,
    dur_lock: Option<f64>,
    step_span_lock: Option<f64>,
    vel_lock: Option<f64>,
}

#[must_use]
#[inline]
fn lift_midi_note_to_min_c3(midi: f64) -> f64 {
    if !midi.is_finite() || midi >= MIN_AUX_CHORD_MIDI {
        return midi;
    }
    let octaves = libm::ceil((MIN_AUX_CHORD_MIDI - midi) / SEMITONES_PER_OCTAVE);
    let lifted = midi + octaves * SEMITONES_PER_OCTAVE;
    if lifted < MIN_AUX_CHORD_MIDI {
        lifted + SEMITONES_PER_OCTAVE
    } else {
        lifted
    }
}

#[must_use]
fn extract_polyrhythm_layers(item: &RuntimeValue) -> Option<&[RuntimeValue]> {
    let mut cur = item;
    loop {
        match cur {
            RuntimeValue::ParamLocked { base, params } => {
                if params.contains_key("polyrhythm_layers")
                    && let RuntimeValue::Array(layers) = base.as_ref()
                {
                    return Some(layers.as_slice());
                }
                cur = base.as_ref();
            }
            RuntimeValue::Array(elems) if elems.len() == 1 => {
                cur = &elems[0];
            }
            _ => return None,
        }
    }
}

fn push_single_resample_note(
    graph: &mut crate::types::CompiledGraph,
    root_gen: &str,
    time_in_beats: f64,
    midi: f64,
    dur_beats: f64,
    vel: f64,
) {
    let params = HashMap::from([
        (PARAM_NOTE.to_string(), serde_json::Value::from(midi)),
        (
            PARAM_DURATION_BEATS.to_string(),
            serde_json::Value::from(dur_beats),
        ),
        (PARAM_VELOCITY.to_string(), serde_json::Value::from(vel)),
    ]);
    graph.events.push(ScheduledEvent {
        time_in_beats,
        target_id: root_gen.to_string(),
        event_type: EVENT_NOTE_ON.to_string(),
        params,
        source_spans: Vec::new(),
    });
}

impl Evaluator {
    pub(super) fn inject_resample_trigger_events(
        &mut self,
        target_graph: &mut crate::types::CompiledGraph,
        target_id: &str,
        root_gen: &str,
        dur_beats: f64,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) {
        if let Some(chord_expr) = named_args.and_then(|n| n.get("chord")) {
            let val = self.eval_expression(chord_expr, env);
            let info = Self::extract_resample_step_info(&val, &self.root, &self.scale);
            if !info.pitches.is_empty() {
                let arr = info
                    .pitches
                    .into_iter()
                    .map(serde_json::Value::from)
                    .collect();
                let vel = info.vel_lock.unwrap_or(DEFAULT_RESAMPLE_VEL);
                let params = HashMap::from([
                    ("notes".to_string(), serde_json::Value::Array(arr)),
                    (
                        PARAM_DURATION_BEATS.to_string(),
                        serde_json::Value::from(dur_beats),
                    ),
                    (PARAM_VELOCITY.to_string(), serde_json::Value::from(vel)),
                ]);
                target_graph.events.push(ScheduledEvent {
                    time_in_beats: ZERO_BEAT,
                    target_id: root_gen.to_string(),
                    event_type: EVENT_PLAY_CHORD.to_string(),
                    params,
                    source_spans: Vec::new(),
                });
                return;
            }
        }

        if let Some(notes_expr) = named_args.and_then(|n| {
            n.get("notes")
                .or_else(|| n.get("melody"))
                .or_else(|| n.get("pattern"))
        }) {
            let val = self.eval_seq_pattern_expr(notes_expr, env);
            if let RuntimeValue::Array(items) = val
                && !items.is_empty()
                && self.schedule_resample_notes_array(target_graph, root_gen, dur_beats, &items)
            {
                return;
            }
        }

        if let Some(note_expr) = named_args.and_then(|n| n.get("note")) {
            let val = self.eval_expression(note_expr, env);
            let info = Self::extract_resample_step_info(&val, &self.root, &self.scale);
            let midi = info
                .pitches
                .first()
                .copied()
                .unwrap_or(DEFAULT_MIDDLE_C_MIDI);
            push_single_resample_note(
                target_graph,
                root_gen,
                ZERO_BEAT,
                midi,
                dur_beats,
                info.vel_lock.unwrap_or(DEFAULT_RESAMPLE_VEL),
            );
            return;
        }

        Self::inject_default_resample_trigger_if_idle(target_graph, target_id, root_gen, dur_beats);
    }

    fn inject_default_resample_trigger_if_idle(
        target_graph: &mut crate::types::CompiledGraph,
        target_id: &str,
        root_gen: &str,
        dur_beats: f64,
    ) {
        let has_trigger = target_graph.events.iter().any(|e| {
            (e.target_id == target_id || e.target_id == root_gen)
                && matches!(e.event_type.as_str(), EVENT_NOTE_ON | EVENT_PLAY_CHORD)
        });
        if has_trigger {
            return;
        }
        let (is_voice, slice_count, base_midi) =
            target_graph
                .nodes
                .get(root_gen)
                .map_or((false, 1usize, DEFAULT_MIDDLE_C_MIDI), |n| {
                    let is_v = n
                        .params
                        .get("voice_syllables")
                        .and_then(serde_json::Value::as_bool)
                        .is_some_and(|flag| flag);
                    let sc = n
                        .params
                        .get(crate::types::constants::PARAM_SLICE_COUNT)
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(1) as usize;
                    let bm = n
                        .params
                        .get("voice_base_midi")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(DEFAULT_MIDDLE_C_MIDI);
                    (is_v, sc.max(1), bm)
                });

        if is_voice && slice_count > 1 {
            let step_dur = dur_beats / (slice_count as f64);
            for i in 0..slice_count {
                push_single_resample_note(
                    target_graph,
                    root_gen,
                    (i as f64) * step_dur,
                    base_midi,
                    step_dur,
                    DEFAULT_RESAMPLE_VEL,
                );
            }
        } else {
            push_single_resample_note(
                target_graph,
                root_gen,
                ZERO_BEAT,
                base_midi,
                dur_beats,
                DEFAULT_RESAMPLE_VEL,
            );
        }
    }

    pub(super) fn inject_idle_aux_carrier_triggers(
        &mut self,
        target_graph: &mut crate::types::CompiledGraph,
        dur_beats: f64,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) {
        let mut aux_roots: Vec<String> = Vec::new();
        for conn in &target_graph.connections {
            if !conn.is_modulation
                && matches!(conn.target_param.as_deref(), Some("carrier" | "modulator"))
            {
                let aux_root = routing_graph::find_root_generator(
                    &conn.source_id,
                    &target_graph.nodes,
                    &target_graph.connections,
                );
                if !aux_roots.contains(&aux_root) {
                    aux_roots.push(aux_root);
                }
            }
        }
        if aux_roots.is_empty() {
            return;
        }
        let chord_notes = self.resolve_aux_carrier_chord_notes(named_args, env);
        for aux_root in aux_roots {
            self.ensure_graph_voice_sample_materialized(target_graph, &aux_root);
            let has_events = target_graph.events.iter().any(|e| {
                e.target_id == aux_root
                    && matches!(e.event_type.as_str(), EVENT_NOTE_ON | EVENT_PLAY_CHORD)
            });
            if has_events {
                continue;
            }
            let Some(node) = target_graph.nodes.get(&aux_root) else {
                continue;
            };
            if !routing_graph::is_generator_module(&node.module_type) {
                continue;
            }
            let mut params = HashMap::from([
                (
                    PARAM_DURATION_BEATS.to_string(),
                    serde_json::Value::from(dur_beats),
                ),
                (
                    PARAM_VELOCITY.to_string(),
                    serde_json::Value::from(AUX_CARRIER_VEL),
                ),
            ]);
            if node.module_type == crate::evaluator::constants::MODULE_POLY_SYNTH {
                let notes_json: Vec<serde_json::Value> = chord_notes
                    .iter()
                    .copied()
                    .map(serde_json::Value::from)
                    .collect();
                params.insert("notes".to_string(), serde_json::Value::Array(notes_json));
                target_graph.events.push(ScheduledEvent {
                    time_in_beats: ZERO_BEAT,
                    target_id: aux_root,
                    event_type: EVENT_PLAY_CHORD.to_string(),
                    params,
                    source_spans: Vec::new(),
                });
            } else {
                params.insert(
                    PARAM_NOTE.to_string(),
                    serde_json::Value::from(chord_notes[0]),
                );
                target_graph.events.push(ScheduledEvent {
                    time_in_beats: ZERO_BEAT,
                    target_id: aux_root,
                    event_type: EVENT_NOTE_ON.to_string(),
                    params,
                    source_spans: Vec::new(),
                });
            }
        }
    }

    fn resolve_aux_carrier_chord_notes(
        &mut self,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Vec<f64> {
        let mut chord_notes: Vec<f64> = Vec::new();
        if let Some(chord_expr) = named_args.and_then(|n| n.get("chord")) {
            let val = self.eval_expression(chord_expr, env);
            match val {
                RuntimeValue::Array(items) => {
                    for it in items {
                        let m = match it {
                            RuntimeValue::Number(n) => n,
                            RuntimeValue::Str(ref s) => parse_note(s).map_or(ZERO_BEAT, |n| n.midi),
                            _ => ZERO_BEAT,
                        };
                        if m > ZERO_BEAT {
                            chord_notes.push(m);
                        }
                    }
                }
                RuntimeValue::Str(ref s) => {
                    chord_notes.extend(resolve_chord_notes(s, &self.root, &self.scale));
                }
                RuntimeValue::Number(m) if m > ZERO_BEAT => chord_notes.push(m),
                _ => {}
            }
        }
        if chord_notes.is_empty() {
            let tonic_sym = if self.scale.to_ascii_lowercase().contains("min") {
                "i"
            } else {
                "I"
            };
            chord_notes = resolve_chord_notes(tonic_sym, &self.root, &self.scale);
        }
        if chord_notes.is_empty() {
            let base = parse_note(&self.root)
                .map_or(FALLBACK_ROOT_MIDI, |n| n.midi)
                .clamp(MIN_FALLBACK_ROOT_MIDI, MAX_FALLBACK_ROOT_MIDI);
            chord_notes = alloc::vec![
                base,
                base + MINOR_THIRD_SEMITONES,
                base + PERFECT_FIFTH_SEMITONES
            ];
        }
        for m in &mut chord_notes {
            *m = lift_midi_note_to_min_c3(*m);
        }
        chord_notes
    }

    #[must_use]
    fn extract_resample_step_info(
        item: &RuntimeValue,
        root: &str,
        scale: &str,
    ) -> ResampleStepInfo {
        let (mut cur, mut dur_lock, mut step_span_lock, mut vel_lock) = (item, None, None, None);
        while let RuntimeValue::ParamLocked { base, params } = cur {
            dur_lock = dur_lock.or_else(|| {
                params
                    .get("duration")
                    .or_else(|| params.get("dur"))
                    .map(RuntimeValue::as_f64)
            });
            step_span_lock =
                step_span_lock.or_else(|| params.get("step_span").map(RuntimeValue::as_f64));
            vel_lock = vel_lock.or_else(|| {
                params
                    .get("velocity")
                    .or_else(|| params.get("vel"))
                    .map(RuntimeValue::as_f64)
            });
            cur = base.as_ref();
        }
        if extract_polyrhythm_layers(item).is_some() {
            return ResampleStepInfo {
                pitches: Vec::new(),
                is_tie: false,
                dur_lock,
                step_span_lock,
                vel_lock,
            };
        }
        let (mut pitches, mut is_tie) = (Vec::new(), false);
        match cur {
            RuntimeValue::Number(n) if *n > ZERO_BEAT => pitches.push(*n),
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) if matches!(s.trim(), "~" | "-") => {
                is_tie = true;
            }
            RuntimeValue::Str(s)
                if !matches!(s.as_str(), "_" | "." | "rest") && !s.starts_with('_') =>
            {
                if let Some(info) = parse_note(s) {
                    pitches.push(info.midi);
                } else {
                    pitches.extend(resolve_chord_notes(s, root, scale));
                }
            }
            RuntimeValue::Array(sub) => {
                let mut all_ties = !sub.is_empty();
                for sub_it in sub {
                    let sub_info = Self::extract_resample_step_info(sub_it, root, scale);
                    all_ties &= sub_info.is_tie && sub_info.pitches.is_empty();
                    pitches.extend(sub_info.pitches);
                }
                if all_ties {
                    is_tie = true;
                }
            }
            _ => {}
        }
        ResampleStepInfo {
            pitches,
            is_tie,
            dur_lock,
            step_span_lock,
            vel_lock,
        }
    }

    #[must_use]
    fn flatten_resample_glyph_repeats(items: &[RuntimeValue]) -> Vec<&RuntimeValue> {
        let mut out = Vec::with_capacity(items.len());
        for it in items {
            if extract_polyrhythm_layers(it).is_none()
                && let RuntimeValue::Array(sub) = it
                && !sub.is_empty()
                && sub.iter().all(|el| {
                    let mut cur = el;
                    while let RuntimeValue::ParamLocked { base, .. } = cur {
                        cur = base.as_ref();
                    }
                    matches!(
                        cur,
                        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s)
                            if matches!(s.trim(), "~" | "-" | "_" | "." | "rest")
                    )
                })
            {
                out.extend(sub.iter());
            } else {
                out.push(it);
            }
        }
        out
    }

    fn schedule_resample_notes_array(
        &self,
        target_graph: &mut crate::types::CompiledGraph,
        root_gen: &str,
        dur_beats: f64,
        items: &[RuntimeValue],
    ) -> bool {
        let events_start = target_graph.events.len();
        let scheduled = self.schedule_resample_notes_array_window(
            target_graph,
            root_gen,
            ZERO_BEAT,
            dur_beats,
            items,
        );
        if scheduled {
            target_graph.events[events_start..]
                .sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
        }
        scheduled
    }

    fn schedule_resample_notes_array_window(
        &self,
        target_graph: &mut crate::types::CompiledGraph,
        root_gen: &str,
        start_beat: f64,
        window_dur_beats: f64,
        items: &[RuntimeValue],
    ) -> bool {
        let flat_items = Self::flatten_resample_glyph_repeats(items);
        let steps: Vec<(&RuntimeValue, ResampleStepInfo)> = flat_items
            .into_iter()
            .map(|it| {
                (
                    it,
                    Self::extract_resample_step_info(it, &self.root, &self.scale),
                )
            })
            .collect();
        let total_units: f64 = steps
            .iter()
            .map(|(_, s)| s.step_span_lock.unwrap_or(DEFAULT_SPAN).max(MIN_STEP_SPAN))
            .sum();
        let unit_beats = window_dur_beats / total_units.max(MIN_STEP_SPAN);
        let (mut cursor_beats, mut last_idx, mut scheduled_any) =
            (start_beat, None::<usize>, false);

        for (raw_item, step) in steps {
            let span_beats = step
                .step_span_lock
                .unwrap_or(DEFAULT_SPAN)
                .max(MIN_STEP_SPAN)
                * unit_beats;
            if let Some(layers) = extract_polyrhythm_layers(raw_item) {
                for layer in layers {
                    if let RuntimeValue::Array(layer_items) = layer
                        && !layer_items.is_empty()
                    {
                        scheduled_any |= self.schedule_resample_notes_array_window(
                            target_graph,
                            root_gen,
                            cursor_beats,
                            span_beats,
                            layer_items,
                        );
                    }
                }
                last_idx = None;
            } else if step.is_tie {
                if let Some(prev_ev) = last_idx.and_then(|i| target_graph.events.get_mut(i))
                    && let Some(prev_d) = prev_ev
                        .params
                        .get(PARAM_DURATION_BEATS)
                        .and_then(serde_json::Value::as_f64)
                {
                    prev_ev.params.insert(
                        PARAM_DURATION_BEATS.to_string(),
                        serde_json::Value::from(prev_d + span_beats),
                    );
                }
            } else if !step.pitches.is_empty() {
                last_idx = Some(Self::push_resample_step_event(
                    target_graph,
                    root_gen,
                    cursor_beats,
                    span_beats,
                    unit_beats,
                    step,
                ));
                scheduled_any = true;
            } else {
                last_idx = None;
            }
            cursor_beats += span_beats;
        }
        scheduled_any
    }

    fn push_resample_step_event(
        target_graph: &mut crate::types::CompiledGraph,
        root_gen: &str,
        cursor_beats: f64,
        span_beats: f64,
        unit_beats: f64,
        step: ResampleStepInfo,
    ) -> usize {
        let scale_grid = step.step_span_lock.is_some();
        let ev_dur = step
            .dur_lock
            .map_or(span_beats, |d| if scale_grid { d * unit_beats } else { d })
            .max(MIN_DUR_BEATS);
        let vel = step
            .vel_lock
            .unwrap_or(DEFAULT_RESAMPLE_VEL)
            .clamp(MIN_VEL, MAX_VEL);
        let mut params = HashMap::from([
            (
                PARAM_DURATION_BEATS.to_string(),
                serde_json::Value::from(ev_dur),
            ),
            (PARAM_VELOCITY.to_string(), serde_json::Value::from(vel)),
        ]);
        let ev_type = if let [midi] = step.pitches.as_slice() {
            params.insert(PARAM_NOTE.to_string(), serde_json::Value::from(*midi));
            EVENT_NOTE_ON
        } else {
            let arr = step
                .pitches
                .into_iter()
                .map(serde_json::Value::from)
                .collect();
            params.insert("notes".to_string(), serde_json::Value::Array(arr));
            EVENT_PLAY_CHORD
        };
        let idx = target_graph.events.len();
        target_graph.events.push(ScheduledEvent {
            time_in_beats: cursor_beats,
            target_id: root_gen.to_string(),
            event_type: ev_type.to_string(),
            params,
            source_spans: Vec::new(),
        });
        idx
    }
}

#[cfg(test)]
mod tests {
    use super::lift_midi_note_to_min_c3;

    #[test]
    fn lift_midi_note_to_min_c3_shifts_sub_c3_pitches_by_integer_octaves() {
        assert_eq!(lift_midi_note_to_min_c3(24.0), 48.0);
        assert_eq!(lift_midi_note_to_min_c3(35.5), 59.5);
        assert_eq!(lift_midi_note_to_min_c3(36.0), 48.0);
        assert_eq!(lift_midi_note_to_min_c3(47.5), 59.5);
        assert_eq!(lift_midi_note_to_min_c3(47.99), 59.99);
        assert!(lift_midi_note_to_min_c3(f64::from_bits(48.0_f64.to_bits() - 1)) >= 48.0);
        assert_eq!(lift_midi_note_to_min_c3(48.0), 48.0);
        assert_eq!(lift_midi_note_to_min_c3(60.0), 60.0);
    }

    #[test]
    fn lift_midi_note_to_min_c3_preserves_non_finite_inputs() {
        assert!(lift_midi_note_to_min_c3(f64::NAN).is_nan());
        assert_eq!(lift_midi_note_to_min_c3(f64::INFINITY), f64::INFINITY);
        assert_eq!(
            lift_midi_note_to_min_c3(f64::NEG_INFINITY),
            f64::NEG_INFINITY
        );
    }
}
