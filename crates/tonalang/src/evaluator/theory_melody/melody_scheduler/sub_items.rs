//! Subdivided pattern-group scheduler (`[[C4 ~/2 _/2] [G4 +2/2 _/2]]`) supporting
//! proportional `step_span` weights, `~` ties, `_` rests, and melodic relative-walk cursors.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use super::{
    DEFAULT_NOTE_GATE, EVENT_NOTE_ON, PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_RELATIVE_CHROMATIC,
    PARAM_RELATIVE_STEP, PARAM_STEP_SPAN, PARAM_VELOCITY, Rng, RuntimeValue, ScheduledEvent,
    StepPlacement, lock_velocity, parse_note, resolve_locked_melody_note_dur,
    runtime_step_length_spec, step_by_scale_degrees,
};

const MIN_SUB_WEIGHT: f64 = 1.0e-6;
const MIN_AUDIBLE_MIDI: f64 = 12.0;
const CHROMATIC_FLAG_THRESHOLD: f64 = 0.5;
const SLIDE_ONSET_FRAC: f64 = 0.45;
const SLIDE_DUR_FRAC: f64 = 0.55;
const SLIDE_VEL_SCALE: f64 = 0.95;

pub(super) struct SubGroupContext<'a> {
    pub(super) target_id: &'a str,
    pub(super) call_velocity: (f64, bool),
    pub(super) step_gate: f64,
    pub(super) root: &'a str,
    pub(super) scale: &'a str,
    pub(super) root_midi: f64,
    pub(super) placement: StepPlacement,
}

enum ResolvedSubItem {
    Rest,
    Single {
        midi: f64,
        dur: f64,
        vel: f64,
        slide_target: Option<f64>,
        locks: HashMap<String, serde_json::Value>,
    },
    Chord {
        notes: Vec<(f64, Option<f64>, HashMap<String, serde_json::Value>)>,
        dur: f64,
        vel: f64,
        locks: HashMap<String, serde_json::Value>,
    },
    Nested(Vec<RuntimeValue>),
}

#[must_use]
fn is_tie_runtime_item(mut item: &RuntimeValue) -> bool {
    while let RuntimeValue::ParamLocked { base, .. } = item {
        item = base.as_ref();
    }
    matches!(item, RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) if matches!(s.trim(), "~" | "-"))
}

fn extend_tied_indices(last_indices: &[usize], extra_beats: f64, events: &mut [ScheduledEvent]) {
    for &idx in last_indices {
        if let Some(ev) = events.get_mut(idx)
            && let Some(dur) = ev.params.get_mut(PARAM_DURATION_BEATS)
        {
            let extended = dur.as_f64().unwrap_or(0.0) + extra_beats;
            *dur = serde_json::Value::from(extended);
        }
    }
}

fn extract_normalized_locks(
    params: &HashMap<String, RuntimeValue>,
) -> HashMap<String, serde_json::Value> {
    let mut out = HashMap::new();
    for (k, v) in params {
        if matches!(
            k.as_str(),
            "chord_cluster"
                | "velocity"
                | "vel"
                | "vol"
                | "duration"
                | "dur"
                | "gate"
                | PARAM_STEP_SPAN
                | PARAM_RELATIVE_STEP
                | PARAM_RELATIVE_CHROMATIC
        ) {
            continue;
        }
        let (norm_k, norm_v) = crate::evaluator::Evaluator::normalize_param_lock_entry(k, v);
        out.insert(norm_k.clone(), norm_v);
        if norm_k != *k {
            out.insert(k.clone(), v.to_json_val());
        }
    }
    out
}

fn resolve_chord_cluster_items(
    items: &[RuntimeValue],
    rng: &mut Rng,
) -> Vec<(f64, Option<f64>, HashMap<String, serde_json::Value>)> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            RuntimeValue::ParamLocked { base, params } => {
                let mat = if params.values().any(RuntimeValue::is_per_trigger_lock) {
                    RuntimeValue::materialize_step_lock_map(params, rng)
                } else {
                    params.clone()
                };
                let locks = extract_normalized_locks(&mat);
                match base.as_ref() {
                    RuntimeValue::Number(n) if *n >= MIN_AUDIBLE_MIDI => {
                        out.push((*n, None, locks));
                    }
                    RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                        if let Some(info) = parse_note(s) {
                            out.push((info.midi, info.slide_target, locks));
                        }
                    }
                    _ => {}
                }
            }
            RuntimeValue::Number(n) if *n >= MIN_AUDIBLE_MIDI => {
                out.push((*n, None, HashMap::new()));
            }
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                if let Some(info) = parse_note(s) {
                    out.push((info.midi, info.slide_target, HashMap::new()));
                }
            }
            _ => {}
        }
    }
    out
}

fn resolve_bare_sub_base(
    base: &RuntimeValue,
    ctx: &SubGroupContext<'_>,
    sub_dur: f64,
    locked_dur: f64,
    vel: f64,
    cursor: Option<f64>,
    mut locks: HashMap<String, serde_json::Value>,
) -> ResolvedSubItem {
    match base {
        RuntimeValue::RelativeStep { chromatic, delta } => {
            let base_m = cursor.unwrap_or(ctx.root_midi);
            let midi = if *chromatic {
                base_m + delta
            } else {
                step_by_scale_degrees(base_m, *delta as i32, ctx.root, ctx.scale)
            };
            ResolvedSubItem::Single {
                midi,
                dur: locked_dur,
                vel,
                slide_target: None,
                locks,
            }
        }
        RuntimeValue::Number(num) => {
            if *num < MIN_AUDIBLE_MIDI {
                ResolvedSubItem::Rest
            } else {
                ResolvedSubItem::Single {
                    midi: *num,
                    dur: locked_dur,
                    vel,
                    slide_target: None,
                    locks,
                }
            }
        }
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            let trimmed = s.trim();
            if matches!(trimmed, "_" | "rest" | "." | "~" | "-") {
                ResolvedSubItem::Rest
            } else if let Some(info) = parse_note(s) {
                ResolvedSubItem::Single {
                    midi: info.midi,
                    dur: locked_dur,
                    vel,
                    slide_target: info.slide_target,
                    locks,
                }
            } else if crate::theory::is_chord_symbol(trimmed) {
                let notes: Vec<_> =
                    crate::theory::resolve_chord_notes(trimmed, ctx.root, ctx.scale)
                        .into_iter()
                        .map(|m| (m, None, HashMap::new()))
                        .collect();
                if notes.is_empty() {
                    ResolvedSubItem::Rest
                } else {
                    ResolvedSubItem::Chord {
                        notes,
                        dur: locked_dur,
                        vel,
                        locks,
                    }
                }
            } else {
                ResolvedSubItem::Rest
            }
        }
        RuntimeValue::SliceTransform {
            index,
            pitch_shift,
            reverse,
            duration: _,
            velocity: sv,
        } => {
            if let Some(p) = pitch_shift {
                locks.insert("pitch_shift".to_string(), serde_json::Value::from(*p));
            }
            locks.insert("reverse".to_string(), serde_json::Value::from(*reverse));
            locks.insert("slice_index".to_string(), serde_json::Value::from(*index));
            let eff_dur = if locked_dur > 0.0 {
                locked_dur
            } else {
                sub_dur * DEFAULT_NOTE_GATE
            };
            ResolvedSubItem::Single {
                midi: *index as f64,
                dur: eff_dur,
                vel: sv.unwrap_or(vel),
                slide_target: None,
                locks,
            }
        }
        RuntimeValue::Array(nested) => ResolvedSubItem::Nested(nested.clone()),
        _ => ResolvedSubItem::Rest,
    }
}

fn resolve_sub_item(
    sub_item: &RuntimeValue,
    ctx: &SubGroupContext<'_>,
    sub_dur: f64,
    cursor: Option<f64>,
    rng: &mut Rng,
) -> ResolvedSubItem {
    let base_vel = ctx.call_velocity.0;
    let default_dur = sub_dur * ctx.step_gate;
    let RuntimeValue::ParamLocked { base, params } = sub_item else {
        return resolve_bare_sub_base(
            sub_item,
            ctx,
            sub_dur,
            default_dur,
            base_vel,
            cursor,
            HashMap::new(),
        );
    };
    let mut merged = params.clone();
    let mut unwrapped: &RuntimeValue = base;
    while let RuntimeValue::ParamLocked {
        base: inner_b,
        params: inner_p,
    } = unwrapped
    {
        for (k, v) in inner_p {
            merged.entry(k.clone()).or_insert_with(|| v.clone());
        }
        unwrapped = inner_b;
    }
    if merged.values().any(RuntimeValue::is_per_trigger_lock) {
        merged = RuntimeValue::materialize_step_lock_map(&merged, rng);
    }
    let locks = extract_normalized_locks(&merged);
    let locked_dur = resolve_locked_melody_note_dur(&merged, sub_dur, ctx.step_gate);
    let eff_vel = lock_velocity(&merged, ctx.call_velocity).unwrap_or(base_vel);

    if let Some(rel_delta) = merged.get(PARAM_RELATIVE_STEP).map(RuntimeValue::as_f64) {
        let chromatic = merged
            .get(PARAM_RELATIVE_CHROMATIC)
            .is_some_and(|v| v.as_f64() > CHROMATIC_FLAG_THRESHOLD);
        let base_m = cursor.unwrap_or(ctx.root_midi);
        let midi = if chromatic {
            base_m + rel_delta
        } else {
            step_by_scale_degrees(base_m, rel_delta as i32, ctx.root, ctx.scale)
        };
        return ResolvedSubItem::Single {
            midi,
            dur: locked_dur,
            vel: eff_vel,
            slide_target: None,
            locks,
        };
    }
    if let RuntimeValue::Array(items) = unwrapped {
        if merged.contains_key("chord_cluster") {
            let notes = resolve_chord_cluster_items(items, rng);
            return if notes.is_empty() {
                ResolvedSubItem::Rest
            } else {
                ResolvedSubItem::Chord {
                    notes,
                    dur: locked_dur,
                    vel: eff_vel,
                    locks,
                }
            };
        }
        return ResolvedSubItem::Nested(items.clone());
    }
    resolve_bare_sub_base(unwrapped, ctx, sub_dur, locked_dur, eff_vel, cursor, locks)
}

fn push_sub_note_and_slide(
    target_id: &str,
    event_time: f64,
    sub_dur: f64,
    (midi, note_dur, vel, slide_target): (f64, f64, f64, Option<f64>),
    mut params: HashMap<String, serde_json::Value>,
    events: &mut Vec<ScheduledEvent>,
) -> usize {
    params.insert(PARAM_NOTE.to_string(), serde_json::Value::from(midi));
    params.insert(
        PARAM_DURATION_BEATS.to_string(),
        serde_json::Value::from(note_dur),
    );
    params.insert(PARAM_VELOCITY.to_string(), serde_json::Value::from(vel));
    params.insert(
        "slide".to_string(),
        serde_json::Value::from(slide_target.is_some()),
    );
    if let Some(tgt) = slide_target {
        params.insert("target_note".to_string(), serde_json::Value::from(tgt));
    }
    params.insert("accent".to_string(), serde_json::Value::from(false));
    events.push(ScheduledEvent {
        time_in_beats: event_time,
        target_id: target_id.to_string(),
        event_type: EVENT_NOTE_ON.to_string(),
        params,
        source_spans: Vec::new(),
    });
    let idx = events.len() - 1;
    if let Some(target_note) = slide_target {
        let slide_time = event_time + sub_dur * SLIDE_ONSET_FRAC;
        let slide_dur = sub_dur * SLIDE_DUR_FRAC;
        let mut slide_params = HashMap::new();
        slide_params.insert("from".to_string(), serde_json::Value::from(midi));
        slide_params.insert("from_note".to_string(), serde_json::Value::from(midi));
        slide_params.insert(PARAM_NOTE.to_string(), serde_json::Value::from(target_note));
        slide_params.insert(
            PARAM_DURATION_BEATS.to_string(),
            serde_json::Value::from(slide_dur),
        );
        slide_params.insert(
            PARAM_VELOCITY.to_string(),
            serde_json::Value::from(vel * SLIDE_VEL_SCALE),
        );
        slide_params.insert(
            "glide_start_beat".to_string(),
            serde_json::Value::from(event_time),
        );
        events.push(ScheduledEvent {
            time_in_beats: slide_time,
            target_id: target_id.to_string(),
            event_type: crate::types::constants::EVENT_NOTE_GLIDE.to_string(),
            params: slide_params,
            source_spans: Vec::new(),
        });
    }
    idx
}

pub(super) fn schedule_sub_items(
    ctx: SubGroupContext<'_>,
    sub_items: &[RuntimeValue],
    cursor: &mut Option<f64>,
    last_indices: &mut Vec<usize>,
    rng: &mut Rng,
    events: &mut Vec<ScheduledEvent>,
) {
    if sub_items.is_empty() {
        return;
    }
    let unit_grid = ctx.placement.grid_step_dur.max(MIN_SUB_WEIGHT);
    let scale_factor = ctx.placement.time_scale.max(MIN_SUB_WEIGHT);
    let weights: Vec<f64> = sub_items
        .iter()
        .map(|it| {
            runtime_step_length_spec(it)
                .to_beats(unit_grid, scale_factor)
                .max(MIN_SUB_WEIGHT)
        })
        .collect();
    let sum_w = weights.iter().sum::<f64>().max(MIN_SUB_WEIGHT);
    let end_limit = ctx.placement.loop_offset + ctx.placement.duration_beats;
    let mut sub_offset = 0.0_f64;

    for (idx, raw_sub) in sub_items.iter().enumerate() {
        let sub_dur = (weights[idx] / sum_w) * ctx.placement.item_step_dur;
        let cur_offset = sub_offset;
        sub_offset += sub_dur;

        let rolled = if let RuntimeValue::Stochastic {
            options,
            weights: opt_w,
            probability,
        } = raw_sub
        {
            if options.is_empty() || !rng.gen_bool(*probability) {
                last_indices.clear();
                continue;
            }
            let pick = rng.sample_weighted_index(opt_w.as_deref(), options.len());
            Some(options[pick].clone())
        } else {
            None
        };
        let sub_item = rolled.as_ref().unwrap_or(raw_sub);
        if is_tie_runtime_item(sub_item) {
            extend_tied_indices(last_indices, sub_dur, events);
            continue;
        }

        let event_time = ctx.placement.rep_offset + ctx.placement.step_base + cur_offset;
        match resolve_sub_item(sub_item, &ctx, sub_dur, *cursor, rng) {
            ResolvedSubItem::Rest => last_indices.clear(),
            ResolvedSubItem::Single {
                midi,
                dur,
                vel,
                slide_target,
                locks,
            } => {
                *cursor = Some(midi);
                last_indices.clear();
                if event_time < end_limit {
                    let pushed = push_sub_note_and_slide(
                        ctx.target_id,
                        event_time,
                        sub_dur,
                        (midi, dur, vel, slide_target),
                        locks,
                        events,
                    );
                    last_indices.push(pushed);
                }
            }
            ResolvedSubItem::Chord {
                notes,
                dur,
                vel,
                locks,
            } => {
                last_indices.clear();
                if let Some(&(first_midi, _, _)) = notes.first() {
                    *cursor = Some(first_midi);
                }
                if event_time < end_limit {
                    for (midi, slide, item_locks) in notes {
                        let mut merged_locks = locks.clone();
                        merged_locks.extend(item_locks);
                        let pushed = push_sub_note_and_slide(
                            ctx.target_id,
                            event_time,
                            sub_dur,
                            (midi, dur, vel, slide),
                            merged_locks,
                            events,
                        );
                        last_indices.push(pushed);
                    }
                }
            }
            ResolvedSubItem::Nested(nested) => {
                let mut sub_placement = ctx.placement;
                sub_placement.step_base += cur_offset;
                sub_placement.item_step_dur = sub_dur;
                schedule_sub_items(
                    SubGroupContext {
                        placement: sub_placement,
                        ..ctx
                    },
                    &nested,
                    cursor,
                    last_indices,
                    rng,
                    events,
                );
            }
        }
    }
}
