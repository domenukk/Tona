//! Performance macro evaluation (`SPEC.md` §11, `ML.14`).

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    ast::MacroDef,
    evaluator::{
        Environment, Evaluator, Expression, RuntimeValue,
        expressions::song_evaluation::canonical_param_name,
        methods::automation::ParamUnit,
        positional_args::{DrumPitchExprUnit, classify_drum_pitch_expr_unit},
    },
    types::{
        AudioNodeConfig, MacroScalingKind, MacroTargetBinding,
        constants::{MODULE_POLY_SYNTH, PARAM_PITCH, PARAM_TUNE},
    },
};

#[derive(Debug, Clone)]
pub struct PendingMacroTargetSpec {
    pub raw_path: String,
    pub min_raw: f64,
    pub max_raw: f64,
    pub min_expr: Expression,
    pub max_expr: Expression,
    pub applied_to_real_node: bool,
}

#[derive(Debug, Clone)]
pub struct PendingMacroSpec {
    pub name: String,
    pub init_val: f64,
    pub targets: Vec<PendingMacroTargetSpec>,
}

#[derive(Debug, Clone, Copy)]
pub struct MacroTargetExprBounds<'a> {
    pub raw_path: &'a str,
    pub min_expr: &'a Expression,
    pub max_expr: &'a Expression,
    pub min_raw: f64,
    pub max_raw: f64,
}

const fn scaling_kind_for_unit(unit: ParamUnit, min_val: f64, max_val: f64) -> MacroScalingKind {
    match unit {
        ParamUnit::Hz if min_val > 0.0 && max_val > 0.0 => MacroScalingKind::LogHz,
        ParamUnit::Decibels => MacroScalingKind::Decibels,
        ParamUnit::Hz | ParamUnit::Unitless => MacroScalingKind::Linear,
    }
}

fn format_node_macro_value(
    scaled_val: f64,
    unit: ParamUnit,
    module_type: &str,
    canon: &str,
) -> f64 {
    if unit == ParamUnit::Decibels
        && crate::audio_engine_bridge::is_linear_amplitude_param(module_type, canon)
    {
        f64::from(audio_engine::metronome::db_to_linear_gain(
            scaled_val as f32,
        ))
    } else {
        scaled_val
    }
}

/// Infers the parameter unit for a macro target based on its path and boundary expressions.
#[must_use]
pub fn resolve_macro_target_unit(
    target_path: &str,
    min_expr: &Expression,
    max_expr: &Expression,
) -> ParamUnit {
    fn has_unit(expr: &Expression, u_name: &str) -> bool {
        match expr {
            Expression::NumberLiteral { unit: Some(u), .. } => u.eq_ignore_ascii_case(u_name),
            Expression::MemberAccess { property, .. } => property.eq_ignore_ascii_case(u_name),
            Expression::UnaryExpression { argument, .. } => has_unit(argument, u_name),
            _ => false,
        }
    }

    if has_unit(min_expr, "hz")
        || has_unit(min_expr, "khz")
        || has_unit(max_expr, "hz")
        || has_unit(max_expr, "khz")
    {
        return ParamUnit::Hz;
    }

    if has_unit(min_expr, "db")
        || has_unit(max_expr, "db")
        || is_neg_inf_db_expr(min_expr)
        || is_neg_inf_db_expr(max_expr)
    {
        return ParamUnit::Decibels;
    }

    let p = target_path.trim().to_ascii_lowercase();
    let leaf = p.rsplit('.').next().unwrap_or(&p);
    match leaf {
        "cutoff" | "cut" | "lpf" | "hpf" | "freq" | "frequency" | "rate" | "center" | "hz" => {
            ParamUnit::Hz
        }
        "gain" | "gain_db" | "db" | "volume" | "vol" | "level" | "amp" | "threshold" | "thresh" => {
            ParamUnit::Decibels
        }
        _ => ParamUnit::Unitless,
    }
}

/// Evaluates a macro target's parameter value for a normalized knob value $V \in [0.0, 1.0]$.
///
/// - Frequency (`ParamUnit::Hz`): log-Hz (per-octave) scaling: $P(V) = min \cdot (max / min)^V$.
/// - Decibels (`ParamUnit::Decibels`): linear in dB: $P(V) = min + (max - min) \cdot V$.
/// - Unitless: linear in value space: $P(V) = min + (max - min) \cdot V$.
#[must_use]
pub fn eval_macro_knob_value(min: f64, max: f64, v: f64, unit: ParamUnit) -> f64 {
    let clamped_v = v.clamp(0.0, 1.0);
    match unit {
        ParamUnit::Hz if min > 0.0 && max > 0.0 => min * (max / min).powf(clamped_v),
        _ => min + (max - min) * clamped_v,
    }
}

#[must_use]
fn is_neg_inf_db_expr(expr: &Expression) -> bool {
    crate::evaluator::decibels::is_neg_inf_db_expr(expr)
}

#[must_use]
fn expr_has_db_unit(expr: &Expression) -> bool {
    match expr {
        Expression::NumberLiteral { unit: Some(u), .. } => {
            u.eq_ignore_ascii_case("db") || u.eq_ignore_ascii_case("dbfs")
        }
        Expression::MemberAccess { property, .. } => {
            property.eq_ignore_ascii_case("db") || property.eq_ignore_ascii_case("dbfs")
        }
        Expression::Identifier { name, .. } => {
            name.eq_ignore_ascii_case("inf")
                || name.eq_ignore_ascii_case("infdb")
                || name.eq_ignore_ascii_case("infdbfs")
        }
        Expression::UnaryExpression { argument, .. } => expr_has_db_unit(argument),
        _ => false,
    }
}

#[must_use]
fn normalize_db_linear_amp_macro_bounds(
    bounds: MacroTargetExprBounds<'_>,
    min_val: f64,
    max_val: f64,
    has_real_module: bool,
) -> (f64, f64, ParamUnit) {
    const ZERO_AMPLITUDE: f64 = 0.0;
    let min_is_neg_inf = is_neg_inf_db_expr(bounds.min_expr);
    let max_is_neg_inf = is_neg_inf_db_expr(bounds.max_expr);
    let min_has_db = expr_has_db_unit(bounds.min_expr);
    let max_has_db = expr_has_db_unit(bounds.max_expr);
    let min_is_silence = min_is_neg_inf || (!min_has_db && min_val <= ZERO_AMPLITUDE);
    let max_is_silence = max_is_neg_inf || (!max_has_db && max_val <= ZERO_AMPLITUDE);

    if (min_has_db || max_has_db) && (min_is_silence || max_is_silence) {
        let endpoint_to_linear = |has_db: bool, val: f64, is_neg_inf: bool| -> f64 {
            if is_neg_inf {
                ZERO_AMPLITUDE
            } else if has_db {
                f64::from(crate::automation_shape::db_ramp_value_to_linear(val as f32))
            } else {
                val.max(ZERO_AMPLITUDE)
            }
        };
        return (
            endpoint_to_linear(min_has_db, min_val, min_is_neg_inf),
            endpoint_to_linear(max_has_db, max_val, max_is_neg_inf),
            ParamUnit::Unitless,
        );
    }
    if min_has_db != max_has_db {
        let norm_min = if min_has_db {
            min_val
        } else {
            crate::evaluator::methods::automation::linear_amplitude_to_db(min_val)
        };
        let norm_max = if max_has_db {
            max_val
        } else {
            crate::evaluator::methods::automation::linear_amplitude_to_db(max_val)
        };
        return (norm_min, norm_max, ParamUnit::Decibels);
    }
    if !min_has_db && !max_has_db && has_real_module {
        return (min_val, max_val, ParamUnit::Unitless);
    }
    (min_val, max_val, ParamUnit::Decibels)
}

impl Evaluator {
    /// Resolves normalized `(min_val, max_val, unit)` for a performance `macro` target against
    /// the spawned module type of `resolved_node_id` (`R11-F01`, `R11-F02`).
    #[must_use]
    pub(crate) fn resolve_macro_target_bounds(
        &self,
        resolved_node_id: &str,
        param_name: &str,
        bounds: MacroTargetExprBounds<'_>,
    ) -> (f64, f64, ParamUnit) {
        const ZERO_AMPLITUDE: f64 = 0.0;
        let canonical_mod = self
            .nodes
            .get(resolved_node_id)
            .filter(|n| n.module_type != "MacroTarget")
            .or_else(|| {
                bounds
                    .raw_path
                    .split_once('.')
                    .and_then(|(root, _)| self.nodes.get(root))
                    .filter(|n| n.module_type != "MacroTarget")
            })
            .map(|n| crate::audio_engine_bridge::resolve_canonical_module(&n.module_type));

        let (mut min_val, mut max_val) = if let Some(ref canon_mod) = canonical_mod {
            (
                self.normalize_drum_ramp_endpoint(
                    resolved_node_id,
                    canon_mod,
                    param_name,
                    bounds.min_expr,
                    bounds.min_raw,
                ),
                self.normalize_drum_ramp_endpoint(
                    resolved_node_id,
                    canon_mod,
                    param_name,
                    bounds.max_expr,
                    bounds.max_raw,
                ),
            )
        } else {
            (bounds.min_raw, bounds.max_raw)
        };

        let mut unit = resolve_macro_target_unit(bounds.raw_path, bounds.min_expr, bounds.max_expr);
        let leaf = param_name.rsplit('.').next().unwrap_or(param_name);
        let canon = canonical_param_name(param_name);
        let mod_for_amp = canonical_mod.as_deref().unwrap_or("");
        let is_lin_amp = crate::audio_engine_bridge::is_linear_amplitude_param(mod_for_amp, &canon);
        if unit == ParamUnit::Decibels && is_lin_amp {
            (min_val, max_val, unit) = normalize_db_linear_amp_macro_bounds(
                bounds,
                min_val,
                max_val,
                canonical_mod.is_some(),
            );
            if unit == ParamUnit::Unitless {
                return (min_val, max_val, unit);
            }
        }
        let has_semitone_bound = classify_drum_pitch_expr_unit(bounds.min_expr)
            == DrumPitchExprUnit::Semitones
            || classify_drum_pitch_expr_unit(bounds.max_expr) == DrumPitchExprUnit::Semitones;
        if canonical_mod.as_deref() == Some(MODULE_POLY_SYNTH)
            && matches!(leaf, PARAM_PITCH | PARAM_TUNE)
            && has_semitone_bound
            && min_val > ZERO_AMPLITUDE
            && max_val > ZERO_AMPLITUDE
        {
            unit = ParamUnit::Hz;
        }
        (min_val, max_val, unit)
    }

    fn resolve_macro_target_path_promoting(
        &mut self,
        raw_path: &str,
        env: &Environment,
    ) -> (String, String) {
        let (node_id, param_name) = self.resolve_automation_target_path(raw_path, env);
        if canonical_param_name(&param_name) == crate::evaluator::constants::PARAM_DRIVE {
            self.promote_lowpass_node_to_ladder(&node_id);
        }
        (node_id, param_name)
    }

    fn write_static_macro_value_to_node(
        &mut self,
        node_id: &str,
        param_name: &str,
        canon: &str,
        scaled_val: f64,
        unit: ParamUnit,
        only_if_missing: bool,
    ) -> bool {
        let Some(node_val) = self
            .nodes
            .get_mut(node_id)
            .filter(|n| n.module_type != "MacroTarget")
            .map(|node| {
                let canon_mod =
                    crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
                let nv = format_node_macro_value(scaled_val, unit, &node.module_type, canon);
                if only_if_missing {
                    node.params
                        .entry(canon.to_string())
                        .or_insert_with(|| serde_json::Value::from(nv));
                } else {
                    node.params
                        .insert(canon.to_string(), serde_json::Value::from(nv));
                    node.params
                        .insert(param_name.to_string(), serde_json::Value::from(nv));
                    if canon_mod == MODULE_POLY_SYNTH
                        && canon == crate::evaluator::constants::PARAM_DRIVE
                    {
                        let timbre =
                            crate::audio_engine_bridge::scale_polysynth_drive_to_timbre(nv);
                        node.params.insert(
                            crate::types::constants::PARAM_TIMBRE.to_string(),
                            serde_json::Value::from(timbre),
                        );
                    }
                }
                nv
            })
        else {
            return false;
        };
        if !only_if_missing {
            self.sync_static_auto_filter_param(node_id, canon, &RuntimeValue::Number(node_val));
        }
        true
    }

    /// Evaluates a top-level `Statement::MacroDef` (`SPEC.md` §11, `ML.14`, `M22.1`).
    pub(crate) fn eval_macro_def(&mut self, macro_def: &MacroDef, env: &mut Environment) {
        let init_val = self.eval_expression(&macro_def.initial_value, env).as_f64();
        env.set(macro_def.name.clone(), RuntimeValue::Number(init_val));

        match serde_json::to_string(macro_def) {
            Ok(json) => {
                env.set(
                    format!("__macro_def_{}", macro_def.name),
                    RuntimeValue::Str(json),
                );
            }
            Err(err) => {
                tracing::warn!(macro_name = %macro_def.name, error = %err, "Failed to serialize MacroDef into environment");
            }
        }

        let mut pending_targets = Vec::with_capacity(macro_def.targets.len());
        for target in &macro_def.targets {
            let min_raw = self.eval_expression(&target.min, env).as_f64();
            let max_raw = self.eval_expression(&target.max, env).as_f64();
            let (resolved_node_id, param_name) =
                self.resolve_macro_target_path_promoting(&target.path, env);
            let (min_val, max_val, unit) = self.resolve_macro_target_bounds(
                &resolved_node_id,
                &param_name,
                MacroTargetExprBounds {
                    raw_path: &target.path,
                    min_expr: &target.min,
                    max_expr: &target.max,
                    min_raw,
                    max_raw,
                },
            );
            let scaled_val = eval_macro_knob_value(min_val, max_val, init_val, unit);
            let canon = canonical_param_name(&param_name);

            let applied_to_real_node = if self.write_static_macro_value_to_node(
                &resolved_node_id,
                &param_name,
                &canon,
                scaled_val,
                unit,
                false,
            ) {
                true
            } else {
                if !self.nodes.contains_key(&resolved_node_id) {
                    let mut node_cfg = AudioNodeConfig {
                        id: resolved_node_id.clone(),
                        module_type: "MacroTarget".to_string(),
                        params: HashMap::new(),
                    };
                    node_cfg
                        .params
                        .insert(canon.to_string(), serde_json::Value::from(scaled_val));
                    node_cfg
                        .params
                        .insert(param_name.clone(), serde_json::Value::from(scaled_val));
                    self.nodes.insert(resolved_node_id.clone(), node_cfg);
                } else if let Some(mt_node) = self.nodes.get_mut(&resolved_node_id) {
                    mt_node
                        .params
                        .insert(canon.to_string(), serde_json::Value::from(scaled_val));
                    mt_node
                        .params
                        .insert(param_name.clone(), serde_json::Value::from(scaled_val));
                }
                false
            };

            if !applied_to_real_node && let Some((root, _)) = target.path.split_once('.') {
                let root_id = match env.get(root) {
                    Some(RuntimeValue::NodeRef(id)) => id.clone(),
                    _ => root.to_string(),
                };
                let _applied_root = self.write_static_macro_value_to_node(
                    &root_id,
                    &param_name,
                    &canon,
                    scaled_val,
                    unit,
                    false,
                );
            }

            pending_targets.push(PendingMacroTargetSpec {
                raw_path: target.path.clone(),
                min_raw,
                max_raw,
                min_expr: target.min.clone(),
                max_expr: target.max.clone(),
                applied_to_real_node,
            });
        }

        self.pending_macro_specs.push(PendingMacroSpec {
            name: macro_def.name.clone(),
            init_val,
            targets: pending_targets,
        });
    }

    /// Applies any Order-4 `macro` initial values declared above `track_name` as soon as `track_name`
    /// is bound (`F-06`), matching below-track macro declaration semantics.
    pub(crate) fn apply_pending_macros_for_track(&mut self, track_name: &str, env: &Environment) {
        if self.pending_macro_specs.is_empty() {
            return;
        }
        let mut raw_entries: Vec<(usize, usize, String, f64, Expression, Expression, f64)> =
            Vec::new();
        for (s_idx, spec) in self.pending_macro_specs.iter().enumerate() {
            for (t_idx, tgt) in spec.targets.iter().enumerate() {
                let root = tgt
                    .raw_path
                    .split('.')
                    .next()
                    .unwrap_or(tgt.raw_path.as_str());
                if root.eq_ignore_ascii_case(track_name) {
                    raw_entries.push((
                        s_idx,
                        t_idx,
                        tgt.raw_path.clone(),
                        tgt.min_raw,
                        tgt.min_expr.clone(),
                        tgt.max_expr.clone(),
                        tgt.max_raw,
                    ));
                }
            }
        }
        for (s_idx, t_idx, raw_path, min_raw, min_expr, max_expr, max_raw) in raw_entries {
            let init_val = self.pending_macro_specs[s_idx].init_val;
            let (resolved_node_id, param_name) =
                self.resolve_macro_target_path_promoting(&raw_path, env);
            let (min_val, max_val, unit) = self.resolve_macro_target_bounds(
                &resolved_node_id,
                &param_name,
                MacroTargetExprBounds {
                    raw_path: &raw_path,
                    min_expr: &min_expr,
                    max_expr: &max_expr,
                    min_raw,
                    max_raw,
                },
            );
            let scaled_val = eval_macro_knob_value(min_val, max_val, init_val, unit);
            let canon = canonical_param_name(&param_name);
            let mut applied = self.write_static_macro_value_to_node(
                &resolved_node_id,
                &param_name,
                &canon,
                scaled_val,
                unit,
                false,
            );
            if !applied && let Some((root, _)) = raw_path.split_once('.') {
                applied = self.write_static_macro_value_to_node(
                    root,
                    &param_name,
                    &canon,
                    scaled_val,
                    unit,
                    false,
                );
            }
            if applied {
                self.pending_macro_specs[s_idx].targets[t_idx].applied_to_real_node = true;
            }
        }
    }

    #[must_use]
    fn macro_initial_knob(&mut self, macro_def: &MacroDef, env: &mut Environment) -> f64 {
        let recorded = self
            .pending_macro_specs
            .iter()
            .rev()
            .find(|s| s.name == macro_def.name)
            .map(|s| s.init_val);
        recorded
            .unwrap_or_else(|| self.eval_expression(&macro_def.initial_value, env).as_f64())
            .clamp(0.0, 1.0)
    }

    /// Evaluates `energy = <val>` for a declared performance macro (`SPEC.md` §11, `F-06`).
    pub(crate) fn eval_macro_set(
        &mut self,
        macro_def: &MacroDef,
        knob_val: f64,
        env: &mut Environment,
    ) {
        let clamped = knob_val.clamp(0.0, 1.0);
        let in_section = self.current_section_duration.is_some();
        let is_sequential = matches!(
            self.opening_song_section,
            super::OpeningSongSection::Sequential
        );
        if !in_section || is_sequential {
            env.set(macro_def.name.clone(), RuntimeValue::Number(clamped));
        }
        let write_static = !in_section || self.is_at_opening_song_beat();
        for target in &macro_def.targets {
            let (node_id, param_name) = self.resolve_macro_target_path_promoting(&target.path, env);
            let canon = canonical_param_name(&param_name);
            let min_raw = self.eval_expression(&target.min, env).as_f64();
            let max_raw = self.eval_expression(&target.max, env).as_f64();
            let (min_val, max_val, unit) = self.resolve_macro_target_bounds(
                &node_id,
                &param_name,
                MacroTargetExprBounds {
                    raw_path: &target.path,
                    min_expr: &target.min,
                    max_expr: &target.max,
                    min_raw,
                    max_raw,
                },
            );
            let scaled_val = eval_macro_knob_value(min_val, max_val, clamped, unit);
            let tgt_mod = self
                .nodes
                .get(&node_id)
                .map_or("", |n| n.module_type.as_str());
            let is_db_lin = unit == ParamUnit::Decibels
                && crate::audio_engine_bridge::is_linear_amplitude_param(tgt_mod, &canon);
            let node_val = format_node_macro_value(scaled_val, unit, tgt_mod, &canon);
            if in_section {
                let evt_val = if is_db_lin { scaled_val } else { node_val };
                crate::evaluator::events_scheduling::schedule_automation(
                    &node_id,
                    &canon,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: evt_val,
                        to: evt_val,
                        duration_beats: 0.0,
                        curve: crate::types::constants::CURVE_STEP,
                    },
                    self.current_loop_offset,
                    &mut self.events,
                    &mut self.current_loop_duration,
                );
                if let Some(last_evt) = self.events.last_mut() {
                    last_evt
                        .params
                        .insert("source".to_string(), serde_json::Value::from("section"));
                    if is_db_lin {
                        last_evt
                            .params
                            .insert("unit".to_string(), serde_json::Value::from("db"));
                    }
                }
            }
            if write_static {
                let _applied = self.write_static_macro_value_to_node(
                    &node_id,
                    &param_name,
                    &canon,
                    scaled_val,
                    unit,
                    false,
                );
            }
        }
    }

    /// Evaluates a 1-value (`energy -> 1.0`) or 2-value (`energy 0.0 -> 1.0`) section macro ramp (`F-06`).
    pub(crate) fn eval_macro_sweep(
        &mut self,
        macro_def: &MacroDef,
        sweep_expr: &Expression,
        omit_first_from: bool,
        env: &mut Environment,
    ) -> RuntimeValue {
        let mut segments = Vec::new();
        crate::evaluator::methods::automation::collect_sweep_segs(sweep_expr, &mut segments);
        let chain_curve = segments.iter().rev().find_map(|s| s.curve.clone());
        let init_knob = self.macro_initial_knob(macro_def, env);
        let is_sequential = matches!(
            self.opening_song_section,
            super::OpeningSongSection::Sequential
        );
        let mut accumulated_dur = 0.0;
        let mut cur_knob = env
            .get(&macro_def.name)
            .map_or(init_knob, RuntimeValue::as_f64)
            .clamp(0.0, 1.0);

        for (idx, seg) in segments.into_iter().enumerate() {
            let explicit_from_knob = (!omit_first_from || idx > 0).then(|| {
                self.eval_expression(&seg.from, env)
                    .as_f64()
                    .clamp(0.0, 1.0)
            });
            let k_to = self.eval_expression(&seg.to, env).as_f64().clamp(0.0, 1.0);
            let seg_dur_beats = if let Some(ref d) = seg.dur {
                self.eval_expression(d, env).as_f64()
            } else {
                let sec_dur = self.current_section_duration.unwrap_or(16.0);
                if accumulated_dur < sec_dur - 1e-6 {
                    sec_dur - accumulated_dur
                } else {
                    sec_dur
                }
            };
            let curve_str = seg.curve.or_else(|| chain_curve.clone()).map_or_else(
                || "smooth".to_string(),
                |c| {
                    self.eval_expression(&c, env)
                        .as_str()
                        .trim_start_matches('#')
                        .to_string()
                },
            );
            let seg_start_beat = self.current_loop_offset + accumulated_dur;
            self.schedule_macro_sweep_targets(
                macro_def,
                (explicit_from_knob, cur_knob, init_knob, k_to),
                (seg_start_beat, seg_dur_beats, curve_str.as_str()),
                env,
            );
            cur_knob = k_to;
            if self.current_section_duration.is_none() || is_sequential {
                env.set(macro_def.name.clone(), RuntimeValue::Number(cur_knob));
            }
            accumulated_dur += seg_dur_beats;
        }
        RuntimeValue::Number(cur_knob)
    }

    #[must_use]
    fn resolve_macro_sweep_start_val(
        &self,
        node_param: (&str, &str),
        bounds_unit: (f64, f64, ParamUnit),
        knobs: (Option<f64>, f64, f64),
        beat_ctx: (f64, Option<f64>),
        is_db_lin: bool,
    ) -> (f64, bool) {
        let (node_id, canon) = node_param;
        let (min_val, max_val, unit) = bounds_unit;
        let (explicit_from_knob, cur_knob, init_scaled) = knobs;
        let (seg_start_beat, min_sec_beat) = beat_ctx;
        if let Some(k_from) = explicit_from_knob {
            (eval_macro_knob_value(min_val, max_val, k_from, unit), false)
        } else if let Some(sec_min) = min_sec_beat {
            if let Some(prev_val) = Self::lookup_param_value_in_events(
                &self.events,
                node_id,
                canon,
                seg_start_beat,
                Some(sec_min),
            ) {
                let prev_scaled = if is_db_lin {
                    crate::evaluator::methods::automation::linear_amplitude_to_db(prev_val)
                } else {
                    prev_val
                };
                (prev_scaled, false)
            } else {
                (init_scaled, true)
            }
        } else {
            let raw_cur = self.current_param_value_at(
                node_id,
                canon,
                seg_start_beat,
                eval_macro_knob_value(min_val, max_val, cur_knob, unit),
            );
            let cur_scaled = if is_db_lin {
                crate::evaluator::methods::automation::linear_amplitude_to_db(raw_cur)
            } else {
                raw_cur
            };
            (cur_scaled, false)
        }
    }

    fn schedule_macro_sweep_targets(
        &mut self,
        macro_def: &MacroDef,
        knobs: (Option<f64>, f64, f64, f64),
        timing: (f64, f64, &str),
        env: &mut Environment,
    ) {
        let (explicit_from_knob, cur_knob, init_knob, k_to) = knobs;
        let (seg_start_beat, seg_dur_beats, curve_str) = timing;
        let min_sec_beat = self.enclosing_section_min_beat(seg_start_beat);

        for target in &macro_def.targets {
            let (node_id, param_name) = self.resolve_macro_target_path_promoting(&target.path, env);
            let canon = canonical_param_name(&param_name);
            let min_raw = self.eval_expression(&target.min, env).as_f64();
            let max_raw = self.eval_expression(&target.max, env).as_f64();
            let (min_val, max_val, unit) = self.resolve_macro_target_bounds(
                &node_id,
                &param_name,
                MacroTargetExprBounds {
                    raw_path: &target.path,
                    min_expr: &target.min,
                    max_expr: &target.max,
                    min_raw,
                    max_raw,
                },
            );
            let init_scaled = eval_macro_knob_value(min_val, max_val, init_knob, unit);
            let to_scaled = eval_macro_knob_value(min_val, max_val, k_to, unit);
            let tgt_mod = self
                .nodes
                .get(&node_id)
                .map_or("", |n| n.module_type.as_str());
            let is_db_lin = unit == ParamUnit::Decibels
                && crate::audio_engine_bridge::is_linear_amplitude_param(tgt_mod, &canon);
            let is_log_hz_non_freq = unit == ParamUnit::Hz
                && min_val > 0.0
                && max_val > 0.0
                && !crate::automation_shape::is_frequency_parameter(&canon);
            let init_for_node = format_node_macro_value(init_scaled, unit, tgt_mod, &canon);
            let (from_scaled, is_song_implicit) = self.resolve_macro_sweep_start_val(
                (&node_id, &canon),
                (min_val, max_val, unit),
                (explicit_from_knob, cur_knob, init_scaled),
                (seg_start_beat, min_sec_beat),
                is_db_lin,
            );

            crate::evaluator::events_scheduling::schedule_automation(
                &node_id,
                &canon,
                crate::evaluator::events_scheduling::AutomationCurve {
                    from: from_scaled,
                    to: to_scaled,
                    duration_beats: seg_dur_beats,
                    curve: curve_str,
                },
                seg_start_beat,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            if let Some(last_evt) = self.events.last_mut() {
                last_evt
                    .params
                    .insert("source".to_string(), serde_json::Value::from("section"));
                if is_db_lin {
                    last_evt
                        .params
                        .insert("unit".to_string(), serde_json::Value::from("db"));
                } else if is_log_hz_non_freq {
                    last_evt
                        .params
                        .insert("unit".to_string(), serde_json::Value::from("hz"));
                }
                if is_song_implicit {
                    last_evt
                        .params
                        .insert("implicit_from".to_string(), serde_json::Value::from(true));
                    last_evt.params.insert(
                        "implicit_fallback".to_string(),
                        serde_json::Value::from(init_for_node),
                    );
                }
            }
        }
    }

    /// Resolves all declared performance macro targets against the finalized node topology (`M22.1`),
    /// ensuring macros declared above track declarations bind to real spawned DSP nodes.
    pub(crate) fn finalize_macro_bindings(
        &mut self,
        env: &Environment,
    ) -> HashMap<String, Vec<MacroTargetBinding>> {
        let mut resolved_map: HashMap<String, Vec<MacroTargetBinding>> = HashMap::new();
        if self.pending_macro_specs.is_empty() {
            return resolved_map;
        }
        let specs = self.pending_macro_specs.clone();
        for spec in specs {
            let mut bindings = Vec::with_capacity(spec.targets.len());
            for tgt in spec.targets {
                let (mut resolved_node_id, param_name) =
                    self.resolve_macro_target_path_promoting(&tgt.raw_path, env);
                let canon = canonical_param_name(&param_name);
                if !self.nodes.contains_key(&resolved_node_id)
                    && let Some((root, _)) = tgt.raw_path.split_once('.')
                    && self.nodes.contains_key(root)
                {
                    resolved_node_id = root.to_string();
                }
                let (min_val, max_val, unit) = self.resolve_macro_target_bounds(
                    &resolved_node_id,
                    &param_name,
                    MacroTargetExprBounds {
                        raw_path: &tgt.raw_path,
                        min_expr: &tgt.min_expr,
                        max_expr: &tgt.max_expr,
                        min_raw: tgt.min_raw,
                        max_raw: tgt.max_raw,
                    },
                );
                let scaling = scaling_kind_for_unit(unit, min_val, max_val);
                let init_scaled = eval_macro_knob_value(min_val, max_val, spec.init_val, unit);
                let _applied = self.write_static_macro_value_to_node(
                    &resolved_node_id,
                    &param_name,
                    &canon,
                    init_scaled,
                    unit,
                    tgt.applied_to_real_node,
                );
                bindings.push(MacroTargetBinding {
                    target_node: resolved_node_id,
                    target_param: param_name,
                    min_val,
                    max_val,
                    scaling,
                });
            }
            resolved_map.insert(spec.name, bindings);
        }
        resolved_map
    }
}
