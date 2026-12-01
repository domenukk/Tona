//! Chord voicing transforms (`drop2`, `inv`, `spread`), gate/velocity transforms, and top-level
//! pattern tiling across song/section spans (`ML.2`).

use super::{
    Environment, Evaluator, Expression, HashMap, HashSet, RuntimeValue, ScheduledEvent, Statement,
    String, ToString, TopLevelPatternRecord, Vec, vec,
};

pub(super) fn extract_chord_notes_from_expr(expr: &Expression) -> Option<Vec<f64>> {
    match expr {
        Expression::Identifier { name, .. } => {
            let s = name.as_str().trim();
            if crate::theory::is_chord_symbol(s) {
                let notes = crate::theory::resolve_chord_notes(s, "C", "major");
                if notes.len() >= 2 {
                    return Some(notes);
                }
            }
            if let Some(note) = crate::theory::parse_note(s) {
                return Some(vec![note.midi]);
            }
            None
        }
        Expression::NoteLiteral { note, midi, .. } => {
            let s = note.trim();
            if crate::theory::is_chord_symbol(s) {
                let notes = crate::theory::resolve_chord_notes(s, "C", "major");
                if notes.len() >= 2 {
                    return Some(notes);
                }
            }
            Some(vec![*midi])
        }
        Expression::NumberLiteral { value, .. } => Some(vec![*value]),
        Expression::ArrayLiteral { elements, .. } => {
            let mut notes = Vec::new();
            for el in elements {
                let sub = extract_chord_notes_from_expr(el)?;
                notes.extend(sub);
            }
            if notes.is_empty() { None } else { Some(notes) }
        }
        Expression::ParamLock { target, .. } => extract_chord_notes_from_expr(target),
        _ => None,
    }
}

pub(super) fn apply_chord_transform(
    notes: &[f64],
    transform: &str,
    args: &[Expression],
    is_cluster: bool,
    loc: &crate::types::SourceLocation,
) -> Expression {
    let mut sorted = notes.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    let transformed = match transform {
        "drop2" => {
            if sorted.len() >= 2 {
                let drop_idx = sorted.len() - 2;
                sorted[drop_idx] -= 12.0;
                sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
            }
            sorted
        }
        "inv" => {
            let n = args
                .first()
                .and_then(extract_number)
                .map_or(1usize, |v| v.max(0.0).round() as usize);
            let len = sorted.len();
            if len > 0 {
                let count = n.min(len);
                for item in sorted.iter_mut().take(count) {
                    *item += 12.0;
                }
                sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
            }
            sorted
        }
        "spread" => {
            for (idx, note) in sorted.iter_mut().enumerate() {
                if idx % 2 == 1 {
                    *note += 12.0;
                }
            }
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
            sorted
        }
        _ => sorted,
    };

    let elements = transformed
        .into_iter()
        .map(|m| Expression::NumberLiteral {
            value: m,
            unit: None,
            loc: loc.clone(),
        })
        .collect();

    let arr_expr = Expression::ArrayLiteral {
        elements,
        loc: loc.clone(),
    };
    if !is_cluster {
        return arr_expr;
    }

    let mut params = HashMap::new();
    params.insert(
        "chord_cluster".to_string(),
        Expression::NumberLiteral {
            value: 1.0,
            unit: None,
            loc: loc.clone(),
        },
    );

    Expression::ParamLock {
        target: alloc::boxed::Box::new(arr_expr),
        params,
        loc: loc.clone(),
    }
}

pub(super) fn apply_gate_transform(
    obj: Expression,
    args: &[Expression],
    named_args: Option<HashMap<String, Expression>>,
    loc: &crate::types::SourceLocation,
) -> Expression {
    let Some(raw_factor) = args.first().and_then(extract_number) else {
        return Expression::MethodCall {
            object: alloc::boxed::Box::new(obj),
            method: "gate".to_string(),
            args: args.to_vec(),
            named_args,
            loc: loc.clone(),
        };
    };
    let factor = raw_factor.clamp(0.01, 10.0);

    match obj {
        Expression::ArrayLiteral {
            elements,
            loc: arr_loc,
        } => {
            let transformed_elements = elements
                .into_iter()
                .map(|el| scale_gate_on_element(el, factor, loc))
                .collect();
            Expression::ArrayLiteral {
                elements: transformed_elements,
                loc: arr_loc,
            }
        }
        Expression::ParamLock { .. } => scale_gate_on_element(obj, factor, loc),
        other => Expression::MethodCall {
            object: alloc::boxed::Box::new(other),
            method: "gate".to_string(),
            args: args.to_vec(),
            named_args,
            loc: loc.clone(),
        },
    }
}

fn scale_gate_on_element(
    el: Expression,
    factor: f64,
    loc: &crate::types::SourceLocation,
) -> Expression {
    match el {
        Expression::ParamLock {
            target,
            mut params,
            loc: pl_loc,
        } => {
            let next_gate = params
                .get("gate")
                .and_then(extract_number)
                .map_or(factor, |existing_gate| existing_gate * factor);
            params.insert(
                "gate".to_string(),
                Expression::NumberLiteral {
                    value: next_gate,
                    unit: None,
                    loc: loc.clone(),
                },
            );
            Expression::ParamLock {
                target,
                params,
                loc: pl_loc,
            }
        }
        other => {
            let mut params = HashMap::new();
            params.insert(
                "gate".to_string(),
                Expression::NumberLiteral {
                    value: factor,
                    unit: None,
                    loc: loc.clone(),
                },
            );
            Expression::ParamLock {
                target: alloc::boxed::Box::new(other),
                params,
                loc: loc.clone(),
            }
        }
    }
}

pub(super) fn apply_map_velocity_transform(
    obj: Expression,
    args: &[Expression],
    named_args: Option<HashMap<String, Expression>>,
    loc: &crate::types::SourceLocation,
) -> Expression {
    Expression::MethodCall {
        object: alloc::boxed::Box::new(obj),
        method: "map_velocity".to_string(),
        args: args.to_vec(),
        named_args,
        loc: loc.clone(),
    }
}

const fn extract_number(expr: &Expression) -> Option<f64> {
    match expr {
        Expression::NumberLiteral { value, .. } => Some(*value),
        _ => None,
    }
}

impl Evaluator {
    /// Inspects a top-level statement before evaluation and returns its single-cycle pattern
    /// duration in beats if it is a bare `track [pattern]` statement (`ML.2`).
    pub(crate) fn inspect_top_level_bare_pattern_duration(
        &mut self,
        stmt: &Statement,
        env: &mut Environment,
    ) -> Option<f64> {
        if self.current_section_duration.is_some() || self.current_loop_offset > 0.0 {
            return None;
        }
        let Statement::ExpressionStatement {
            expression:
                Expression::MethodCall {
                    object,
                    method,
                    args,
                    named_args,
                    loc,
                },
            ..
        } = stmt
        else {
            return None;
        };
        if method != "play" || loc != object.location() {
            return None;
        }
        if named_args.as_ref().is_some_and(|na| {
            na.contains_key("dur")
                || na.contains_key("duration")
                || na.contains_key("len")
                || na.contains_key("length")
                || na.contains_key("repeat")
                || na.contains_key("rep")
                || na.contains_key("count")
                || na.contains_key("times")
        }) {
            return None;
        }
        let first_arg = args.first()?;
        let saved_rng = self.rng.clone();
        let saved_diag_len = self.diagnostics.len();
        let val = self.eval_expression(first_arg, env);
        let step_dur = if let Some(s_expr) = named_args.as_ref().and_then(|n| n.get("step")) {
            self.eval_step_duration_beats(s_expr, env) / self.current_time_scale
        } else {
            0.25 / self.current_time_scale
        };
        self.rng = saved_rng;
        self.diagnostics.truncate(saved_diag_len);

        match val {
            RuntimeValue::Array(arr) if !arr.is_empty() => {
                let (_, total_dur) = self.compute_step_durs(&arr, step_dur);
                (total_dur > 0.0).then_some(total_dur)
            }
            RuntimeValue::Pattern(rhythm) if !rhythm.is_empty() => {
                Some((rhythm.len() as f64) * step_dur)
            }
            _ => None,
        }
    }

    /// Tiles recorded top-level patterns across `[0.0, total_song_beats)` wherever the target
    /// track is not overridden by a section pattern (`ML.2`).
    pub(crate) fn tile_top_level_patterns(&mut self, top_level_patterns: &[TopLevelPatternRecord]) {
        if top_level_patterns.is_empty() {
            return;
        }
        let total_song_beats = if self.recorded_sections.is_empty() {
            (4.0 * self.beats_per_bar).max(self.current_loop_duration)
        } else {
            self.last_section_end.max(self.current_loop_duration)
        };
        self.current_loop_duration = self.current_loop_duration.max(total_song_beats);

        let all_initial_indices: HashSet<usize> = top_level_patterns
            .iter()
            .flat_map(|p| p.event_indices.iter().copied())
            .collect();

        let mut indices_to_remove: HashSet<usize> = HashSet::new();
        let mut tiled_events: Vec<ScheduledEvent> = Vec::new();

        for pat in top_level_patterns {
            if pat.pattern_dur <= 1e-6 {
                continue;
            }
            // Only widen the tiling period if a base event's onset itself falls on or past
            // `pat.pattern_dur`; never widen for a swung note's gate/release duration overhang.
            let max_base_onset = pat
                .base_events
                .iter()
                .map(|ev| ev.time_in_beats)
                .fold(0.0_f64, f64::max);
            let effective_pat_dur = if max_base_onset >= pat.pattern_dur - 1e-6 {
                let mult = (max_base_onset / pat.pattern_dur).floor() + 1.0;
                mult * pat.pattern_dur
            } else {
                pat.pattern_dur
            };
            if total_song_beats <= effective_pat_dur + 1e-6 {
                continue;
            }
            let mut overridden_spans: Vec<(f64, f64)> = Vec::new();
            for &(sec_start, sec_dur) in self.recorded_sections.values() {
                let sec_end = sec_start + sec_dur;
                let has_sec_events = self.events.iter().enumerate().any(|(idx, ev)| {
                    !all_initial_indices.contains(&idx)
                        && ev.target_id == pat.target_id
                        && matches!(
                            ev.event_type.as_str(),
                            crate::types::constants::EVENT_NOTE_ON
                                | crate::types::constants::EVENT_NOTE_GLIDE
                                | "play_chord"
                        )
                        && ev.time_in_beats >= sec_start - 1e-6
                        && ev.time_in_beats < sec_end - 1e-6
                });
                if has_sec_events {
                    overridden_spans.push((sec_start, sec_end));
                }
            }

            for &idx in &pat.event_indices {
                if let Some(ev) = self.events.get(idx)
                    && overridden_spans
                        .iter()
                        .any(|&(s, e)| ev.time_in_beats >= s - 1e-6 && ev.time_in_beats < e - 1e-6)
                {
                    indices_to_remove.insert(idx);
                }
            }

            let max_reps = (total_song_beats / effective_pat_dur).ceil() as usize;
            for rep in 1..max_reps {
                let delta = (rep as f64) * effective_pat_dur;
                if delta >= total_song_beats - 1e-6 {
                    break;
                }
                for base_evt in &pat.base_events {
                    let t = base_evt.time_in_beats + delta;
                    if t >= total_song_beats - 1e-6 {
                        continue;
                    }
                    if overridden_spans
                        .iter()
                        .any(|&(s, e)| t >= s - 1e-6 && t < e - 1e-6)
                    {
                        continue;
                    }
                    let mut cloned_evt = base_evt.clone();
                    cloned_evt.time_in_beats = t;
                    for key in ["glide_start_beat", "start_beat", "end_beat"] {
                        if let Some(val) = cloned_evt
                            .params
                            .get(key)
                            .and_then(serde_json::Value::as_f64)
                        {
                            cloned_evt
                                .params
                                .insert(key.to_string(), serde_json::json!(val + delta));
                        }
                    }
                    tiled_events.push(cloned_evt);
                }
            }
        }

        if !indices_to_remove.is_empty() {
            let mut idx = 0usize;
            self.events.retain(|_| {
                let keep = !indices_to_remove.contains(&idx);
                idx += 1;
                keep
            });
        }
        self.events.extend(tiled_events);
    }
}
