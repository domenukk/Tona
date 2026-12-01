//! Scale quantization, voice leading, conditional step matching, and melody event scheduler.

use super::{
    DEFAULT_NOTE_GATE, EVENT_NOTE_ON, Feel, HashMap, MelodyParams, NoteEvent, PARAM_DURATION_BEATS,
    PARAM_NOTE, PARAM_VELOCITY, RenderSink, Rng, RuntimeValue, ScheduledEvent, StepPlacement,
    ToString, Vec, clamp_humanized_event_time, compute_groove_and_swing_at_offset, get_scale_notes,
    parse_musical_division, parse_note, step_by_scale_degrees,
};
use crate::{
    evaluator::{constants::locked_step_velocity, velocity_overshoot::clamp_note_velocity},
    parser::patterns::{
        PARAM_RELATIVE_CHROMATIC, PARAM_RELATIVE_STEP, PARAM_STEP_SPAN, runtime_step_length_spec,
    },
};

mod sub_items;

const MAJOR_SCALE_SEMITONES: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
const MIN_PHRASE_LEN_BEATS: f64 = 0.001;
const REPEAT_ROUNDING_EPSILON: f64 = 1e-9;

#[must_use]
fn parse_custom_scale_semitones(scale: &str) -> Option<Vec<f64>> {
    let rest = scale.strip_prefix(crate::evaluator::routing_graph::CUSTOM_SCALE_PREFIX)?;
    let mut intervals = Vec::new();
    for tok in rest.split(',') {
        match tok.trim().parse::<f64>() {
            Ok(n) if n.is_finite() => intervals.push(n),
            Ok(_) => return None,
            Err(err) => {
                tracing::debug!(token = tok, error = %err, "Invalid custom scale interval");
                return None;
            }
        }
    }
    (!intervals.is_empty()).then_some(intervals)
}

/// Snaps a MIDI pitch to the nearest tone of `root`/`scale` (SPEC §0.5 `.quantize(#scale)`).
/// On a tie the lower pitch wins for determinism. Returns `base` unchanged if the scale is empty.
#[must_use]
pub fn quantize_to_scale(base: f64, root: &str, scale: &str) -> f64 {
    if let Some(custom_intervals) = parse_custom_scale_semitones(scale) {
        const SEMITONES_PER_OCTAVE: f64 = 12.0;
        let root_midi = parse_note(root).map_or(60.0, |n| n.midi);
        let root_pc = root_midi.rem_euclid(SEMITONES_PER_OCTAVE);
        let mut candidates = Vec::with_capacity(custom_intervals.len() * 12);
        for oct in -1_i32..=10_i32 {
            let oct_base = root_pc + f64::from(oct) * SEMITONES_PER_OCTAVE;
            for &semi in &custom_intervals {
                let m = oct_base + semi;
                if (0.0..=127.0).contains(&m) {
                    candidates.push(m);
                }
            }
        }
        candidates.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
        let mut best = base;
        let mut min_diff = f64::MAX;
        for m in candidates {
            let diff = (m - base).abs();
            if diff < min_diff {
                min_diff = diff;
                best = m;
            }
        }
        return best;
    }
    let scale_notes = get_scale_notes(root, scale, 0, 88);
    let mut best = base;
    let mut min_diff = f64::MAX;
    for m in scale_notes {
        let diff = (m - base).abs();
        if diff < min_diff {
            min_diff = diff;
            best = m;
        }
    }
    best
}

/// Maps scale degree expressions (e.g. 1, "b3", 4, 5, "b7", "#4") to MIDI pitches relative to root & scale.
#[must_use]
pub fn resolve_degree_to_midi(degree_str: &str, root: &str, scale: &str) -> Option<f64> {
    let root_midi = parse_note(root).map_or(60.0, |n| n.midi);
    let trimmed = degree_str.trim();

    let (accidental, rest) = if let Some(stripped) = trimmed.strip_prefix('b') {
        (-1.0, stripped)
    } else if let Some(stripped) = trimmed.strip_prefix('#') {
        (1.0, stripped)
    } else {
        (0.0, trimmed)
    };

    let deg_num = match rest.parse::<usize>() {
        Ok(num) if num > 0 => num,
        Ok(_) => return None,
        Err(err) => {
            tracing::debug!(degree = degree_str, error = %err, "Non-numeric scale degree token");
            return None;
        }
    };
    let deg_0 = deg_num - 1;
    if let Some(custom_intervals) = parse_custom_scale_semitones(scale) {
        let scale_len = custom_intervals.len().max(1);
        let octave = deg_0 / scale_len;
        let scale_idx = deg_0 % scale_len;
        let semitones = custom_intervals.get(scale_idx).copied().unwrap_or(0.0) + accidental;
        return Some(root_midi + (octave as f64 * 12.0) + semitones);
    }
    let intervals = crate::theory::get_scale_intervals(scale);
    let scale_len = intervals.len().max(1);
    let octave = deg_0 / scale_len;
    let scale_idx = deg_0 % scale_len;
    let semitones = if accidental == 0.0 {
        match intervals.get(scale_idx) {
            Some(&semi) => f64::from(semi),
            None => 0.0,
        }
    } else {
        let base_semi = match MAJOR_SCALE_SEMITONES.get(scale_idx % MAJOR_SCALE_SEMITONES.len()) {
            Some(&semi) => f64::from(semi),
            None => 0.0,
        };
        base_semi + accidental
    };
    Some(root_midi + (octave as f64 * 12.0) + semitones)
}

/// Optimizes voice leading across a sequence of chord pitch vectors by minimizing voice travel.
#[must_use]
pub fn optimize_voice_leading(chords: &[Vec<f64>]) -> Vec<Vec<f64>> {
    if chords.is_empty() {
        return Vec::new();
    }
    let mut result = Vec::with_capacity(chords.len());
    result.push(chords[0].clone());

    for k in 1..chords.len() {
        let prev = &result[k - 1];
        let curr = &chords[k];
        if prev.is_empty() || curr.is_empty() {
            result.push(curr.clone());
            continue;
        }

        let prev_mean: f64 = prev.iter().sum::<f64>() / prev.len() as f64;
        let mut lead_chord = curr.clone();

        for note in &mut lead_chord {
            let mut best_pitch = *note;
            let mut min_diff = (best_pitch - prev_mean).abs();

            for shift in [-24.0, -12.0, 12.0, 24.0] {
                let candidate = *note + shift;
                let diff = (candidate - prev_mean).abs();
                if diff < min_diff {
                    min_diff = diff;
                    best_pitch = candidate;
                }
            }
            *note = best_pitch;
        }
        lead_chord.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
        result.push(lead_chord);
    }

    result
}

/// Generates random notes constrained to a musical scale.
#[must_use]
pub fn eval_random_scale_notes(
    root: &str,
    scale: &str,
    octave: i32,
    count: usize,
    rng: &mut Rng,
) -> RuntimeValue {
    let scale_notes = get_scale_notes(root, scale, octave, 14);
    let mut notes = Vec::new();
    for _ in 0..count {
        let idx = rng.gen_range(0, scale_notes.len());
        notes.push(RuntimeValue::Number(scale_notes[idx]));
    }
    RuntimeValue::Array(notes)
}

/// Evaluates whether a conditional step iteration matches the current loop repetition.
#[must_use]
pub fn matches_step_condition(condition: &str, rep: usize, total_reps: usize) -> bool {
    let cond = condition
        .trim()
        .trim_start_matches('#')
        .to_ascii_lowercase();
    match cond.as_str() {
        "1st" | "first" => rep == 0,
        "not_1st" | "not_first" | "!1st" => rep > 0,
        "last" => total_reps > 0 && rep + 1 == total_reps,
        "fill" => (rep + 1).is_multiple_of(4) || (rep + 1 == total_reps && total_reps >= 2),
        "odd" => rep.is_multiple_of(2),
        "even" => !rep.is_multiple_of(2),
        "2nd" => (rep % 4) == 1,
        "3rd" => (rep % 4) == 2,
        "4th" => (rep % 4) == 3,
        _ => {
            if let Some((n_str, m_str)) = cond.split_once('/').or_else(|| cond.split_once("of")) {
                match (n_str.trim().parse::<usize>(), m_str.trim().parse::<usize>()) {
                    (Ok(n), Ok(m)) => m > 0 && (rep % m) + 1 == n,
                    (Err(err), _) | (_, Err(err)) => {
                        tracing::debug!(condition, error = %err, "Unrecognized ratio step condition");
                        true
                    }
                }
            } else {
                true
            }
        }
    }
}

#[inline]
#[must_use]
fn resolve_locked_melody_note_dur(
    params: &HashMap<alloc::string::String, RuntimeValue>,
    item_step_dur: f64,
    step_gate: f64,
) -> f64 {
    let eff_gate = params.get("gate").map_or(step_gate, RuntimeValue::as_f64);
    item_step_dur * eff_gate
}

/// Resolves a melody step's velocity lock (`C4@0.8`, `[C4 E4]@0.6`) against the call velocity
/// with the shared [`locked_step_velocity`] rule (SPEC §5.2), or `None` without a lock.
fn lock_velocity(
    params: &HashMap<String, RuntimeValue>,
    (call_velocity, call_velocity_explicit): (f64, bool),
) -> Option<f64> {
    params
        .get("velocity")
        .or_else(|| params.get("vel"))
        .or_else(|| params.get("vol"))
        .map(|lock| locked_step_velocity(lock.as_f64(), call_velocity, call_velocity_explicit))
}

/// Evaluates melody/notes method on a synth node.
pub fn schedule_melody(
    target_id: &str,
    notes_arr: &[RuntimeValue],
    params: MelodyParams,
    feel: Feel<'_>,
    root: &str,
    scale: &str,
    sink: RenderSink<'_>,
) {
    let MelodyParams {
        raw_step,
        step_override,
        default_gate,
        swing: _,
        humanize: _,
        duration_beats,
        velocity,
        velocity_explicit,
        loop_offset: current_loop_offset,
        time_scale: current_time_scale,
    } = params;
    let call_velocity = (velocity, velocity_explicit);
    let RenderSink {
        rng,
        events,
        max_duration,
    } = sink;
    if notes_arr.is_empty() {
        return;
    }
    let has_polyrhythm_step_dur = notes_arr.first().and_then(|it| {
        if let RuntimeValue::ParamLocked { params, .. } = it {
            params.get("step_dur").map(RuntimeValue::as_f64)
        } else {
            None
        }
    });
    // `step_override` (the `dur:`-without-`step:` auto-spread, cleanup g) supplies the
    // per-step duration directly; otherwise derive it from the musical division `raw_step`.
    let grid_step_dur = has_polyrhythm_step_dur
        .unwrap_or_else(|| step_override.unwrap_or_else(|| parse_musical_division(raw_step)))
        / current_time_scale;
    let item_step_durs: Vec<f64> = notes_arr
        .iter()
        .map(|it| runtime_step_length_spec(it).to_beats(grid_step_dur, current_time_scale))
        .collect();
    let melody_len_beats = item_step_durs.iter().sum::<f64>().max(MIN_PHRASE_LEN_BEATS);
    let repeat_count = (((duration_beats / melody_len_beats) - REPEAT_ROUNDING_EPSILON)
        .ceil()
        .max(1.0)) as usize;
    // SPEC §0.6 relative walk cursor + SPEC §3 tie sustain state. Both persist across repeats so
    // the walk continues seamlessly and a tie at a loop boundary extends the prior note.
    let root_midi = parse_note(root).map_or(60.0, |n| n.midi);
    let mut cursor: Option<f64> = None;
    let mut last_event_indices: Vec<usize> = Vec::new();
    for rep in 0..repeat_count {
        let rep_offset = current_loop_offset + (rep as f64) * melody_len_beats;
        let mut running_offset = 0.0_f64;
        for (i, note_item) in notes_arr.iter().enumerate() {
            let item_step_dur = item_step_durs.get(i).copied().unwrap_or(grid_step_dur);
            let step_base = running_offset;
            running_offset += item_step_dur;
            let placement = StepPlacement {
                note_index: i,
                step_base,
                grid_step_dur,
                item_step_dur,
                time_scale: current_time_scale,
                rep_offset,
                duration_beats,
                loop_offset: current_loop_offset,
            };
            let step_gate = feel
                .gates
                .filter(|g| !g.is_empty())
                .map_or(default_gate, |g| g[i % g.len()]);
            if let RuntimeValue::ParamLocked { params, .. } = note_item
                && let Some(cond_val) = params.get("condition").or_else(|| params.get("cond"))
            {
                let cond_str = cond_val.as_str();
                if !matches_step_condition(&cond_str, rep, repeat_count) {
                    last_event_indices.clear();
                    continue;
                }
            }

            // SPEC §0.6 per-trigger choice: re-roll `choose`/`?p` carriers fresh for this
            // (rep, step) using the seeded RNG. A failed probability roll is a silent step.
            let resolved_stochastic = if let RuntimeValue::Stochastic {
                options,
                weights,
                probability,
            } = note_item
            {
                if options.is_empty() || !rng.gen_bool(*probability) {
                    last_event_indices.clear();
                    continue;
                }
                let idx = rng.sample_weighted_index(weights.as_deref(), options.len());
                Some(options[idx].clone())
            } else {
                None
            };
            let note_item: &RuntimeValue = resolved_stochastic.as_ref().unwrap_or(note_item);

            // SPEC §5.1 tie `~`: sustain all notes of the previous step by `item_step_dur`.
            let mut tie_inner = note_item;
            while let RuntimeValue::ParamLocked { base, .. } = tie_inner {
                tie_inner = base.as_ref();
            }
            if let RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) = tie_inner
                && matches!(s.trim(), "~" | "-")
            {
                for &idx in &last_event_indices {
                    if let Some(ev) = events.get_mut(idx)
                        && let Some(dur) = ev.params.get_mut(PARAM_DURATION_BEATS)
                    {
                        let extended = dur.as_f64().unwrap_or(0.0) + item_step_dur;
                        *dur = serde_json::Value::from(extended);
                    }
                }
                continue;
            }

            let mut locked_params = HashMap::new();
            let (midi, note_dur, custom_offset, note_vel, slide_tgt) = match note_item {
                RuntimeValue::RelativeStep { chromatic, delta } => {
                    // Resolve against the running cursor (SPEC §0.6). Diatonic steps move by
                    // scale degrees; chromatic steps move by semitones.
                    let base = cursor.unwrap_or(root_midi);
                    let midi = if *chromatic {
                        base + delta
                    } else {
                        step_by_scale_degrees(base, *delta as i32, root, scale)
                    };
                    (midi, item_step_dur * step_gate, None, velocity, None)
                }
                RuntimeValue::Number(m) => {
                    if *m <= 0.0 {
                        last_event_indices.clear();
                        continue;
                    }
                    (*m, item_step_dur * step_gate, None, velocity, None)
                }
                RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                    let trimmed = s.trim();
                    if trimmed == "_"
                        || trimmed == "~"
                        || trimmed == "rest"
                        || trimmed == "-"
                        || trimmed == "."
                    {
                        last_event_indices.clear();
                        continue;
                    }
                    if let Some(info) = parse_note(s) {
                        (
                            info.midi,
                            item_step_dur * step_gate,
                            None,
                            velocity,
                            info.slide_target,
                        )
                    } else if crate::theory::is_chord_symbol(trimmed) {
                        let chord_notes = crate::theory::resolve_chord_notes(trimmed, root, scale);
                        if !chord_notes.is_empty() {
                            last_event_indices = schedule_chord_event(
                                target_id,
                                &chord_notes,
                                (item_step_dur * step_gate, call_velocity.0),
                                (placement, feel),
                                &HashMap::new(),
                                rng,
                                events,
                            );
                            continue;
                        }
                        last_event_indices.clear();
                        continue;
                    } else {
                        last_event_indices.clear();
                        continue;
                    }
                }
                RuntimeValue::ParamLocked { base, params } => {
                    let mut merged_params = params.clone();
                    let mut unwrapped_base: &RuntimeValue = base;
                    while let RuntimeValue::ParamLocked {
                        base: inner_base,
                        params: inner_params,
                    } = unwrapped_base
                    {
                        for (k, v) in inner_params {
                            merged_params.entry(k.clone()).or_insert_with(|| v.clone());
                        }
                        unwrapped_base = inner_base;
                    }
                    if merged_params
                        .values()
                        .any(RuntimeValue::is_per_trigger_lock)
                    {
                        merged_params =
                            RuntimeValue::materialize_step_lock_map(&merged_params, rng);
                    }
                    let params = &merged_params;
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
                        let (norm_k, norm_v) =
                            crate::evaluator::Evaluator::normalize_param_lock_entry(k, v);
                        locked_params.insert(norm_k.clone(), norm_v);
                        if norm_k != *k {
                            locked_params.insert(k.clone(), v.to_json_val());
                        }
                    }
                    let locked_dur =
                        resolve_locked_melody_note_dur(params, item_step_dur, step_gate);
                    let (m, d, off, vel, sl) = if let Some(rel_delta) =
                        params.get(PARAM_RELATIVE_STEP).map(RuntimeValue::as_f64)
                    {
                        let chromatic = params
                            .get(PARAM_RELATIVE_CHROMATIC)
                            .is_some_and(|v| v.as_f64() > 0.5);
                        let base_m = cursor.unwrap_or(root_midi);
                        let midi = if chromatic {
                            base_m + rel_delta
                        } else {
                            step_by_scale_degrees(base_m, rel_delta as i32, root, scale)
                        };
                        (midi, locked_dur, None, velocity, None)
                    } else {
                        match unwrapped_base {
                            RuntimeValue::Array(items) => {
                                let vel_val =
                                    lock_velocity(params, call_velocity).unwrap_or(call_velocity.0);
                                last_event_indices = schedule_locked_array_notes(
                                    target_id,
                                    items,
                                    (locked_dur, vel_val),
                                    (placement, feel),
                                    &locked_params,
                                    rng,
                                    events,
                                );
                                continue;
                            }
                            RuntimeValue::RelativeStep { chromatic, delta } => {
                                let base_m = cursor.unwrap_or(root_midi);
                                let midi = if *chromatic {
                                    base_m + delta
                                } else {
                                    step_by_scale_degrees(base_m, *delta as i32, root, scale)
                                };
                                (midi, locked_dur, None, velocity, None)
                            }
                            RuntimeValue::Number(num) => {
                                if *num <= 0.0 {
                                    last_event_indices.clear();
                                    continue;
                                }
                                (*num, locked_dur, None, velocity, None)
                            }
                            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                                let trimmed = s.trim();
                                if let Some(info) = parse_note(s) {
                                    (info.midi, locked_dur, None, velocity, info.slide_target)
                                } else if crate::theory::is_chord_symbol(trimmed) {
                                    let chord_notes =
                                        crate::theory::resolve_chord_notes(trimmed, root, scale);
                                    if !chord_notes.is_empty() {
                                        let vel_val = lock_velocity(params, call_velocity)
                                            .unwrap_or(call_velocity.0);
                                        last_event_indices = schedule_chord_event(
                                            target_id,
                                            &chord_notes,
                                            (locked_dur, vel_val),
                                            (placement, feel),
                                            &locked_params,
                                            rng,
                                            events,
                                        );
                                        continue;
                                    }
                                    last_event_indices.clear();
                                    continue;
                                } else {
                                    last_event_indices.clear();
                                    continue;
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
                                    locked_params
                                        .insert("pitch_shift".to_string(), serde_json::json!(p));
                                }
                                locked_params
                                    .insert("reverse".to_string(), serde_json::json!(reverse));
                                locked_params
                                    .insert("slice_index".to_string(), serde_json::json!(index));
                                let v = sv.unwrap_or(velocity);
                                (*index as f64, locked_dur, None, v, None)
                            }
                            _ => {
                                last_event_indices.clear();
                                continue;
                            }
                        }
                    };
                    let vel = lock_velocity(params, call_velocity).unwrap_or(vel);
                    let off_val = params
                        .get("offset")
                        .or_else(|| params.get("time"))
                        .or_else(|| params.get("arg0"))
                        .map(RuntimeValue::as_f64);
                    let off = off_val.or(off);
                    (m, d, off, vel, sl)
                }
                RuntimeValue::SliceTransform {
                    index,
                    pitch_shift,
                    reverse,
                    duration: _,
                    velocity: sv,
                } => {
                    if let Some(p) = pitch_shift {
                        locked_params.insert("pitch_shift".to_string(), serde_json::json!(p));
                    }
                    locked_params.insert("reverse".to_string(), serde_json::json!(reverse));
                    locked_params.insert("slice_index".to_string(), serde_json::json!(index));
                    let v = sv.unwrap_or(velocity);
                    (*index as f64, item_step_dur * step_gate, None, v, None)
                }
                RuntimeValue::Array(sub_items) => {
                    sub_items::schedule_sub_items(
                        sub_items::SubGroupContext {
                            target_id,
                            call_velocity,
                            step_gate,
                            root,
                            scale,
                            root_midi,
                            placement,
                        },
                        sub_items,
                        &mut cursor,
                        &mut last_event_indices,
                        rng,
                        events,
                    );
                    continue;
                }
                _ => {
                    last_event_indices.clear();
                    continue;
                }
            };
            // Advance the relative-walk cursor to the pitch we are about to play (SPEC §0.6).
            cursor = Some(midi);
            last_event_indices.clear();
            if let Some(idx) = emit_note_event(
                target_id,
                NoteEvent {
                    midi,
                    note_dur,
                    custom_offset,
                    note_vel,
                    slide_tgt,
                },
                &locked_params,
                placement,
                feel,
                rng,
                events,
            ) {
                last_event_indices.push(idx);
            }
        }
    }
    *max_duration = max_duration.max(current_loop_offset + duration_beats);
}

/// Emits a single melody note event (with optional slide) after applying swing, groove, humanize, and timing offsets.
///
/// Returns the index in `events` of the primary note event that was pushed (used for SPEC §3
/// tie sustain), or `None` if the step fell outside the active window and nothing was scheduled.
fn emit_note_event(
    target_id: &str,
    note: NoteEvent,
    locked_params: &HashMap<alloc::string::String, serde_json::Value>,
    placement: StepPlacement,
    feel: Feel<'_>,
    rng: &mut Rng,
    events: &mut Vec<ScheduledEvent>,
) -> Option<usize> {
    let NoteEvent {
        midi,
        note_dur,
        custom_offset,
        note_vel,
        slide_tgt,
    } = note;
    let StepPlacement {
        note_index: i,
        step_base,
        grid_step_dur,
        item_step_dur,
        time_scale,
        rep_offset,
        duration_beats,
        loop_offset: current_loop_offset,
    } = placement;
    let (sw_dt, gr_vel) = compute_groove_and_swing_at_offset(
        step_base,
        grid_step_dur,
        time_scale,
        feel.swing,
        feel.groove,
    );
    let hit_offset = if let Some(off) = custom_offset {
        if off.abs() < grid_step_dur * 2.0 {
            step_base + off
        } else {
            off
        }
    } else if let Some(times) = feel.times {
        times.get(i % times.len()).copied().unwrap_or(step_base)
    } else {
        let mut t = step_base + sw_dt;
        if feel.humanize > 0.0 {
            t += (rng.next_f64() * 2.0 - 1.0) * feel.humanize * 0.02 * grid_step_dur;
        }
        t
    };
    // A per-step `nudge` (in beats) from `.swing(amt)` or `.humanize(...)` shifts the hit offset.
    let nudge = locked_params
        .get("nudge")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0);
    let hit_offset = hit_offset + nudge;

    let step_vel_mult = if let Some(v_arr) = feel.vels.filter(|v| !v.is_empty()) {
        v_arr[i % v_arr.len()] * (0.5 + 0.5 * gr_vel)
    } else {
        gr_vel
    };
    let contoured_vel = note_vel * step_vel_mult;
    let final_vel = if feel.humanize > 0.0 {
        clamp_note_velocity(
            contoured_vel * (1.0 + (rng.next_f64() * 2.0 - 1.0) * feel.humanize * 0.15),
        )
    } else {
        clamp_note_velocity(contoured_vel)
    };

    let raw_event_time = rep_offset + hit_offset;
    let event_time = clamp_humanized_event_time(raw_event_time, current_loop_offset);
    if event_time < current_loop_offset + duration_beats {
        let actual_dur = if slide_tgt.is_some() {
            note_dur.max(item_step_dur * 0.95)
        } else {
            note_dur
        };
        let mut params = HashMap::new();
        params.insert(PARAM_NOTE.to_string(), serde_json::json!(midi));
        params.insert(
            PARAM_DURATION_BEATS.to_string(),
            serde_json::json!(actual_dur),
        );
        params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(final_vel));
        let is_slide = slide_tgt.is_some();
        params.insert("slide".to_string(), serde_json::json!(is_slide));
        if let Some(target_note) = slide_tgt {
            params.insert("target_note".to_string(), serde_json::json!(target_note));
        }
        params.insert("accent".to_string(), serde_json::json!(false));
        for (k, v) in locked_params {
            params.insert(k.clone(), v.clone());
        }

        events.push(ScheduledEvent {
            time_in_beats: event_time,
            target_id: target_id.to_string(),
            event_type: EVENT_NOTE_ON.to_string(),
            params,
            source_spans: alloc::vec::Vec::new(),
        });
        let primary_idx = events.len() - 1;

        if let Some(target_note) = slide_tgt {
            let slide_time = event_time + note_dur * 0.45;
            let slide_dur = note_dur * 0.55;
            if slide_time < current_loop_offset + duration_beats {
                let mut slide_params = HashMap::new();
                slide_params.insert("from".to_string(), serde_json::json!(midi));
                slide_params.insert("from_note".to_string(), serde_json::json!(midi));
                slide_params.insert(PARAM_NOTE.to_string(), serde_json::json!(target_note));
                slide_params.insert(
                    PARAM_DURATION_BEATS.to_string(),
                    serde_json::json!(slide_dur),
                );
                slide_params.insert(
                    PARAM_VELOCITY.to_string(),
                    serde_json::json!(final_vel * 0.95),
                );
                slide_params.insert(
                    "glide_start_beat".to_string(),
                    serde_json::json!(event_time),
                );
                slide_params.insert("slide".to_string(), serde_json::json!(false));
                slide_params.insert("accent".to_string(), serde_json::json!(false));

                events.push(ScheduledEvent {
                    time_in_beats: slide_time,
                    target_id: target_id.to_string(),
                    event_type: crate::types::constants::EVENT_NOTE_GLIDE.to_string(),
                    params: slide_params,
                    source_spans: alloc::vec::Vec::new(),
                });
            }
        }
        Some(primary_idx)
    } else {
        None
    }
}

/// Computes `(hit_offset_beats, groove_velocity_mult)` for chord/array events inside a melody,
/// honoring `swing`, `groove`, `humanize`, `times`, and `.swing()` per-step `"nudge"` locks
/// identically to [`emit_note_event`].
fn compute_step_hit_offset_and_groove_vel(
    placement: StepPlacement,
    feel: Feel<'_>,
    locked_params: &HashMap<alloc::string::String, serde_json::Value>,
    rng: &mut Rng,
) -> (f64, f64) {
    let StepPlacement {
        note_index,
        step_base,
        grid_step_dur,
        time_scale,
        ..
    } = placement;
    let (sw_dt, gr_vel) = compute_groove_and_swing_at_offset(
        step_base,
        grid_step_dur,
        time_scale,
        feel.swing,
        feel.groove,
    );
    let base = if let Some(times) = feel.times {
        times
            .get(note_index % times.len())
            .copied()
            .unwrap_or(step_base)
    } else {
        let mut t = step_base + sw_dt;
        if feel.humanize > 0.0 {
            t += (rng.next_f64() * 2.0 - 1.0) * feel.humanize * 0.02 * grid_step_dur;
        }
        t
    };
    let nudge = locked_params
        .get("nudge")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0);
    (base + nudge, gr_vel)
}

/// Schedules note events for each item in a locked array (polyphonic notes).
fn schedule_locked_array_notes(
    target_id: &str,
    items: &[RuntimeValue],
    (dur_val, vel_val): (f64, f64),
    (placement, feel): (StepPlacement, Feel<'_>),
    locked_params: &HashMap<alloc::string::String, serde_json::Value>,
    rng: &mut Rng,
    events: &mut Vec<ScheduledEvent>,
) -> Vec<usize> {
    let StepPlacement {
        note_index,
        grid_step_dur,
        rep_offset,
        duration_beats,
        loop_offset: current_loop_offset,
        ..
    } = placement;
    let (hit_offset, gr_vel) =
        compute_step_hit_offset_and_groove_vel(placement, feel, locked_params, rng);
    let step_vel_mult = feel
        .vels
        .filter(|v| !v.is_empty())
        .map_or(gr_vel, |v| v[note_index % v.len()] * (0.5 + 0.5 * gr_vel));
    let vel_val = vel_val * step_vel_mult;
    let raw_event_time = rep_offset + hit_offset;
    let event_time = clamp_humanized_event_time(raw_event_time, current_loop_offset);
    let mut indices = Vec::with_capacity(items.len());
    if event_time < current_loop_offset + duration_beats {
        for (chord_idx, item) in items.iter().enumerate() {
            let mut item_locks = HashMap::new();
            let (midi, slide) = match item {
                RuntimeValue::ParamLocked { base, params } => {
                    let materialized;
                    let params = if params.values().any(RuntimeValue::is_per_trigger_lock) {
                        materialized = RuntimeValue::materialize_step_lock_map(params, rng);
                        &materialized
                    } else {
                        params
                    };
                    for (k, v) in params {
                        if k == "chord_cluster" {
                            continue;
                        }
                        let (norm_k, norm_v) =
                            crate::evaluator::Evaluator::normalize_param_lock_entry(k, v);
                        item_locks.insert(norm_k.clone(), norm_v);
                        if norm_k != *k {
                            item_locks.insert(k.clone(), v.to_json_val());
                        }
                    }
                    match &**base {
                        RuntimeValue::Number(num) => (*num, None),
                        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                            if let Some(info) = parse_note(s) {
                                (info.midi, info.slide_target)
                            } else {
                                continue;
                            }
                        }
                        _ => continue,
                    }
                }
                RuntimeValue::Number(num) => (*num, None),
                RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                    if let Some(info) = parse_note(s) {
                        (info.midi, info.slide_target)
                    } else {
                        continue;
                    }
                }
                _ => continue,
            };
            let final_vel = if feel.humanize > 0.0 {
                clamp_note_velocity(
                    vel_val * (1.0 + (rng.next_f64() * 2.0 - 1.0) * feel.humanize * 0.12),
                )
            } else {
                clamp_note_velocity(vel_val)
            };
            let strum_beats = if feel.humanize > 0.0 && items.len() > 1 {
                (chord_idx as f64) * feel.humanize * 0.18 * grid_step_dur.min(0.5)
            } else {
                0.0
            };
            let note_time =
                (event_time + strum_beats).min(current_loop_offset + duration_beats - 1e-4);
            let mut p = HashMap::new();
            p.insert(PARAM_NOTE.to_string(), serde_json::json!(midi));
            p.insert(PARAM_DURATION_BEATS.to_string(), serde_json::json!(dur_val));
            p.insert(PARAM_VELOCITY.to_string(), serde_json::json!(final_vel));
            p.insert("slide".to_string(), serde_json::json!(slide.is_some()));
            if let Some(target_note) = slide {
                p.insert("target_note".to_string(), serde_json::json!(target_note));
            }
            p.insert("accent".to_string(), serde_json::json!(false));
            for (k, v) in locked_params {
                if k != "chord_cluster" {
                    p.insert(k.clone(), v.clone());
                }
            }
            for (k, v) in item_locks {
                p.insert(k, v);
            }
            events.push(ScheduledEvent {
                time_in_beats: note_time,
                target_id: target_id.to_string(),
                event_type: EVENT_NOTE_ON.to_string(),
                params: p,
                source_spans: alloc::vec::Vec::new(),
            });
            indices.push(events.len() - 1);
            if let Some(target_note) = slide {
                let slide_time = note_time + dur_val * 0.45;
                let slide_dur = dur_val * 0.55;
                let mut slide_params = HashMap::new();
                slide_params.insert("from".to_string(), serde_json::json!(midi));
                slide_params.insert("from_note".to_string(), serde_json::json!(midi));
                slide_params.insert(PARAM_NOTE.to_string(), serde_json::json!(target_note));
                slide_params.insert(
                    PARAM_DURATION_BEATS.to_string(),
                    serde_json::json!(slide_dur),
                );
                slide_params.insert(
                    PARAM_VELOCITY.to_string(),
                    serde_json::json!(final_vel * 0.95),
                );
                slide_params.insert("glide_start_beat".to_string(), serde_json::json!(note_time));
                events.push(ScheduledEvent {
                    time_in_beats: slide_time,
                    target_id: target_id.to_string(),
                    event_type: crate::types::constants::EVENT_NOTE_GLIDE.to_string(),
                    params: slide_params,
                    source_spans: alloc::vec::Vec::new(),
                });
            }
        }
    }
    indices
}

/// Emits note events for each note in a chord at the given step position.
fn schedule_chord_event(
    target_id: &str,
    chord_notes: &[f64],
    (dur_val, vel_val): (f64, f64),
    (placement, feel): (StepPlacement, Feel<'_>),
    locked_params: &HashMap<alloc::string::String, serde_json::Value>,
    rng: &mut Rng,
    events: &mut Vec<ScheduledEvent>,
) -> Vec<usize> {
    let StepPlacement {
        note_index,
        grid_step_dur,
        rep_offset,
        duration_beats,
        loop_offset: current_loop_offset,
        ..
    } = placement;
    let (hit_offset, gr_vel) =
        compute_step_hit_offset_and_groove_vel(placement, feel, locked_params, rng);
    let step_vel_mult = feel
        .vels
        .filter(|v| !v.is_empty())
        .map_or(gr_vel, |v| v[note_index % v.len()] * (0.5 + 0.5 * gr_vel));
    let vel_val = vel_val * step_vel_mult;
    let raw_event_time = rep_offset + hit_offset;
    let event_time = clamp_humanized_event_time(raw_event_time, current_loop_offset);
    let mut indices = Vec::with_capacity(chord_notes.len());
    if event_time < current_loop_offset + duration_beats {
        for (chord_idx, chord_m) in chord_notes.iter().enumerate() {
            let final_vel = if feel.humanize > 0.0 {
                clamp_note_velocity(
                    vel_val * (1.0 + (rng.next_f64() * 2.0 - 1.0) * feel.humanize * 0.12),
                )
            } else {
                clamp_note_velocity(vel_val)
            };
            let strum_beats = if feel.humanize > 0.0 && chord_notes.len() > 1 {
                (chord_idx as f64) * feel.humanize * 0.18 * grid_step_dur.min(0.5)
            } else {
                0.0
            };
            let note_time =
                (event_time + strum_beats).min(current_loop_offset + duration_beats - 1e-4);
            let mut p = HashMap::new();
            p.insert(PARAM_NOTE.to_string(), serde_json::json!(*chord_m));
            p.insert(PARAM_DURATION_BEATS.to_string(), serde_json::json!(dur_val));
            p.insert(PARAM_VELOCITY.to_string(), serde_json::json!(final_vel));
            p.insert("slide".to_string(), serde_json::json!(false));
            p.insert("accent".to_string(), serde_json::json!(false));
            for (k, v) in locked_params {
                p.insert(k.clone(), v.clone());
            }
            events.push(ScheduledEvent {
                time_in_beats: note_time,
                target_id: target_id.to_string(),
                event_type: EVENT_NOTE_ON.to_string(),
                params: p,
                source_spans: alloc::vec::Vec::new(),
            });
            indices.push(events.len() - 1);
        }
    }
    indices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_quantize_to_scale_and_degree_resolution() {
        let snapped = quantize_to_scale(61.0, "C4", "major");
        assert!((snapped - 60.0).abs() < 1e-6);

        let deg_midi = resolve_degree_to_midi("5", "C4", "minor").expect("degree 5");
        assert!((deg_midi - 67.0).abs() < 1e-6);
    }

    #[test]
    fn test_matches_step_condition_fill_and_parity() {
        assert!(matches_step_condition("1st", 0, 4));
        assert!(!matches_step_condition("1st", 1, 4));
        assert!(matches_step_condition("fill", 3, 4));
        assert!(matches_step_condition("even", 1, 4));
        assert!(matches_step_condition("odd", 0, 4));
    }
}
