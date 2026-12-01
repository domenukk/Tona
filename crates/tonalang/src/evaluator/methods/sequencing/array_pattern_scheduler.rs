//! Array pattern step scheduler (`eval_seq_play_array_pattern`) with swing, groove, conditions,
//! stochastic re-rolling, ties, slice transforms, and tuplets.

use super::{
    DEFAULT_STEP_GATE, EVENT_NOTE_ON, Environment, Evaluator, Expression, HashMap,
    PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_VELOCITY, RuntimeValue, ScheduledEvent, StepTiming,
    ToString, theory_melody,
};

#[must_use]
fn is_cycle_stampable_item(item: &RuntimeValue) -> bool {
    match item {
        RuntimeValue::Stochastic { .. } => false,
        RuntimeValue::Array(items) => items.iter().all(is_cycle_stampable_item),
        RuntimeValue::ParamLocked { base, params } => {
            !params.contains_key("condition")
                && !params.contains_key("cond")
                && !params.contains_key("prob")
                && !params.contains_key("probability")
                && !params.contains_key("nudge")
                && !params.contains_key("offset")
                && !params.contains_key("time")
                && !params.contains_key("arg0")
                && !params.contains_key("slide")
                && !params.contains_key("glide")
                && !params.contains_key("portamento")
                && !params.contains_key("target_note")
                && !params.contains_key(theory_melody::pattern_transforms::PARAM_PARALLEL_EXACT)
                && !params.values().any(RuntimeValue::is_per_trigger_lock)
                && is_cycle_stampable_item(base)
        }
        RuntimeValue::Str(s) => {
            let trimmed = s.trim();
            trimmed == "~" || trimmed == "-" || (!trimmed.contains("->") && !trimmed.contains('~'))
        }
        _ => true,
    }
}

#[must_use]
fn can_stamp_pattern_cycles(arr: &[RuntimeValue], repeat_count: usize, pattern_dur: f64) -> bool {
    if repeat_count <= 1 || pattern_dur <= 1e-6 {
        return false;
    }
    let Some(first) = arr.first() else {
        return false;
    };
    let mut head = first;
    while let RuntimeValue::ParamLocked { base, .. } = head {
        head = base.as_ref();
    }
    match head {
        RuntimeValue::Array(_) => return false,
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) if matches!(s.trim(), "~" | "-") => {
            return false;
        }
        _ => {}
    }
    arr.iter().all(is_cycle_stampable_item)
}

impl Evaluator {
    /// Handles step sequencer array patterns: processes binary/note arrays with swing,
    /// repeat, and subdivision (tuplet) support.
    pub(crate) fn eval_seq_play_array_pattern(
        &mut self,
        target_id: &str,
        arr: &[RuntimeValue],
        velocity: f64,
        duration_beats: f64,
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) {
        self.check_step_velocities(target_id, arr, velocity);
        let swing = self.resolve_effective_swing_opt(named_args, env);
        let groove = self.resolve_effective_groove(named_args, env);
        let (has_explicit_dur, step_dur) =
            self.resolve_array_pattern_step_dur(target_id, arr, duration_beats, named_args, env);
        let (step_durs, pattern_dur) = self.compute_step_durs(arr, step_dur);
        let active_duration = if has_explicit_dur {
            duration_beats
        } else {
            self.current_section_duration
                .unwrap_or_else(|| pattern_dur.max(self.beats_per_bar))
        };
        let explicit_repeat = named_args
            .and_then(|n| n.get("repeat").or_else(|| n.get("rep")))
            .map(|r| self.eval_expression(r, env).as_f64().max(1.0) as usize);
        let has_window = self.current_section_duration.is_some() || has_explicit_dur;
        let repeat_count = if let Some(r) = explicit_repeat {
            r
        } else if has_window {
            ((active_duration / pattern_dur.max(0.001)) - 1e-9)
                .ceil()
                .max(1.0) as usize
        } else {
            1
        };
        let truncate_to_window = explicit_repeat.is_none() && has_window;
        let section_end = self.current_loop_offset + active_duration;

        let (scalar_gate, gates_arr) = self.resolve_step_gates(named_args, env);
        let vels_arr = self.resolve_step_velocities(named_args, env);
        let cutoffs_arr = self.resolve_step_cutoffs(named_args, env);
        let effective_gates = gates_arr
            .as_deref()
            .or_else(|| scalar_gate.as_ref().map(core::slice::from_ref));
        let articulated_owned;
        let arr: &[RuntimeValue] =
            if effective_gates.is_none() && vels_arr.is_none() && cutoffs_arr.is_none() {
                arr
            } else {
                articulated_owned = theory_melody::apply_step_articulation(
                    arr,
                    effective_gates,
                    vels_arr.as_deref(),
                    cutoffs_arr.as_deref(),
                );
                articulated_owned.as_slice()
            };
        let is_sampler = self.is_sampler_target(target_id);
        let is_drum = is_sampler || self.is_drum_target(target_id);
        if is_drum {
            self.validate_drum_step_tokens(target_id, arr);
        } else {
            self.warn_if_glyphs_on_melodic(target_id, arr);
        }
        let default_midi = if is_drum {
            self.resolve_target_default_midi(target_id)
        } else {
            60.0
        };
        let events_before_pattern = self.events.len();
        let stamp_full_reps = if can_stamp_pattern_cycles(arr, repeat_count, pattern_dur) {
            let last_is_partial = truncate_to_window
                && self.current_loop_offset + (repeat_count as f64) * pattern_dur
                    > section_end + 1e-6;
            if last_is_partial {
                repeat_count.saturating_sub(1)
            } else {
                repeat_count
            }
        } else {
            0
        };
        let mut last_event_range: Option<(usize, usize)> = None;
        let mut rep = 0usize;
        while rep < repeat_count {
            let cycle_loop_before = self.current_loop_duration;
            let rep_offset = self.current_loop_offset + (rep as f64) * pattern_dur;
            let mut running_offset = 0.0_f64;
            for (i, item) in arr.iter().enumerate() {
                let item_step_dur = step_durs.get(i).copied().unwrap_or(step_dur);
                let step_base = running_offset;
                running_offset += item_step_dur;
                if let RuntimeValue::ParamLocked { params, .. } = item
                    && let Some(cond_val) = params.get("condition").or_else(|| params.get("cond"))
                {
                    let cond_str = cond_val.as_str();
                    if !theory_melody::matches_step_condition(&cond_str, rep, repeat_count) {
                        last_event_range = None;
                        continue;
                    }
                }

                let mut base_offset = step_base;
                let step_swing = if let RuntimeValue::ParamLocked { params, .. } = item
                    && params.contains_key("swing_override")
                {
                    Some(0.0)
                } else {
                    swing
                };
                let (sw_dt, gr_vel) =
                    self.compute_swung_beat(step_base, step_dur, step_swing, groove.as_deref());
                base_offset += sw_dt;
                let step_velocity = (velocity * gr_vel).clamp(0.0, 1.0);
                // Law 6 truncation: drop auto-fill steps that fall past the active window.
                if truncate_to_window && rep_offset + base_offset >= section_end - 1e-6 {
                    continue;
                }

                // SPEC §0.6 per-trigger choice: re-roll `choose`/`?p` fresh for this (rep, step).
                let resolved_stochastic = match item {
                    RuntimeValue::Stochastic {
                        options,
                        weights,
                        probability,
                    } => {
                        if options.is_empty() || !self.rng.gen_bool(*probability) {
                            last_event_range = None;
                            continue;
                        }
                        let idx = self
                            .rng
                            .sample_weighted_index(weights.as_deref(), options.len());
                        Some(options[idx].clone())
                    }
                    _ => None,
                };
                let item: &RuntimeValue = resolved_stochastic.as_ref().unwrap_or(item);

                // SPEC §5.1 tie `~`: sustain all notes of the previous hit by `item_step_dur`.
                let mut tie_inner = item;
                while let RuntimeValue::ParamLocked { base, .. } = tie_inner {
                    tie_inner = base.as_ref();
                }
                if let RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) = tie_inner
                    && matches!(s.trim(), "~" | "-")
                {
                    if let Some((start_idx, end_idx)) = last_event_range {
                        for ev in &mut self.events[start_idx..end_idx] {
                            if ev.event_type == EVENT_NOTE_ON
                                && let Some(dur) = ev.params.get_mut(PARAM_DURATION_BEATS)
                            {
                                *dur = serde_json::Value::from(
                                    dur.as_f64().unwrap_or(0.0) + item_step_dur,
                                );
                            }
                        }
                    }
                    continue;
                }

                let before_len = self.events.len();
                match item {
                    RuntimeValue::SliceTransform {
                        index,
                        pitch_shift,
                        reverse,
                        duration: _,
                        velocity: item_vel,
                    } => {
                        let d = item_step_dur * DEFAULT_STEP_GATE;
                        let v = crate::evaluator::velocity_overshoot::clamp_note_velocity(
                            item_vel.unwrap_or(step_velocity),
                        );
                        let event_time = rep_offset + base_offset;
                        let note = if is_sampler { 36 + *index } else { *index } as f64;
                        let mut p = HashMap::from([
                            (PARAM_NOTE.to_string(), serde_json::json!(note)),
                            (PARAM_DURATION_BEATS.to_string(), serde_json::json!(d)),
                            (PARAM_VELOCITY.to_string(), serde_json::json!(v)),
                            ("slice_index".to_string(), serde_json::json!(*index)),
                            ("reverse".to_string(), serde_json::json!(*reverse)),
                        ]);
                        if let Some(ps) = pitch_shift {
                            p.insert("pitch_shift".to_string(), serde_json::json!(*ps));
                        }
                        self.events.push(ScheduledEvent {
                            time_in_beats: event_time,
                            target_id: target_id.to_string(),
                            event_type: EVENT_NOTE_ON.to_string(),
                            params: p,
                            source_spans: alloc::vec::Vec::new(),
                        });
                        self.current_loop_duration =
                            self.current_loop_duration.max(event_time + item_step_dur);
                    }
                    RuntimeValue::ParamLocked {
                        base,
                        params: p_locks,
                    } if matches!(&**base, RuntimeValue::Array(_)) => {
                        if let RuntimeValue::Array(sub_items) = &**base {
                            let step_timing = StepTiming {
                                velocity: step_velocity,
                                step_dur: item_step_dur,
                                rep_offset,
                                base_offset,
                            };
                            if p_locks.contains_key("chord_cluster") {
                                self.schedule_chord_cluster_step(
                                    target_id,
                                    sub_items,
                                    p_locks,
                                    step_timing,
                                );
                            } else if p_locks.contains_key(
                                theory_melody::pattern_transforms::PARAM_PARALLEL_EXACT,
                            ) {
                                let mut parallel_locks = p_locks.clone();
                                parallel_locks.remove(
                                    theory_melody::pattern_transforms::PARAM_PARALLEL_EXACT,
                                );
                                parallel_locks.remove(
                                    theory_melody::pattern_transforms::PARAM_POLYRHYTHM_LAYERS,
                                );
                                parallel_locks
                                    .remove(theory_melody::pattern_transforms::PARAM_STEP_DUR);
                                let saved_offset = self.current_loop_offset;
                                let saved_sec_dur = self.current_section_duration;
                                self.current_loop_offset = rep_offset + base_offset;
                                let layer_window = if truncate_to_window {
                                    (section_end - self.current_loop_offset).min(item_step_dur)
                                } else {
                                    item_step_dur
                                };
                                self.current_section_duration = Some(layer_window.max(0.0));
                                let mut rep_named = HashMap::new();
                                rep_named.insert(
                                    "repeat".to_string(),
                                    Expression::NumberLiteral {
                                        value: 1.0,
                                        unit: None,
                                        loc: crate::types::SourceLocation::default(),
                                    },
                                );
                                for layer in sub_items {
                                    if let RuntimeValue::Array(layer_steps) = layer {
                                        let effective_layer: alloc::vec::Vec<RuntimeValue> =
                                            if parallel_locks.is_empty() {
                                                layer_steps.clone()
                                            } else {
                                                layer_steps
                                                    .iter()
                                                    .map(|ls| match ls {
                                                        RuntimeValue::ParamLocked {
                                                            base: lb,
                                                            params: lp,
                                                        } => {
                                                            let mut m = parallel_locks.clone();
                                                            for (k, v) in lp {
                                                                m.insert(k.clone(), v.clone());
                                                            }
                                                            RuntimeValue::ParamLocked {
                                                                base: lb.clone(),
                                                                params: m,
                                                            }
                                                        }
                                                        other => RuntimeValue::ParamLocked {
                                                            base: alloc::boxed::Box::new(
                                                                other.clone(),
                                                            ),
                                                            params: parallel_locks.clone(),
                                                        },
                                                    })
                                                    .collect()
                                            };
                                        self.eval_seq_play_array_pattern(
                                            target_id,
                                            &effective_layer,
                                            velocity,
                                            layer_window.max(0.0),
                                            Some(&rep_named),
                                            env,
                                        );
                                        if truncate_to_window {
                                            let mut ev_idx = 0usize;
                                            self.events.retain(|ev| {
                                                let keep = ev_idx < before_len
                                                    || ev.time_in_beats < section_end - 1e-6;
                                                ev_idx += 1;
                                                keep
                                            });
                                        }
                                    }
                                }
                                self.current_loop_offset = saved_offset;
                                self.current_section_duration = saved_sec_dur;
                                last_event_range = (self.events.len() > before_len)
                                    .then_some((before_len, self.events.len()));
                                continue;
                            } else if p_locks.contains_key("polyrhythm_layers") {
                                for layer in sub_items {
                                    if let RuntimeValue::Array(layer_steps) = layer {
                                        let mut layer_tie = last_event_range;
                                        self.schedule_tuplet_subdivision_with_locks(
                                            target_id,
                                            layer_steps,
                                            Some(p_locks),
                                            step_timing,
                                            &mut layer_tie,
                                        );
                                    }
                                }
                                last_event_range = (self.events.len() > before_len)
                                    .then_some((before_len, self.events.len()));
                                continue;
                            } else {
                                self.schedule_tuplet_subdivision_with_locks(
                                    target_id,
                                    sub_items,
                                    Some(p_locks),
                                    step_timing,
                                    &mut last_event_range,
                                );
                                continue;
                            }
                        }
                    }
                    RuntimeValue::ParamLocked {
                        base,
                        params: p_locks,
                    } => {
                        self.schedule_param_locked_step(
                            target_id,
                            base,
                            p_locks,
                            StepTiming {
                                velocity: step_velocity,
                                step_dur: item_step_dur,
                                rep_offset,
                                base_offset,
                            },
                        );
                    }
                    RuntimeValue::Array(sub_items) => {
                        self.schedule_tuplet_subdivision_with_locks(
                            target_id,
                            sub_items,
                            None,
                            StepTiming {
                                velocity: step_velocity,
                                step_dur: item_step_dur,
                                rep_offset,
                                base_offset,
                            },
                            &mut last_event_range,
                        );
                        continue;
                    }
                    RuntimeValue::Number(idx)
                        if is_sampler && *idx >= 0.0 && !idx.is_sign_negative() =>
                    {
                        let slice_index = idx.round() as usize;
                        let event_time = rep_offset + base_offset;
                        self.events.push(ScheduledEvent {
                            time_in_beats: event_time,
                            target_id: target_id.to_string(),
                            event_type: EVENT_NOTE_ON.to_string(),
                            params: HashMap::from([
                                (
                                    PARAM_NOTE.to_string(),
                                    serde_json::json!(36.0 + slice_index as f64),
                                ),
                                (
                                    PARAM_DURATION_BEATS.to_string(),
                                    serde_json::json!(item_step_dur * DEFAULT_STEP_GATE),
                                ),
                                (PARAM_VELOCITY.to_string(), serde_json::json!(step_velocity)),
                                ("slice_index".to_string(), serde_json::json!(slice_index)),
                            ]),
                            source_spans: alloc::vec::Vec::new(),
                        });
                        self.current_loop_duration =
                            self.current_loop_duration.max(event_time + item_step_dur);
                    }
                    _ => self.schedule_plain_step_item_cached(
                        target_id,
                        item,
                        StepTiming {
                            velocity: step_velocity,
                            step_dur: item_step_dur,
                            rep_offset,
                            base_offset,
                        },
                        is_sampler,
                        is_drum,
                        default_midi,
                    ),
                }
                last_event_range =
                    (self.events.len() > before_len).then_some((before_len, self.events.len()));
            }
            if rep == 0 && stamp_full_reps > 1 {
                let cycle0_len = self.events.len().saturating_sub(events_before_pattern);
                if cycle0_len > 0 {
                    let cycle0_rel_max = if self.current_loop_duration > cycle_loop_before {
                        Some(self.current_loop_duration - self.current_loop_offset)
                    } else {
                        None
                    };
                    let extra_reps = stamp_full_reps - 1;
                    self.events.reserve(cycle0_len * extra_reps);
                    let base_offset = self.current_loop_offset;
                    for dup_rep in 1..stamp_full_reps {
                        let shift = (dup_rep as f64) * pattern_dur;
                        for src_idx in events_before_pattern..(events_before_pattern + cycle0_len) {
                            let mut cloned = self.events[src_idx].clone();
                            cloned.time_in_beats += shift;
                            if !truncate_to_window || cloned.time_in_beats < section_end - 1e-6 {
                                self.events.push(cloned);
                            }
                        }
                    }
                    if let Some(rel_end) = cycle0_rel_max {
                        let last_shift = ((stamp_full_reps - 1) as f64) * pattern_dur;
                        self.current_loop_duration = self
                            .current_loop_duration
                            .max(base_offset + last_shift + rel_end);
                    }
                    last_event_range = last_event_range.map(|(s, e)| {
                        let width = e.saturating_sub(s);
                        let new_end = self.events.len();
                        (new_end.saturating_sub(width), new_end)
                    });
                }
                rep = stamp_full_reps;
                continue;
            }
            rep += 1;
        }
        if self.events.len() == events_before_pattern && has_window {
            self.silence_target_in_window(target_id, self.current_loop_offset, section_end);
        }
    }
}
