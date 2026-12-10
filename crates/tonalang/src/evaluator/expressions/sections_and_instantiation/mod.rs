//! Arrangement section blocks, pattern stacking, resampling, and inline module instantiation.

use super::{
    CALLEE_AT, Environment, Evaluator, Expression, HashMap, KW_ROOT, KW_SCALE, NODE_MASTER,
    NODE_OUT, PARAM_CUTOFF, PARAM_FROM, PARAM_TO, RuntimeValue, String, ToString, Vec,
    events_scheduling, transitions,
};
use crate::evaluator::expressions::section_morph::{IncomingPlacement, SectionSpan};

pub(super) const SUB_WIN_MARKER_KEY: &str = "__sub_window";

fn append_block_statements(existing: &mut Expression, extra: &Expression) {
    let extra_stmts = match extra {
        Expression::Block { statements, .. } => statements.clone(),
        Expression::Lambda { body, .. } => match body.as_ref() {
            Expression::Block { statements, .. } => statements.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    if extra_stmts.is_empty() {
        return;
    }
    match existing {
        Expression::Block { statements, .. } => statements.extend(extra_stmts),
        Expression::Lambda { body, .. } => {
            if let Expression::Block { statements, .. } = body.as_mut() {
                statements.extend(extra_stmts);
            }
        }
        _ => {}
    }
}

impl Evaluator {
    pub(super) fn eval_hold_param_lock(
        &mut self,
        target: &Expression,
        hold_expr: &Expression,
        env: &mut Environment,
    ) -> Vec<RuntimeValue> {
        let target_val = self.eval_expression(target, env);
        let mut out = Vec::new();
        if super::builtins_and_assertions::is_bar_unit_expr(hold_expr) {
            let hold_beats = self.eval_expression(hold_expr, env).as_f64();
            let hold_bars = (hold_beats / self.beats_per_bar.max(0.01)).round().max(1.0) as usize;
            match target_val {
                RuntimeValue::Array(sub_arr)
                    if !super::is_inline_subdivision_expr(target)
                        && !super::builtins_and_assertions::is_chord_voicing_or_tuple(&sub_arr) =>
                {
                    for _ in 0..hold_bars {
                        out.extend(sub_arr.clone());
                    }
                }
                other => {
                    for _ in 0..hold_bars {
                        out.push(other.clone());
                    }
                }
            }
        } else {
            let hold_steps = self
                .eval_expression(hold_expr, env)
                .as_f64()
                .round()
                .max(1.0) as usize;
            out.push(target_val);
            for _ in 1..hold_steps {
                out.push(RuntimeValue::Str("-".to_string()));
            }
        }
        out
    }

    pub(crate) fn eval_builtin_section(
        &mut self,
        callee: &str,
        callee_lower: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let is_at_call = callee_lower == CALLEE_AT;
        let is_end_relative = matches!(callee_lower, "last" | "pickup");
        let prev_offset = self.current_loop_offset;
        let prev_section_dur = self.current_section_duration;
        let prev_time_scale = self.current_time_scale;
        let prev_root = self.root.clone();
        let prev_scale = self.scale.clone();
        let prev_beats_per_bar = self.beats_per_bar;
        let prev_bpm = self.bpm;
        // Evaluate section-local or inherited `meter:` / `time_sig:` before positional duration args (ML.3).
        if let Some(bpb) = self.resolve_section_initial_beats_per_bar(
            is_at_call || is_end_relative,
            args,
            named_args,
            env,
        ) {
            self.beats_per_bar = bpb;
        }
        let (section_name, explicit_start_beat, positional_dur) = if is_at_call {
            let start_beat = args.first().and_then(|e| {
                if matches!(e, Expression::Block { .. }) {
                    None
                } else {
                    Some(self.eval_expression(e, env).as_f64())
                }
            });
            (None, start_beat, None)
        } else if is_end_relative {
            let sub_dur = args.first().and_then(|e| {
                if matches!(e, Expression::Block { .. }) {
                    None
                } else {
                    Some(self.eval_expression(e, env).as_f64())
                }
            });
            (None, None, sub_dur)
        } else if let Some(first) = args.first() {
            if matches!(first, Expression::Block { .. }) {
                (Some(callee.to_string()), None, None)
            } else {
                let v = self.eval_expression(first, env);
                match v {
                    RuntimeValue::Str(s) => {
                        let second_val = args.get(1).and_then(|e| {
                            if matches!(e, Expression::Block { .. }) {
                                None
                            } else {
                                Some(self.eval_expression(e, env))
                            }
                        });
                        let third_val = args.get(2).and_then(|e| {
                            if matches!(e, Expression::Block { .. }) {
                                None
                            } else {
                                Some(self.eval_expression(e, env))
                            }
                        });
                        let (start, dur) = if named_args
                            .and_then(|n| {
                                n.get("dur")
                                    .or_else(|| n.get("duration"))
                                    .or_else(|| n.get("bars"))
                                    .or_else(|| n.get("len"))
                            })
                            .is_some()
                        {
                            (
                                second_val.and_then(|val| {
                                    if let RuntimeValue::Number(n) = val {
                                        Some(n)
                                    } else {
                                        None
                                    }
                                }),
                                None,
                            )
                        } else {
                            match (second_val, third_val) {
                                (
                                    Some(RuntimeValue::Number(n1)),
                                    Some(RuntimeValue::Number(n2)),
                                ) => (Some(n1), Some(n2)),
                                (Some(RuntimeValue::Number(n1)), _) => (None, Some(n1)),
                                _ => (None, None),
                            }
                        };
                        (Some(s), start, dur)
                    }
                    RuntimeValue::Number(n) => (Some(callee.to_string()), None, Some(n)),
                    _ => (Some(callee.to_string()), None, None),
                }
            }
        } else {
            (Some(callee.to_string()), None, None)
        };
        let has_local_bars = named_args.is_some_and(|n| n.contains_key("local_bars"));
        let mut section_bpm_override: Option<f64> = None;
        if let Some(target_bpm_expr) =
            named_args.and_then(|n| n.get("bpm").or_else(|| n.get("tempo")))
        {
            let target_bpm = self.eval_expression(target_bpm_expr, env).as_f64();
            if target_bpm > 0.0 && prev_bpm > 0.0 {
                if is_at_call || has_local_bars {
                    self.current_time_scale = prev_time_scale * (target_bpm / prev_bpm);
                } else {
                    section_bpm_override = Some(target_bpm);
                }
            }
        } else if let Some(ratio_expr) = named_args.and_then(|n| {
            n.get("ratio")
                .or_else(|| n.get("speed"))
                .or_else(|| n.get("time_scale"))
        }) {
            let factor = self.eval_expression(ratio_expr, env).as_f64();
            if factor > 0.0 {
                self.current_time_scale = prev_time_scale * factor;
            }
        }
        let section_dur =
            if let Some(local_bars_expr) = named_args.and_then(|n| n.get("local_bars")) {
                let bars = self.eval_expression(local_bars_expr, env).as_f64();
                Some(bars * (self.beats_per_bar / self.current_time_scale))
            } else if let Some(secs_expr) =
                named_args.and_then(|n| n.get("duration_secs").or_else(|| n.get("secs")))
            {
                let secs = self.eval_expression(secs_expr, env).as_f64();
                let eff_bpm = section_bpm_override.unwrap_or(self.bpm);
                Some(secs * (eff_bpm / 60.0))
            } else if let Some(named_d) = named_args.and_then(|n| {
                n.get("dur")
                    .or_else(|| n.get("duration"))
                    .or_else(|| n.get("bars"))
                    .or_else(|| n.get("len"))
                    .or_else(|| n.get("length"))
            }) {
                let d = self.eval_expression(named_d, env).as_f64();
                let already_has_bar_unit = match named_d {
                    Expression::NumberLiteral { unit: Some(u), .. } => {
                        matches!(u.to_ascii_lowercase().as_str(), "bar" | "bars")
                    }
                    Expression::MemberAccess { property, .. } => {
                        matches!(property.to_ascii_lowercase().as_str(), "bar" | "bars")
                    }
                    _ => false,
                };
                if named_args.and_then(|n| n.get("bars")).is_some() && !already_has_bar_unit {
                    Some(d * self.beats_per_bar)
                } else {
                    Some(d)
                }
            } else {
                positional_dur
            };
        let inherit_base = named_args.and_then(|n| n.get("inherit")).map(|e| {
            self.eval_expression(e, env)
                .as_str()
                .trim_start_matches('#')
                .trim_start_matches(':')
                .to_string()
        });
        let clean_section_name = section_name.as_ref().map(|name| {
            name.trim_start_matches('#')
                .trim_start_matches(':')
                .to_string()
        });
        let existing_section = clean_section_name
            .as_ref()
            .and_then(|name| self.recorded_sections.get(name).copied());
        let is_section_extension = !is_at_call
            && !is_end_relative
            && explicit_start_beat.is_none()
            && inherit_base.is_none()
            && existing_section.is_some();
        let default_sec_beats = 8.0 * self.beats_per_bar;
        let actual_dur = if let Some((_, existing_dur)) =
            existing_section.filter(|_| is_section_extension)
        {
            if let Some(d) = section_dur {
                let has_explicit = clean_section_name.as_ref().is_some_and(|n| {
                    self.section_time_scales
                        .contains_key(&alloc::format!("__explicit_len_{n}"))
                });
                if has_explicit {
                    let sec_label = clean_section_name.as_deref().unwrap_or(callee);
                    let loc = self.current_call_loc.clone();
                    self.diagnostics.push(
                            crate::types::Diagnostic::new(
                                alloc::format!(
                                    "Section '#{sec_label}' already has an explicit length; omit the length when adding parts to an existing section (SPEC §12)"
                                ),
                                loc.line.max(1),
                                loc.column.max(1),
                                crate::types::constants::SEVERITY_ERROR,
                            )
                            .with_code(crate::types::DiagnosticCode::DuplicateSectionLength),
                        );
                    existing_dur.max(d)
                } else {
                    d
                }
            } else {
                existing_dur
            }
        } else {
            section_dur.unwrap_or_else(|| {
                if is_at_call {
                    let st = explicit_start_beat.unwrap_or(0.0);
                    self.current_section_duration
                        .map_or(default_sec_beats, |pd| (pd - st).max(0.0))
                } else if is_end_relative {
                    self.beats_per_bar
                } else if let Some(ref base_name) = inherit_base
                    && let Some(&(_b_start, b_dur)) = self.recorded_sections.get(base_name)
                {
                    b_dur
                } else {
                    default_sec_beats
                }
            })
        };
        // Compute Start Beat: (1) end-relative `last`/`pickup`, (2) explicit start beat,
        // (3) relative `after:` lookup from recorded sections, or (4) sequential `last_section_end`.
        let base_start = if is_section_extension && let Some((existing_start, _)) = existing_section
        {
            existing_start
        } else if is_end_relative {
            (self.current_section_duration.unwrap_or(default_sec_beats) - actual_dur).max(0.0)
        } else if let Some(start) = explicit_start_beat {
            start
        } else if let Some(after_expr) =
            named_args.and_then(|n| n.get("after").or_else(|| n.get("from")))
        {
            let after_name = self
                .eval_expression(after_expr, env)
                .as_str()
                .trim_start_matches(':')
                .to_string();
            if let Some(&(s_start, s_dur)) = self.recorded_sections.get(&after_name) {
                s_start + s_dur
            } else {
                self.last_section_end
            }
        } else {
            self.last_section_end
        };
        // Apply `gap` (bars/beats between sections) or `overlap` (bars/beats merged together)
        let gap = if let Some(g) = named_args.and_then(|n| {
            n.get("gap")
                .or_else(|| n.get("bridge_gap"))
                .or_else(|| n.get("in"))
        }) {
            self.eval_expression(g, env).as_f64()
        } else {
            0.0
        };
        let overlap = if let Some(ov) = named_args.and_then(|n| {
            n.get("overlap")
                .or_else(|| n.get("merge"))
                .or_else(|| n.get("crossfade"))
        }) {
            self.eval_expression(ov, env).as_f64()
        } else {
            0.0
        };
        let is_sequential = !is_at_call && !is_end_relative;
        let morph = self
            .parse_morph_request(named_args, env)
            .and_then(|request| {
                let placement = IncomingPlacement {
                    base_start,
                    gap,
                    overlap,
                    dur_beats: actual_dur,
                    time_scale: self.current_time_scale,
                };
                self.begin_section_morph(request, placement, is_sequential)
            });
        let start_beat = match &morph {
            Some((morph_start, _)) => *morph_start,
            None => (base_start + gap - overlap).max(0.0),
        };
        // If a bridge style is specified for the gap between sections, schedule auto-transition
        if gap > 0.0
            && let Some(bridge_expr) =
                named_args.and_then(|n| n.get("bridge").or_else(|| n.get("transition_gap")))
        {
            let b_style = self.eval_expression(bridge_expr, env).as_str();
            transitions::schedule_section_transition(
                &b_style,
                transitions::TransitionTiming {
                    transition_dur_beats: gap,
                    section_start_beat: base_start,
                    section_dur_beats: gap,
                },
                &mut self.nodes,
                &mut self.connections,
                &mut self.events,
                &mut self.current_loop_duration,
            );
        }
        self.current_loop_offset = prev_offset + start_beat;
        self.current_section_duration = Some(actual_dur);
        if section_bpm_override.is_some() {
            let sec_start = self.current_loop_offset;
            // Remove any zero-duration restore `bpm` event from an immediately preceding section at `sec_start`.
            self.events.retain(|ev| {
                !(ev.event_type == crate::types::constants::EVENT_AUTOMATE
                    && ev.params.get("parameter").and_then(|v| v.as_str()) == Some("bpm")
                    && (ev.time_in_beats - sec_start).abs() < 1e-6
                    && ev
                        .params
                        .get("end_beat")
                        .and_then(serde_json::Value::as_f64)
                        .is_some_and(|eb| (eb - sec_start).abs() < 1e-6))
            });
        }
        let scope_id = self.inline_counter as u64;
        self.inline_counter += 1;
        let is_sub_window = is_end_relative || is_at_call;
        let has_inherit_or_morph = inherit_base.is_some() || morph.is_some();
        let pre_sec_events_len = self.events.len();
        let pre_sec_marker_key = if has_inherit_or_morph {
            let key = alloc::format!("__pre_sec_{scope_id}");
            self.mark_pre_section_events(&key);
            key
        } else {
            alloc::string::String::new()
        };
        let origin_snap_key = if is_sub_window {
            alloc::string::String::new()
        } else {
            let key = alloc::format!("__origin_snap_{scope_id}");
            for ev in &mut self.events {
                ev.params.insert(key.clone(), serde_json::Value::Bool(true));
            }
            key
        };
        if let Some(target_bpm) = section_bpm_override {
            let sec_start = self.current_loop_offset;
            events_scheduling::schedule_automation(
                "master",
                "bpm",
                crate::evaluator::events_scheduling::AutomationCurve {
                    from: target_bpm,
                    to: target_bpm,
                    duration_beats: actual_dur,
                    curve: crate::types::constants::CURVE_STEP,
                },
                sec_start,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            self.bpm = target_bpm;
        }
        let recorded_time_scale = section_bpm_override.map_or(self.current_time_scale, |tbpm| {
            prev_time_scale * (tbpm / prev_bpm)
        });
        self.section_time_scales
            .insert("__beats_per_bar".to_string(), self.beats_per_bar);
        env.set(
            crate::visual_shader::ENV_BEATS_PER_BAR_KEY.to_string(),
            RuntimeValue::Number(self.beats_per_bar),
        );
        if let Some(clean_name) = clean_section_name.clone() {
            let decl_idx = self.recorded_sections.len() as f64;
            self.section_time_scales
                .entry(alloc::format!("__decl_order_{clean_name}"))
                .or_insert(decl_idx);
            if section_dur.is_some() {
                self.section_time_scales
                    .insert(alloc::format!("__explicit_len_{clean_name}"), actual_dur);
            }
            self.recorded_sections
                .insert(clean_name.clone(), (self.current_loop_offset, actual_dur));
            self.section_time_scales
                .insert(clean_name.clone(), recorded_time_scale);
            self.record_section_beats_per_bar(&clean_name, self.beats_per_bar);
            if let Some(ref base_name) = inherit_base {
                self.record_section_parent(&clean_name, base_name);
            }
            if let Some(action) = args.last()
                && matches!(action, Expression::Block { .. } | Expression::Lambda { .. })
            {
                if is_section_extension
                    && let Some(existing_body) = self.section_bodies.get_mut(&clean_name)
                {
                    append_block_statements(existing_body, action);
                } else {
                    self.section_bodies.insert(clean_name, action.clone());
                }
            }
        }
        if is_sequential && !is_section_extension {
            self.last_section_end = self
                .last_section_end
                .max(self.current_loop_offset + actual_dur);
        }
        if let Some(r_expr) = named_args.and_then(|n| n.get(KW_ROOT)) {
            let r_val = self.eval_expression(r_expr, env);
            self.root = r_val.as_str();
        }
        if let Some(s_expr) = named_args.and_then(|n| n.get(KW_SCALE)) {
            let s_val = self.eval_expression(s_expr, env);
            self.scale = s_val.as_str();
        }
        if let Some(kit_expr) = named_args.and_then(|n| n.get("kit")) {
            let kit_name = self.eval_expression(kit_expr, env).as_str();
            let clean_kit = kit_name.trim_start_matches('#');
            if !self.try_expand_kit_macro(clean_kit, env) {
                crate::evaluator::kits::apply_kit_preset(
                    clean_kit,
                    &mut self.nodes,
                    &mut self.connections,
                );
            }
        }
        let win_start = self.current_loop_offset;
        let win_end = self.current_loop_offset + actual_dur;
        let inherited_marker_key = alloc::format!("__inherited_sec_{scope_id}");
        let pre_sub_marker_key = alloc::format!("__pre_sub_win_{scope_id}");
        if let Some(ref base_name) = inherit_base {
            self.eval_inherited_section_chain(
                base_name,
                &pre_sec_marker_key,
                win_start,
                win_end,
                &inherited_marker_key,
                env,
            );
        }
        if is_sub_window {
            self.mark_pre_sub_window_events(win_start, win_end, &pre_sub_marker_key);
        }
        if is_at_call
            && let Some(named) = named_args
            && let (Some(t_expr), Some(p_expr), Some(v_expr)) = (
                named.get("Target").or_else(|| named.get("target")),
                named
                    .get("Param")
                    .or_else(|| named.get("param"))
                    .or_else(|| named.get("parameter")),
                named
                    .get("Value")
                    .or_else(|| named.get("value"))
                    .or_else(|| named.get("to")),
            )
        {
            let tgt_val = self.eval_expression(t_expr, env);
            let raw_tgt = match tgt_val {
                RuntimeValue::NodeRef(id) => id,
                RuntimeValue::ParamTarget { node_id, .. } => node_id,
                _ => tgt_val.as_str(),
            };
            let raw_param = match p_expr {
                Expression::Identifier { name, .. } => name.to_string(),
                _ => self.eval_expression(p_expr, env).as_str(),
            };
            let canon_param = Self::canonical_automation_param_alias(&raw_param);
            let resolved_tgt = self.resolve_chain_param_node(&raw_tgt, &canon_param);
            let mod_type = self
                .nodes
                .get(&resolved_tgt)
                .map_or_else(String::new, |n| n.module_type.clone());
            let eval_v = self.eval_param_value(&mod_type, &canon_param, v_expr, env);
            let num_v =
                super::routing_graph::resolve_symbolic_enum_param(&mod_type, &canon_param, &eval_v)
                    .unwrap_or_else(|| eval_v.as_f64());
            events_scheduling::schedule_automation(
                &resolved_tgt,
                &canon_param,
                crate::evaluator::events_scheduling::AutomationCurve {
                    from: num_v,
                    to: num_v,
                    duration_beats: 0.0,
                    curve: crate::types::constants::CURVE_STEP,
                },
                self.current_loop_offset,
                &mut self.events,
                &mut self.current_loop_duration,
            );
        }
        for ev in &mut self.events {
            if ev.time_in_beats < win_start - 1e-6 {
                ev.params
                    .insert("__before_loop_offset".to_string(), serde_json::json!(true));
            } else {
                ev.params.remove("__before_loop_offset");
            }
        }
        if let Some(action) = args.last() {
            self.eval_section_body_block(action, env);
        }
        if let Some(ref clean_name) = clean_section_name {
            self.record_section_beats_per_bar(clean_name, self.beats_per_bar);
        }
        if !is_sub_window {
            self.schedule_pitch_lock_harmony_for_section(win_start, actual_dur);
        }
        // Derived sections (`#drop_b < #drop`) and sub-windows (`last`/`pickup`/`at`) replace earlier
        // track events in their window without letting sub-window fills wipe full-section patterns.
        if is_sub_window {
            self.replace_overridden_sub_window_events(win_start, win_end, &pre_sub_marker_key);
        } else if inherit_base.is_some() {
            self.deduplicate_inherited_section_events(
                &pre_sec_marker_key,
                win_start,
                win_end,
                &inherited_marker_key,
            );
        }
        // Auto transition on section end if specified (scheduled before finish_pre_section_events
        // so transition sweeps/rolls receive `PARAM_SECTION_ORIGIN`, using a marker key so
        // transitions like `#break` / `#riser` that call `events.retain(...)` never panic OOB).
        if let Some(trans_expr) =
            named_args.and_then(|n| n.get("transition").or_else(|| n.get("trans")))
        {
            let style = self.eval_expression(trans_expr, env).as_str();
            let trans_dur = if let Some(d) =
                named_args.and_then(|n| n.get("trans_dur").or_else(|| n.get("transition_dur")))
            {
                self.eval_expression(d, env).as_f64()
            } else {
                self.beats_per_bar
            };
            let pre_trans_key = alloc::format!("__pre_trans_{}", self.inline_counter);
            self.inline_counter += 1;
            for ev in &mut self.events {
                ev.params
                    .insert(pre_trans_key.clone(), serde_json::Value::Bool(true));
            }
            let mut trans_max_dur = self.current_loop_duration;
            transitions::schedule_section_transition(
                &style,
                transitions::TransitionTiming {
                    transition_dur_beats: trans_dur,
                    section_start_beat: self.current_loop_offset,
                    section_dur_beats: actual_dur,
                },
                &mut self.nodes,
                &mut self.connections,
                &mut self.events,
                &mut trans_max_dur,
            );
            for ev in &mut self.events {
                if ev.params.remove(&pre_trans_key).is_none() {
                    ev.params.insert(
                        crate::evaluator::PARAM_TRANSITION_AUX.to_string(),
                        serde_json::Value::Bool(true),
                    );
                }
            }
            self.current_loop_duration = self
                .current_loop_duration
                .max(self.current_loop_offset + actual_dur);
        }
        let mut first_origin_idx = self.events.len();
        if !is_sub_window {
            let origin_val = clean_section_name.as_ref().map(|clean_name| {
                serde_json::Value::String(
                    clean_name
                        .trim_start_matches(['#', ':'])
                        .to_ascii_lowercase(),
                )
            });
            for (idx, ev) in self.events.iter_mut().enumerate() {
                if ev.params.remove(&origin_snap_key).is_none() {
                    if idx < first_origin_idx {
                        first_origin_idx = idx;
                    }
                    ev.params.remove(SUB_WIN_MARKER_KEY);
                    if let Some(ref origin) = origin_val {
                        ev.params
                            .entry(crate::evaluator::PARAM_SECTION_ORIGIN.to_string())
                            .or_insert_with(|| origin.clone());
                    }
                }
            }
        }
        let section_events_start = if has_inherit_or_morph {
            self.finish_pre_section_events(&pre_sec_marker_key, !is_sub_window)
        } else if is_sub_window {
            pre_sec_events_len.min(self.events.len())
        } else {
            first_origin_idx.min(self.events.len())
        };
        let recorded_dur = match morph {
            Some((_, active)) => self.finish_section_morph(
                active,
                section_events_start,
                clean_section_name.as_deref(),
                actual_dur,
            ),
            None => actual_dur,
        };
        if section_bpm_override.is_some() {
            let sec_end = self.current_loop_offset + recorded_dur;
            events_scheduling::schedule_automation(
                "master",
                "bpm",
                crate::evaluator::events_scheduling::AutomationCurve {
                    from: prev_bpm,
                    to: prev_bpm,
                    duration_beats: 0.0,
                    curve: crate::types::constants::CURVE_STEP,
                },
                sec_end,
                &mut self.events,
                &mut self.current_loop_duration,
            );
        }
        if is_sequential
            && !is_section_extension
            && let Some(name) = clean_section_name
        {
            self.last_section_span = Some(SectionSpan {
                name,
                start_beat: self.current_loop_offset,
                dur_beats: recorded_dur,
                events: section_events_start..self.events.len(),
                time_scale: recorded_time_scale,
            });
        }
        for ev in &mut self.events {
            if prev_offset > 1e-6 && ev.time_in_beats < prev_offset - 1e-6 {
                ev.params
                    .insert("__before_loop_offset".to_string(), serde_json::json!(true));
            } else {
                ev.params.remove("__before_loop_offset");
            }
        }
        self.current_loop_offset = prev_offset;
        self.current_section_duration = prev_section_dur;
        self.current_time_scale = prev_time_scale;
        self.root = prev_root;
        self.scale = prev_scale;
        self.beats_per_bar = prev_beats_per_bar;
        env.set(
            crate::visual_shader::ENV_BEATS_PER_BAR_KEY.to_string(),
            RuntimeValue::Number(self.beats_per_bar),
        );
        self.bpm = prev_bpm;
        RuntimeValue::Bool(true)
    }

    /// If `name` resolves to a block `macro` in scope (a kit defined in the standard library or the user
    /// script), expand its statements at the current scope and return `true`. This lets
    /// `use #lofi` / `kit #lofi` (and the `kit:` directive) resolve a std-library-defined kit
    /// BEFORE falling back to the Rust genre-kit table (SPEC §0.7 std-library migration). Lookup is
    /// case-insensitive so `#LoFi` and `#lofi` behave alike.
    pub(crate) fn try_expand_kit_macro(&mut self, name: &str, env: &mut Environment) -> bool {
        let resolved = env.resolve_symbol(name);
        let clean = resolved.trim_start_matches('#').trim_start_matches(':');
        // A kit defined in this file wins over an imported one and is found wherever it is
        // written: canonical order puts the `kit:` setting above the definition.
        let body = if let Some(hoisted) = self
            .hoisted_kit_definitions
            .get(&clean.to_ascii_lowercase())
        {
            hoisted.clone()
        } else if let Some(RuntimeValue::Macro { body }) = env
            .get_case_insensitive(clean)
            .or_else(|| env.get_case_insensitive(resolved))
            .or_else(|| env.get_case_insensitive(name))
        {
            body.as_ref().clone()
        } else {
            return false;
        };
        let crate::types::MacroBody::Block(stmts) = body else {
            return false;
        };
        for stmt in &stmts {
            self.eval_statement(stmt, env);
        }
        true
    }

    /// Records every top-level `kit name = { ... }` definition before evaluation starts.
    pub(crate) fn hoist_kit_definitions(&mut self, stmts: &[crate::types::Statement]) {
        for stmt in stmts {
            if let crate::types::Statement::LegacyMacroDef {
                name,
                body: body @ crate::types::MacroBody::Block(_),
                ..
            } = stmt
            {
                self.hoisted_kit_definitions
                    .insert(name.to_ascii_lowercase(), body.clone());
            }
        }
    }

    pub(crate) fn eval_builtin_kit(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let kit_name = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_str()
        } else if let Some(named) = named_args.and_then(|n| {
            n.get("name")
                .or_else(|| n.get("type"))
                .or_else(|| n.get("kit"))
        }) {
            self.eval_expression(named, env).as_str()
        } else {
            "default".to_string()
        };
        // A stdlib / user block-macro kit of this name shadows the Rust genre-kit table.
        if self.try_expand_kit_macro(&kit_name, env) {
            return RuntimeValue::Bool(true);
        }
        let resolved = env.resolve_symbol(&kit_name);
        crate::evaluator::kits::apply_kit_preset(resolved, &mut self.nodes, &mut self.connections);
        RuntimeValue::Bool(true)
    }

    pub(crate) fn eval_builtin_transition(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let style = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_str()
        } else if let Some(named) =
            named_args.and_then(|n| n.get("style").or_else(|| n.get("type")))
        {
            self.eval_expression(named, env).as_str()
        } else {
            "riser".to_string()
        };
        let trans_dur = if let Some(named) = named_args.and_then(|n| {
            n.get("dur")
                .or_else(|| n.get("duration"))
                .or_else(|| n.get("len"))
        }) {
            self.eval_expression(named, env).as_f64()
        } else if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else {
            4.0
        };
        let section_start = self.current_loop_offset;
        let section_dur = self.current_section_duration.unwrap_or(32.0);
        let pre_trans_key = alloc::format!("__pre_trans_{}", self.inline_counter);
        self.inline_counter += 1;
        for ev in &mut self.events {
            ev.params
                .insert(pre_trans_key.clone(), serde_json::Value::Bool(true));
        }
        let mut trans_max_dur = self.current_loop_duration;
        transitions::schedule_section_transition(
            &style,
            transitions::TransitionTiming {
                transition_dur_beats: trans_dur,
                section_start_beat: section_start,
                section_dur_beats: section_dur,
            },
            &mut self.nodes,
            &mut self.connections,
            &mut self.events,
            &mut trans_max_dur,
        );
        for ev in &mut self.events {
            if ev.params.remove(&pre_trans_key).is_none() {
                ev.params.insert(
                    crate::evaluator::PARAM_TRANSITION_AUX.to_string(),
                    serde_json::Value::Bool(true),
                );
            }
        }
        RuntimeValue::Bool(true)
    }

    pub(crate) fn eval_builtin_automate(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let (target_id, param_name) = if let Some(first) = args.first() {
            let first_val = self.eval_expression(first, env);
            match first_val {
                RuntimeValue::ParamTarget {
                    node_id,
                    param_name,
                } => (node_id, param_name),
                RuntimeValue::Str(s) => {
                    let parts: Vec<&str> = s.split('.').collect();
                    if parts.len() >= 2 {
                        (parts[0].to_string(), parts[1].to_string())
                    } else {
                        (NODE_MASTER.to_string(), s)
                    }
                }
                RuntimeValue::NodeRef(id) => (id, PARAM_CUTOFF.to_string()),
                _ => (NODE_MASTER.to_string(), PARAM_CUTOFF.to_string()),
            }
        } else {
            (NODE_MASTER.to_string(), PARAM_CUTOFF.to_string())
        };
        let from_val = if let Some(from_expr) = named_args.and_then(|n| n.get(PARAM_FROM)) {
            self.eval_expression(from_expr, env).as_f64()
        } else {
            0.0
        };
        let to_val = if let Some(to_expr) = named_args.and_then(|n| n.get(PARAM_TO)) {
            self.eval_expression(to_expr, env).as_f64()
        } else if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else {
            1.0
        };
        let duration_beats = if let Some(dur_expr) = named_args.and_then(|n| {
            n.get("dur")
                .or_else(|| n.get("duration"))
                .or_else(|| n.get("len"))
                .or_else(|| n.get("length"))
        }) {
            self.eval_expression(dur_expr, env).as_f64()
        } else {
            16.0
        };
        let curve = if let Some(c_expr) = named_args.and_then(|n| n.get("curve")) {
            self.eval_expression(c_expr, env).as_str()
        } else {
            "linear".to_string()
        };
        events_scheduling::schedule_automation(
            &target_id,
            &param_name,
            crate::evaluator::events_scheduling::AutomationCurve {
                from: from_val,
                to: to_val,
                duration_beats,
                curve: &curve,
            },
            self.current_loop_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::Bool(true)
    }
}

mod module_instantiation;
