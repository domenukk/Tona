use alloc::{string::ToString, vec::Vec};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        Evaluator,
        constants::{
            EVENT_AUTOMATE, METHOD_STEP, PARAM_CURVE, PARAM_CUTOFF, PARAM_DECAY, PARAM_DRIVE,
            PARAM_DUR, PARAM_DURATION, PARAM_FEEDBACK, PARAM_FREQUENCY, PARAM_FROM, PARAM_GAIN,
            PARAM_MIX, PARAM_PAN, PARAM_PARAMETER, PARAM_RESONANCE, PARAM_THRESHOLD, PARAM_TO,
            PARAM_WAVEFORM, PARAM_WIDTH,
        },
        values::{Environment, RuntimeValue},
    },
    types::{
        Expression,
        constants::{PARAM_END_BEAT, PARAM_START_BEAT},
    },
};

impl Evaluator {
    pub(crate) fn canonical_automation_param_alias(raw: &str) -> alloc::string::String {
        let lower = raw.trim().to_ascii_lowercase();
        if let Some((voice, sub)) = lower.split_once('.')
            && crate::audio_engine_bridge::drum_params::is_known_drum_voice(voice)
        {
            return alloc::format!("{voice}.{}", Self::canonical_automation_param_alias(sub));
        }
        if let Some(&(_, target)) = crate::audio_engine_bridge::module_registry()
            .get_parameter_aliases(audio_engine::modules::names::MODULE_VIDEO_OUT)
            .iter()
            .find(|&&(alias, _)| alias.eq_ignore_ascii_case(&lower))
            && !matches!(
                lower.as_str(),
                "kick" | "snare" | "hat" | "bass" | "lead" | "pad" | "vocal" | "perc" | "fx"
            )
        {
            return target.to_string();
        }
        match lower.as_str() {
            "cut" => PARAM_CUTOFF.to_string(),
            "res" => PARAM_RESONANCE.to_string(),
            "fb" => PARAM_FEEDBACK.to_string(),
            "freq" => PARAM_FREQUENCY.to_string(),
            "vol" | "volume" | "gain_db" | "db" => PARAM_GAIN.to_string(),
            "pan" => PARAM_PAN.to_string(),
            "drv" | "drive" => PARAM_DRIVE.to_string(),
            "mix" => PARAM_MIX.to_string(),
            "dec" | "decay" => PARAM_DECAY.to_string(),
            "wid" | "width" => PARAM_WIDTH.to_string(),
            "thresh" => PARAM_THRESHOLD.to_string(),
            "wave" => PARAM_WAVEFORM.to_string(),
            _ => lower,
        }
    }

    pub(crate) fn dispatch_param_step_seq(
        &mut self,
        (method_lower, target_id, resolved_tgt, canon_param): (&str, &str, &str, &str),
        first: &Expression,
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let seq_obj = RuntimeValue::ParamTarget {
            node_id: resolved_tgt.to_string(),
            param_name: canon_param.to_string(),
        };
        let seq_args = core::slice::from_ref(first);
        self.eval_auto_seq(method_lower, target_id, &seq_obj, seq_args, named_args, env)
    }

    #[must_use]
    pub(crate) fn is_ast_step_seq_arg(expr: &Expression) -> bool {
        match expr {
            Expression::ArrayLiteral { .. } => true,
            Expression::BinaryExpression { operator, left, .. }
                if matches!(operator.as_str(), "*" | "/") =>
            {
                Self::is_ast_step_seq_arg(left)
            }
            _ => false,
        }
    }

    pub(crate) fn eval_auto_seq(
        &mut self,
        method_lower: &str,
        target_id: &str,
        obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let is_param_target = matches!(obj, RuntimeValue::ParamTarget { .. });
        let has_explicit_param = args.len() > 1
            && matches!(
                args.first(),
                Some(Expression::Identifier { .. } | Expression::StringLiteral { .. })
            );

        if !is_param_target
            && !has_explicit_param
            && matches!(method_lower, "steps" | METHOD_STEP | "pattern")
        {
            return None;
        }

        let (raw_tgt, param_name) = match obj {
            RuntimeValue::ParamTarget {
                node_id,
                param_name,
            } => (node_id.clone(), param_name.clone()),
            RuntimeValue::NodeRef(id) => {
                let p_name = if let Some(first_expr) = args.first() {
                    if matches!(
                        first_expr,
                        Expression::Identifier { .. } | Expression::StringLiteral { .. }
                    ) {
                        self.eval_expression(first_expr, env).as_str()
                    } else {
                        PARAM_CUTOFF.to_string()
                    }
                } else {
                    PARAM_CUTOFF.to_string()
                };
                (id.clone(), p_name)
            }
            _ => (target_id.to_string(), PARAM_CUTOFF.to_string()),
        };

        let mut canon_param = Self::canonical_automation_param_alias(&param_name);
        if !is_param_target
            && canon_param.eq_ignore_ascii_case(crate::evaluator::constants::PARAM_DRIVE)
        {
            let _promoted = self.promote_chain_lowpass_to_ladder_for_drive(&raw_tgt);
        }
        let raw_resolved_tgt = if is_param_target {
            raw_tgt
        } else {
            self.resolve_chain_param_node(&raw_tgt, &canon_param)
        };
        let tgt = self.ensure_named_inline_stage_id(&raw_resolved_tgt);
        let af_id = alloc::format!("{tgt}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        let has_companion_filter = self.nodes.contains_key(&af_id);
        if let Some(node) = self.nodes.get_mut(&tgt) {
            let canonical_mod =
                crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
            if crate::audio_engine_bridge::instrument_params::is_filter_topology_module(
                &canonical_mod,
            ) && matches!(canon_param.as_str(), "type" | "filter_type" | "mode")
            {
                if matches!(
                    canonical_mod.as_str(),
                    "LowPass" | "LadderFilter" | "HighPass"
                ) {
                    let default_ft = match canonical_mod.as_str() {
                        "LadderFilter" => 5.0_f64,
                        "HighPass" => 1.0_f64,
                        _ => 0.0_f64,
                    };
                    node.module_type = "ZdfFilter".to_string();
                    node.params
                        .entry("filter_type".to_string())
                        .or_insert_with(|| serde_json::Value::from(default_ft));
                }
                canon_param = "filter_type".to_string();
            } else {
                let preserve_drive = canon_param
                    .eq_ignore_ascii_case(crate::evaluator::constants::PARAM_DRIVE)
                    && (has_companion_filter
                        || canonical_mod == crate::types::constants::MODULE_POLY_SYNTH);
                if !preserve_drive {
                    canon_param = crate::audio_engine_bridge::module_registry()
                        .resolve_parameter_name(&canonical_mod, &canon_param);
                }
            }
        }
        let tgt_module_type = self
            .nodes
            .get(&tgt)
            .map_or_else(alloc::string::String::new, |n| n.module_type.clone());

        let array_expr = if matches!(obj, RuntimeValue::ParamTarget { .. }) {
            args.first()
        } else if args.len() > 1 {
            args.get(1)
        } else {
            args.first()
        };

        let mut weighted_steps: Vec<WeightedAutoSeqStep> = Vec::new();
        let mut grid_step_beats: Option<f64> = None;
        if let Some(expr) = array_expr {
            let (core_expr, div_beats) = self.extract_auto_seq_grid_div(expr, env);
            grid_step_beats = div_beats;
            self.collect_auto_seq_steps(
                (&tgt_module_type, &canon_param, method_lower),
                core_expr,
                &mut weighted_steps,
                env,
            );
        }

        let total_weight: f64 = weighted_steps.iter().map(|s| s.weight).sum();
        if !weighted_steps.is_empty() && total_weight > 0.0 {
            let total_beats = if let Some(dur_expr) = named_args.and_then(|n| {
                n.get(PARAM_DUR)
                    .or_else(|| n.get(PARAM_DURATION))
                    .or_else(|| n.get("bars"))
                    .or_else(|| n.get("len"))
            }) {
                self.eval_expression(dur_expr, env).as_f64()
            } else {
                self.current_section_duration.unwrap_or(self.beats_per_bar)
            };

            self.emit_weighted_auto_seq_events(
                &tgt,
                &canon_param,
                &weighted_steps,
                total_weight,
                total_beats,
                grid_step_beats,
            );
        }
        Some(RuntimeValue::NodeRef(tgt))
    }

    fn extract_auto_seq_grid_div<'a>(
        &mut self,
        expr: &'a Expression,
        env: &mut Environment,
    ) -> (&'a Expression, Option<f64>) {
        if let Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } = expr
            && operator == "/"
        {
            let div = match right.as_ref() {
                Expression::NumberLiteral { value, unit, .. } => {
                    let triplet = unit
                        .as_deref()
                        .is_some_and(|u| u.eq_ignore_ascii_case("t") || u == "triplet");
                    if triplet { *value * 1.5 } else { *value }
                }
                other => self.eval_expression(other, env).as_f64(),
            };
            if div > 0.0 && div.is_finite() {
                return (left, Some(self.beats_per_bar / div));
            }
        }
        (expr, None)
    }

    fn emit_weighted_auto_seq_events(
        &mut self,
        tgt: &str,
        canon_param: &str,
        weighted_steps: &[WeightedAutoSeqStep],
        total_weight: f64,
        total_beats: f64,
        grid_step_beats: Option<f64>,
    ) {
        const AUTO_SEQ_EPS: f64 = 1.0e-6;
        const MIN_STEP_UNIT_WEIGHT: f64 = 0.01;
        let unit_beats = grid_step_beats.unwrap_or(total_beats / total_weight);
        if unit_beats <= 0.0 || !unit_beats.is_finite() {
            return;
        }
        let mut rel_beat = 0.0_f64;
        let mut prev_val: Option<f64> = None;
        let max_steps = if grid_step_beats.is_some() {
            ((total_beats / (unit_beats * MIN_STEP_UNIT_WEIGHT).max(AUTO_SEQ_EPS)).ceil() as usize)
                .saturating_add(1)
        } else {
            weighted_steps.len()
        };

        for step_idx in 0..max_steps {
            if rel_beat >= total_beats - AUTO_SEQ_EPS {
                break;
            }
            let step = weighted_steps[step_idx % weighted_steps.len()];
            let dur = (step.weight * unit_beats)
                .min((total_beats - rel_beat).max(0.0))
                .max(AUTO_SEQ_EPS);
            let resolved_opt = match step.item {
                AutoSeqStepItem::Value(v) => {
                    prev_val = Some(v);
                    Some(v)
                }
                AutoSeqStepItem::HoldPrev => prev_val,
            };
            if let Some(val) = resolved_opt {
                let beat_offset = self.current_loop_offset + rel_beat;
                let mut params = HashMap::new();
                params.insert(canon_param.to_string(), serde_json::Value::from(val));
                params.insert(
                    PARAM_PARAMETER.to_string(),
                    serde_json::Value::from(canon_param),
                );
                params.insert(PARAM_FROM.to_string(), serde_json::Value::from(val));
                params.insert(PARAM_TO.to_string(), serde_json::Value::from(val));
                params.insert(
                    PARAM_START_BEAT.to_string(),
                    serde_json::Value::from(beat_offset),
                );
                params.insert(
                    PARAM_END_BEAT.to_string(),
                    serde_json::Value::from(beat_offset + dur),
                );
                params.insert(
                    PARAM_CURVE.to_string(),
                    serde_json::Value::from(METHOD_STEP),
                );
                params.insert(PARAM_DURATION.to_string(), serde_json::Value::from(dur));
                self.events.push(crate::types::ScheduledEvent {
                    time_in_beats: beat_offset,
                    target_id: tgt.to_string(),
                    event_type: EVENT_AUTOMATE.to_string(),
                    params,
                    source_spans: alloc::vec::Vec::new(),
                });
            }
            rel_beat += dur;
        }
        let end_beat = self.current_loop_offset + total_beats;
        if end_beat > self.current_loop_duration {
            self.current_loop_duration = end_beat;
        }
    }

    fn collect_auto_seq_steps(
        &mut self,
        ctx: (&str, &str, &str),
        expr: &Expression,
        out: &mut Vec<WeightedAutoSeqStep>,
        env: &mut Environment,
    ) {
        if let Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } = expr
        {
            if operator == "*" {
                let count = self.eval_expression(right, env).as_f64().round().max(1.0) as usize;
                let mut sub = Vec::new();
                self.collect_auto_seq_steps(ctx, left, &mut sub, env);
                for _ in 0..count {
                    out.extend_from_slice(&sub);
                }
                return;
            }
            if operator == "/" {
                self.collect_auto_seq_steps(ctx, left, out, env);
                return;
            }
        }

        if let Expression::ArrayLiteral { elements, .. } = expr {
            for el in elements {
                self.eval_single_auto_seq_ast_step(ctx, el, 1.0, out, env);
            }
            return;
        }

        let items_val = self.eval_expression(expr, env);
        match items_val {
            RuntimeValue::Array(arr) => {
                for item in &arr {
                    self.collect_runtime_auto_seq_item(ctx, item, 1.0, out);
                }
            }
            RuntimeValue::Number(_) | RuntimeValue::Str(_) => {
                self.eval_single_auto_seq_ast_step(ctx, expr, 1.0, out, env);
            }
            _ => {}
        }
    }

    fn eval_single_auto_seq_ast_step(
        &mut self,
        ctx: (&str, &str, &str),
        el: &Expression,
        weight_scale: f64,
        out: &mut Vec<WeightedAutoSeqStep>,
        env: &mut Environment,
    ) {
        let (module_type, canon_param, method_lower) = ctx;
        if let Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } = el
            && operator == "*"
        {
            let count = self.eval_expression(right, env).as_f64().round().max(1.0) as usize;
            let mut sub = Vec::new();
            self.eval_single_auto_seq_ast_step(ctx, left, weight_scale, &mut sub, env);
            for _ in 0..count {
                out.extend_from_slice(&sub);
            }
            return;
        }

        if let Expression::ParamLock { target, .. } = el {
            let span = ast_step_span_units(el, self.beats_per_bar) * weight_scale;
            self.eval_single_auto_seq_ast_step(ctx, target, span, out, env);
            return;
        }

        if let Expression::SliceTransform {
            index, duration, ..
        } = el
        {
            let span = duration.unwrap_or(1.0).max(0.01) * weight_scale;
            let raw_val = *index as f64;
            let val = if matches!(method_lower, "gain_db" | "db") {
                f64::from(audio_engine::fast_math::db_to_linear(raw_val as f32))
            } else {
                raw_val
            };
            out.push(WeightedAutoSeqStep {
                weight: span,
                item: AutoSeqStepItem::Value(val),
            });
            return;
        }

        if let Expression::ArrayLiteral { elements, .. } = el {
            let mut sub = Vec::new();
            for sub_el in elements {
                self.eval_single_auto_seq_ast_step(ctx, sub_el, 1.0, &mut sub, env);
            }
            let sub_sum: f64 = sub.iter().map(|s| s.weight).sum::<f64>().max(1.0e-9);
            for mut s in sub {
                s.weight = weight_scale * (s.weight / sub_sum);
                out.push(s);
            }
            return;
        }

        if let Expression::Identifier { name, .. } = el {
            let trimmed = name.trim();
            if matches!(trimmed, "~" | "_" | "." | "rest") {
                out.push(WeightedAutoSeqStep {
                    weight: weight_scale,
                    item: AutoSeqStepItem::HoldPrev,
                });
                return;
            }
            if let Some(tail) = trimmed.strip_prefix('_')
                && !tail.is_empty()
                && tail.chars().all(|c| c.is_ascii_digit())
                && let Ok(steps) = tail.parse::<f64>()
                && steps > 0.0
            {
                out.push(WeightedAutoSeqStep {
                    weight: weight_scale * steps,
                    item: AutoSeqStepItem::HoldPrev,
                });
                return;
            }
        }

        if matches!(method_lower, "gain_db" | "db") {
            let db_val = self.eval_expression(el, env).as_f64();
            let lin = f64::from(audio_engine::fast_math::db_to_linear(db_val as f32));
            out.push(WeightedAutoSeqStep {
                weight: weight_scale,
                item: AutoSeqStepItem::Value(lin),
            });
            return;
        }

        let raw = self.eval_param_value(module_type, canon_param, el, env);
        if let RuntimeValue::Array(sub_arr) = raw {
            let sub_len = (sub_arr.len() as f64).max(1.0);
            for sub_item in &sub_arr {
                self.collect_runtime_auto_seq_item(ctx, sub_item, weight_scale / sub_len, out);
            }
            return;
        }
        let normalized = crate::evaluator::positional_args::normalize_drum_semitone_runtime_val(
            module_type,
            canon_param,
            el,
            raw,
        );
        let coerced = crate::evaluator::coerce_freq_param_value(canon_param, Some(el), normalized);
        let scalar = self.auto_seq_runtime_item_to_f64(ctx, &coerced);
        out.push(WeightedAutoSeqStep {
            weight: weight_scale,
            item: AutoSeqStepItem::Value(scalar),
        });
    }

    fn collect_runtime_auto_seq_item(
        &mut self,
        ctx: (&str, &str, &str),
        item: &RuntimeValue,
        weight: f64,
        out: &mut Vec<WeightedAutoSeqStep>,
    ) {
        let (module_type, canon_param, method_lower) = ctx;
        match item {
            RuntimeValue::Number(n) if *n == 0.0 && n.is_sign_negative() => {
                out.push(WeightedAutoSeqStep {
                    weight,
                    item: AutoSeqStepItem::HoldPrev,
                });
            }
            RuntimeValue::Str(s) if matches!(s.trim(), "_" | "~" | "." | "rest") => {
                out.push(WeightedAutoSeqStep {
                    weight,
                    item: AutoSeqStepItem::HoldPrev,
                });
            }
            RuntimeValue::Array(sub_arr) => {
                let sub_len = (sub_arr.len() as f64).max(1.0);
                for sub_item in sub_arr {
                    self.collect_runtime_auto_seq_item(ctx, sub_item, weight / sub_len, out);
                }
            }
            RuntimeValue::ParamLocked { base, params } => {
                let has_step_len = params.contains_key(crate::parser::patterns::PARAM_STEP_SPAN)
                    || params.contains_key("duration")
                    || params.contains_key("dur");
                let span = if has_step_len {
                    match crate::parser::patterns::runtime_step_length_spec(item) {
                        crate::parser::patterns::StepLengthSpec::Steps(s) => s.max(0.01),
                        crate::parser::patterns::StepLengthSpec::Beats(b) => b.max(0.01),
                    }
                } else {
                    1.0
                };
                if params.contains_key(crate::evaluator::values::PARAM_DB_UNIT_TAG)
                    && !matches!(method_lower, "gain_db" | "db")
                    && crate::audio_engine_bridge::is_linear_amplitude_param(
                        module_type,
                        canon_param,
                    )
                {
                    let lin = f64::from(crate::automation_shape::db_ramp_value_to_linear(
                        base.as_f64() as f32,
                    ));
                    out.push(WeightedAutoSeqStep {
                        weight: weight * span,
                        item: AutoSeqStepItem::Value(lin),
                    });
                } else {
                    self.collect_runtime_auto_seq_item(ctx, base, weight * span, out);
                }
            }
            other => {
                let coerced =
                    crate::evaluator::coerce_freq_param_value(canon_param, None, other.clone());
                let val = self.auto_seq_runtime_item_to_f64(ctx, &coerced);
                out.push(WeightedAutoSeqStep {
                    weight,
                    item: AutoSeqStepItem::Value(val),
                });
            }
        }
    }

    fn auto_seq_runtime_item_to_f64(
        &mut self,
        ctx: (&str, &str, &str),
        item: &RuntimeValue,
    ) -> f64 {
        let (module_type, canon_param, method_lower) = ctx;
        let val = match item {
            RuntimeValue::Number(n) => *n,
            RuntimeValue::Str(s) => {
                let canonical_mod =
                    crate::audio_engine_bridge::resolve_canonical_module(module_type);
                if let Some(num) = crate::evaluator::routing_graph::resolve_symbolic_enum_param(
                    module_type,
                    canon_param,
                    item,
                )
                .or_else(|| {
                    crate::evaluator::routing_graph::resolve_section_symbolic_enum_param(
                        &canonical_mod,
                        canon_param,
                        item,
                    )
                }) {
                    num
                } else if let Some((_, num)) =
                    crate::audio_engine_bridge::resolve_video_out_tag_value(canon_param, s)
                {
                    f64::from(num)
                } else if let Some(n) = crate::theory::parse_note(s) {
                    n.freq
                } else {
                    match s.parse::<f64>() {
                        Ok(parsed) => parsed,
                        Err(err) => {
                            tracing::debug!(token = %s, error = %err, "Non-numeric step-sequence item");
                            let trimmed = s.trim();
                            if !matches!(trimmed, "" | "_" | "~" | "-" | "." | "rest") {
                                let line = self.current_call_loc.line.max(1);
                                let col = self.current_call_loc.column.max(1);
                                self.emit_strict_diag(
                                    alloc::format!(
                                        "Invalid symbolic value '#{}' for parameter '{canon_param}' in step sequence.",
                                        trimmed.trim_start_matches('#')
                                    ),
                                    line,
                                    col,
                                    crate::types::constants::SEVERITY_ERROR,
                                    None,
                                    None,
                                );
                            }
                            0.0
                        }
                    }
                }
            }
            other => other.as_f64(),
        };
        if matches!(method_lower, "gain_db" | "db") {
            f64::from(audio_engine::fast_math::db_to_linear(val as f32))
        } else {
            val
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum AutoSeqStepItem {
    Value(f64),
    HoldPrev,
}

#[derive(Debug, Clone, Copy)]
struct WeightedAutoSeqStep {
    weight: f64,
    item: AutoSeqStepItem,
}

#[must_use]
fn ast_step_span_units(el: &Expression, beats_per_bar: f64) -> f64 {
    match crate::parser::patterns::ast_step_length_spec(el) {
        crate::parser::patterns::StepLengthSpec::Steps(s) => s.max(0.01),
        crate::parser::patterns::StepLengthSpec::Beats(b) => {
            let step_beats = (beats_per_bar / 16.0).max(0.01);
            (b / step_beats).max(0.01)
        }
    }
}

#[cfg(test)]
mod ml39_tests {
    use crate::compile;

    fn collect_cutoff_ramps(
        g: &crate::types::CompiledGraph,
        target: &str,
    ) -> Vec<(f64, f64, f64, f64)> {
        g.events
            .iter()
            .filter(|e| e.event_type == "automate" && e.target_id == target)
            .filter(|e| {
                e.params
                    .get("parameter")
                    .and_then(serde_json::Value::as_str)
                    == Some("cutoff")
            })
            .map(|e| {
                let f = |k| e.params[k].as_f64().unwrap_or(0.0);
                (f("from"), f("to"), f("start_beat"), f("end_beat"))
            })
            .collect()
    }

    #[test]
    fn test_ml39_a_target_only_and_multi_segment_ramps_continue_across_sections() {
        let src = "bpm: 120\nlead = PolySynth(cutoff: 800hz)\n#a 4bars {\n    lead.cutoff -> 2khz\n    lead [C4 _ _ _]\n}\n#b 8bars {\n    lead.cutoff -> 600hz over 4bars -> 3khz over 4bars\n    lead [C4 _ _ _]\n}\n";
        let g = compile(src).graph.expect("compiled graph");
        assert_eq!(
            collect_cutoff_ramps(&g, "lead"),
            alloc::vec![
                (800.0, 2000.0, 0.0, 16.0),
                (2000.0, 600.0, 16.0, 32.0),
                (600.0, 3000.0, 32.0, 48.0)
            ]
        );
    }

    #[test]
    fn test_ml39_b_open_and_close_continue_from_previous_section_cutoff() {
        let src = "bpm: 120\nchords = PolySynth()\nchords_filter = LowPass(cutoff: 620hz)\nchords > chords_filter > out\n#intro 4bars {\n    chords [C4 _ _ _]\n    chords_filter.cutoff -> 1400hz\n}\n#groove 4bars {\n    chords [C4 _ _ _]\n    chords_filter.cutoff -> 800hz\n}\n";
        let g = compile(src).graph.expect("compiled graph");
        assert_eq!(
            collect_cutoff_ramps(&g, "chords_filter"),
            alloc::vec![(620.0, 1400.0, 0.0, 16.0), (1400.0, 800.0, 16.0, 32.0)]
        );
    }

    #[test]
    fn test_ml39_c_step_preserves_16th_grid_on_multi_bar_dur_window() {
        let src = "bpm: 120\nkick = Drum(#kick)\n#intro 4bars {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n}\n";
        let g = compile(src).graph.expect("compiled graph");
        let beats: Vec<f64> = g
            .events
            .iter()
            .filter(|e| e.event_type == "note_on" && e.target_id == "kick")
            .map(|e| e.time_in_beats)
            .collect();
        assert_eq!(beats, (0..16).map(f64::from).collect::<Vec<f64>>());
    }

    #[test]
    fn test_ml39_d_preset_and_sequential_fx_preserve_chain_tail() {
        let src = "bpm: 120\npreset Rhodes = PolySynth(osc: #sine).chorus(0.5hz).reverb(0.3)\nkeys = Rhodes()\ncomp = Compressor()\nkeys > comp > out\nlead = Saw()\nlead.lpf(1.2khz)\nlead.chorus(0.5hz)\n#intro 4bars {\n    keys [C4 _ _ _]\n    lead [G4 _ _ _]\n}\n";
        let g = compile(src).graph.expect("compiled graph");
        let next = |from: &str| {
            g.connections
                .iter()
                .find(|c| c.source_id == from && !c.is_modulation)
                .map(|c| c.target_id.clone())
        };
        let keys_reverb = next(&next("keys").expect("chorus")).expect("reverb");
        assert!(
            g.connections
                .iter()
                .any(|c| c.source_id == keys_reverb && c.target_id == "comp" && !c.is_modulation)
        );
        let lead_chorus = next(&next("lead").expect("lpf")).expect("chorus");
        assert!(
            g.connections
                .iter()
                .any(|c| c.source_id == lead_chorus && !c.is_modulation)
        );
    }
}
